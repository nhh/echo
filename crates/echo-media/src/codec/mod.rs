//! Eigene Decoder fuer Filmton, den das System nicht dekodiert (echo-157):
//! AC-3 und E-AC-3 (`ac3`), der Kern von DTS (`dts`). Beide in reinem Rust,
//! portiert vom C#-Vorgaenger (echo-240) und mit dessen Ausgabe verglichen.
//!
//! Ein Decoder bekommt einen ganzen Rahmen und schreibt die Abtastwerte
//! verschraenkt in der Kanalreihenfolge von Windows (vorne, Mitte, LFE,
//! Surround). Heruntergemischt wird hier nicht; das macht, wer weiss, wohin
//! der Ton geht. Ein kaputter Rahmen ist ein Fehlerwert, nie ein Panic.

pub mod ac3;
mod bits;
pub mod dts;

use std::ops::Deref;

pub use crate::Speaker;

/// Mehr Lautsprecher hat kein Kanalmodus, den diese Decoder ausgeben (5.1).
const MAX_SPEAKERS: usize = 6;

/// Die Lautsprecher eines Rahmens in Ausgabereihenfolge. Ein kleiner Wert
/// statt einer Liste, damit das Lesen eines Kopfs nichts allokiert.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpeakerLayout {
    speakers: [Speaker; MAX_SPEAKERS],
    len: usize,
}

impl SpeakerLayout {
    /// Die Anordnung `front_and_surround`, mit LFE hinter den vorderen
    /// Kanaelen und vor dem Surround, wie Windows sie zaehlt.
    fn with_lfe(front_and_surround: &[Speaker], lfe: bool) -> Self {
        let mut layout = Self {
            speakers: [Speaker::Left; MAX_SPEAKERS],
            len: 0,
        };
        let front = front_and_surround
            .iter()
            .filter(|s| matches!(s, Speaker::Left | Speaker::Right | Speaker::Centre))
            .count();
        for (i, &speaker) in front_and_surround.iter().enumerate() {
            if lfe && i == front {
                layout.push(Speaker::LowFrequency);
            }
            layout.push(speaker);
        }
        if lfe && front == front_and_surround.len() {
            layout.push(Speaker::LowFrequency);
        }
        layout
    }

    fn push(&mut self, speaker: Speaker) {
        if let Some(slot) = self.speakers.get_mut(self.len) {
            *slot = speaker;
            self.len += 1;
        }
    }
}

impl Deref for SpeakerLayout {
    type Target = [Speaker];

    fn deref(&self) -> &[Speaker] {
        &self.speakers[..self.len]
    }
}

/// Warum ein Rahmen nicht dekodiert wurde. Der Text ist Englisch und fuer
/// Logs (echo-326).
///
/// Bei `NoHeader`, `Truncated`, `NotPrimary` und `OutputTooSmall` bleibt die
/// Ausgabe unberuehrt; bei `Checksum` und `Corrupt` steht dort Stille, und
/// der naechste Rahmen dekodiert wieder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum DecodeError {
    #[error("no frame header the decoder knows")]
    NoHeader,
    #[error("incomplete frame: {needed} bytes needed, {available} available")]
    Truncated { needed: usize, available: usize },
    #[error("the substream does not belong to the played program")]
    NotPrimary,
    #[error("output too small: {needed} values needed, room for {available}")]
    OutputTooSmall { needed: usize, available: usize },
    #[error("frame checksum mismatch")]
    Checksum,
    #[error("corrupt frame: {0}")]
    Corrupt(&'static str),
}

/// Ein Rahmen aus Sicht einer Tonspur: wie lang er ist, wie viel Ton er
/// traegt, auf welchen Lautsprechern, und ob er zum gespielten Programm
/// gehoert.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameInfo {
    pub sample_rate: u32,
    pub frame_bytes: usize,
    pub samples: usize,
    pub speakers: SpeakerLayout,
    pub playable: bool,
}

/// Ein Decoder fuer Ton aus Rahmen, so weit eine Tonspur ihn braucht.
pub trait FrameDecoder {
    /// Abtastwerte je Kanal, die ein Rahmen hoechstens hat.
    fn max_samples(&self) -> usize;

    /// So viele Bytes braucht `read_frame`, um einen Kopf zu erkennen.
    fn header_bytes(&self) -> usize;

    /// Liest den Kopf, wenn `data` mit einem Rahmen beginnt.
    fn read_frame(&self, data: &[u8]) -> Option<FrameInfo>;

    /// Dekodiert einen Rahmen, verschraenkt in der Reihenfolge von `speakers`.
    fn decode(&mut self, frame: &[u8], output: &mut [f32]) -> Result<(), DecodeError>;

    /// Vergisst, was vom vorigen Rahmen nachklingt, etwa nach einem Sprung.
    fn reset(&mut self);
}

/// AC-3 und E-AC-3 mit dem eigenen `Ac3Decoder` (echo-158, echo-159).
#[derive(Debug, Default)]
pub struct DolbyFrames {
    decoder: ac3::Ac3Decoder,
}

impl FrameDecoder for DolbyFrames {
    fn max_samples(&self) -> usize {
        ac3::Ac3Decoder::SAMPLES_PER_FRAME
    }

    fn header_bytes(&self) -> usize {
        ac3::Ac3Header::BYTES
    }

    fn read_frame(&self, data: &[u8]) -> Option<FrameInfo> {
        let header = ac3::Ac3Header::read(data)?;
        Some(FrameInfo {
            sample_rate: header.sample_rate,
            frame_bytes: header.frame_bytes,
            samples: header.samples(),
            speakers: header.speakers(),
            playable: header.primary,
        })
    }

    fn decode(&mut self, frame: &[u8], output: &mut [f32]) -> Result<(), DecodeError> {
        self.decoder.decode(frame, output)
    }

    fn reset(&mut self) {
        self.decoder = ac3::Ac3Decoder::new();
    }
}

/// Der Kern von DTS mit dem eigenen `DtsDecoder` (echo-162). Bei DTS-HD
/// folgt dem Kernrahmen ein Erweiterungsstrom; den ueberliest die Spur beim
/// Suchen des naechsten Kopfs.
#[derive(Debug, Default)]
pub struct DtsFrames {
    decoder: dts::DtsDecoder,
}

impl FrameDecoder for DtsFrames {
    fn max_samples(&self) -> usize {
        dts::DtsDecoder::SAMPLES_PER_FRAME
    }

    fn header_bytes(&self) -> usize {
        dts::DtsHeader::BYTES
    }

    fn read_frame(&self, data: &[u8]) -> Option<FrameInfo> {
        let header = dts::DtsHeader::read(data)?;
        Some(FrameInfo {
            sample_rate: header.sample_rate,
            frame_bytes: header.frame_bytes,
            samples: header.samples,
            speakers: header.speakers(),
            playable: true,
        })
    }

    fn decode(&mut self, frame: &[u8], output: &mut [f32]) -> Result<(), DecodeError> {
        self.decoder.decode(frame, output)
    }

    fn reset(&mut self) {
        self.decoder = dts::DtsDecoder::new();
    }
}

/// Eine kleine Ganzzahl als `f32`. Die Decoder rechnen mit Codes und
/// Tabellenwerten unter 2^24; die sind als `f32` exakt, wie in C#, wo
/// `int` stillschweigend zu `float` wird.
#[allow(clippy::cast_precision_loss)]
fn small_f32(value: i32) -> f32 {
    value as f32
}

/// Wie `small_f32` fuer Zaehler und Indizes.
#[allow(clippy::cast_precision_loss)]
fn count_f32(value: usize) -> f32 {
    value as f32
}

/// Ein Index als `f64`, fuer die Tabellen, die beim Start errechnet werden.
#[allow(clippy::cast_precision_loss)]
fn index_f64(value: usize) -> f64 {
    value as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lfe_goes_behind_the_front() {
        use Speaker::{Centre, Left, LowFrequency, Right, SurroundLeft, SurroundRight};
        let layout =
            SpeakerLayout::with_lfe(&[Left, Right, Centre, SurroundLeft, SurroundRight], true);
        assert_eq!(
            &*layout,
            &[
                Left,
                Right,
                Centre,
                LowFrequency,
                SurroundLeft,
                SurroundRight
            ]
        );
        let mono = SpeakerLayout::with_lfe(&[Centre], true);
        assert_eq!(&*mono, &[Centre, LowFrequency]);
        let plain = SpeakerLayout::with_lfe(&[Left, Right], false);
        assert_eq!(&*plain, &[Left, Right]);
    }

    #[test]
    fn errors_read_like_sentences() {
        let text = DecodeError::Truncated {
            needed: 10,
            available: 3,
        }
        .to_string();
        assert!(text.contains("10"));
        assert!(DecodeError::Corrupt("test").to_string().ends_with("test"));
    }
}
