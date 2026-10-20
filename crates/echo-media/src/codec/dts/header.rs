//! Der Kopf eines DTS-Kernrahmens.

use super::tables;
use crate::codec::bits::BitReader;
use crate::codec::{Speaker, SpeakerLayout};

/// Gueltige Grenzen aus Abschnitt 5.4.2.
const MIN_BLOCKS: usize = 5;
const MIN_FRAME_SIZE: usize = 95;

/// Bis AMODE 9 (C L R SL SR) steckt alles im Kern; darueber braucht es
/// Erweiterungen, die echo nicht spielt.
const MAX_CORE_MODE: u8 = 9;

/// LFF 3 ist ungueltig.
const INVALID_LFE: u32 = 3;

const SAMPLES_PER_BLOCK: usize = 32;

/// Der Kopf eines DTS-Kernrahmens (ETSI TS 102 114, Abschnitt 5.4.2): genug,
/// um den Rahmen abzugrenzen und die Ausgabe vorzubereiten. Erwartet wird
/// die 16-Bit-Form mit dem hoechsten Byte zuerst (Sync 7FFE8001), wie in mp4
/// und mkv.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DtsHeader {
    pub sample_rate: u32,
    pub frame_bytes: usize,
    /// Abtastwerte je Kanal.
    pub samples: usize,
    /// AMODE, 0 bis 9.
    pub coding_mode: u8,
    pub lfe: bool,
}

impl DtsHeader {
    pub const SYNC_WORD: u32 = 0x7FFE_8001;

    /// So viele Bytes braucht `read` mindestens.
    pub const BYTES: usize = 16;

    /// Die Kanaele, die der Decoder ausgibt, samt LFE.
    #[must_use]
    pub fn channels(&self) -> usize {
        tables::CHANNELS[usize::from(self.coding_mode & 15)] + usize::from(self.lfe)
    }

    /// Welcher Lautsprecher hinter jedem ausgegebenen Kanal steht, in der
    /// Reihenfolge von Windows (Tabelle 5-4, umsortiert: vorne, Mitte, LFE,
    /// Surround). Mono (AMODE 0) ist die Mitte, zweimal Mono links und rechts.
    #[must_use]
    pub fn speakers(&self) -> SpeakerLayout {
        use Speaker::{Centre, Left, Right, Surround, SurroundLeft, SurroundRight};
        let speakers: &[Speaker] = match self.coding_mode {
            0 => &[Centre],
            5 => &[Left, Right, Centre],
            6 => &[Left, Right, Surround],
            7 => &[Left, Right, Centre, Surround],
            8 => &[Left, Right, SurroundLeft, SurroundRight],
            9 => &[Left, Right, Centre, SurroundLeft, SurroundRight],
            _ => &[Left, Right],
        };
        SpeakerLayout::with_lfe(speakers, self.lfe)
    }

    /// Liest den Kopf, wenn `data` mit einem Kernrahmen beginnt, den echo
    /// dekodieren kann.
    #[must_use]
    pub fn read(data: &[u8]) -> Option<Self> {
        let head = data.get(..Self::BYTES)?;
        if u32::from_be_bytes([head[0], head[1], head[2], head[3]]) != Self::SYNC_WORD {
            return None;
        }

        let mut bits = BitReader::default();
        bits.reset(head);
        bits.skip(32 + 1 + 5 + 1); // SYNC, FTYPE, SHORT, CPF
        let blocks = bits.read_index(7) + 1;
        let frame_bytes = bits.read_index(14) + 1;
        let mode = bits.read(6);
        let rate = tables::SAMPLE_RATES[bits.read_index(4)];
        bits.skip(5 + 1 + 1 + 1 + 1 + 1 + 3 + 1 + 1); // RATE bis ASPF
        let lfe = bits.read(2);
        if blocks <= MIN_BLOCKS
            || frame_bytes <= MIN_FRAME_SIZE
            || rate == 0
            || mode > u32::from(MAX_CORE_MODE)
            || lfe == INVALID_LFE
        {
            return None;
        }

        Some(Self {
            sample_rate: rate,
            frame_bytes,
            samples: blocks * SAMPLES_PER_BLOCK,
            coding_mode: u8::try_from(mode).ok()?,
            lfe: lfe != 0,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ein Kopf mit `blocks` Bloecken, `bytes` Bytes, AMODE `mode`, SFREQ
    /// `rate` und LFF `lfe`, Bit fuer Bit wie in Abschnitt 5.4.2.
    fn header(blocks: u32, bytes: u32, mode: u32, rate: u32, lfe: u32) -> [u8; 16] {
        let mut value: u128 = u128::from(DtsHeader::SYNC_WORD) << 96;
        let mut at = 96 - 7; // hinter FTYPE, SHORT, CPF
        let mut put = |bits: u32, field: u32| {
            at -= bits;
            value |= u128::from(field) << at;
        };
        put(7, blocks - 1);
        put(14, bytes - 1);
        put(6, mode);
        put(4, rate);
        put(5 + 1 + 1 + 1 + 1 + 1 + 3 + 1 + 1, 0);
        put(2, lfe);
        value.to_be_bytes()
    }

    #[test]
    fn the_header_says_what_it_is() {
        let header = DtsHeader::read(&header(16, 1024, 9, 13, 2)).unwrap();
        assert_eq!(header.sample_rate, 48000);
        assert_eq!(header.samples, 512);
        assert_eq!(header.frame_bytes, 1024);
        assert_eq!(header.channels(), 6);
        assert_eq!(
            &*header.speakers(),
            &[
                Speaker::Left,
                Speaker::Right,
                Speaker::Centre,
                Speaker::LowFrequency,
                Speaker::SurroundLeft,
                Speaker::SurroundRight
            ]
        );
    }

    /// Ab AMODE 10 stecken Kanaele in Erweiterungen, die echo nicht spielt.
    #[test]
    fn what_the_core_cannot_play_is_rejected() {
        assert!(DtsHeader::read(&header(16, 1024, 10, 13, 0)).is_none());
        assert!(DtsHeader::read(&header(5, 1024, 2, 13, 0)).is_none());
        assert!(DtsHeader::read(&header(16, 95, 2, 13, 0)).is_none());
        assert!(DtsHeader::read(&header(16, 1024, 2, 4, 0)).is_none());
        assert!(DtsHeader::read(&header(16, 1024, 2, 13, 3)).is_none());
        assert!(DtsHeader::read(&header(16, 1024, 2, 13, 0)[..15]).is_none());
        assert!(DtsHeader::read(&[0; 16]).is_none());
    }

    #[test]
    fn speakers_of_every_mode() {
        for (mode, count) in [
            (0, 1),
            (1, 2),
            (2, 2),
            (3, 2),
            (4, 2),
            (5, 3),
            (6, 3),
            (7, 4),
            (8, 4),
            (9, 5),
        ] {
            let header = DtsHeader::read(&header(16, 1024, mode, 13, 0)).unwrap();
            assert_eq!(header.speakers().len(), count);
            assert_eq!(header.channels(), count);
        }
    }
}
