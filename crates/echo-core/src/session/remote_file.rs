//! Eine Datei des Servers als `Read + Seek` (echo-178), fuer Demuxer, die
//! blockierend lesen. Der C#-Vorgaenger hatte dafuer einen kleinen
//! HTTP-Server auf Loopback, weil Media Foundation nur Adressen oeffnet;
//! die Decoder hier sind Rust und lesen direkt.
//!
//! Jeder Sprung, der nicht kurz nach vorn geht, legt auf und holt ab der
//! neuen Stelle eine neue Datenverbindung, erst beim naechsten Lesen.

use std::io::{self, Read, Seek, SeekFrom};
use std::sync::mpsc;

use super::Session;
use super::data_connection::RemoteRead;

/// Ein Sprung nach vorn bis hierhin wird gelesen und verworfen; das ist
/// schneller als eine neue Verbindung.
const SKIP_INSTEAD_OF_REOPEN: u64 = 256 * 1024;

/// So viel liest ein einzelner Schritt hoechstens; der Puffer wandert dafuer
/// einmal ueber die Laufzeit.
const MAX_READ_BYTES: usize = 1024 * 1024;

/// Blockiert den rufenden Thread, bis die Bytes da sind: fuer Decoder-Threads,
/// nicht fuer die Oberflaeche und nicht fuer tokio-Threads.
#[derive(Debug)]
pub struct RemoteFile {
    session: Session,
    runtime: tokio::runtime::Handle,
    file_id: String,
    size: u64,
    position: u64,
    reader: Option<RemoteRead>,
}

impl RemoteFile {
    pub(super) fn new(
        session: Session,
        runtime: tokio::runtime::Handle,
        file_id: &str,
        size: u64,
    ) -> Self {
        Self {
            session,
            runtime,
            file_id: file_id.to_owned(),
            size,
            position: 0,
            reader: None,
        }
    }

    #[must_use]
    pub fn len(&self) -> u64 {
        self.size
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.size == 0
    }

    /// Fuehrt `work` auf der Laufzeit der Session aus und wartet darauf.
    /// Ueber einen Kanal statt `block_on`: das geriete auf einem Thread der
    /// Laufzeit in Panik.
    fn wait<T: Send + 'static>(
        &self,
        work: impl Future<Output = T> + Send + 'static,
    ) -> io::Result<T> {
        let (done, result) = mpsc::sync_channel(1);
        self.runtime.spawn(async move {
            let _ = done.send(work.await);
        });
        result
            .recv()
            .map_err(|_| io::Error::other("Die Verbindung ist weg."))
    }

    fn open(&mut self) -> io::Result<RemoteRead> {
        if let Some(reader) = self.reader.take() {
            return Ok(reader);
        }
        let (session, file_id, offset) =
            (self.session.clone(), self.file_id.clone(), self.position);
        self.wait(async move { session.open_file(&file_id, offset).await })?
            .map_err(io::Error::other)
    }

    fn skip(&mut self, bytes: u64) -> io::Result<()> {
        let mut sink = vec![0u8; usize::try_from(bytes).unwrap_or(0)];
        self.read_exact(&mut sink)
    }
}

impl Read for RemoteFile {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.position >= self.size || buffer.is_empty() {
            return Ok(0);
        }
        let mut reader = self.open()?;
        let wanted = buffer.len().min(MAX_READ_BYTES);
        let (reader, read) = self.wait(async move {
            let mut chunk = vec![0u8; wanted];
            let read = reader.read(&mut chunk).await.map(|n| {
                chunk.truncate(n);
                chunk
            });
            (reader, read)
        })?;
        let chunk = read.map_err(io::Error::other)?;
        buffer[..chunk.len()].copy_from_slice(&chunk);
        self.position += chunk.len() as u64;
        self.reader = Some(reader);
        Ok(chunk.len())
    }
}

impl Seek for RemoteFile {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let target = match to {
            SeekFrom::Start(offset) => Some(offset),
            SeekFrom::End(delta) => self.size.checked_add_signed(delta),
            SeekFrom::Current(delta) => self.position.checked_add_signed(delta),
        }
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?
        .min(self.size);
        match target.checked_sub(self.position) {
            Some(0) => {}
            Some(ahead) if ahead <= SKIP_INSTEAD_OF_REOPEN && self.reader.is_some() => {
                self.skip(ahead)?;
            }
            _ => {
                self.reader = None;
                self.position = target;
            }
        }
        Ok(self.position)
    }
}
