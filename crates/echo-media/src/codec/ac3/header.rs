//! Der Kopf eines AC-3- oder E-AC-3-Rahmens.

use super::tables::{self, BLOCK_SAMPLES, BLOCKS, FULL_CHANNELS, SAMPLE_RATES};
use crate::codec::{Speaker, SpeakerLayout};

/// bsid bis 8 ist AC-3; 9 und 10 sind seltene Varianten mit halber und
/// Viertel-Abtastrate, die auch Anhang E nicht dekodiert. 11 bis 16 ist
/// E-AC-3.
const MAX_AC3_BIT_STREAM_ID: u8 = 8;
const MIN_ENHANCED_BIT_STREAM_ID: u8 = 11;
const MAX_ENHANCED_BIT_STREAM_ID: u8 = 16;

/// Tabelle E2.3: die halben Abtastraten bei fscod 3.
const REDUCED_SAMPLE_RATES: [u32; 3] = [24000, 22050, 16000];

/// Tabelle E2.4: Bloecke je Rahmen aus numblkscod.
const BLOCKS_PER_FRAME: [usize; 4] = [1, 2, 3, 6];

/// strmtyp 1: ein abhaengiger Teilstrom.
const DEPENDENT_STREAM: u8 = 1;

/// Der Kopf eines AC-3- oder E-AC-3-Rahmens (syncinfo und der Anfang von
/// bsi, A/52 Abschnitt 5.3 und Anhang E 2.2): genug, um den Rahmen
/// abzugrenzen und die Ausgabe vorzubereiten.
///
/// Ob AC-3 oder E-AC-3, sagt bsid, das bei beiden an derselben Stelle steht.
/// `primary` ist der unabhaengige Teilstrom 0; abhaengige Teilstroeme (etwa
/// die hinteren Kanaele von 7.1) und weitere Programme spielt echo nicht.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ac3Header {
    pub sample_rate: u32,
    pub frame_bytes: usize,
    /// acmod, 0 bis 7 (Tabelle 5.8).
    pub coding_mode: u8,
    pub lfe: bool,
    /// Bloecke zu 256 Abtastwerten: 6 bei AC-3, bei E-AC-3 1, 2, 3 oder 6.
    pub blocks: usize,
    pub enhanced: bool,
    pub primary: bool,
}

impl Ac3Header {
    /// So viele Bytes braucht `read` mindestens.
    pub const BYTES: usize = 7;

    /// Abtastwerte je Kanal in diesem Rahmen.
    #[must_use]
    pub fn samples(&self) -> usize {
        self.blocks * BLOCK_SAMPLES
    }

    /// Die Kanaele, die der Decoder ausgibt, samt LFE.
    #[must_use]
    pub fn channels(&self) -> usize {
        FULL_CHANNELS[usize::from(self.coding_mode & 7)] + usize::from(self.lfe)
    }

    /// Welcher Lautsprecher hinter jedem ausgegebenen Kanal steht, in der
    /// Reihenfolge des Decoders (Tabelle 5.8, umsortiert wie bei Windows:
    /// vorne, Mitte, LFE, Surround). acmod 0 (zweimal Mono) gilt als links und
    /// rechts.
    #[must_use]
    pub fn speakers(&self) -> SpeakerLayout {
        use Speaker::{Centre, Left, Right, Surround, SurroundLeft, SurroundRight};
        let speakers: &[Speaker] = match self.coding_mode {
            1 => &[Centre],
            3 => &[Left, Right, Centre],
            4 => &[Left, Right, Surround],
            5 => &[Left, Right, Centre, Surround],
            6 => &[Left, Right, SurroundLeft, SurroundRight],
            7 => &[Left, Right, Centre, SurroundLeft, SurroundRight],
            _ => &[Left, Right],
        };
        SpeakerLayout::with_lfe(speakers, self.lfe)
    }

    /// Liest den Kopf, wenn `data` mit einem gueltigen Rahmen beginnt.
    #[must_use]
    pub fn read(data: &[u8]) -> Option<Self> {
        let head = data.get(..Self::BYTES)?;
        if u16::from_be_bytes([head[0], head[1]]) != tables::SYNC_WORD {
            return None;
        }
        match head[5] >> 3 {
            ..=MAX_AC3_BIT_STREAM_ID => Self::read_ac3(head),
            MIN_ENHANCED_BIT_STREAM_ID..=MAX_ENHANCED_BIT_STREAM_ID => Self::read_enhanced(head),
            _ => None,
        }
    }

    fn read_ac3(data: &[u8]) -> Option<Self> {
        let fscod = usize::from(data[4] >> 6);
        let frmsizecod = usize::from(data[4] & 0x3f);
        if fscod == 3 || frmsizecod >= 2 * tables::BIT_RATES.len() {
            return None;
        }

        let acmod = data[6] >> 5;
        // lfeon steht hinter den Mischpegeln, die es nur fuer manche acmod gibt.
        let skip = 3
            + if acmod & 1 != 0 && acmod != 1 { 2 } else { 0 }
            + if acmod & 4 != 0 { 2 } else { 0 }
            + if acmod == 2 { 2 } else { 0 };
        let lfe_bit = (6 * 8) + skip;
        let lfe = (data[lfe_bit >> 3] >> (7 - (lfe_bit & 7))) & 1 == 1;
        Some(Self {
            sample_rate: SAMPLE_RATES[fscod],
            frame_bytes: tables::frame_words(fscod, frmsizecod) * 2,
            coding_mode: acmod,
            lfe,
            blocks: BLOCKS,
            enhanced: false,
            primary: true,
        })
    }

    /// strmtyp, substreamid, frmsiz, fscod, numblkscod, acmod, lfeon
    /// (Tabelle E1.2).
    fn read_enhanced(data: &[u8]) -> Option<Self> {
        let stream_type = data[2] >> 6;
        let substream = (data[2] >> 3) & 0x7;
        let frame_bytes = (((usize::from(data[2] & 0x7) << 8) | usize::from(data[3])) + 1) * 2;
        let fscod = usize::from(data[4] >> 6);
        let code2 = usize::from((data[4] >> 4) & 0x3);
        let (sample_rate, blocks) = if fscod == 3 {
            (*REDUCED_SAMPLE_RATES.get(code2)?, BLOCKS)
        } else {
            (SAMPLE_RATES[fscod], BLOCKS_PER_FRAME[code2])
        };

        Some(Self {
            sample_rate,
            frame_bytes,
            coding_mode: (data[4] >> 1) & 0x7,
            lfe: data[4] & 1 == 1,
            blocks,
            enhanced: true,
            primary: stream_type != DEPENDENT_STREAM && substream == 0,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 48 kHz, 192 kbit/s, bsid 8, acmod 7 mit LFE.
    const SURROUND: [u8; 7] = [0x0B, 0x77, 0, 0, 0x14, 0x40, 0xE0 | 0b0000_0010];

    #[test]
    fn an_ac3_header_says_what_it_is() {
        // acmod 7: cmixlev, surmixlev, dann lfeon (Bit 55).
        let mut data = SURROUND;
        data[6] = 0b1110_0000 | 0b0000_0001;
        let header = Ac3Header::read(&data).unwrap();
        assert_eq!(header.sample_rate, 48000);
        assert_eq!(header.frame_bytes, 768);
        assert_eq!(header.coding_mode, 7);
        assert!(header.lfe);
        assert_eq!(header.channels(), 6);
        assert_eq!(header.samples(), 1536);
        assert!(header.primary && !header.enhanced);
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

    #[test]
    fn reserved_rates_and_sizes_are_rejected() {
        let mut data = SURROUND;
        data[4] = 0xC0;
        assert!(Ac3Header::read(&data).is_none());
        data[4] = 38;
        assert!(Ac3Header::read(&data).is_none());
        data[4] = 0x14;
        data[5] = 9 << 3;
        assert!(Ac3Header::read(&data).is_none());
        assert!(Ac3Header::read(&data[..6]).is_none());
        assert!(Ac3Header::read(&[0; 7]).is_none());
    }

    #[test]
    fn an_enhanced_header_names_its_substream() {
        // strmtyp 0, substream 0, frmsiz 255 (512 Bytes), fscod 0, numblkscod 3,
        // acmod 2, kein LFE, bsid 16.
        let data = [0x0B, 0x77, 0x00, 0xFF, 0b0011_0100, 16 << 3, 0];
        let header = Ac3Header::read(&data).unwrap();
        assert!(header.enhanced && header.primary);
        assert_eq!(header.frame_bytes, 512);
        assert_eq!(header.blocks, 6);
        assert_eq!(header.channels(), 2);

        let mut dependent = data;
        dependent[2] |= 0x40;
        assert!(!Ac3Header::read(&dependent).unwrap().primary);

        // Halbe Rate: fscod 3, fscod2 1.
        let mut reduced = data;
        reduced[4] = 0b1101_0100;
        let header = Ac3Header::read(&reduced).unwrap();
        assert_eq!(header.sample_rate, 22050);
        assert_eq!(header.blocks, 6);
        reduced[4] = 0b1111_0100;
        assert!(Ac3Header::read(&reduced).is_none());
    }

    #[test]
    fn speakers_of_every_mode() {
        let mut header = Ac3Header::read(&SURROUND).unwrap();
        for (mode, count) in [
            (0, 2),
            (1, 1),
            (2, 2),
            (3, 3),
            (4, 3),
            (5, 4),
            (6, 4),
            (7, 5),
        ] {
            header.coding_mode = mode;
            header.lfe = false;
            assert_eq!(header.speakers().len(), count);
            assert_eq!(header.channels(), count);
            header.lfe = true;
            assert_eq!(header.speakers().len(), count + 1);
        }
    }
}
