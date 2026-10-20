//! Ein aufgenommenes Bild und wohin es geht.

use std::time::Duration;

/// BGRA, 8 Bit je Kanal.
pub const BYTES_PER_PIXEL: usize = 4;

/// Ein Bild in BGRA, Zeile an Zeile ohne Polster (`width * 4` Bytes je
/// Zeile). Geliehen: wer es behalten will, kopiert es.
#[derive(Debug, Clone, Copy)]
pub struct BgraFrame<'a> {
    pub width: u32,
    pub height: u32,
    pub data: &'a [u8],
    /// Zeit der Aufnahme auf der Systemuhr, fuer Takt und Lippen-Sync.
    pub timestamp: Duration,
}

/// Bekommt die Bilder auf dem Aufnahme-Thread von Windows. Soll schnell
/// zurueckkehren; sonst laesst Windows Bilder aus.
pub trait FrameSink: Send + 'static {
    fn frame(&mut self, frame: &BgraFrame<'_>);

    /// Das Fenster wurde geschlossen; es kommen keine Bilder mehr.
    fn closed(&mut self) {}
}

impl<F: FnMut(&BgraFrame<'_>) + Send + 'static> FrameSink for F {
    fn frame(&mut self, frame: &BgraFrame<'_>) {
        self(frame);
    }
}

/// Die Zeilen eines Bilds ohne das Polster am Zeilenende, das die
/// Grafikkarte anhaengt. Ohne Polster ist das die Quelle selbst; sonst wird
/// in `packed` kopiert, das nur beim ersten Bild einer Groesse waechst.
#[must_use]
pub fn pack_rows<'a>(
    source: &'a [u8],
    row_pitch: usize,
    width: u32,
    height: u32,
    packed: &'a mut Vec<u8>,
) -> &'a [u8] {
    let row = usize::try_from(width).unwrap_or(0) * BYTES_PER_PIXEL;
    let rows = usize::try_from(height).unwrap_or(0);
    let size = row * rows;
    if row_pitch == row && source.len() >= size {
        return &source[..size];
    }
    packed.resize(size, 0);
    for (y, target) in packed.chunks_exact_mut(row.max(1)).take(rows).enumerate() {
        let start = y * row_pitch;
        if let Some(line) = source.get(start..start + row) {
            target.copy_from_slice(line);
        } else {
            target.fill(0);
        }
    }
    packed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_without_padding_are_passed_through() {
        let source: Vec<u8> = (0..32).collect();
        let mut packed = Vec::new();
        let rows = pack_rows(&source, 8, 2, 4, &mut packed);
        assert_eq!(rows, &source[..]);
        assert!(packed.is_empty(), "nichts kopiert");
    }

    #[test]
    fn padding_is_cut_away() {
        // 2 Pixel breit, 3 Zeilen, je Zeile 4 Bytes Polster.
        let source: Vec<u8> = (0..36).collect();
        let mut packed = Vec::new();
        let rows = pack_rows(&source, 12, 2, 3, &mut packed).to_vec();
        let expected: Vec<u8> = (0..8).chain(12..20).chain(24..32).collect();
        assert_eq!(rows, expected);
    }

    #[test]
    fn a_short_source_leaves_missing_rows_black() {
        let source = vec![9u8; 12];
        let mut packed = Vec::new();
        let rows = pack_rows(&source, 12, 2, 2, &mut packed);
        assert_eq!(&rows[..8], &[9; 8]);
        assert_eq!(&rows[8..], &[0; 8]);
    }

    #[test]
    fn closures_are_sinks() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let count = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&count);
        let mut sink = move |f: &BgraFrame<'_>| {
            seen.fetch_add(f.data.len(), Ordering::Relaxed);
        };
        let frame = BgraFrame {
            width: 1,
            height: 1,
            data: &[1, 2, 3, 4],
            timestamp: Duration::ZERO,
        };
        FrameSink::frame(&mut sink, &frame);
        sink.closed();
        assert_eq!(count.load(Ordering::Relaxed), 4);
    }
}
