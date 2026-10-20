//! Wandelt zwischen dem Geraeteformat (meist 32-Bit-Float, Mixrate des
//! Geraets, zwei oder mehr Kanaele) und dem, was Opus erwartet (Float, 48 kHz,
//! mono fuer Sprache, stereo im Mix). Reine Rechnerei ohne Zustand bis auf den
//! Resampler; nichts davon allokiert.

/// Die Abtastrate von Opus und vom Mix.
pub const SAMPLE_RATE: u32 = 48_000;

/// Unter diesem Effektivwert gilt ein Block als Stille.
const SILENCE_RMS: f64 = 1e-9;

/// Der Pegel der Stille in dBFS.
pub const SILENCE_DB: f32 = -100.0;

/// Der Bereich der Pegelanzeige: von hier (leer) bis 0 dBFS (voll).
const METER_FLOOR_DB: f32 = -60.0;

const I16_SCALE: f32 = 32_768.0;
const I16_MAX: f32 = 32_767.0;
const I32_SCALE: f32 = 2_147_483_648.0;
const I24_MAX: f32 = 8_388_607.0;
const U8_SCALE: f32 = 128.0;
const U8_MAX: f32 = 127.0;
const U8_ZERO: f32 = 128.0;

/// Wie ein Geraet ein Sample ablegt; alles little endian.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleFormat {
    /// IEEE-Float, 32 Bit (Standard bei WASAPI im Shared Mode).
    F32,
    /// Ganzzahl, 32 Bit.
    I32,
    /// Ganzzahl, 24 Bit gepackt.
    I24,
    /// Ganzzahl, 16 Bit.
    I16,
    /// 8 Bit ohne Vorzeichen, Nullpunkt bei 128.
    U8,
}

impl SampleFormat {
    #[must_use]
    pub const fn bytes(self) -> usize {
        match self {
            Self::F32 | Self::I32 => 4,
            Self::I24 => 3,
            Self::I16 => 2,
            Self::U8 => 1,
        }
    }
}

/// Das Format eines Geraets, wie es der Geraete-Layer meldet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceFormat {
    pub sample_rate: u32,
    pub channels: usize,
    pub sample: SampleFormat,
}

impl DeviceFormat {
    /// Bytes je Abtastzeitpunkt ueber alle Kanaele.
    #[must_use]
    pub const fn block_align(&self) -> usize {
        self.channels * self.sample.bytes()
    }
}

/// Geraetebytes -> Float-Samples (interleaved, -1..1). Liefert die Zahl der
/// Samples.
pub fn decode_to_float(data: &[u8], format: SampleFormat, output: &mut [f32]) -> usize {
    let size = format.bytes();
    let mut count = 0;
    for (bytes, out) in data.chunks_exact(size).zip(output.iter_mut()) {
        *out = sample_to_float(bytes, format);
        count += 1;
    }
    count
}

#[allow(clippy::cast_precision_loss)] // Audio braucht keine 32 Bit Genauigkeit.
fn sample_to_float(bytes: &[u8], format: SampleFormat) -> f32 {
    match (format, bytes) {
        (SampleFormat::F32, &[a, b, c, d]) => f32::from_le_bytes([a, b, c, d]),
        (SampleFormat::I32, &[a, b, c, d]) => i32::from_le_bytes([a, b, c, d]) as f32 / I32_SCALE,
        (SampleFormat::I24, &[a, b, c]) => i32::from_le_bytes([0, a, b, c]) as f32 / I32_SCALE,
        (SampleFormat::I16, &[a, b]) => f32::from(i16::from_le_bytes([a, b])) / I16_SCALE,
        (SampleFormat::U8, &[a]) => (f32::from(a) - U8_ZERO) / U8_SCALE,
        // `chunks_exact` liefert immer genau `format.bytes()` Bytes.
        _ => 0.0,
    }
}

/// Float-Samples -> Geraetebytes. Liefert die Zahl der geschriebenen Bytes.
pub fn encode_from_float(samples: &[f32], format: SampleFormat, output: &mut [u8]) -> usize {
    let size = format.bytes();
    let mut written = 0;
    for (&sample, out) in samples.iter().zip(output.chunks_exact_mut(size)) {
        write_sample(sample.clamp(-1.0, 1.0), format, out);
        written += size;
    }
    written
}

// Die Werte sind auf -1..1 begrenzt; `as` saettigt, so wird +1,0 bei 32 Bit
// zu `i32::MAX` statt ueberzulaufen.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn write_sample(value: f32, format: SampleFormat, out: &mut [u8]) {
    match format {
        SampleFormat::F32 => out.copy_from_slice(&value.to_le_bytes()),
        SampleFormat::I32 => out.copy_from_slice(&((value * I32_SCALE) as i32).to_le_bytes()),
        SampleFormat::I24 => {
            let bytes = ((value * I24_MAX) as i32).to_le_bytes();
            out.copy_from_slice(&bytes[..3]);
        }
        SampleFormat::I16 => out.copy_from_slice(&((value * I16_MAX) as i16).to_le_bytes()),
        SampleFormat::U8 => out[0] = (value * U8_MAX + U8_ZERO) as u8,
    }
}

/// Interleaved n Kanaele -> mono (Mittelwert). Liefert die Zahl der Frames.
#[allow(clippy::cast_precision_loss)] // Kanalzahlen sind klein.
pub fn to_mono(interleaved: &[f32], channels: usize, mono: &mut [f32]) -> usize {
    if channels <= 1 {
        let count = interleaved.len().min(mono.len());
        mono[..count].copy_from_slice(&interleaved[..count]);
        return count;
    }

    let mut frames = 0;
    for (frame, out) in interleaved.chunks_exact(channels).zip(mono.iter_mut()) {
        *out = frame.iter().sum::<f32>() / channels as f32;
        frames += 1;
    }
    frames
}

/// Stereo -> interleaved n Kanaele: die ersten beiden bekommen L/R, der Rest
/// bleibt still (Surround-Ausgaenge); mono bekommt den Mittelwert. Liefert
/// die Zahl der geschriebenen Samples.
pub fn stereo_to_channels(stereo: &[f32], channels: usize, output: &mut [f32]) -> usize {
    if channels == 0 {
        return 0;
    }

    let frames = (stereo.len() / 2).min(output.len() / channels);
    let output = &mut output[..frames * channels];
    if channels == 2 {
        output.copy_from_slice(&stereo[..frames * 2]);
        return output.len();
    }

    for (pair, out) in stereo
        .as_chunks::<2>()
        .0
        .iter()
        .zip(output.chunks_exact_mut(channels))
    {
        if let [only] = out {
            *only = f32::midpoint(pair[0], pair[1]);
        } else {
            out.fill(0.0);
            out[..2].copy_from_slice(pair);
        }
    }
    output.len()
}

/// 16-Bit-PCM (little endian) -> Float. Liefert die Zahl der Samples.
pub fn int16_to_float(pcm: &[u8], output: &mut [f32]) -> usize {
    decode_to_float(pcm, SampleFormat::I16, output)
}

/// Float -> 16-Bit-PCM (little endian). Liefert die Zahl der Samples.
pub fn float_to_int16(samples: &[f32], pcm: &mut [u8]) -> usize {
    encode_from_float(samples, SampleFormat::I16, pcm) / SampleFormat::I16.bytes()
}

/// Effektivwert in dBFS; `SILENCE_DB` fuer Stille.
#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
#[must_use]
pub fn rms_db(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return SILENCE_DB;
    }

    let sum: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    let rms = (sum / samples.len() as f64).sqrt();
    if rms <= SILENCE_RMS {
        SILENCE_DB
    } else {
        (20.0 * rms.log10()) as f32
    }
}

/// dBFS (-60..0) -> Pegel 0..1 fuer eine Anzeige.
#[must_use]
pub fn db_to_meter(db: f32) -> f32 {
    ((db - METER_FLOOR_DB) / -METER_FLOOR_DB).clamp(0.0, 1.0)
}

/// Linearer Resampler mit Zustand je Kanal (das letzte Sample des vorigen
/// Blocks), damit Blockgrenzen nicht knacken. Interleaved. Fuer Sprache
/// reicht linear; Musik aus Dateien geht ueber einen eigenen Weg.
#[derive(Debug)]
pub struct LinearResampler {
    source_rate: u32,
    target_rate: u32,
    channels: usize,
    last: Vec<f32>,
    phase: f64,
}

impl LinearResampler {
    #[must_use]
    pub fn new(source_rate: u32, target_rate: u32, channels: usize) -> Self {
        let channels = channels.max(1);
        Self {
            source_rate,
            target_rate,
            channels,
            last: vec![0.0; channels],
            phase: 0.0,
        }
    }

    #[must_use]
    pub fn source_rate(&self) -> u32 {
        self.source_rate
    }

    #[must_use]
    pub fn target_rate(&self) -> u32 {
        self.target_rate
    }

    #[must_use]
    pub fn is_identity(&self) -> bool {
        self.source_rate == self.target_rate
    }

    /// Wie viele Zielframes aus `source_frames` hoechstens werden.
    #[must_use]
    pub fn output_frames(&self, source_frames: usize) -> usize {
        scale_up(source_frames, self.target_rate, self.source_rate) + 1
    }

    /// Wie viele Quellframes fuer `target_frames` gebraucht werden.
    #[must_use]
    pub fn input_frames(&self, target_frames: usize) -> usize {
        scale_up(target_frames, self.source_rate, self.target_rate) + 1
    }

    /// Wandelt `input` nach `output`; liefert die Zahl der Zielframes.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    pub fn process(&mut self, input: &[f32], output: &mut [f32]) -> usize {
        let channels = self.channels;
        let in_frames = input.len() / channels;
        let max_out = output.len() / channels;
        if self.is_identity() {
            let n = in_frames.min(max_out) * channels;
            output[..n].copy_from_slice(&input[..n]);
            return n / channels;
        }

        let step = f64::from(self.source_rate) / f64::from(self.target_rate);
        let mut produced = 0;
        // Position -1 ist das gemerkte letzte Sample, 0 das erste neue.
        let mut position = self.phase - 1.0;
        while produced < max_out {
            let index = position.floor();
            let frac = (position - index) as f32;
            let next = index + 1.0;
            if next >= in_frames as f64 {
                break;
            }

            let next = next as usize;
            for c in 0..channels {
                let a = if index < 0.0 {
                    self.last[c]
                } else {
                    input[(next - 1) * channels + c]
                };
                let b = input[next * channels + c];
                output[produced * channels + c] = a + (b - a) * frac;
            }

            produced += 1;
            position += step;
        }

        if in_frames > 0 {
            self.last
                .copy_from_slice(&input[(in_frames - 1) * channels..in_frames * channels]);
        }

        // Fallstrick aus dem C#-Vorbild: endet der Block, weil `output` voll
        // ist, liegt die Position noch vor dem letzten Sample. Ohne Begrenzung
        // griffe der naechste Block vor das gemerkte Sample. Was nicht mehr
        // in `output` passte, faellt so weg.
        self.phase = (position - (in_frames as f64 - 1.0)).max(0.0);
        produced
    }
}

/// `ceil(frames * numerator / denominator)` ohne Gleitkomma.
fn scale_up(frames: usize, numerator: u32, denominator: u32) -> usize {
    let numerator = u64::from(numerator);
    let denominator = u64::from(denominator.max(1));
    let scaled = (frames as u64 * numerator).div_ceil(denominator);
    usize::try_from(scaled).unwrap_or(usize::MAX)
}

#[cfg(test)]
// Kopien und exakt darstellbare Werte sind bitgleich.
#[allow(clippy::float_cmp)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn float_round_trips_through_int16() {
        let samples = [0.0, 0.5, -0.5, 1.0, -1.0];
        let mut pcm = [0u8; 10];
        let mut back = [0f32; 5];

        assert_eq!(float_to_int16(&samples, &mut pcm), 5);
        assert_eq!(int16_to_float(&pcm, &mut back), 5);

        for (a, b) in samples.iter().zip(back) {
            assert!((a - b).abs() < 0.001, "{a} != {b}");
        }
    }

    #[test]
    fn device_format_round_trips_float32() {
        let samples = [0.25, -0.75, 0.1, 0.9];
        let mut bytes = [0u8; 16];
        let mut back = [0f32; 4];

        assert_eq!(
            encode_from_float(&samples, SampleFormat::F32, &mut bytes),
            16
        );
        assert_eq!(decode_to_float(&bytes, SampleFormat::F32, &mut back), 4);

        assert_eq!(samples, back);
    }

    #[test]
    fn every_integer_format_round_trips_closely() {
        let samples = [0.0, 0.5, -0.5, 0.999, -0.999];
        for format in [
            SampleFormat::I32,
            SampleFormat::I24,
            SampleFormat::I16,
            SampleFormat::U8,
        ] {
            let mut bytes = [0u8; 20];
            let mut back = [0f32; 5];
            let written = encode_from_float(&samples, format, &mut bytes);
            assert_eq!(written, 5 * format.bytes());
            decode_to_float(&bytes[..written], format, &mut back);
            let tolerance = if format == SampleFormat::U8 {
                0.02
            } else {
                0.001
            };
            for (a, b) in samples.iter().zip(back) {
                assert!((a - b).abs() < tolerance, "{format:?}: {a} != {b}");
            }
        }
    }

    #[test]
    fn encoding_clamps_and_full_scale_does_not_wrap() {
        let mut bytes = [0u8; 8];
        encode_from_float(&[2.0, -2.0], SampleFormat::I32, &mut bytes);
        assert_eq!(i32::from_le_bytes(bytes[..4].try_into().unwrap()), i32::MAX);
        assert_eq!(i32::from_le_bytes(bytes[4..].try_into().unwrap()), i32::MIN);
    }

    #[test]
    fn short_buffers_limit_the_count() {
        let mut out = [0f32; 1];
        assert_eq!(decode_to_float(&[0, 0, 0], SampleFormat::I16, &mut out), 1);
        let mut bytes = [0u8; 3];
        assert_eq!(
            encode_from_float(&[0.1, 0.2], SampleFormat::I16, &mut bytes),
            2
        );
    }

    #[test]
    fn to_mono_averages_channels() {
        let stereo = [1.0, 0.0, 0.5, 0.5];
        let mut mono = [0f32; 2];

        assert_eq!(to_mono(&stereo, 2, &mut mono), 2);
        assert_eq!(mono, [0.5, 0.5]);

        let mut copy = [0f32; 3];
        assert_eq!(to_mono(&[0.1, 0.2, 0.3], 1, &mut copy), 3);
        assert_eq!(copy, [0.1, 0.2, 0.3]);
    }

    #[test]
    fn stereo_to_surround_leaves_extra_channels_silent() {
        let mut six = [1f32; 6];
        assert_eq!(stereo_to_channels(&[0.3, -0.3], 6, &mut six), 6);
        assert_eq!(six, [0.3, -0.3, 0.0, 0.0, 0.0, 0.0]);

        let mut mono = [0f32; 2];
        assert_eq!(stereo_to_channels(&[0.2, 0.4, 1.0, 0.0], 1, &mut mono), 2);
        assert!((mono[0] - 0.3).abs() < 1e-6 && (mono[1] - 0.5).abs() < 1e-6);

        let mut two = [0f32; 2];
        assert_eq!(stereo_to_channels(&[0.1, 0.2], 2, &mut two), 2);
        assert_eq!(two, [0.1, 0.2]);
        assert_eq!(stereo_to_channels(&[0.1, 0.2], 0, &mut two), 0);
    }

    #[test]
    fn rms_db_of_silence_is_very_low() {
        assert!(rms_db(&[0.0; 480]) < -90.0);
        assert!((rms_db(&[1.0; 480])).abs() < 0.01);
        assert!((rms_db(&[]) - SILENCE_DB).abs() < f32::EPSILON);
        assert!((db_to_meter(-30.0) - 0.5).abs() < 0.001);
        assert!(db_to_meter(-90.0).abs() < f32::EPSILON);
        assert!((db_to_meter(10.0) - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn device_format_knows_its_block_align() {
        let format = DeviceFormat {
            sample_rate: 44_100,
            channels: 6,
            sample: SampleFormat::I24,
        };
        assert_eq!(format.block_align(), 18);
    }

    #[test]
    fn resampler_keeps_length_proportional() {
        let mut resampler = LinearResampler::new(44_100, 48_000, 1);
        let input: Vec<f32> = (0..441u16).map(|i| (f32::from(i) * 0.1).sin()).collect();
        let mut output = vec![0f32; resampler.output_frames(input.len())];

        let produced = resampler.process(&input, &mut output);

        assert!((470..=481).contains(&produced), "{produced}");
        assert!(
            resampler.process(&input, &mut output) > 0,
            "second block continues"
        );
        assert_eq!(resampler.source_rate(), 44_100);
        assert_eq!(resampler.target_rate(), 48_000);
    }

    #[test]
    fn resampler_identity_copies() {
        let mut resampler = LinearResampler::new(48_000, 48_000, 2);
        let input = [1.0, 2.0, 3.0, 4.0];
        let mut output = [0f32; 4];

        assert!(resampler.is_identity());
        assert_eq!(resampler.process(&input, &mut output), 2);
        assert_eq!(input, output);
    }

    #[test]
    fn resampler_survives_a_full_output_buffer() {
        let mut resampler = LinearResampler::new(48_000, 44_100, 2);
        let input = vec![0.5f32; 2 * 481];
        let mut output = vec![0f32; 2 * 441];
        for block in 0..10 {
            let frames = resampler.input_frames(441);
            assert_eq!(resampler.process(&input[..frames * 2], &mut output), 441);
            // Der erste Block beginnt beim gemerkten Sample, das noch 0 ist.
            let settled = if block == 0 {
                &output[2..]
            } else {
                &output[..]
            };
            assert!(
                settled.iter().all(|&s| (s - 0.5).abs() < 1e-6),
                "Block {block}"
            );
        }
    }

    proptest! {
        #[test]
        fn resampling_never_panics_and_stays_in_range(
            source in 8_000u32..192_000,
            target in 8_000u32..192_000,
            blocks in proptest::collection::vec(1usize..600, 1..8),
        ) {
            let mut resampler = LinearResampler::new(source, target, 2);
            for frames in blocks {
                let input = vec![0.25f32; frames * 2];
                let mut output = vec![0f32; resampler.output_frames(frames) * 2];
                let produced = resampler.process(&input, &mut output);
                prop_assert!(produced <= resampler.output_frames(frames));
                prop_assert!(output[..produced * 2].iter().all(|s| (0.0..=0.25).contains(s)));
            }
        }

        #[test]
        fn int16_round_trip_is_within_one_step(samples in proptest::collection::vec(-1f32..=1.0, 0..64)) {
            let mut pcm = vec![0u8; samples.len() * 2];
            let mut back = vec![0f32; samples.len()];
            float_to_int16(&samples, &mut pcm);
            int16_to_float(&pcm, &mut back);
            for (a, b) in samples.iter().zip(back) {
                prop_assert!((a - b).abs() <= 2.0 / 32_768.0);
            }
        }
    }
}
