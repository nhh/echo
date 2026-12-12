//! AC-3 (Dolby Digital, ATSC A/52, echo-158) und E-AC-3 (Dolby Digital Plus,
//! Anhang E, echo-159).

mod aht;
mod bit_allocation;
mod crc;
mod eac3_tables;
mod header;
mod spx;
mod tables;
mod transform;

pub use header::Ac3Header;

use crate::codec::bits::BitReader;
use crate::codec::{DecodeError, small_f32};
use bit_allocation::{BitAllocationParameters, ChannelAllocation, DeltaAllocation};
use spx::{SpectralExtension, power_of_two};
use tables::{BINS, BLOCK_SAMPLES, BLOCKS, MAX_FULL_CHANNELS};
use transform::Ac3Transform;

const CPL: usize = 5;
const LFE: usize = 6;
const SLOTS: usize = 7;
const COUPLING_SUBBANDS: usize = 18;
const LFE_END: usize = 7;
const MAX_EXPONENT: i32 = 24;
const REUSE_EXPONENTS: u8 = 0;
const NEW_DELTAS: u8 = 1;
const NO_DELTAS: u8 = 2;
const RESERVED_DELTAS: u8 = 3;

/// strmtyp (Tabelle E2.1): 0 unabhaengig, 1 abhaengig, 2 aus AC-3 gewandelt.
const INDEPENDENT_STREAM: u32 = 0;
const DEPENDENT_STREAM: u32 = 1;
const CONVERTED_STREAM: u32 = 2;

/// numblkscod 3: sechs Bloecke je Rahmen.
const SIX_BLOCKS_CODE: u32 = 3;

/// snroffststr (Tabelle E2.9): ein Versatz je Rahmen, einer je Block fuer
/// alle Kanaele, oder je Kanal; 3 ist reserviert.
const FRAME_SNR_OFFSETS: u32 = 0;
const BLOCK_SNR_OFFSETS: u32 = 1;
const RESERVED_SNR_STRATEGY: u32 = 3;

/// Ohne bamode gelten diese Codes (Tabelle E1.4): sdcycod, fdcycod,
/// sgaincod, dbpbcod, floorcod; ohne fgaincode gilt fgaincod 4.
const DEFAULT_SLOW_DECAY: usize = 2;
const DEFAULT_FAST_DECAY: usize = 1;
const DEFAULT_SLOW_GAIN: usize = 1;
const DEFAULT_DB_PER_BIT: usize = 2;
const DEFAULT_FLOOR: usize = 7;
const DEFAULT_FAST_GAIN: usize = 4;

/// Groesster gueltiger chbwcod (Abschnitt 5.4.3.24).
const MAX_BANDWIDTH_CODE: usize = 60;

/// Drei Differenzen zu je fuenf Werten: 125 gueltige Codes je Gruppe.
const EXPONENT_GROUP_CODES: u32 = 5 * 5 * 5;

/// Grundwert der Lecks des Kopplungskanals (Abschnitt 7.2.2.1).
const LEAK_BASE: i32 = 768;

/// Rauschen statt Null fuer Mantissen ohne Bits, gleichverteilt in
/// +-0,707 (Abschnitt 7.3.4).
const DITHER_SCALE: f32 = 0.707;

/// Startwert des Rauschgenerators, wie im C#-Vorgaenger.
const RANDOM_SEED: u32 = 0x9E37_79B9;

/// 2^-e fuer die Exponenten 0 bis 24, exakt.
const EXPONENT_SCALE: [f32; 25] = make_exponent_scale();

/// Die Kanaele je acmod in der Reihenfolge von Windows (links, rechts, Mitte,
/// Surround); im Bitstrom steht die Mitte zwischen links und rechts.
const WAVE_ORDER: [&[usize]; 8] = [
    &[0, 1],
    &[0],
    &[0, 1],
    &[0, 2, 1],
    &[0, 1, 2],
    &[0, 2, 1, 3],
    &[0, 1, 2, 3],
    &[0, 2, 1, 3, 4],
];

/// Wo in der Windows-Reihenfolge der LFE-Kanal steht: hinter den vorderen.
const LFE_POSITION: [usize; 8] = [2, 1, 2, 3, 2, 3, 2, 3];

const fn make_exponent_scale() -> [f32; 25] {
    let mut scale = [0.0; 25];
    let mut e = 0u32;
    while e < 25 {
        scale[e as usize] = f32::from_bits((127 - e) << 23);
        e += 1;
    }
    scale
}

/// Dekodiert AC-3 und E-AC-3 in Rust, ohne Fremdbibliothek. Windows bringt
/// dafuer keinen Decoder mehr mit, und ffmpeg soll echo nicht brauchen
/// (echo-157).
///
/// E-AC-3 teilt den Kern mit AC-3 (Exponenten, Bitzuteilung, Kopplung,
/// Transformation); dazu kommen der Rahmenteil audfrm, eine knappere
/// Blocksyntax, die Adaptive Hybrid Transform und die Spectral Extension.
/// Die erweiterte Kopplung (ecplinu) kann der Decoder nicht; solche Rahmen
/// gelten als kaputt. Gespielt wird nur der unabhaengige Teilstrom 0, bei
/// 7.1 also dessen 5.1.
///
/// Ein Rahmen hinein, bis zu 1536 Abtastwerte je Kanal heraus, verschraenkt
/// in der Reihenfolge von Windows: vorne links, vorne rechts, Mitte, LFE,
/// dann die Surround-Kanaele. Heruntergemischt wird hier nicht.
///
/// Der Dynamikumfang (dynrng) wird angewendet wie ueblich: Explosionen im
/// Film werden leiser, Dialoge bleiben. Nach dem ersten Rahmen allokiert der
/// Decoder nichts mehr.
// Die Flags sind je ein Feld des Bitstroms; ein Zustandsautomat bildete sie
// nicht besser ab.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug)]
pub struct Ac3Decoder {
    bits: BitReader,
    transform: Ac3Transform,
    exponents: [[u8; BINS]; SLOTS],
    bap: [[u8; BINS]; SLOTS],
    coefficients: [[f32; BINS]; SLOTS],
    delay: [[f32; BINS]; SLOTS],
    pcm: [f32; BLOCK_SAMPLES],
    end: [usize; SLOTS],
    strategy: [u8; SLOTS],
    fine_snr: [i32; SLOTS],
    fast_gain: [i32; SLOTS],
    delta_mode: [u8; SLOTS],
    deltas: [DeltaAllocation; SLOTS],
    in_coupling: [bool; MAX_FULL_CHANNELS],
    short_blocks: [bool; MAX_FULL_CHANNELS],
    dither: [bool; MAX_FULL_CHANNELS],
    coupling_coordinates: [[f32; COUPLING_SUBBANDS]; MAX_FULL_CHANNELS],
    subband_to_band: [usize; COUPLING_SUBBANDS],
    phase_flags: [bool; COUPLING_SUBBANDS],
    rematrix: [bool; tables::REMATRIX_BANDS.len() - 1],
    groups: MantissaGroups,
    noise: Noise,

    // E-AC-3, je Rahmen aus audfrm (Tabelle E1.3).
    coupling_strategy_in_block: [bool; BLOCKS],
    coupling_in_block: [bool; BLOCKS],
    strategy_in_block: [[u8; SLOTS]; BLOCKS],
    aht: [bool; SLOTS],
    aht_read: [bool; SLOTS],
    /// Je Slot `BINS * aht::VALUES` Werte; als Vec, weil der Decoder sonst
    /// sehr gross fuer den Stack wird.
    aht_values: Vec<f32>,
    first_coupling_coordinates: [bool; MAX_FULL_CHANNELS],
    coupling_structure: [bool; COUPLING_SUBBANDS],
    spx: SpectralExtension,

    acmod: u8,
    lfe_on: bool,
    full_channels: usize,
    gain: f32,
    gain2: f32,
    coupling_in_use: bool,
    phase_flags_in_use: bool,
    coupling_begin: usize,
    coupling_end: usize,
    coupling_bands: usize,
    rematrix_bands: usize,
    allocation: BitAllocationParameters,
    coarse_snr: i32,
    fast_leak: i32,
    slow_leak: i32,

    enhanced: bool,
    blocks: usize,
    frame_words: usize,
    stream_type: u32,
    block_switch_syntax: bool,
    dither_syntax: bool,
    bit_allocation_syntax: bool,
    fast_gain_syntax: bool,
    delta_syntax: bool,
    skip_syntax: bool,
    snr_strategy: u32,
    frame_coarse_snr: i32,
    frame_fine_snr: i32,
    first_coupling_leak: bool,
    coupling_structure_set: bool,

    sample_rate: u32,
    output_channels: usize,
    samples: usize,
}

impl Default for Ac3Decoder {
    fn default() -> Self {
        Self::new()
    }
}

/// Ergebnis eines Leseschritts: `Err` mit dem Grund, warum der Rahmen kaputt ist.
type Step = Result<(), DecodeError>;

fn corrupt(reason: &'static str) -> DecodeError {
    DecodeError::Corrupt(reason)
}

impl Ac3Decoder {
    /// So viele Abtastwerte je Kanal hat ein Rahmen hoechstens.
    pub const SAMPLES_PER_FRAME: usize = BLOCKS * BLOCK_SAMPLES;

    /// Ein Decoder mit Rauschen fuer Mantissen ohne Bits, wie die Norm es
    /// vorsieht.
    #[must_use]
    pub fn new() -> Self {
        Self {
            bits: BitReader::default(),
            transform: Ac3Transform::new(),
            exponents: [[0; BINS]; SLOTS],
            bap: [[0; BINS]; SLOTS],
            coefficients: [[0.0; BINS]; SLOTS],
            delay: [[0.0; BINS]; SLOTS],
            pcm: [0.0; BLOCK_SAMPLES],
            end: [0; SLOTS],
            strategy: [0; SLOTS],
            fine_snr: [0; SLOTS],
            fast_gain: [0; SLOTS],
            delta_mode: [0; SLOTS],
            deltas: [DeltaAllocation::default(); SLOTS],
            in_coupling: [false; MAX_FULL_CHANNELS],
            short_blocks: [false; MAX_FULL_CHANNELS],
            dither: [false; MAX_FULL_CHANNELS],
            coupling_coordinates: [[0.0; COUPLING_SUBBANDS]; MAX_FULL_CHANNELS],
            subband_to_band: [0; COUPLING_SUBBANDS],
            phase_flags: [false; COUPLING_SUBBANDS],
            rematrix: [false; tables::REMATRIX_BANDS.len() - 1],
            groups: MantissaGroups::default(),
            noise: Noise {
                random: RANDOM_SEED,
                enabled: true,
            },
            coupling_strategy_in_block: [false; BLOCKS],
            coupling_in_block: [false; BLOCKS],
            strategy_in_block: [[0; SLOTS]; BLOCKS],
            aht: [false; SLOTS],
            aht_read: [false; SLOTS],
            aht_values: vec![0.0; SLOTS * BINS * aht::VALUES],
            first_coupling_coordinates: [false; MAX_FULL_CHANNELS],
            coupling_structure: [false; COUPLING_SUBBANDS],
            spx: SpectralExtension::default(),
            acmod: 0,
            lfe_on: false,
            full_channels: 0,
            gain: 0.0,
            gain2: 0.0,
            coupling_in_use: false,
            phase_flags_in_use: false,
            coupling_begin: 0,
            coupling_end: 0,
            coupling_bands: 0,
            rematrix_bands: 0,
            allocation: BitAllocationParameters::default(),
            coarse_snr: 0,
            fast_leak: 0,
            slow_leak: 0,
            enhanced: false,
            blocks: 0,
            frame_words: 0,
            stream_type: 0,
            block_switch_syntax: false,
            dither_syntax: false,
            bit_allocation_syntax: false,
            fast_gain_syntax: false,
            delta_syntax: false,
            skip_syntax: false,
            snr_strategy: 0,
            frame_coarse_snr: 0,
            frame_fine_snr: 0,
            first_coupling_leak: false,
            coupling_structure_set: false,
            sample_rate: 0,
            output_channels: 0,
            samples: 0,
        }
    }

    /// Ohne Rauschen ist die Ausgabe bestimmt; so vergleichen die Tests
    /// bitgenau mit anderen Decodern.
    #[must_use]
    pub fn without_dither() -> Self {
        let mut decoder = Self::new();
        decoder.noise.enabled = false;
        decoder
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

    /// Abtastwerte je Kanal des zuletzt gelesenen Rahmens: 1536 bei AC-3,
    /// bei E-AC-3 256, 512, 768 oder 1536.
    #[must_use]
    pub fn samples(&self) -> usize {
        self.samples
    }

    /// Dekodiert einen ganzen Rahmen nach `output` (mindestens
    /// `samples() * channels()` Werte, verschraenkt, -1..1). Bei einem
    /// kaputten Rahmen steht dort Stille (siehe `DecodeError`).
    pub fn decode(&mut self, frame: &[u8], output: &mut [f32]) -> Result<(), DecodeError> {
        let header = Ac3Header::read(frame).ok_or(DecodeError::NoHeader)?;
        if frame.len() < header.frame_bytes {
            return Err(DecodeError::Truncated {
                needed: header.frame_bytes,
                available: frame.len(),
            });
        }
        if !header.primary {
            return Err(DecodeError::NotPrimary);
        }

        let frame = &frame[..header.frame_bytes];
        self.sample_rate = header.sample_rate;
        self.output_channels = header.channels();
        self.samples = header.samples();
        self.enhanced = header.enhanced;
        self.blocks = header.blocks;
        self.frame_words = header.frame_bytes / 2;
        let needed = self.samples * self.output_channels;
        let Some(samples) = output.get_mut(..needed) else {
            return Err(DecodeError::OutputTooSmall {
                needed,
                available: output.len(),
            });
        };
        if !crc::is_intact(frame.get(2..).unwrap_or_default()) {
            samples.fill(0.0);
            return Err(DecodeError::Checksum);
        }

        self.bits.reset(frame);
        let result = self.decode_frame(samples);
        if result.is_err() {
            samples.fill(0.0);
        }
        result
    }

    fn decode_frame(&mut self, samples: &mut [f32]) -> Step {
        if self.enhanced {
            self.read_enhanced_header();
            self.read_audio_frame()?;
        } else {
            self.read_header();
        }

        for block in 0..self.blocks {
            self.read_block(block)?;
            if self.bits.overrun() {
                return Err(corrupt("Block reicht über das Ende des Rahmens"));
            }

            self.decouple();
            self.extend_spectrum();
            self.rematrix();
            self.apply_dynamic_range();
            self.output(block, samples);
        }

        Ok(())
    }

    /// syncinfo und bsi (Abschnitt 5.3.1 f.); gebraucht werden nur wenige
    /// Felder, der Rest wird ueberlesen.
    fn read_header(&mut self) {
        self.bits.skip(16 + 16);
        let fscod = self.bits.read_index(2);
        self.bits.skip(6 + 5 + 3);
        self.set_coding_mode();
        let acmod = self.acmod;
        if acmod & 1 != 0 && acmod != 1 {
            self.bits.skip(2); // cmixlev
        }
        if acmod & 4 != 0 {
            self.bits.skip(2); // surmixlev
        }
        if acmod == 2 {
            self.bits.skip(2); // dsurmod
        }

        self.lfe_on = self.bits.read_flag();
        self.skip_program_info();
        if acmod == 0 {
            self.skip_program_info();
        }

        self.bits.skip(2); // copyrightb, origbs
        self.bits.skip_if(14); // timecod1
        self.bits.skip_if(14); // timecod2
        self.skip_additional_info();
        self.allocation.sample_rate_code = fscod;
        self.allocation.sample_rate_shift = 0;
        self.start_frame();
    }

    /// acmod und die Zahl der Vollbandkanaele.
    fn set_coding_mode(&mut self) {
        // Drei Bits: immer ein gueltiger Index.
        let acmod = self.bits.read_index(3) & 7;
        self.acmod = u8::try_from(acmod).unwrap_or(0);
        self.full_channels = tables::FULL_CHANNELS[acmod];
    }

    /// addbsi: Laenge in Bytes minus eins, dann die Bytes.
    fn skip_additional_info(&mut self) {
        if self.bits.read_flag() {
            let bytes = self.bits.read_index(6) + 1;
            self.bits.skip(bytes * 8);
        }
    }

    /// Was fuer jeden Rahmen neu beginnt.
    fn start_frame(&mut self) {
        // Delta-Segmente gelten nie ueber einen Rahmen hinaus (7.2.2.6).
        for delta in &mut self.deltas {
            delta.clear();
        }

        self.aht_read = [false; SLOTS];
        self.first_coupling_coordinates = [true; MAX_FULL_CHANNELS];
        self.first_coupling_leak = true;
        self.coupling_structure_set = false;
        self.spx.start_frame();
    }

    /// bsi von E-AC-3 (Tabelle E1.2); gebraucht werden nur Rate, Bloecke,
    /// Kanaele und Stromtyp, der Rest wird ueberlesen.
    fn read_enhanced_header(&mut self) {
        self.bits.skip(16);
        self.stream_type = self.bits.read(2);
        self.bits.skip(3 + 11); // substreamid, frmsiz
        let fscod = self.bits.read(2);
        let reduced = fscod == 3;
        let rate_code = if reduced {
            self.bits.read_index(2)
        } else {
            fscod as usize
        };
        let numblkscod = if reduced {
            SIX_BLOCKS_CODE
        } else {
            self.bits.read(2)
        };
        self.set_coding_mode();
        self.lfe_on = self.bits.read_flag();
        self.bits.skip(5 + 5); // bsid, dialnorm
        self.bits.skip_if(8); // compr
        if self.acmod == 0 {
            self.bits.skip(5);
            self.bits.skip_if(8);
        }

        if self.stream_type == DEPENDENT_STREAM {
            self.bits.skip_if(16); // chanmap
        }

        if self.bits.read_flag() {
            self.skip_mixing_metadata(numblkscod);
        }

        if self.bits.read_flag() {
            self.skip_informational_metadata(fscod);
        }

        if self.stream_type == INDEPENDENT_STREAM && numblkscod != SIX_BLOCKS_CODE {
            self.bits.skip(1); // convsync
        }

        if self.stream_type == CONVERTED_STREAM
            && (numblkscod == SIX_BLOCKS_CODE || self.bits.read_flag())
        {
            self.bits.skip(6); // frmsizecod
        }

        self.skip_additional_info();
        self.allocation.sample_rate_code = rate_code;
        self.allocation.sample_rate_shift = u32::from(reduced);
        self.start_frame();
    }

    /// mixmdate (Tabelle E1.2): Mischpegel und Metadaten fuer das Mischen
    /// mit anderen Programmen, fuer echo ohne Belang.
    fn skip_mixing_metadata(&mut self, numblkscod: u32) {
        let acmod = self.acmod;
        if acmod > 2 {
            self.bits.skip(2); // dmixmod
        }
        if acmod & 1 != 0 && acmod > 2 {
            self.bits.skip(3 + 3);
        }
        if acmod & 4 != 0 {
            self.bits.skip(3 + 3);
        }
        if self.lfe_on {
            self.bits.skip_if(5);
        }
        if self.stream_type != INDEPENDENT_STREAM {
            return;
        }

        self.bits.skip_if(6); // pgmscl
        if acmod == 0 {
            self.bits.skip_if(6);
        }

        self.bits.skip_if(6); // extpgmscl
        match self.bits.read(2) {
            1 => self.bits.skip(1 + 1 + 3),
            2 => self.bits.skip(12),
            3 => {
                // mixdeflen: so viele Bytes plus zwei, samt Fuellbits.
                let bytes = self.bits.read_index(5) + 2;
                self.bits.skip(bytes * 8);
            }
            _ => {}
        }

        if acmod < 2 {
            self.bits.skip_if(8 + 6); // panmean, paninfo
            if acmod == 0 {
                self.bits.skip_if(8 + 6);
            }
        }

        if self.bits.read_flag() {
            for _ in 0..self.blocks {
                if numblkscod == 0 || self.bits.read_flag() {
                    self.bits.skip(5); // blkmixcfginfo
                }
            }
        }
    }

    /// infomdate (Tabelle E1.2).
    fn skip_informational_metadata(&mut self, fscod: u32) {
        self.bits.skip(3 + 1 + 1); // bsmod, copyrightb, origbs
        if self.acmod == 2 {
            self.bits.skip(2 + 2);
        }
        if self.acmod >= 6 {
            self.bits.skip(2);
        }
        self.bits.skip_if(5 + 2 + 1);
        if self.acmod == 0 {
            self.bits.skip_if(5 + 2 + 1);
        }
        if fscod < 3 {
            self.bits.skip(1); // sourcefscod
        }
    }

    /// audfrm (Tabelle E1.3): was bei E-AC-3 fuer den ganzen Rahmen gilt.
    fn read_audio_frame(&mut self) -> Step {
        let six_blocks = self.blocks == BLOCKS;
        let strategies_per_block = !six_blocks || self.bits.read_flag();
        let aht_enabled = six_blocks && self.bits.read_flag();
        self.snr_strategy = self.bits.read(2);
        let transient_processing = self.bits.read_flag();
        self.block_switch_syntax = self.bits.read_flag();
        self.dither_syntax = self.bits.read_flag();
        self.bit_allocation_syntax = self.bits.read_flag();
        self.fast_gain_syntax = self.bits.read_flag();
        self.delta_syntax = self.bits.read_flag();
        self.skip_syntax = self.bits.read_flag();
        let spx_attenuation = self.bits.read_flag();

        self.read_coupling_in_blocks();
        self.read_strategies_in_blocks(strategies_per_block);
        // convexpstre ist bei sechs Bloecken immer an.
        if self.stream_type == INDEPENDENT_STREAM && (six_blocks || self.bits.read_flag()) {
            self.bits.skip(5 * self.full_channels); // convexpstr
        }

        self.read_aht_in_use(aht_enabled);
        if self.snr_strategy == FRAME_SNR_OFFSETS {
            self.frame_coarse_snr = self.bits.read_int(6);
            self.frame_fine_snr = self.bits.read_int(4);
        }

        if transient_processing {
            for _ in 0..self.full_channels {
                self.bits.skip_if(10 + 8); // transprocloc, transproclen
            }
        }

        self.spx.attenuation = [None; MAX_FULL_CHANNELS];
        if spx_attenuation {
            for ch in 0..self.full_channels {
                if self.bits.read_flag() {
                    self.spx.attenuation[ch] = Some(self.bits.read_index(5));
                }
            }
        }

        if self.blocks > 1 && self.bits.read_flag() {
            // blkstrtinfo: (Bloecke - 1) * (4 + ceil(log2(Worte))) Bits.
            let mut word_bits = 0;
            while (1usize << word_bits) < self.frame_words {
                word_bits += 1;
            }
            self.bits.skip((self.blocks - 1) * (4 + word_bits));
        }

        if self.snr_strategy == RESERVED_SNR_STRATEGY {
            return Err(corrupt("reservierte SNR-Strategie"));
        }
        Ok(())
    }

    /// cplstre und cplinu je Block; unter zwei Kanaelen gibt es keine Kopplung.
    fn read_coupling_in_blocks(&mut self) {
        self.coupling_strategy_in_block = [false; BLOCKS];
        self.coupling_in_block = [false; BLOCKS];
        if self.acmod <= 1 {
            return;
        }

        for block in 0..self.blocks {
            self.coupling_strategy_in_block[block] = block == 0 || self.bits.read_flag();
            self.coupling_in_block[block] = if self.coupling_strategy_in_block[block] {
                self.bits.read_flag()
            } else {
                self.coupling_in_block[block - 1]
            };
        }
    }

    /// Exponentenstrategien aller Bloecke: einzeln oder als ein Code je Kanal
    /// fuer den ganzen Rahmen (Tabelle E2.10).
    fn read_strategies_in_blocks(&mut self, per_block: bool) {
        if per_block {
            for block in 0..self.blocks {
                if self.coupling_in_block[block] {
                    self.strategy_in_block[block][CPL] = self.read_strategy_code(2);
                }
                for ch in 0..self.full_channels {
                    self.strategy_in_block[block][ch] = self.read_strategy_code(2);
                }
            }
        } else {
            if self.acmod > 1 && self.coupling_in_block[..self.blocks].iter().any(|&c| c) {
                let code = self.bits.read_index(5);
                self.spread_strategy(CPL, code);
            }
            for ch in 0..self.full_channels {
                let code = self.bits.read_index(5);
                self.spread_strategy(ch, code);
            }
        }

        if self.lfe_on {
            for block in 0..self.blocks {
                self.strategy_in_block[block][LFE] = self.read_strategy_code(1);
            }
        }
    }

    fn read_strategy_code(&mut self, bits: u32) -> u8 {
        // Hoechstens zwei Bits.
        u8::try_from(self.bits.read(bits) & 3).unwrap_or(0)
    }

    fn spread_strategy(&mut self, slot: usize, code: usize) {
        let strategies = &eac3_tables::FRAME_EXPONENT_STRATEGIES[code & 31];
        for (in_block, &strategy) in self
            .strategy_in_block
            .iter_mut()
            .zip(strategies)
            .take(self.blocks)
        {
            in_block[slot] = strategy;
        }
    }

    /// AHT geht nur fuer einen Kanal, dessen Exponenten einmal im Rahmen
    /// kommen, beim Kopplungskanal zudem nur, wenn er in allen Bloecken
    /// koppelt (Abschnitt 3.4.2).
    fn read_aht_in_use(&mut self, enabled: bool) {
        self.aht = [false; SLOTS];
        if !enabled {
            return;
        }

        let coupling_everywhere = self.coupling_in_block.iter().all(|&c| c);
        let coupling_regions = (0..self.blocks)
            .filter(|&b| {
                self.coupling_strategy_in_block[b]
                    || self.strategy_in_block[b][CPL] != REUSE_EXPONENTS
            })
            .count();
        self.aht[CPL] = coupling_everywhere && coupling_regions == 1 && self.bits.read_flag();
        for ch in 0..self.full_channels {
            self.aht[ch] = self.regions(ch) == 1 && self.bits.read_flag();
        }
        if self.lfe_on {
            self.aht[LFE] = self.regions(LFE) == 1 && self.bits.read_flag();
        }
    }

    fn regions(&self, slot: usize) -> usize {
        (0..self.blocks)
            .filter(|&b| self.strategy_in_block[b][slot] != REUSE_EXPONENTS)
            .count()
    }

    /// dialnorm, compr, langcod, mixlevel und roomtyp eines Programms.
    fn skip_program_info(&mut self) {
        self.bits.skip(5);
        self.bits.skip_if(8);
        self.bits.skip_if(8);
        self.bits.skip_if(5 + 2);
    }

    /// Ein audblk (Abschnitt 5.3.3): alles bis zu den Koeffizienten.
    fn read_block(&mut self, block: usize) -> Step {
        for ch in 0..self.full_channels {
            self.short_blocks[ch] =
                (!self.enhanced || self.block_switch_syntax) && self.bits.read_flag();
        }

        for ch in 0..self.full_channels {
            // Ohne dithflage ist Rauschen bei E-AC-3 immer an.
            self.dither[ch] = (self.enhanced && !self.dither_syntax) || self.bits.read_flag();
        }

        self.gain = self.read_dynamic_range(block, self.gain);
        if self.acmod == 0 {
            self.gain2 = self.read_dynamic_range(block, self.gain2);
        }

        if self.enhanced {
            self.spx
                .read_strategy(&mut self.bits, block, self.acmod, self.full_channels)
                .map_err(|_| corrupt("unmögliche Bänder der Spectral Extension"))?;
            self.spx
                .read_coordinates(&mut self.bits, self.full_channels);
        } else {
            self.spx.disable();
        }

        self.read_coupling_strategy(block)?;
        self.read_coupling_coordinates();
        self.read_rematrixing(block);
        self.read_exponents(block)?;
        self.read_bit_allocation(block)?;
        self.read_mantissas(block);
        Ok(())
    }

    /// Fehlt dynrng, gilt der vorige Wert, in Block 0 aber 0 dB.
    fn read_dynamic_range(&mut self, block: usize, previous: f32) -> f32 {
        if self.bits.read_flag() {
            return dynamic_range_gain(self.bits.read_int(8));
        }
        if block == 0 { 1.0 } else { previous }
    }

    /// cplstre bis cplbndstrc. Bei E-AC-3 steht, ob gekoppelt wird, schon
    /// in audfrm, und die erweiterte Kopplung wird abgelehnt.
    fn read_coupling_strategy(&mut self, block: usize) -> Step {
        let present = if self.enhanced {
            self.coupling_strategy_in_block[block]
        } else {
            self.bits.read_flag()
        };
        if !present {
            if self.enhanced && block == 0 {
                // Unter zwei Kanaelen gibt es bei E-AC-3 gar keine Kopplung.
                self.coupling_in_use = false;
                self.in_coupling = [false; MAX_FULL_CHANNELS];
            }

            // Bei AC-3 muss die Strategie in Block 0 stehen.
            if self.enhanced || block > 0 {
                return Ok(());
            }
            return Err(corrupt("Kopplungsstrategie fehlt in Block 0"));
        }

        let was_in_use = self.coupling_in_use;
        self.coupling_in_use = if self.enhanced {
            self.coupling_in_block[block]
        } else {
            self.bits.read_flag()
        };
        if !self.coupling_in_use {
            self.in_coupling = [false; MAX_FULL_CHANNELS];
            self.first_coupling_coordinates = [true; MAX_FULL_CHANNELS];
            self.first_coupling_leak = true;
            self.phase_flags_in_use = false;
            return Ok(());
        }

        if self.enhanced && self.bits.read_flag() {
            return Err(corrupt("erweiterte Kopplung wird nicht unterstützt"));
        }

        for ch in 0..self.full_channels {
            let was = was_in_use && self.in_coupling[ch];
            self.in_coupling[ch] = (self.enhanced && self.acmod == 2) || self.bits.read_flag();
            if self.in_coupling[ch] && !was {
                // Neu in der Kopplung: die Koordinaten muessen kommen.
                self.coupling_coordinates[ch] = [0.0; COUPLING_SUBBANDS];
            }
        }

        self.phase_flags_in_use = self.acmod == 2 && self.bits.read_flag();
        self.coupling_begin = self.bits.read_index(4);

        // Mit Spectral Extension endet die Kopplung, wo sie beginnt (3.3.1);
        // cplendf kann dabei negativ werden.
        let begin_code = i32::try_from(self.spx.begin_code()).unwrap_or(i32::MAX);
        let end_code = if !self.spx.in_use() {
            self.bits.read_int(4)
        } else if begin_code < 6 {
            begin_code - 2
        } else {
            (begin_code * 2) - 7
        };
        let end = usize::try_from(end_code + 3).unwrap_or(0);
        if end <= self.coupling_begin || end > COUPLING_SUBBANDS {
            return Err(corrupt("Kopplung ohne Unterbänder"));
        }

        self.coupling_end = end;
        self.read_coupling_bands(end - self.coupling_begin);
        self.end[CPL] = subband_start(self.coupling_end);
        Ok(())
    }

    /// cplbndstrc, je Unterband ab dem zweiten. Bei E-AC-3 kann es fehlen:
    /// im ersten gekoppelten Block des Rahmens gilt dann Tabelle E2.12,
    /// danach die vorige Struktur.
    fn read_coupling_bands(&mut self, subbands: usize) {
        if !self.enhanced || self.bits.read_flag() {
            for sub in 1..subbands {
                self.coupling_structure[self.coupling_begin + sub] = self.bits.read_flag();
            }
            self.coupling_structure_set = true;
        } else if !self.coupling_structure_set {
            self.coupling_structure = eac3_tables::DEFAULT_COUPLING_BANDS;
            self.coupling_structure_set = true;
        }

        self.coupling_bands = 0;
        for sub in 0..subbands {
            if sub == 0 || !self.coupling_structure[self.coupling_begin + sub] {
                self.coupling_bands += 1;
            }
            self.subband_to_band[sub] = self.coupling_bands - 1;
        }
    }

    fn coupling_start(&self) -> usize {
        subband_start(self.coupling_begin)
    }

    /// Abschnitt 7.4.3: Koordinaten je Kanal und Band, dazu die Phasen.
    fn read_coupling_coordinates(&mut self) {
        if !self.coupling_in_use {
            return;
        }

        let mut any_new = false;
        let mut bands = [0.0f32; COUPLING_SUBBANDS];
        for ch in 0..self.full_channels {
            if !self.in_coupling[ch] {
                self.first_coupling_coordinates[ch] = true;
                continue;
            }

            // Bei E-AC-3 kommen die ersten Koordinaten ohne cplcoe.
            let present =
                (self.enhanced && self.first_coupling_coordinates[ch]) || self.bits.read_flag();
            self.first_coupling_coordinates[ch] = false;
            if !present {
                continue;
            }

            any_new = true;
            let master = self.bits.read_int(2) * 3;
            for band in bands.iter_mut().take(self.coupling_bands) {
                let exponent = self.bits.read_int(4);
                let mantissa = self.bits.read_int(4);
                let value = if exponent == 15 {
                    small_f32(mantissa) / 16.0
                } else {
                    small_f32(mantissa + 16) / 32.0
                };
                *band = value * power_of_two(-(exponent + master));
            }

            for sub in 0..self.coupling_end - self.coupling_begin {
                self.coupling_coordinates[ch][sub] = bands[self.subband_to_band[sub]];
            }
        }

        if self.acmod == 2 && self.phase_flags_in_use && any_new {
            for band in 0..self.coupling_bands {
                self.phase_flags[band] = self.bits.read_flag();
            }
        } else if !self.phase_flags_in_use {
            self.phase_flags = [false; COUPLING_SUBBANDS];
        }
    }

    fn read_rematrixing(&mut self, block: usize) {
        // Bei E-AC-3 kommen die Flags in Block 0 ohne rematstr.
        if self.acmod != 2 || !((self.enhanced && block == 0) || self.bits.read_flag()) {
            return;
        }

        // Tabelle 5.15, mit Spectral Extension Anhang E 3.3.2.
        self.rematrix_bands = if self.coupling_in_use {
            match self.coupling_begin {
                0 => 2,
                1 | 2 => 3,
                _ => 4,
            }
        } else if self.spx.in_use() {
            if self.spx.begin_code() < 2 { 3 } else { 4 }
        } else {
            4
        };
        for band in 0..self.rematrix_bands {
            self.rematrix[band] = self.bits.read_flag();
        }
    }

    /// Abschnitt 7.1: Strategien, Bandbreiten und die Exponenten selbst.
    fn read_exponents(&mut self, block: usize) -> Step {
        if self.enhanced {
            self.strategy = self.strategy_in_block[block];
        } else {
            self.read_strategies();
        }

        for ch in 0..self.full_channels {
            if self.strategy[ch] == REUSE_EXPONENTS {
                if block == 0 {
                    return Err(corrupt("Exponenten fehlen in Block 0"));
                }
                continue;
            }

            if self.in_coupling[ch] {
                self.end[ch] = self.coupling_start();
            } else if self.spx.in_use() && self.spx.in_channel[ch] {
                self.end[ch] = self.spx.begin_bin();
            } else {
                let bandwidth = self.bits.read_index(6);
                if bandwidth > MAX_BANDWIDTH_CODE {
                    return Err(corrupt("unmögliche Bandbreite"));
                }

                // Abschnitt 7.1.3: endmant = ((chbwcod + 12) * 3) + 37
                self.end[ch] = ((bandwidth + 12) * 3) + 37;
            }
        }

        if self.coupling_in_use && self.strategy[CPL] != REUSE_EXPONENTS {
            let absolute = self.bits.read_int(4) << 1;
            let size = group_size(self.strategy[CPL]);
            let start = self.coupling_start();
            let groups = self.end[CPL].saturating_sub(start) / (3 * size);
            self.decode_exponents(CPL, start, absolute, groups, size, false)?;
        }

        for ch in 0..self.full_channels {
            if self.strategy[ch] == REUSE_EXPONENTS {
                continue;
            }

            let absolute = self.bits.read_int(4);
            let size = group_size(self.strategy[ch]);
            let groups = (self.end[ch] + (3 * size)).saturating_sub(4) / (3 * size);
            self.decode_exponents(ch, 0, absolute, groups, size, true)?;
            self.bits.skip(2); // gainrng
        }

        if self.lfe_on && self.strategy[LFE] != REUSE_EXPONENTS {
            self.end[LFE] = LFE_END;
            let absolute = self.bits.read_int(4);
            self.decode_exponents(LFE, 0, absolute, 2, 1, true)?;
        }

        Ok(())
    }

    /// chexpstr und Co. bei AC-3, im Block.
    fn read_strategies(&mut self) {
        if self.coupling_in_use {
            self.strategy[CPL] = self.read_strategy_code(2);
        }
        for ch in 0..self.full_channels {
            self.strategy[ch] = self.read_strategy_code(2);
        }
        if self.lfe_on {
            self.strategy[LFE] = self.read_strategy_code(1);
        }
    }

    /// Abschnitt 7.1.3: je sieben Bits drei Differenzen von -2 bis +2.
    fn decode_exponents(
        &mut self,
        slot: usize,
        first: usize,
        absolute: i32,
        groups: usize,
        size: usize,
        with_absolute: bool,
    ) -> Step {
        let target = &mut self.exponents[slot];
        let mut position = first;
        if with_absolute {
            target[position] = exponent_byte(absolute);
            position += 1;
        }

        let mut previous = absolute;
        for _ in 0..groups {
            let code = self.bits.read(7);
            if code >= EXPONENT_GROUP_CODES {
                return Err(corrupt("unmöglicher Exponentencode"));
            }

            for mapped in [code / 25, code % 25 / 5, code % 5] {
                previous += i32::try_from(mapped).unwrap_or(0) - 2;
                if !(0..=MAX_EXPONENT).contains(&previous) || position + size > BINS {
                    return Err(corrupt("Exponent ausserhalb der Grenzen"));
                }

                target[position..position + size].fill(exponent_byte(previous));
                position += size;
            }
        }

        Ok(())
    }

    /// Die Parameter der Bitzuteilung (Abschnitt 5.3.3) und die Zuteilung
    /// selbst fuer jeden Kanal.
    fn read_bit_allocation(&mut self, block: usize) -> Step {
        if !self.enhanced || self.bit_allocation_syntax {
            if self.bits.read_flag() {
                self.allocation.slow_decay = tables::SLOW_DECAY[self.bits.read_index(2)];
                self.allocation.fast_decay = tables::FAST_DECAY[self.bits.read_index(2)];
                self.allocation.slow_gain = tables::SLOW_GAIN[self.bits.read_index(2)];
                self.allocation.db_knee = tables::DB_PER_BIT[self.bits.read_index(2)];
                self.allocation.floor = tables::FLOOR[self.bits.read_index(3)];
            } else if block == 0 {
                return Err(corrupt("Parameter der Bitzuteilung fehlen in Block 0"));
            }
        } else {
            self.allocation.slow_decay = tables::SLOW_DECAY[DEFAULT_SLOW_DECAY];
            self.allocation.fast_decay = tables::FAST_DECAY[DEFAULT_FAST_DECAY];
            self.allocation.slow_gain = tables::SLOW_GAIN[DEFAULT_SLOW_GAIN];
            self.allocation.db_knee = tables::DB_PER_BIT[DEFAULT_DB_PER_BIT];
            self.allocation.floor = tables::FLOOR[DEFAULT_FLOOR];
        }

        if self.enhanced {
            self.read_enhanced_snr(block);
        } else {
            self.read_snr(block)?;
        }

        if self.coupling_in_use
            && ((self.enhanced && self.first_coupling_leak) || self.bits.read_flag())
        {
            self.fast_leak = (self.bits.read_int(3) << 8) + LEAK_BASE;
            self.slow_leak = (self.bits.read_int(3) << 8) + LEAK_BASE;
        }

        if self.coupling_in_use {
            self.first_coupling_leak = false;
        }

        self.read_deltas(block)?;
        if (!self.enhanced || self.skip_syntax) && self.bits.read_flag() {
            let bytes = self.bits.read_index(9);
            self.bits.skip(bytes * 8); // skipfld
        }

        self.allocate();
        Ok(())
    }

    /// snroffste bis lfefgaincod bei AC-3 (Tabelle 5.3).
    fn read_snr(&mut self, block: usize) -> Step {
        if !self.bits.read_flag() {
            if block > 0 {
                return Ok(());
            }
            return Err(corrupt("SNR-Versätze fehlen in Block 0"));
        }

        self.coarse_snr = self.bits.read_int(6);
        if self.coupling_in_use {
            self.read_fine_snr(CPL);
        }
        for ch in 0..self.full_channels {
            self.read_fine_snr(ch);
        }
        if self.lfe_on {
            self.read_fine_snr(LFE);
        }
        Ok(())
    }

    /// Die SNR-Versaetze nach snroffststr, die Fast-Gain-Codes und convsnroffst
    /// bei E-AC-3 (Tabelle E1.4).
    fn read_enhanced_snr(&mut self, block: usize) {
        if self.snr_strategy == FRAME_SNR_OFFSETS {
            self.coarse_snr = self.frame_coarse_snr;
            self.fine_snr = [self.frame_fine_snr; SLOTS];
        } else if block == 0 || self.bits.read_flag() {
            self.coarse_snr = self.bits.read_int(6);
            if self.snr_strategy == BLOCK_SNR_OFFSETS {
                self.fine_snr = [self.bits.read_int(4); SLOTS];
            } else {
                if self.coupling_in_use {
                    self.fine_snr[CPL] = self.bits.read_int(4);
                }
                for ch in 0..self.full_channels {
                    self.fine_snr[ch] = self.bits.read_int(4);
                }
                if self.lfe_on {
                    self.fine_snr[LFE] = self.bits.read_int(4);
                }
            }
        }

        if self.fast_gain_syntax && self.bits.read_flag() {
            if self.coupling_in_use {
                self.fast_gain[CPL] = tables::FAST_GAIN[self.bits.read_index(3)];
            }
            for ch in 0..self.full_channels {
                self.fast_gain[ch] = tables::FAST_GAIN[self.bits.read_index(3)];
            }
            if self.lfe_on {
                self.fast_gain[LFE] = tables::FAST_GAIN[self.bits.read_index(3)];
            }
        } else {
            self.fast_gain = [tables::FAST_GAIN[DEFAULT_FAST_GAIN]; SLOTS];
        }

        if self.stream_type == INDEPENDENT_STREAM {
            self.bits.skip_if(10); // convsnroffst
        }
    }

    fn read_fine_snr(&mut self, slot: usize) {
        self.fine_snr[slot] = self.bits.read_int(4);
        self.fast_gain[slot] = tables::FAST_GAIN[self.bits.read_index(3)];
    }

    /// Abschnitt 7.2.2.6. Fehlt deltbaie in Block 0, gilt keine Anpassung.
    fn read_deltas(&mut self, block: usize) -> Step {
        if (self.enhanced && !self.delta_syntax) || !self.bits.read_flag() {
            if block == 0 {
                self.delta_mode = [NO_DELTAS; SLOTS];
            }
            return Ok(());
        }

        if self.coupling_in_use {
            self.delta_mode[CPL] = self.read_strategy_code(2);
        }
        for ch in 0..self.full_channels {
            self.delta_mode[ch] = self.read_strategy_code(2);
        }

        if self.coupling_in_use && self.delta_mode[CPL] == NEW_DELTAS {
            self.read_delta_segments(CPL);
        }
        for ch in 0..self.full_channels {
            if self.delta_mode[ch] == NEW_DELTAS {
                self.read_delta_segments(ch);
            }
        }

        // 3 ist reserviert: nicht dekodieren (Tabelle 5.16).
        if self.delta_mode[..self.full_channels].contains(&RESERVED_DELTAS)
            || (self.coupling_in_use && self.delta_mode[CPL] == RESERVED_DELTAS)
        {
            return Err(corrupt("reservierte Delta-Zuteilung"));
        }
        Ok(())
    }

    fn read_delta_segments(&mut self, slot: usize) {
        let delta = &mut self.deltas[slot];
        delta.segments = self.bits.read_index(3) + 1;
        for segment in 0..delta.segments {
            delta.offset[segment] = self.bits.read_index(5);
            delta.length[segment] = self.bits.read_index(4);
            delta.adjustment[segment] = self.bits.read_int(3);
        }
    }

    /// Abschnitt 7.2.2. Sind alle SNR-Versaetze null, bekommt keine Mantisse
    /// Bits (7.2.2.1.1).
    fn allocate(&mut self) {
        let silent = self.coarse_snr == 0
            && self.fine_snr[..self.full_channels].iter().all(|&f| f == 0)
            && (!self.coupling_in_use || self.fine_snr[CPL] == 0)
            && (!self.lfe_on || self.fine_snr[LFE] == 0);
        for ch in 0..self.full_channels {
            self.allocate_slot(ch, 0, self.end[ch], silent);
        }
        if self.coupling_in_use {
            self.allocate_slot(CPL, self.coupling_start(), self.end[CPL], silent);
        }
        if self.lfe_on {
            self.allocate_slot(LFE, 0, LFE_END, silent);
        }
    }

    fn allocate_slot(&mut self, slot: usize, start: usize, end: usize, silent: bool) {
        if self.aht[slot] && self.aht_read[slot] {
            // Die Werte aller Bloecke sind schon gelesen, mit dieser Zuteilung.
            return;
        }

        if silent {
            self.bap[slot] = [0; BINS];
            return;
        }

        let snr_offset = (((self.coarse_snr - 15) << 4) + self.fine_snr[slot]) << 2;
        let delta =
            (slot != LFE && self.delta_mode[slot] != NO_DELTAS).then_some(&self.deltas[slot]);
        let channel = ChannelAllocation {
            start,
            end,
            fast_gain: self.fast_gain[slot],
            snr_offset,
            fast_leak: self.fast_leak,
            slow_leak: self.slow_leak,
            delta,
            high_efficiency: self.aht[slot],
        };
        bit_allocation::compute(
            &self.exponents[slot],
            &channel,
            &self.allocation,
            &mut self.bap[slot],
        );
    }

    /// Abschnitt 7.3: die Mantissen aller Kanaele, der Kopplungskanal hinter
    /// dem ersten gekoppelten.
    fn read_mantissas(&mut self, block: usize) {
        self.groups.clear();
        let mut got_coupling = false;
        for ch in 0..self.full_channels {
            self.read_slot(ch, 0, self.end[ch], self.dither[ch], block);
            if self.coupling_in_use && self.in_coupling[ch] && !got_coupling {
                // Rauschen fuer die Kopplung kommt erst je Kanal (decouple).
                self.read_slot(CPL, self.coupling_start(), self.end[CPL], false, block);
                got_coupling = true;
            }
        }

        if self.lfe_on {
            self.read_slot(LFE, 0, LFE_END, false, block);
        }
    }

    /// Die Koeffizienten eines Kanals in diesem Block: gelesen, oder bei AHT
    /// aus den im ersten Block gelesenen Werten aller Bloecke.
    fn read_slot(&mut self, slot: usize, start: usize, end: usize, dither: bool, block: usize) {
        let (start, end) = (start.min(BINS), end.min(BINS));
        if !self.aht[slot] {
            self.read_slot_mantissas(slot, start, end, dither);
            return;
        }

        let values =
            &mut self.aht_values[slot * BINS * aht::VALUES..(slot + 1) * BINS * aht::VALUES];
        if !self.aht_read[slot] {
            aht::read(&mut self.bits, &self.bap[slot], start, end, values);
            self.aht_read[slot] = true;
        }

        let coefficients = &mut self.coefficients[slot];
        clear_outside(coefficients, start, end);
        for bin in start..end {
            let value = if self.bap[slot][bin] == 0 {
                if dither {
                    self.noise.next_dither()
                } else {
                    0.0
                }
            } else {
                values[(bin * aht::VALUES) + block]
            };
            coefficients[bin] = value * exponent_scale(self.exponents[slot][bin]);
        }
    }

    fn read_slot_mantissas(&mut self, slot: usize, start: usize, end: usize, dither: bool) {
        let bap = &self.bap[slot];
        let exponents = &self.exponents[slot];
        let coefficients = &mut self.coefficients[slot];
        let bits = &mut self.bits;
        clear_outside(coefficients, start, end);
        for bin in start..end {
            let value = match bap[bin] {
                0 => {
                    if dither {
                        self.noise.next_dither()
                    } else {
                        0.0
                    }
                }
                1 => self.groups.three(bits),
                2 => self.groups.five(bits),
                3 => symmetric(bits.read(3), 7),
                4 => self.groups.eleven(bits),
                5 => symmetric(bits.read(4), 15),
                b => asymmetric(bits, b),
            };
            coefficients[bin] = value * exponent_scale(exponents[bin]);
        }
    }

    /// Abschnitt 7.4.3: die gekoppelten Kanaele aus dem Kopplungskanal, mal
    /// Koordinate mal 8. Wo der Kopplungskanal keine Bits hat, bekommt jeder
    /// Kanal sein eigenes Rauschen (7.3.4).
    fn decouple(&mut self) {
        if !self.coupling_in_use {
            return;
        }

        let (channels, rest) = self.coefficients.split_at_mut(CPL);
        let cpl = &rest[0];
        let bap = &self.bap[CPL];
        let exponents = &self.exponents[CPL];
        for (ch, target) in channels.iter_mut().enumerate().take(self.full_channels) {
            if !self.in_coupling[ch] {
                continue;
            }

            for sub in 0..self.coupling_end - self.coupling_begin {
                let coordinate = self.coupling_coordinates[ch][sub] * 8.0;
                let invert =
                    ch == 1 && self.acmod == 2 && self.phase_flags[self.subband_to_band[sub]];
                let first = subband_start(self.coupling_begin + sub);
                for bin in first..first + tables::COUPLING_SUBBAND_BINS {
                    let mantissa = if bap[bin] == 0 {
                        if self.dither[ch] {
                            self.noise.next_dither() * exponent_scale(exponents[bin])
                        } else {
                            0.0
                        }
                    } else {
                        cpl[bin]
                    };
                    let value = mantissa * coordinate;
                    target[bin] = if invert { -value } else { value };
                }
            }
        }
    }

    /// Anhang E 3.6: die Hoehen der Kanaele mit Spectral Extension.
    fn extend_spectrum(&mut self) {
        if !self.spx.in_use() {
            return;
        }

        for ch in 0..self.full_channels {
            if self.spx.in_channel[ch] {
                let noise = &mut self.noise;
                self.spx
                    .apply(&mut self.coefficients[ch], ch, &mut || noise.next_noise());
            }
        }
    }

    /// Abschnitt 7.5: im Modus 2/0 Summe und Differenz zurueck zu links und
    /// rechts, nur unterhalb der Kopplung und der kleineren Bandbreite.
    fn rematrix(&mut self) {
        if self.acmod != 2 {
            return;
        }

        let mut limit = self.end[0].min(self.end[1]);
        if self.coupling_in_use {
            limit = limit.min(self.coupling_start());
        }

        let (left, right) = self.coefficients.split_at_mut(1);
        let (left, right) = (&mut left[0], &mut right[0]);
        for (band, _) in self.rematrix[..self.rematrix_bands]
            .iter()
            .enumerate()
            .filter(|(_, on)| **on)
        {
            let end = tables::REMATRIX_BANDS[band + 1].min(limit);
            for bin in tables::REMATRIX_BANDS[band]..end {
                let l = left[bin];
                let r = right[bin];
                left[bin] = l + r;
                right[bin] = l - r;
            }
        }
    }

    fn apply_dynamic_range(&mut self) {
        for ch in 0..self.full_channels {
            let gain = if self.acmod == 0 && ch == 1 {
                self.gain2
            } else {
                self.gain
            };
            scale(&mut self.coefficients[ch], gain);
        }
        if self.lfe_on {
            scale(&mut self.coefficients[LFE], self.gain);
        }
    }

    /// Transformiert jeden Kanal und schreibt ihn an seinen Platz in der
    /// Windows-Reihenfolge.
    fn output(&mut self, block: usize, samples: &mut [f32]) {
        let acmod = usize::from(self.acmod & 7);
        let order = WAVE_ORDER[acmod];
        let lfe_at = LFE_POSITION[acmod];
        let channels = self.output_channels;
        for (i, &slot) in order.iter().enumerate() {
            let position = if self.lfe_on && i >= lfe_at { i + 1 } else { i };
            self.transform.inverse(
                &self.coefficients[slot],
                self.short_blocks[slot],
                &mut self.delay[slot],
                &mut self.pcm,
            );
            interleave(&self.pcm, samples, block, position, channels);
        }

        if self.lfe_on {
            self.transform.inverse(
                &self.coefficients[LFE],
                false,
                &mut self.delay[LFE],
                &mut self.pcm,
            );
            interleave(&self.pcm, samples, block, lfe_at, channels);
        }
    }
}

/// Abschnitt 7.7.1.2: die oberen 3 Bits sind (vorzeichenbehaftet) ganze
/// 6-dB-Schritte, die unteren 5 der Bruch 0.1yyyyy.
pub(crate) fn dynamic_range_gain(code: i32) -> f32 {
    let steps = (code >> 5) - if code & 0x80 != 0 { 8 } else { 0 };
    power_of_two(steps + 1) * small_f32((code & 0x1f) | 0x20) / 64.0
}

/// Tabellen 7.19 bis 7.23: Code c von n Stufen ist (2c - (n-1)) / n.
/// Codes jenseits der Stufen kommen nur in kaputten Rahmen vor; sie
/// werden zu 0.
fn symmetric(code: u32, levels: u32) -> f32 {
    if code >= levels {
        return 0.0;
    }
    let (code, levels) = (
        i32::try_from(code).unwrap_or(0),
        i32::try_from(levels).unwrap_or(1),
    );
    small_f32((2 * code) - (levels - 1)) / small_f32(levels)
}

/// Tabelle 7.18: bap 6 bis 15 sind Zweierkomplement-Brueche.
fn asymmetric(bits: &mut BitReader, bap: u8) -> f32 {
    let Some(&width) = tables::ASYMMETRIC_BITS.get(usize::from(bap)) else {
        return 0.0;
    };
    if width == 0 {
        return 0.0;
    }
    small_f32(bits.read_signed(width)) / small_f32(1 << (width - 1))
}

/// D15, D25, D45: wie viele Koeffizienten sich einen Exponenten teilen.
fn group_size(strategy: u8) -> usize {
    1 << (strategy.clamp(1, 3) - 1)
}

/// Exponenten liegen nach der Pruefung in 0..=24 (der absolute des
/// Kopplungskanals wird nie gespeichert).
fn exponent_byte(exponent: i32) -> u8 {
    u8::try_from(exponent).unwrap_or(0)
}

fn exponent_scale(exponent: u8) -> f32 {
    EXPONENT_SCALE
        .get(usize::from(exponent))
        .copied()
        .unwrap_or(0.0)
}

fn subband_start(subband: usize) -> usize {
    (subband * tables::COUPLING_SUBBAND_BINS) + tables::COUPLING_FIRST_BIN
}

fn clear_outside(coefficients: &mut [f32; BINS], start: usize, end: usize) {
    coefficients[..start].fill(0.0);
    coefficients[end..].fill(0.0);
}

fn scale(coefficients: &mut [f32; BINS], gain: f32) {
    // Gewollt exakt: nur der Wert 1 aus dem Bitstrom laesst alles, wie es ist.
    #[allow(clippy::float_cmp)]
    if gain == 1.0 {
        return;
    }
    for c in coefficients {
        *c *= gain;
    }
}

fn interleave(
    pcm: &[f32; BLOCK_SAMPLES],
    samples: &mut [f32],
    block: usize,
    position: usize,
    channels: usize,
) {
    let offset = block * BLOCK_SAMPLES * channels;
    for (n, &value) in pcm.iter().enumerate() {
        if let Some(sample) = samples.get_mut(offset + (n * channels) + position) {
            *sample = value.clamp(-1.0, 1.0);
        }
    }
}

/// Rauschen fuer Mantissen ohne Bits und fuer die Spectral Extension, aus
/// einem Xorshift wie im C#-Vorgaenger: mit demselben Startwert dieselben
/// Werte.
#[derive(Debug)]
struct Noise {
    random: u32,
    enabled: bool,
}

impl Noise {
    /// Gleichverteiltes Rauschen in -1..1 fuer die Spectral Extension; ohne
    /// Rauschen (Tests) 0.
    fn next_noise(&mut self) -> f32 {
        if self.enabled {
            self.next_random()
        } else {
            0.0
        }
    }

    fn next_dither(&mut self) -> f32 {
        if !self.enabled {
            return 0.0;
        }
        self.next_random() * DITHER_SCALE
    }

    // Gewollt: u32 zu f32 rundet wie `(float)uint` in C#.
    #[allow(clippy::cast_precision_loss)]
    fn next_random(&mut self) -> f32 {
        self.random ^= self.random << 13;
        self.random ^= self.random >> 17;
        self.random ^= self.random << 5;
        (self.random as f32 / u32::MAX as f32 * 2.0) - 1.0
    }
}

/// Die gruppierten Mantissen (Abschnitt 7.3.5): Drei- und Fuenf-Stufen-Werte
/// kommen zu dritt, Elf-Stufen-Werte zu zweit in einem Code. Angebrochene
/// Gruppen reichen ueber Kanalgrenzen hinweg bis zum Ende des Blocks.
#[derive(Debug, Default)]
struct MantissaGroups {
    three: [f32; 3],
    five: [f32; 3],
    eleven: [f32; 2],
    three_left: usize,
    five_left: usize,
    eleven_left: usize,
}

impl MantissaGroups {
    fn clear(&mut self) {
        self.three_left = 0;
        self.five_left = 0;
        self.eleven_left = 0;
    }

    fn three(&mut self, bits: &mut BitReader) -> f32 {
        if self.three_left == 0 {
            let code = bits.read(5);
            self.three = [
                symmetric(code / 9, 3),
                symmetric(code % 9 / 3, 3),
                symmetric(code % 3, 3),
            ];
            self.three_left = 3;
        }
        let value = self.three[3 - self.three_left];
        self.three_left -= 1;
        value
    }

    fn five(&mut self, bits: &mut BitReader) -> f32 {
        if self.five_left == 0 {
            let code = bits.read(7);
            self.five = [
                symmetric(code / 25, 5),
                symmetric(code % 25 / 5, 5),
                symmetric(code % 5, 5),
            ];
            self.five_left = 3;
        }
        let value = self.five[3 - self.five_left];
        self.five_left -= 1;
        value
    }

    fn eleven(&mut self, bits: &mut BitReader) -> f32 {
        if self.eleven_left == 0 {
            let code = bits.read(7);
            self.eleven = [symmetric(code / 11, 11), symmetric(code % 11, 11)];
            self.eleven_left = 2;
        }
        let value = self.eleven[2 - self.eleven_left];
        self.eleven_left -= 1;
        value
    }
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

    /// Tabelle 7.29: drei Bits ganze 6-dB-Schritte ab +6 dB, fuenf Bits der
    /// Bruch 0.1yyyyy; 0x00 ist unveraendert.
    #[test]
    fn dynamic_range_codes_mean_what_the_standard_says() {
        for (code, gain) in [
            (0x00, 1.0),
            (0x1f, 63.0 / 32.0),
            (0x20, 2.0),
            (0xe0, 0.5),
            (0x80, 1.0 / 16.0),
        ] {
            assert!((dynamic_range_gain(code) - gain).abs() < 1e-6, "{code:#x}");
        }
    }

    #[test]
    fn symmetric_codes_are_centred() {
        assert_eq!(symmetric(0, 3), -2.0 / 3.0);
        assert_eq!(symmetric(1, 3), 0.0);
        assert_eq!(symmetric(14, 15), 14.0 / 15.0);
        assert_eq!(symmetric(15, 15), 0.0);
    }

    #[test]
    fn something_that_is_not_ac3_is_rejected() {
        let mut decoder = Ac3Decoder::new();
        let mut output = vec![0.0; Ac3Decoder::SAMPLES_PER_FRAME * 6];
        assert_eq!(
            decoder.decode(&[0; 1024], &mut output),
            Err(DecodeError::NoHeader)
        );
    }

    #[test]
    fn exponent_scales_are_exact_powers() {
        assert_eq!(EXPONENT_SCALE[0], 1.0);
        assert_eq!(EXPONENT_SCALE[24], 1.0 / 16_777_216.0);
        assert_eq!(exponent_scale(200), 0.0);
        assert_eq!(group_size(3), 4);
    }

    #[test]
    fn noise_is_bounded_and_repeatable() {
        let mut a = Noise {
            random: RANDOM_SEED,
            enabled: true,
        };
        let mut b = Noise {
            random: RANDOM_SEED,
            enabled: true,
        };
        for _ in 0..1000 {
            let x = a.next_dither();
            assert!(x.abs() <= DITHER_SCALE);
            assert_eq!(x.to_bits(), b.next_dither().to_bits());
        }
        let mut silent = Noise {
            random: RANDOM_SEED,
            enabled: false,
        };
        assert_eq!(silent.next_noise(), 0.0);
        assert_eq!(silent.next_dither(), 0.0);
    }
}
