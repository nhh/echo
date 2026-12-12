//! Die Spectral Extension aus E-AC-3 (A/52 Anhang E, Abschnitt 3.6).

use super::eac3_tables::{DEFAULT_SPX_BANDS, SPX_ATTENUATION, SPX_FIRST_BIN};
use super::tables::{BINS, MAX_FULL_CHANNELS};
use crate::codec::bits::BitReader;
use crate::codec::{count_f32, small_f32};

const SUBBANDS: usize = 17;
const SUBBAND_BINS: usize = 12;

/// Die Hoehen eines Kanals werden nicht uebertragen, sondern aus seinen
/// tieferen Koeffizienten kopiert, mit Rauschen gemischt und je Band auf die
/// uebertragene Huellkurve gebracht.
///
/// Haelt den Zustand ueber die Bloecke eines Rahmens; `start_frame` setzt ihn
/// dort zurueck, wo die Norm es verlangt.
#[derive(Debug, Default)]
pub(crate) struct SpectralExtension {
    structure: [bool; SUBBANDS],
    band_size: [usize; SUBBANDS],
    first: [bool; MAX_FULL_CHANNELS],
    coordinates: [[f32; SUBBANDS]; MAX_FULL_CHANNELS],
    signal_blend: [[f32; SUBBANDS]; MAX_FULL_CHANNELS],
    noise_blend: [[f32; SUBBANDS]; MAX_FULL_CHANNELS],
    wrap: [bool; SUBBANDS],
    rms: [f32; SUBBANDS],
    structure_set: bool,
    copy_start: usize,
    begin_subband: usize,
    end_subband: usize,
    bands: usize,
    in_use: bool,
    /// Welche Kanaele erweitert werden.
    pub(crate) in_channel: [bool; MAX_FULL_CHANNELS],
    /// Die Daempfung der Uebergaenge je Kanal (spxattencod), `None` = keine.
    pub(crate) attenuation: [Option<usize>; MAX_FULL_CHANNELS],
    /// spxbegf; daraus leiten sich Kopplungsende und Rematrix-Baender ab.
    begin_code: usize,
}

/// Was `read_strategy` an einem Rahmen auszusetzen hat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct InvalidBands;

impl SpectralExtension {
    pub(crate) fn in_use(&self) -> bool {
        self.in_use
    }

    pub(crate) fn begin_code(&self) -> usize {
        self.begin_code
    }

    /// Ab hier synthetisiert, das ist das Ende der uebertragenen Koeffizienten.
    pub(crate) fn begin_bin(&self) -> usize {
        SPX_FIRST_BIN + (SUBBAND_BINS * self.begin_subband)
    }

    fn end_bin(&self) -> usize {
        SPX_FIRST_BIN + (SUBBAND_BINS * self.end_subband)
    }

    /// Bei AC-3 gibt es keine Spectral Extension.
    pub(crate) fn disable(&mut self) {
        self.in_use = false;
        self.in_channel = [false; MAX_FULL_CHANNELS];
    }

    pub(crate) fn start_frame(&mut self) {
        self.first = [true; MAX_FULL_CHANNELS];
        self.structure_set = false;
    }

    /// spxstre bis spxbndstrc (Tabelle E1.4).
    pub(crate) fn read_strategy(
        &mut self,
        bits: &mut BitReader,
        block: usize,
        coding_mode: u8,
        channels: usize,
    ) -> Result<(), InvalidBands> {
        if block > 0 && !bits.read_flag() {
            return Ok(());
        }

        self.in_use = bits.read_flag();
        if !self.in_use {
            self.in_channel = [false; MAX_FULL_CHANNELS];
            self.first = [true; MAX_FULL_CHANNELS];
            return Ok(());
        }

        for in_channel in &mut self.in_channel[..channels] {
            *in_channel = coding_mode == 1 || bits.read_flag();
        }

        self.copy_start = SPX_FIRST_BIN + (SUBBAND_BINS * bits.read_index(2));
        self.begin_code = bits.read_index(3);
        let end_code = bits.read_index(3);
        self.begin_subband = if self.begin_code < 6 {
            self.begin_code + 2
        } else {
            (self.begin_code * 2) - 3
        };
        self.end_subband = if end_code < 3 {
            end_code + 5
        } else {
            (end_code * 2) + 3
        };
        if self.begin_subband >= self.end_subband || self.copy_start >= self.begin_bin() {
            return Err(InvalidBands);
        }

        if bits.read_flag() {
            for sub in self.begin_subband + 1..self.end_subband {
                self.structure[sub] = bits.read_flag();
            }
            self.structure_set = true;
        } else if !self.structure_set {
            // Im ersten Block mit Spectral Extension gilt sonst Tabelle E2.11.
            self.structure = DEFAULT_SPX_BANDS;
            self.structure_set = true;
        }

        self.bands = 0;
        for sub in self.begin_subband..self.end_subband {
            if sub == self.begin_subband || !self.structure[sub] {
                self.band_size[self.bands] = SUBBAND_BINS;
                self.bands += 1;
            } else {
                self.band_size[self.bands - 1] += SUBBAND_BINS;
            }
        }

        Ok(())
    }

    /// Die Koordinaten und Mischfaktoren je Kanal (Abschnitte 3.6.3 und
    /// 3.6.4.2.1).
    pub(crate) fn read_coordinates(&mut self, bits: &mut BitReader, channels: usize) {
        if !self.in_use {
            return;
        }

        let end_bin = count_f32(self.end_bin());
        for ch in 0..channels {
            if !self.in_channel[ch] {
                self.first[ch] = true;
                continue;
            }

            let present = self.first[ch] || bits.read_flag();
            self.first[ch] = false;
            if !present {
                continue;
            }

            let blend = small_f32(bits.read_int(5)) / 32.0;
            let master = bits.read_int(2) * 3;
            let mut bin = self.begin_bin();
            for band in 0..self.bands {
                let exponent = bits.read_int(4);
                let mantissa = bits.read_int(2);
                let value = if exponent == 15 {
                    small_f32(mantissa) / 4.0
                } else {
                    small_f32(mantissa + 4) / 8.0
                };
                self.coordinates[ch][band] = value * power_of_two(-(exponent + master));

                let size = count_f32(self.band_size[band]);
                let ratio = (((count_f32(bin) + (0.5 * size)) / end_bin) - blend).clamp(0.0, 1.0);
                self.noise_blend[ch][band] = ratio.sqrt();
                self.signal_blend[ch][band] = (1.0 - ratio).sqrt();
                bin += self.band_size[band];
            }
        }
    }

    /// Abschnitt 3.6.4: kopieren, Energie messen, Uebergaenge daempfen,
    /// mit Rauschen mischen und skalieren. `noise` liefert Werte in -1..1.
    pub(crate) fn apply(
        &mut self,
        coefficients: &mut [f32; BINS],
        channel: usize,
        noise: &mut dyn FnMut() -> f32,
    ) {
        // Rauschen mit Varianz 1: gleichverteilt in +-sqrt(3).
        let noise_scale_of_unit = 3.0f32.sqrt();
        self.translate(coefficients);
        self.measure_bands(coefficients);
        if let Some(code) = self.attenuation[channel] {
            self.notch(
                coefficients,
                &SPX_ATTENUATION[code.min(SPX_ATTENUATION.len() - 1)],
            );
        }

        let mut bin = self.begin_bin();
        for band in 0..self.bands {
            let coordinate = self.coordinates[channel][band] * 32.0;
            let signal = self.signal_blend[channel][band] * coordinate;
            let noise_scale =
                self.noise_blend[channel][band] * self.rms[band] * coordinate * noise_scale_of_unit;
            for _ in 0..self.band_size[band] {
                coefficients[bin] = (coefficients[bin] * signal) + (noise() * noise_scale);
                bin += 1;
            }
        }
    }

    /// 3.6.4.1: die tieferen Koeffizienten nach oben, bandweise; reicht die
    /// Quelle nicht, beginnt sie von vorn (und das Band wird markiert).
    fn translate(&mut self, coefficients: &mut [f32; BINS]) {
        let begin = self.begin_bin();
        let mut copy = self.copy_start;
        let mut insert = begin;
        for band in 0..self.bands {
            self.wrap[band] = copy + self.band_size[band] > begin;
            if self.wrap[band] {
                copy = self.copy_start;
            }

            for _ in 0..self.band_size[band] {
                if copy == begin {
                    copy = self.copy_start;
                }
                coefficients[insert] = coefficients[copy];
                insert += 1;
                copy += 1;
            }
        }
    }

    /// 3.6.4.2.2: RMS der kopierten Koeffizienten je Band.
    fn measure_bands(&mut self, coefficients: &[f32; BINS]) {
        let mut bin = self.begin_bin();
        for band in 0..self.bands {
            let mut sum = 0.0f32;
            for _ in 0..self.band_size[band] {
                sum += coefficients[bin] * coefficients[bin];
                bin += 1;
            }
            self.rms[band] = (sum / count_f32(self.band_size[band])).sqrt();
        }
    }

    /// 3.6.4.2.3: je fuenf Koeffizienten um die Grenze zum Grundband und um
    /// jeden Neuanfang der Kopie herum gedaempft, symmetrisch.
    fn notch(&self, coefficients: &mut [f32; BINS], attenuation: &[f32; 3]) {
        let mut border = self.begin_bin();
        for band in 0..self.bands {
            if band == 0 || self.wrap[band] {
                coefficients[border - 2] *= attenuation[0];
                coefficients[border - 1] *= attenuation[1];
                coefficients[border] *= attenuation[2];
                coefficients[border + 1] *= attenuation[1];
                coefficients[border + 2] *= attenuation[0];
            }
            border += self.band_size[band];
        }
    }
}

/// 2^exponent fuer die Koordinaten, exakt (wie `MathF.Pow(2, n)` in C#);
/// `exponent` liegt in -24..=0.
pub(crate) fn power_of_two(exponent: i32) -> f32 {
    f32::from_bits(u32::try_from(127 + exponent.clamp(-126, 127)).unwrap_or(127) << 23)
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
    fn powers_of_two_are_exact() {
        assert_eq!(power_of_two(0), 1.0);
        assert_eq!(power_of_two(-24), 1.0 / 16_777_216.0);
        assert_eq!(power_of_two(3), 8.0);
    }

    fn reader(bytes: &[u8]) -> BitReader {
        let mut bits = BitReader::default();
        bits.reset(bytes);
        bits
    }

    #[test]
    fn the_high_bands_are_copied_scaled_and_notched() {
        let mut spx = SpectralExtension::default();
        spx.start_frame();
        // spxinu, Kanal 0 dabei, copy 0, begf 0 (Unterband 2), endf 0
        // (Unterband 5), keine eigene Struktur.
        let mut bits = reader(&[0b1100_0000, 0b0000_0000, 0xff, 0xff, 0xff, 0xff]);
        spx.read_strategy(&mut bits, 0, 2, 1).unwrap();
        assert!(spx.in_use());
        assert_eq!(spx.begin_bin(), 49);
        spx.read_coordinates(&mut bits, 1);
        spx.attenuation[0] = Some(3);

        let mut coefficients = [0.0f32; BINS];
        for (i, c) in coefficients.iter_mut().enumerate().take(49) {
            *c = (i as f32).sin();
        }
        let mut noise = || 0.5;
        spx.apply(&mut coefficients, 0, &mut noise);
        assert!(coefficients[49..85].iter().any(|&c| c != 0.0));
        assert!(coefficients[85..].iter().all(|&c| c == 0.0));
    }

    #[test]
    fn impossible_bands_are_rejected() {
        let mut spx = SpectralExtension::default();
        // spxinu, copy 3 (61), begf 0 (49): die Quelle laege hinter dem Ziel.
        let mut bits = reader(&[0b1110_0000, 0]);
        assert_eq!(spx.read_strategy(&mut bits, 0, 1, 1), Err(InvalidBands));
        // Ohne spxstre im Block 1 bleibt alles, wie es war.
        let mut bits = reader(&[0]);
        assert_eq!(spx.read_strategy(&mut bits, 1, 1, 1), Ok(()));
        spx.disable();
        assert!(!spx.in_use());
    }
}
