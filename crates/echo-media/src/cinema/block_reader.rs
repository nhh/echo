//! Liest eine Quelle in Bloecken und behaelt die letzten davon. MP4 springt
//! bei jedem Sample, und Ton und Bild liegen oft ein Stueck auseinander: ein
//! `BufReader` wuerfe bei jedem Sprung seinen Puffer weg und laese neu. Bei
//! einer Datei vom Server (echo-386) waere jeder davon eine neue Verbindung.

use std::collections::VecDeque;
use std::io::{self, BufRead, Read, Seek, SeekFrom};

/// Gross genug fuer ruhiges Lesen von NAS und Server, klein genug, dass der
/// erste Block eines Videos sofort da ist.
const BLOCK_BYTES: usize = 512 * 1024;
/// Zusammen 12 MiB: ein paar Sekunden Abstand zwischen Ton und Bild.
const KEPT_BLOCKS: usize = 24;

/// Was ein Demuxer lesen kann: eine lokale Datei oder eine vom Server.
pub trait MediaSource: Read + Seek + Send {}

impl<T: Read + Seek + Send> MediaSource for T {}

struct Block {
    index: u64,
    bytes: Vec<u8>,
}

pub(super) struct BlockReader {
    source: Box<dyn MediaSource>,
    len: u64,
    position: u64,
    /// Zuletzt benutzte hinten.
    blocks: VecDeque<Block>,
}

impl BlockReader {
    pub(super) fn new(mut source: Box<dyn MediaSource>) -> io::Result<Self> {
        let len = source.seek(SeekFrom::End(0))?;
        Ok(Self {
            source,
            len,
            position: 0,
            blocks: VecDeque::with_capacity(KEPT_BLOCKS),
        })
    }

    pub(super) fn len(&self) -> u64 {
        self.len
    }

    /// Bringt den Block nach hinten und laedt ihn, wenn er fehlt.
    fn touch(&mut self, index: u64) -> io::Result<()> {
        if self.blocks.back().is_some_and(|b| b.index == index) {
            return Ok(());
        }
        if let Some(at) = self.blocks.iter().position(|b| b.index == index) {
            if let Some(block) = self.blocks.remove(at) {
                self.blocks.push_back(block);
            }
            return Ok(());
        }
        // Nach einer langen Pause kann die Verbindung zum Server weg sein;
        // der zweite Versuch holt eine neue.
        let bytes = self.load(index).or_else(|_| self.load(index))?;
        if self.blocks.len() >= KEPT_BLOCKS {
            self.blocks.pop_front();
        }
        self.blocks.push_back(Block { index, bytes });
        Ok(())
    }

    fn load(&mut self, index: u64) -> io::Result<Vec<u8>> {
        let start = index * BLOCK_BYTES as u64;
        let wanted = usize::try_from(self.len.saturating_sub(start))
            .unwrap_or(BLOCK_BYTES)
            .min(BLOCK_BYTES);
        let mut bytes = vec![0u8; wanted];
        self.source.seek(SeekFrom::Start(start))?;
        self.source.read_exact(&mut bytes)?;
        Ok(bytes)
    }
}

impl BufRead for BlockReader {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if self.position >= self.len {
            return Ok(&[]);
        }
        let block = BLOCK_BYTES as u64;
        self.touch(self.position / block)?;
        let offset = usize::try_from(self.position % block).unwrap_or(0);
        Ok(self
            .blocks
            .back()
            .and_then(|b| b.bytes.get(offset..))
            .unwrap_or_default())
    }

    fn consume(&mut self, amount: usize) {
        self.position += amount as u64;
    }
}

impl Read for BlockReader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let available = self.fill_buf()?;
        let count = available.len().min(buffer.len());
        buffer[..count].copy_from_slice(&available[..count]);
        self.consume(count);
        Ok(count)
    }
}

impl Seek for BlockReader {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.position = match to {
            SeekFrom::Start(offset) => Some(offset),
            SeekFrom::End(delta) => self.len.checked_add_signed(delta),
            SeekFrom::Current(delta) => self.position.checked_add_signed(delta),
        }
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        Ok(self.position)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    /// Zaehlt die Spruenge und scheitert beim ersten Lesen.
    struct Flaky {
        inner: Cursor<Vec<u8>>,
        seeks: Arc<AtomicUsize>,
        failed: bool,
    }

    impl Read for Flaky {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            if !std::mem::replace(&mut self.failed, true) {
                return Err(io::Error::other("weg"));
            }
            self.inner.read(buffer)
        }
    }

    impl Seek for Flaky {
        fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
            self.seeks.fetch_add(1, Ordering::Relaxed);
            self.inner.seek(to)
        }
    }

    #[test]
    fn jumping_between_two_places_reads_each_block_once() {
        let data: Vec<u8> = (0..3 * BLOCK_BYTES + 100)
            .map(|i| u8::try_from(i % 251).unwrap_or(0))
            .collect();
        let seeks = Arc::new(AtomicUsize::new(0));
        let source = Flaky {
            inner: Cursor::new(data.clone()),
            seeks: Arc::clone(&seeks),
            failed: false,
        };
        let mut reader = BlockReader::new(Box::new(source)).unwrap();
        assert_eq!(reader.len(), data.len() as u64);
        let far = 2 * BLOCK_BYTES + 7;
        for step in 0..50usize {
            for start in [step * 10, far + step * 10] {
                let mut got = [0u8; 10];
                reader.seek(SeekFrom::Start(start as u64)).unwrap();
                reader.read_exact(&mut got).unwrap();
                assert_eq!(got, data[start..start + 10]);
            }
        }
        // Laenge, der gescheiterte Versuch und zwei Bloecke.
        assert_eq!(seeks.load(Ordering::Relaxed), 4);

        let mut all = Vec::new();
        reader.seek(SeekFrom::Start(0)).unwrap();
        reader.read_to_end(&mut all).unwrap();
        assert_eq!(all, data);
        assert_eq!(reader.read(&mut [0u8; 4]).unwrap(), 0);
        assert!(reader.seek(SeekFrom::Current(i64::MIN)).is_err());
    }
}
