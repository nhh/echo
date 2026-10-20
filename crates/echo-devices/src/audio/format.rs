//! Welches Format echo beim Geraet bestellt. Im Shared Mode ist das
//! Mixformat des Geraets der sichere Weg (meist 32-Bit-Float); kann
//! `echo-media` damit nicht rechnen, bestellt echo Float in 48 kHz stereo
//! und laesst Windows umwandeln (AUTOCONVERTPCM).

use std::fmt;

use echo_media::dsp::{DeviceFormat, SAMPLE_RATE, SampleFormat};

/// Mehr Kanaele hat kein Geraet, das echo kennt (7.1).
const MAX_CHANNELS: u16 = 8;

/// Das Format, wie Windows es meldet (WAVEFORMATEXTENSIBLE, auf das
/// Noetige gekuerzt).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MixFormat {
    pub sample_rate: u32,
    pub channels: u16,
    /// Bits je Sample im Speicher (Container).
    pub bits: u16,
    /// Davon belegt; 24 in einem 32-Bit-Container ist ueblich.
    pub valid_bits: u16,
    pub float: bool,
}

impl MixFormat {
    /// Float in 48 kHz stereo: das Format, auf das Windows umwandelt, wenn
    /// das Mixformat nicht passt.
    pub const FALLBACK: Self = Self {
        sample_rate: SAMPLE_RATE,
        channels: 2,
        bits: 32,
        valid_bits: 32,
        float: true,
    };
}

impl fmt::Display for MixFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = if self.float { "Float" } else { "PCM" };
        write!(
            f,
            "{} Hz, {} Kanäle, {kind} {}/{} Bit",
            self.sample_rate, self.channels, self.valid_bits, self.bits
        )
    }
}

/// Was bestellt wird und wie `echo-media` es liest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Negotiated {
    /// So wird der Strom beim Geraet angelegt.
    pub request: MixFormat,
    /// So rechnet die Pipeline mit den Bytes.
    pub format: DeviceFormat,
    /// Windows wandelt vom Mixformat in `request` um.
    pub autoconvert: bool,
}

/// Das Mixformat, wenn `echo-media` es lesen kann, sonst der Rueckfall mit
/// Umwandlung durch Windows.
#[must_use]
pub fn negotiate(mix: MixFormat) -> Negotiated {
    match readable(mix) {
        Some(format) => Negotiated {
            request: mix,
            format,
            autoconvert: false,
        },
        None => Negotiated {
            request: MixFormat::FALLBACK,
            format: DeviceFormat {
                sample_rate: SAMPLE_RATE,
                channels: 2,
                sample: SampleFormat::F32,
            },
            autoconvert: true,
        },
    }
}

/// Das Format, wie `echo-media` es liest, oder `None`. Ganzzahlen stehen bei
/// WASAPI linksbuendig im Container; 24 Bit in 32 liest sich darum als I32.
fn readable(mix: MixFormat) -> Option<DeviceFormat> {
    if mix.sample_rate == 0 || mix.channels == 0 || mix.channels > MAX_CHANNELS {
        return None;
    }
    let sample = match (mix.float, mix.bits) {
        (true, 32) => SampleFormat::F32,
        (false, 32) => SampleFormat::I32,
        (false, 24) => SampleFormat::I24,
        (false, 16) => SampleFormat::I16,
        (false, 8) => SampleFormat::U8,
        _ => return None,
    };
    Some(DeviceFormat {
        sample_rate: mix.sample_rate,
        channels: usize::from(mix.channels),
        sample,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mix(sample_rate: u32, channels: u16, bits: u16, valid_bits: u16, float: bool) -> MixFormat {
        MixFormat {
            sample_rate,
            channels,
            bits,
            valid_bits,
            float,
        }
    }

    #[test]
    fn the_usual_float_mix_is_taken_as_it_is() {
        let n = negotiate(mix(44_100, 2, 32, 32, true));
        assert!(!n.autoconvert);
        assert_eq!(n.request, mix(44_100, 2, 32, 32, true));
        assert_eq!(n.format.sample, SampleFormat::F32);
        assert_eq!(n.format.sample_rate, 44_100);
        assert_eq!(n.format.channels, 2);
    }

    #[test]
    fn integer_mixes_map_to_their_sample_format() {
        let cases = [
            (32, 24, SampleFormat::I32),
            (32, 32, SampleFormat::I32),
            (24, 24, SampleFormat::I24),
            (16, 16, SampleFormat::I16),
            (8, 8, SampleFormat::U8),
        ];
        for (bits, valid, sample) in cases {
            let n = negotiate(mix(48_000, 6, bits, valid, false));
            assert!(!n.autoconvert);
            assert_eq!(n.format.sample, sample, "{bits}/{valid}");
            assert_eq!(n.format.block_align(), 6 * usize::from(bits / 8));
        }
    }

    #[test]
    fn unreadable_mixes_fall_back_to_float_stereo_with_conversion() {
        for odd in [
            mix(48_000, 2, 64, 64, true),
            mix(48_000, 2, 20, 20, false),
            mix(0, 2, 32, 32, true),
            mix(48_000, 0, 32, 32, true),
            mix(48_000, 16, 32, 32, true),
        ] {
            let n = negotiate(odd);
            assert!(n.autoconvert, "{odd}");
            assert_eq!(n.request, MixFormat::FALLBACK);
            assert_eq!(n.format.block_align(), 8);
        }
    }

    #[test]
    fn the_format_reads_well_in_a_message() {
        assert_eq!(
            mix(48_000, 2, 32, 24, false).to_string(),
            "48000 Hz, 2 Kanäle, PCM 24/32 Bit"
        );
        assert!(MixFormat::FALLBACK.to_string().contains("Float"));
    }
}
