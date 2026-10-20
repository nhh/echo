//! Der Kern von DTS (Coherent Acoustics, ETSI TS 102 114, echo-162).

mod header;
mod huffman;
mod tables;

pub use header::DtsHeader;

use crate::codec::bits::BitReader;
use crate::codec::{DecodeError, Speaker, small_f32};
use huffman::{CODEBOOKS, Codebooks};
use tables::{ADPCM_ORDER, SUBBANDS};

const MAX_CHANNELS: usize = 5;
const MAX_SUBBAND_SAMPLES: usize = 128;
const HISTORY: usize = ADPCM_ORDER;
const SUBBAND_LENGTH: usize = HISTORY + MAX_SUBBAND_SAMPLES;
const SAMPLES_PER_SUBSUBFRAME: usize = 8;
const QMF_TAPS: usize = 512;
const LFE_HISTORY: usize = 8;
const LOSSLESS_RATE: u32 = 0x1F;
const DATA_SYNC: u32 = 0xFFFF;

/// Hoehere Versionen des Bitstroms sind nicht kompatibel (Tabelle 5-16).
const MAX_VERSION: u32 = 7;

/// AMODE 3 ist Summe und Differenz vorne, ohne dass SUMF es sagen muss.
const SUM_DIFFERENCE_MODE: u8 = 3;

/// So viele ABITS kennt die Seiteninformation; was darueber liegt, ist kaputt.
const MAX_ALLOCATION: i32 = 26;

/// Die Filterbank rechnet in Einheiten von 24-Bit-PCM (Anhang C.3.6). Ihr
/// Ausgabefaktor rScale bleibt im Pseudocode der Norm offen; mit 128 * sqrt(2)
/// stimmt der Pegel mit dem LFE-Kanal und mit anderen Decodern ueberein.
const PCM_SCALE: f32 = 128.0 * std::f32::consts::SQRT_2 / 8_388_608.0;
const LFE_SCALE: f32 = 1.0 / 8_388_608.0;

/// Schrittweiten stehen mal 2^22 in der Tabelle, ADPCM-Koeffizienten mal
/// 2^13, Hochfrequenz-Vektoren mal 2^4.
const STEP_SCALE: f32 = 1.0 / 4_194_304.0;
const ADPCM_SCALE: f32 = 1.0 / 8192.0;
const VECTOR_SCALE: f32 = 1.0 / 16.0;

/// Schrittweite der LFE-Samples (Abschnitt 5.6).
const LFE_STEP: f32 = 0.035;

/// Wie viele Huffman-Codebuecher es je ABITS 1 bis 10 gibt; SEL darueber
/// heisst Blockcode (ABITS bis 7) oder direkt kodiert.
const HUFFMAN_BOOKS: [u32; 10] = [1, 3, 3, 3, 3, 7, 7, 7, 7, 7];

/// Bis hierhin gibt es Blockcodes.
const MAX_BLOCK_CODE_ALLOCATION: usize = 7;

/// SHUFF und BHUFF 7 sind ungueltig, SHUFF 6 heisst 7-Bit-Skalenfaktoren.
const INVALID_BOOK: usize = 7;
const SEVEN_BIT_SCALES: usize = 6;
const HUFFMAN_SCALE_BOOKS: usize = 5;

type Subbands = Vec<[f32; SUBBAND_LENGTH]>;

/// Dekodiert den Kern von DTS (Coherent Acoustics, Abschnitt 5 und
/// Anhang C) in Rust, ohne Fremdbibliothek. Windows bringt dafuer keinen
/// Decoder mit, und ffmpeg soll echo nicht brauchen (echo-157).
///
/// Bis zu fuenf Kanaele und LFE: 32 Subbaender je Kanal mit Huffman-,
/// Block- oder direkt kodierten Samples, ADPCM-Vorhersage, Joint Intensity,
/// Vektoren fuer die hohen Subbaender, Summe/Differenz, dann die
/// 32-Band-Filterbank. Erweiterungen (XCh fuer 6.1, X96, XBR, XLL) werden
/// ueberlesen; bei DTS-HD spielt echo den Kern. Den Dynamikumfang (RANGE)
/// laesst der Decoder weg, die Norm erlaubt das.
///
/// Heraus kommen `samples()` Werte je Kanal, verschraenkt in der Reihenfolge
/// von Windows (`DtsHeader::speakers`). Nach dem ersten Rahmen allokiert der
/// Decoder nichts mehr.
// Die Flags sind je ein Feld des Bitstroms; ein Zustandsautomat bildete sie
// nicht besser ab.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug)]
pub struct DtsDecoder {
    bits: BitReader,
    books: &'static Codebooks,

    /// Je Kanal und Subband die Samples des Rahmens, davor die ADPCM-Vorgeschichte.
    subband: Vec<Subbands>,
    qmf_history: [[f32; QMF_TAPS]; MAX_CHANNELS],
    qmf_output: [[f32; 2 * SUBBANDS]; MAX_CHANNELS],
    lfe: [f32; LFE_HISTORY + (Self::SAMPLES_PER_FRAME / 64)],
    /// Je Kanal und fuer LFE (zuletzt) die PCM-Samples des Rahmens.
    pcm: Vec<[f32; Self::SAMPLES_PER_FRAME]>,

    // Primary audio coding header (Tabelle 5-21), je Kanal.
    subbands_active: [usize; MAX_CHANNELS],
    vq_start: [usize; MAX_CHANNELS],
    joint: [usize; MAX_CHANNELS],
    transient_book: [usize; MAX_CHANNELS],
    scale_book: [usize; MAX_CHANNELS],
    allocation_book: [usize; MAX_CHANNELS],
    select: [[u32; 10]; MAX_CHANNELS],
    adjust: [[f32; 10]; MAX_CHANNELS],

    // Seiteninformation eines Subframes (Tabelle 5-28), je Kanal und Subband.
    predicted: [[bool; SUBBANDS]; MAX_CHANNELS],
    predictor: [[usize; SUBBANDS]; MAX_CHANNELS],
    allocation: [[usize; SUBBANDS]; MAX_CHANNELS],
    transient: [[usize; SUBBANDS]; MAX_CHANNELS],
    scale: [[f32; SUBBANDS]; MAX_CHANNELS],
    scale_after: [[f32; SUBBANDS]; MAX_CHANNELS],
    joint_scale: [[f32; SUBBANDS]; MAX_CHANNELS],

    mode: u8,
    core_channels: usize,
    subframes: usize,
    lfe_factor: usize,
    sync_every_subsubframe: bool,
    keep_history: bool,
    perfect: bool,
    front_sum_difference: bool,
    surround_sum_difference: bool,
    lossless: bool,
    crc_present: bool,
    range_present: bool,
    lfe_count: usize,

    sample_rate: u32,
    output_channels: usize,
    samples: usize,
}

impl Default for DtsDecoder {
    fn default() -> Self {
        Self::new()
    }
}

type Step = Result<(), DecodeError>;

fn corrupt(reason: &'static str) -> DecodeError {
    DecodeError::Corrupt(reason)
}

impl DtsDecoder {
    /// So viele Abtastwerte je Kanal hat ein Rahmen hoechstens.
    pub const SAMPLES_PER_FRAME: usize = MAX_SUBBAND_SAMPLES * SUBBANDS;

    #[must_use]
    pub fn new() -> Self {
        Self {
            bits: BitReader::default(),
            books: &CODEBOOKS,
            subband: vec![vec![[0.0; SUBBAND_LENGTH]; SUBBANDS]; MAX_CHANNELS],
            qmf_history: [[0.0; QMF_TAPS]; MAX_CHANNELS],
            qmf_output: [[0.0; 2 * SUBBANDS]; MAX_CHANNELS],
            lfe: [0.0; LFE_HISTORY + (Self::SAMPLES_PER_FRAME / 64)],
            pcm: vec![[0.0; Self::SAMPLES_PER_FRAME]; MAX_CHANNELS + 1],
            subbands_active: [0; MAX_CHANNELS],
            vq_start: [0; MAX_CHANNELS],
            joint: [0; MAX_CHANNELS],
            transient_book: [0; MAX_CHANNELS],
            scale_book: [0; MAX_CHANNELS],
            allocation_book: [0; MAX_CHANNELS],
            select: [[0; 10]; MAX_CHANNELS],
            adjust: [[0.0; 10]; MAX_CHANNELS],
            predicted: [[false; SUBBANDS]; MAX_CHANNELS],
            predictor: [[0; SUBBANDS]; MAX_CHANNELS],
            allocation: [[0; SUBBANDS]; MAX_CHANNELS],
            transient: [[0; SUBBANDS]; MAX_CHANNELS],
            scale: [[0.0; SUBBANDS]; MAX_CHANNELS],
            scale_after: [[0.0; SUBBANDS]; MAX_CHANNELS],
            joint_scale: [[0.0; SUBBANDS]; MAX_CHANNELS],
            mode: 0,
            core_channels: 0,
            subframes: 0,
            lfe_factor: 0,
            sync_every_subsubframe: false,
            keep_history: false,
            perfect: false,
            front_sum_difference: false,
            surround_sum_difference: false,
            lossless: false,
            crc_present: false,
            range_present: false,
            lfe_count: 0,
            sample_rate: 0,
            output_channels: 0,
            samples: 0,
        }
    }

    /// Abtastrate des zuletzt gelesenen Rahmens.
    #[must_use]
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Kanalzahl des zuletzt gelesenen Rahmens, samt LFE.
    #[must_use]
    pub fn channels(&self) -> usize {
        self.output_channels
    }

    /// Abtastwerte je Kanal des zuletzt gelesenen Rahmens.
    #[must_use]
    pub fn samples(&self) -> usize {
        self.samples
    }

    /// Dekodiert einen Kernrahmen nach `output` (mindestens `samples() *
    /// channels()` Werte, -1..1). Bei einem kaputten Rahmen steht dort
    /// Stille, und alles, was nachklingt, beginnt von vorn.
    pub fn decode(&mut self, frame: &[u8], output: &mut [f32]) -> Result<(), DecodeError> {
        let header = DtsHeader::read(frame).ok_or(DecodeError::NoHeader)?;
        if frame.len() < header.frame_bytes {
            return Err(DecodeError::Truncated {
                needed: header.frame_bytes,
                available: frame.len(),
            });
        }

        self.sample_rate = header.sample_rate;
        self.output_channels = header.channels();
        self.samples = header.samples;
        let needed = self.samples * self.output_channels;
        let Some(samples) = output.get_mut(..needed) else {
            return Err(DecodeError::OutputTooSmall {
                needed,
                available: output.len(),
            });
        };

        self.bits.reset(&frame[..header.frame_bytes]);
        if let Err(error) = self.decode_frame(&header) {
            samples.fill(0.0);
            self.reset_state();
            return Err(error);
        }

        self.interleave(&header, samples);
        Ok(())
    }

    fn decode_frame(&mut self, header: &DtsHeader) -> Step {
        self.read_header(header)?;
        self.read_coding_header()?;
        self.start_frame();
        let mut position = 0;
        self.lfe_count = 0;
        for _ in 0..self.subframes {
            position += self.read_subframe(position)?;
            if self.bits.overrun() {
                return Err(corrupt("Subframe reicht über das Ende des Rahmens"));
            }
        }

        if position * SUBBANDS != self.samples {
            return Err(corrupt("Subframes passen nicht zur Länge des Rahmens"));
        }

        self.sum_difference(position);
        for ch in 0..self.core_channels {
            self.synthesize(ch, position);
        }

        if self.lfe_factor > 0 {
            self.interpolate_lfe();
        }

        self.keep_history_of(position);
        Ok(())
    }

    /// Abschnitt 5.4.2; gebraucht werden nur wenige Felder.
    fn read_header(&mut self, header: &DtsHeader) -> Step {
        let bits = &mut self.bits;
        bits.skip(32 + 1 + 5);
        self.crc_present = bits.read_flag();
        bits.skip(7 + 14);
        self.mode = u8::try_from(bits.read(6)).unwrap_or(u8::MAX);
        bits.skip(4);
        self.lossless = bits.read(5) == LOSSLESS_RATE;
        bits.skip(1);
        self.range_present = bits.read_flag();
        bits.skip(1 + 1 + 1 + 3 + 1); // TIMEF, AUXF, HDCD, EXT_AUDIO_ID, EXT_AUDIO
        self.sync_every_subsubframe = bits.read_flag();
        self.lfe_factor = match bits.read(2) {
            0 => 0,
            1 => 128,
            _ => 64,
        };
        self.keep_history = bits.read_flag();
        if self.crc_present {
            bits.skip(16);
        }

        self.perfect = bits.read_flag();
        let version = bits.read(4);
        bits.skip(2 + 3); // CHIST, PCMR
        self.front_sum_difference = bits.read_flag() || self.mode == SUM_DIFFERENCE_MODE;
        self.surround_sum_difference = bits.read_flag();
        bits.skip(4); // DIALNORM
        // Hoehere Versionen sind nicht kompatibel; dann stumm (Tabelle 5-16).
        if version > MAX_VERSION || header.coding_mode != self.mode {
            return Err(corrupt("unbekannte Version des Bitstroms"));
        }
        Ok(())
    }

    /// Primary audio coding header, Tabelle 5-21.
    fn read_coding_header(&mut self) -> Step {
        self.subframes = self.bits.read_index(4) + 1;
        self.core_channels = self.bits.read_index(3) + 1;
        if self.core_channels != tables::CHANNELS[usize::from(self.mode & 15)]
            || self.core_channels > MAX_CHANNELS
        {
            return Err(corrupt("Kanalzahl passt nicht zum Modus"));
        }

        for ch in 0..self.core_channels {
            self.subbands_active[ch] = self.bits.read_index(5) + 2;
            if self.subbands_active[ch] > SUBBANDS {
                return Err(corrupt("zu viele aktive Subbänder"));
            }
        }

        for ch in 0..self.core_channels {
            self.vq_start[ch] = (self.bits.read_index(5) + 1).min(self.subbands_active[ch]);
        }

        for ch in 0..self.core_channels {
            self.joint[ch] = self.bits.read_index(3);
            if self.joint[ch] > ch {
                // Die Quelle muss vor dem Kanal liegen.
                return Err(corrupt("Joint Intensity ohne Quelle"));
            }
        }

        for ch in 0..self.core_channels {
            self.transient_book[ch] = self.bits.read_index(2);
        }
        for ch in 0..self.core_channels {
            self.scale_book[ch] = self.bits.read_index(3);
        }
        for ch in 0..self.core_channels {
            self.allocation_book[ch] = self.bits.read_index(3);
        }
        for ch in 0..self.core_channels {
            if self.scale_book[ch] == INVALID_BOOK || self.allocation_book[ch] == INVALID_BOOK {
                return Err(corrupt("ungültiges Codebuch"));
            }
        }

        for abits in 0..10 {
            let width = match abits {
                0 => 1,
                1..5 => 2,
                _ => 3,
            };
            for ch in 0..self.core_channels {
                self.select[ch][abits] = self.bits.read(width);
            }
        }

        for (abits, &books) in HUFFMAN_BOOKS.iter().enumerate() {
            for ch in 0..self.core_channels {
                // Nur bei Huffman-kodierten Samples gibt es eine Anpassung.
                self.adjust[ch][abits] = if self.select[ch][abits] < books {
                    tables::SCALE_ADJUSTMENT[self.bits.read_index(2)]
                } else {
                    1.0
                };
            }
        }

        if self.crc_present {
            self.bits.skip(16);
        }

        if self.bits.overrun() {
            return Err(corrupt("Kopf reicht über das Ende des Rahmens"));
        }
        Ok(())
    }

    /// Die Subbaender beginnen leer; die Vorgeschichte fuer ADPCM gilt nur,
    /// wenn der Rahmen es sagt (HFLAG).
    fn start_frame(&mut self) {
        for channel in &mut self.subband {
            for band in channel.iter_mut() {
                if !self.keep_history {
                    band[..HISTORY].fill(0.0);
                }
                band[HISTORY..].fill(0.0);
            }
        }
    }

    /// Ein Subframe: Seiteninformation (5.5), Daten (5.6), dann ADPCM und
    /// Joint Intensity (C.3.3, C.3.4). Liefert seine Laenge in Subband-Samples.
    fn read_subframe(&mut self, position: usize) -> Result<usize, DecodeError> {
        let subsubframes = self.bits.read_index(2) + 1;
        self.bits.skip(3); // PSC
        let length = subsubframes * SAMPLES_PER_SUBSUBFRAME;
        if position + length > MAX_SUBBAND_SAMPLES {
            return Err(corrupt("zu viele Subband-Samples"));
        }
        self.read_side_information(subsubframes)?;
        self.read_high_frequency_vectors(position, length);
        if self.lfe_factor > 0 {
            self.read_lfe(subsubframes)?;
        }

        for subsubframe in 0..subsubframes {
            for ch in 0..self.core_channels {
                for band in 0..self.vq_start[ch] {
                    let offset = position + (subsubframe * SAMPLES_PER_SUBSUBFRAME);
                    self.read_samples(ch, band, offset, subsubframe, subsubframes)?;
                }
            }

            if (subsubframe == subsubframes - 1 || self.sync_every_subsubframe)
                && self.bits.read(16) != DATA_SYNC
            {
                return Err(corrupt("DSYNC fehlt"));
            }
        }

        self.predict(position, length);
        self.apply_joint_intensity(position, length);
        Ok(length)
    }

    /// Tabelle 5-28.
    fn read_side_information(&mut self, subsubframes: usize) -> Step {
        let books = self.books;
        for ch in 0..self.core_channels {
            for band in 0..self.subbands_active[ch] {
                self.predicted[ch][band] = self.bits.read_flag();
            }
        }

        for ch in 0..self.core_channels {
            for band in 0..self.subbands_active[ch] {
                if self.predicted[ch][band] {
                    self.predictor[ch][band] = self.bits.read_index(12);
                }
            }
        }

        for ch in 0..self.core_channels {
            self.allocation[ch] = [0; SUBBANDS];
            for band in 0..self.vq_start[ch] {
                let book = self.allocation_book[ch];
                let abits = match books.bit_allocation.get(book) {
                    Some(code) => code.read(&mut self.bits).unwrap_or(-1),
                    // BHUFF 5 und 6: ABITS mit 4 bzw. 5 Bit.
                    None => self.bits.read_int(u32::try_from(book).unwrap_or(1) - 1),
                };
                self.allocation[ch][band] = usize::try_from(abits)
                    .ok()
                    .filter(|_| abits <= MAX_ALLOCATION)
                    .ok_or(corrupt("unmögliche Bitzuteilung"))?;
            }
        }

        for ch in 0..self.core_channels {
            self.transient[ch] = [0; SUBBANDS];
            if subsubframes <= 1 {
                continue;
            }

            for band in 0..self.vq_start[ch] {
                if self.allocation[ch][band] > 0 {
                    let mode = books.transient_mode[self.transient_book[ch]]
                        .read(&mut self.bits)
                        .and_then(|m| usize::try_from(m).ok())
                        .ok_or(corrupt("unmöglicher Einschwingmodus"))?;
                    self.transient[ch][band] = mode;
                }
            }
        }

        for ch in 0..self.core_channels {
            self.read_scales(ch)?;
        }

        let mut joint_books = [0usize; MAX_CHANNELS];
        for (book, &joint) in joint_books
            .iter_mut()
            .zip(&self.joint)
            .take(self.core_channels)
        {
            if joint > 0 {
                *book = self.bits.read_index(3);
            }
        }

        for (ch, &book) in joint_books.iter().enumerate().take(self.core_channels) {
            if self.joint[ch] > 0 {
                self.read_joint_scales(ch, book)?;
            }
        }

        if self.range_present {
            self.bits.skip(8); // RANGE, siehe Typkommentar
        }

        if self.crc_present {
            self.bits.skip(16);
        }

        if self.bits.overrun() {
            return Err(corrupt(
                "Seiteninformation reicht über das Ende des Rahmens",
            ));
        }
        Ok(())
    }

    /// Ein Skalenfaktor: bei Huffman als Differenz zum vorigen (`index`),
    /// sonst direkt.
    fn next_scale(&mut self, book: usize, index: &mut i32) -> Result<f32, DecodeError> {
        let invalid = corrupt("unmöglicher Skalenfaktor");
        *index = if book < HUFFMAN_SCALE_BOOKS {
            *index
                + self.books.scales[book]
                    .read(&mut self.bits)
                    .ok_or(invalid)?
        } else {
            self.bits.read_int(u32::try_from(book).unwrap_or(0) + 1)
        };
        let table: &[i32] = if book == SEVEN_BIT_SCALES {
            &tables::SCALE7
        } else {
            &tables::SCALE6
        };
        usize::try_from(*index)
            .ok()
            .and_then(|i| table.get(i))
            .map(|&s| small_f32(s))
            .ok_or(invalid)
    }

    /// Die Skalenfaktoren eines Kanals: zwei je Subband bei einem
    /// Einschwingvorgang, einer fuer die Vektor-Subbaender.
    fn read_scales(&mut self, ch: usize) -> Step {
        let book = self.scale_book[ch];
        let mut index = 0;
        for band in 0..self.vq_start[ch] {
            self.scale[ch][band] = 0.0;
            if self.allocation[ch][band] == 0 {
                continue;
            }

            self.scale[ch][band] = self.next_scale(book, &mut index)?;
            self.scale_after[ch][band] = self.scale[ch][band];
            if self.transient[ch][band] > 0 {
                self.scale_after[ch][band] = self.next_scale(book, &mut index)?;
            }
        }

        for band in self.vq_start[ch]..self.subbands_active[ch] {
            self.scale[ch][band] = self.next_scale(book, &mut index)?;
        }

        Ok(())
    }

    /// Die Faktoren, mit denen der Kanal die Subbaender seiner Quelle
    /// uebernimmt (Tabelle D.3), immer als Wert, auch bei Huffman.
    fn read_joint_scales(&mut self, ch: usize, book: usize) -> Step {
        let source = self.joint[ch] - 1;
        for band in self.subbands_active[ch]..self.subbands_active[source] {
            let code = if book < HUFFMAN_SCALE_BOOKS {
                self.books.scales[book].read(&mut self.bits)
            } else {
                Some(self.bits.read_int(u32::try_from(book).unwrap_or(0) + 1))
            };
            let scale = code
                .and_then(|c| usize::try_from(c + 64).ok())
                .and_then(|i| tables::JOINT_SCALE.get(i))
                .ok_or(corrupt("unmöglicher Faktor der Joint Intensity"))?;
            self.joint_scale[ch][band] = *scale;
        }

        Ok(())
    }

    /// Die Vektor-Subbaender (HFREQ): 32 Werte aus dem Codebuch, davon so
    /// viele, wie der Subframe lang ist.
    fn read_high_frequency_vectors(&mut self, position: usize, length: usize) {
        for ch in 0..self.core_channels {
            for band in self.vq_start[ch]..self.subbands_active[ch] {
                let vector = self.bits.read_index(10) * 32;
                let scale = self.scale[ch][band] * VECTOR_SCALE;
                let target =
                    &mut self.subband[ch][band][HISTORY + position..HISTORY + position + length];
                for (m, value) in target.iter_mut().enumerate() {
                    *value = f32::from(tables::high_frequency_vector(vector + m)) * scale;
                }
            }
        }
    }

    /// Die dezimierten LFE-Samples des Subframes: 8 Bit je Wert, dahinter
    /// der Skalenfaktor aus der 7-Bit-Tabelle.
    fn read_lfe(&mut self, subsubframes: usize) -> Step {
        let count = 2 * (if self.lfe_factor == 128 { 1 } else { 2 }) * subsubframes;
        let mut raw = [0i8; 2 * 2 * 4];
        for value in raw.iter_mut().take(count) {
            *value = i8::from_be_bytes([u8::try_from(self.bits.read(8)).unwrap_or(0)]);
        }

        let index = self.bits.read_index(8);
        let start = LFE_HISTORY + self.lfe_count;
        let (Some(&scale), Some(target)) = (
            tables::SCALE7.get(index),
            self.lfe.get_mut(start..start + count),
        ) else {
            return Err(corrupt("unmöglicher LFE-Skalenfaktor"));
        };

        let scale = small_f32(scale) * LFE_STEP;
        for (out, &value) in target.iter_mut().zip(&raw) {
            *out = f32::from(value) * scale;
        }
        self.lfe_count += count;
        Ok(())
    }

    /// Acht Samples eines Subbands, nach ABITS und SEL (Tabelle 5-26):
    /// Huffman, Blockcode oder direkt; dann Schrittweite, Skalenfaktor
    /// (vor oder nach dem Einschwingvorgang) und Anpassung.
    fn read_samples(
        &mut self,
        ch: usize,
        band: usize,
        offset: usize,
        subsubframe: usize,
        subsubframes: usize,
    ) -> Step {
        let abits = self.allocation[ch][band];
        let range = HISTORY + offset..HISTORY + offset + SAMPLES_PER_SUBSUBFRAME;
        if abits == 0 {
            self.subband[ch][band][range].fill(0.0);
            return Ok(());
        }

        let mut codes = [0i32; SAMPLES_PER_SUBSUBFRAME];
        let mut adjust = 1.0f32;
        let select = if abits <= 10 {
            self.select[ch][abits - 1]
        } else {
            u32::MAX
        };
        if abits <= 10 && select < HUFFMAN_BOOKS[abits - 1] {
            let book = &self.books.samples[abits - 1][select as usize];
            for code in &mut codes {
                *code = book
                    .read(&mut self.bits)
                    .ok_or(corrupt("unmöglicher Huffman-Code"))?;
            }
            adjust = self.adjust[ch][abits - 1];
        } else if abits <= MAX_BLOCK_CODE_ALLOCATION {
            let (first, second) = codes.split_at_mut(4);
            self.read_block_code(abits, first)?;
            self.read_block_code(abits, second)?;
        } else {
            let width = u32::try_from(abits).unwrap_or(3) - 3;
            for code in &mut codes {
                *code = self.bits.read_signed(width);
            }
        }

        let steps = if self.lossless {
            &tables::LOSSLESS_STEP
        } else {
            &tables::LOSSY_STEP
        };
        let step = small_f32(steps[abits]) * STEP_SCALE;
        let boundary = if self.transient[ch][band] == 0 {
            subsubframes
        } else {
            self.transient[ch][band]
        };
        let scale = if subsubframe < boundary {
            self.scale[ch][band]
        } else {
            self.scale_after[ch][band]
        };
        let factor = step * scale * adjust;
        for (target, &code) in self.subband[ch][band][range].iter_mut().zip(&codes) {
            *target = small_f32(code) * factor;
        }

        Ok(())
    }

    /// Anhang C.3.2: vier Samples in einem Code, Stellen zur Basis der
    /// Stufenzahl, die niedrigste zuerst.
    fn read_block_code(&mut self, abits: usize, values: &mut [i32]) -> Step {
        let mut code = self.bits.read(tables::BLOCK_CODE_BITS[abits - 1]);
        let levels = tables::LEVELS[abits - 1];
        let offset = i32::try_from((levels - 1) / 2).unwrap_or(0);
        for value in values.iter_mut() {
            *value = i32::try_from(code % levels).unwrap_or(0) - offset;
            code /= levels;
        }

        if code != 0 {
            return Err(corrupt("unmöglicher Blockcode"));
        }
        Ok(())
    }

    /// Anhang C.3.3: in Subbaendern mit Vorhersage kommt zu jedem Sample die
    /// Vorhersage aus den vier vorigen.
    fn predict(&mut self, position: usize, length: usize) {
        for ch in 0..self.core_channels {
            for band in 0..self.subbands_active[ch] {
                if !self.predicted[ch][band] {
                    continue;
                }

                let first = self.predictor[ch][band] * HISTORY;
                let mut coefficients = [0.0f32; HISTORY];
                for (n, c) in coefficients.iter_mut().enumerate() {
                    *c = f32::from(tables::adpcm_coefficient(first + n));
                }
                let samples = &mut self.subband[ch][band];
                for m in HISTORY + position..HISTORY + position + length {
                    let mut prediction = 0.0f32;
                    for (n, &c) in coefficients.iter().enumerate() {
                        prediction += c * ADPCM_SCALE * samples[m - n - 1];
                    }
                    samples[m] += prediction;
                }
            }
        }
    }

    /// Anhang C.3.4: oberhalb seiner eigenen aktiven Subbaender uebernimmt
    /// ein Kanal die seiner Quelle, skaliert.
    fn apply_joint_intensity(&mut self, position: usize, length: usize) {
        for ch in 0..self.core_channels {
            if self.joint[ch] == 0 {
                continue;
            }

            // Die Quelle liegt vor dem Kanal (read_coding_header).
            let source = self.joint[ch] - 1;
            let (before, from_channel) = self.subband.split_at_mut(ch);
            let (from, to) = (&before[source], &mut from_channel[0]);
            for band in self.subbands_active[ch]..self.subbands_active[source] {
                let scale = self.joint_scale[ch][band];
                for m in HISTORY + position..HISTORY + position + length {
                    to[band][m] = from[band][m] * scale;
                }
            }
        }
    }

    /// Anhang C.3.5: Summe und Differenz vorne (SUMF, AMODE 3) und hinten (SUMS).
    fn sum_difference(&mut self, length: usize) {
        let with_centre = matches!(self.mode, 5 | 7 | 9);
        if self.front_sum_difference && self.core_channels >= 2 {
            let left = usize::from(with_centre);
            self.sum_difference_of(left, left + 1, length);
        }

        if self.surround_sum_difference && matches!(self.mode, 8 | 9) {
            self.sum_difference_of(self.core_channels - 2, self.core_channels - 1, length);
        }
    }

    /// `right` ist der Kanal direkt hinter `left`.
    fn sum_difference_of(&mut self, left: usize, right: usize, length: usize) {
        let (l, r) = self.subband.split_at_mut(right);
        let (l, r) = (&mut l[left], &mut r[0]);
        for band in 0..SUBBANDS {
            for m in HISTORY..HISTORY + length {
                let (a, b) = (l[band][m], r[band][m]);
                l[band][m] = a + b;
                r[band][m] = a - b;
            }
        }
    }

    /// Anhang C.3.6: 32 Subband-Samples werden 32 PCM-Samples, mit der
    /// Filterbank nach FILTS.
    // Die Namen x, z, a, b, j sind die des Pseudocodes in C.3.6.
    #[allow(clippy::many_single_char_names)]
    fn synthesize(&mut self, ch: usize, length: usize) {
        let coefficients = if self.perfect {
            &tables::PERFECT_RECONSTRUCTION
        } else {
            &tables::NON_PERFECT_RECONSTRUCTION
        };
        let modulation = &*COSINE_MODULATION;
        let x = &mut self.qmf_history[ch];
        let z = &mut self.qmf_output[ch];
        let output = &mut self.pcm[ch];
        let subbands = &self.subband[ch];
        let mut input = [0.0f32; SUBBANDS];
        let mut sum = [0.0f32; 16];
        let mut difference = [0.0f32; 16];
        let mut a = [0.0f32; 16];
        for sample in 0..length {
            for (band, value) in input.iter_mut().enumerate() {
                *value = subbands[band][HISTORY + sample];
            }

            let mut j = 0;
            for value in &mut a {
                *value = 0.0;
                for i in 0..16 {
                    *value += (input[2 * i] + input[(2 * i) + 1]) * modulation[j];
                    j += 1;
                }
            }

            for k in 0..16 {
                let mut b = 0.0f32;
                for i in 0..16 {
                    let pair = if i > 0 {
                        input[2 * i] + input[(2 * i) - 1]
                    } else {
                        input[2 * i]
                    };
                    b += pair * modulation[j];
                    j += 1;
                }

                sum[k] = a[k] + b;
                difference[k] = a[k] - b;
            }

            for (k, &s) in sum.iter().enumerate() {
                x[k] = modulation[j] * s;
                j += 1;
            }

            for (k, &d) in difference.iter().enumerate() {
                x[32 - k - 1] = modulation[j] * d;
                j += 1;
            }

            for i in 0..32 {
                let k = 31 - i;
                for t in (0..QMF_TAPS).step_by(64) {
                    z[i] += coefficients[i + t] * (x[i + t] - x[t + k]);
                    z[32 + i] += coefficients[32 + i + t] * (-x[i + t] - x[t + k]);
                }
            }

            output[sample * 32..sample * 32 + 32].copy_from_slice(&z[..32]);
            x.copy_within(0..QMF_TAPS - 32, 32);
            z.copy_within(32..64, 0);
            z[32..].fill(0.0);
        }
    }

    /// Anhang C.3.7: aus jedem dezimierten LFE-Sample werden 64 oder 128
    /// Samples, mit dem 512-Tap-Filter ueber die vorigen.
    fn interpolate_lfe(&mut self) {
        let factor = self.lfe_factor;
        let coefficients = if factor == 128 {
            &tables::LFE128
        } else {
            &tables::LFE64
        };
        let taps = QMF_TAPS / factor;
        let output = &mut self.pcm[MAX_CHANNELS];
        for n in 0..self.lfe_count {
            for k in 0..factor {
                let mut value = 0.0f32;
                for j in 0..taps {
                    value += self.lfe[LFE_HISTORY + n - j] * coefficients[k + (j * factor)];
                }
                output[(n * factor) + k] = value;
            }
        }

        // Die letzten dezimierten Samples sind die Vorgeschichte des naechsten Rahmens.
        self.lfe
            .copy_within(self.lfe_count..self.lfe_count + LFE_HISTORY, 0);
    }

    /// Die letzten vier Subband-Samples je Subband tragen die Vorhersage in
    /// den naechsten Rahmen.
    fn keep_history_of(&mut self, length: usize) {
        for channel in &mut self.subband {
            for band in channel.iter_mut() {
                band.copy_within(length..length + HISTORY, 0);
            }
        }
    }

    /// Nach einem kaputten Rahmen beginnt alles von vorn.
    fn reset_state(&mut self) {
        for band in self.subband.iter_mut().flatten() {
            band.fill(0.0);
        }
        self.qmf_history = [[0.0; QMF_TAPS]; MAX_CHANNELS];
        self.qmf_output = [[0.0; 2 * SUBBANDS]; MAX_CHANNELS];
        self.lfe = [0.0; LFE_HISTORY + (Self::SAMPLES_PER_FRAME / 64)];
    }

    /// Kanaele in der Reihenfolge von Windows; der Kern zaehlt sie so, wie
    /// Tabelle 5-4 sie auflistet (die Mitte zuerst).
    fn interleave(&self, header: &DtsHeader, samples: &mut [f32]) {
        let speakers = header.speakers();
        let with_centre = matches!(self.mode, 5 | 7 | 9);
        let count = speakers.len();
        let last = self.core_channels.saturating_sub(1);
        for (position, &speaker) in speakers.iter().enumerate() {
            let source = match speaker {
                Speaker::LowFrequency => MAX_CHANNELS,
                Speaker::Centre => 0, // auch Mono
                Speaker::Left => usize::from(with_centre),
                Speaker::Right => usize::from(with_centre) + 1,
                Speaker::SurroundLeft => self.core_channels.saturating_sub(2),
                Speaker::Surround | Speaker::SurroundRight => last,
            };
            let scale = if speaker == Speaker::LowFrequency {
                LFE_SCALE
            } else {
                PCM_SCALE
            };
            let pcm = &self.pcm[source];
            for (n, &value) in pcm.iter().take(self.samples).enumerate() {
                if let Some(sample) = samples.get_mut((n * count) + position) {
                    *sample = (value * scale).clamp(-1.0, 1.0);
                }
            }
        }
    }
}

/// Die Tabelle der Cosinus-Modulation (C.3.6): 16 x 16 fuer die geraden,
/// 16 x 16 fuer die ungeraden Paare, dann je 16 Faktoren fuer Summe und
/// Differenz. In `f64` wie im C#-Vorgaenger, erst am Ende zu `f32`.
static COSINE_MODULATION: std::sync::LazyLock<[f32; 16 * 16 * 2 + 32]> =
    std::sync::LazyLock::new(make_cosine_modulation);

#[allow(clippy::cast_possible_truncation)]
fn make_cosine_modulation() -> [f32; 16 * 16 * 2 + 32] {
    use std::f64::consts::PI;
    let mut table = [0.0f32; 16 * 16 * 2 + 32];
    let mut j = 0;
    for k in 0..16 {
        for i in 0..16 {
            table[j] = (f64::from(((2 * i) + 1) * ((2 * k) + 1)) * PI / 64.0).cos() as f32;
            j += 1;
        }
    }

    for k in 0..16 {
        for i in 0..16 {
            table[j] = (f64::from(i * ((2 * k) + 1)) * PI / 32.0).cos() as f32;
            j += 1;
        }
    }

    for k in 0..16 {
        table[j] = (0.25 / (2.0 * (f64::from((2 * k) + 1) * PI / 128.0).cos())) as f32;
        j += 1;
    }

    for k in 0..16 {
        table[j] = (-0.25 / (2.0 * (f64::from((2 * k) + 1) * PI / 128.0).sin())) as f32;
        j += 1;
    }

    table
}

#[cfg(test)]
// Tests vergleichen bitgenau und rechnen Testsignale aus Indizes.
#[allow(
    clippy::float_cmp,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation
)]
mod tests {
    use super::*;

    #[test]
    fn something_that_is_not_dts_is_rejected() {
        let mut decoder = DtsDecoder::new();
        let mut output = vec![0.0; DtsDecoder::SAMPLES_PER_FRAME * 6];
        assert_eq!(
            decoder.decode(&[0; 1024], &mut output),
            Err(DecodeError::NoHeader)
        );
    }

    #[test]
    fn block_codes_carry_four_digits() {
        let mut decoder = DtsDecoder::new();
        // ABITS 1: drei Stufen, 7 Bit; 22 = 1 + 1*3 + 2*9 + 0*27, je Stelle minus 1.
        decoder.bits.reset(&[0b0010_1100]);
        let mut values = [0i32; 4];
        decoder.read_block_code(1, &mut values).unwrap();
        assert_eq!(values, [0, 0, 1, -1]);
        // 0b1111111 = 127 ist mehr, als vier Stellen tragen.
        decoder.bits.reset(&[0xff]);
        assert!(decoder.read_block_code(1, &mut values).is_err());
    }
}
