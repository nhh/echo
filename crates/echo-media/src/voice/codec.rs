//! Der Codec fuer Sprache und Musik hinter einem Trait, damit das Crate
//! tauschbar bleibt (docs/techstack.md). Heute Opus in reinem Rust
//! (rusty-opus): 48 kHz, 20-ms-Frames; Sprache mono im VoIP-Modus mit
//! In-Band-FEC, Musik stereo im Musikmodus. Dieselben Parameter auf beiden
//! Seiten; der Server beruehrt die Nutzlast nie.

use std::fmt::Debug;

use rusty_opus::{Application, OpusDecoder, OpusEncoder, SignalType};

use crate::dsp::SAMPLE_RATE;

/// Laenge eines Frames: Sprache und Musik laufen im selben Takt (echo-16).
pub const FRAME_MS: u32 = 20;

/// Abtastzeitpunkte je Frame und Kanal.
pub const FRAME_SAMPLES: usize = (SAMPLE_RATE * FRAME_MS / 1000) as usize;

/// Das groesste Opus-Paket (RFC 6716, 3.2.1).
pub const MAX_PACKET_BYTES: usize = 1275;

/// Bitrate der Sprache. 24 kbit/s klingen fuer Sprache wie 32 (Opus
/// bleibt im Breitband) und sparen ein Viertel der Leitung, auch bei FEC.
/// DTX bleibt aus: die Sprachaktivierung schweigt ohnehin, und bei
/// Push-to-Talk wuerden Pakete mit 1–2 Byte im Jitter-Puffer nur Luecken
/// reissen.
pub const VOICE_BITRATE: u32 = 24_000;

/// Bitrate der Musik ohne Einstellung.
pub const MUSIC_BITRATE: u32 = 96_000;

/// Musik ist stereo.
pub const MUSIC_CHANNELS: usize = 2;

/// Werte eines Musikframes, interleaved (links, rechts, links, ...).
pub const MUSIC_FRAME_VALUES: usize = FRAME_SAMPLES * MUSIC_CHANNELS;

/// So viel Verlust erwartet der Sprach-Encoder; danach richtet er die
/// Redundanz fuer FEC aus.
const EXPECTED_LOSS_PERCENT: i32 = 10;

/// Was der Codec kodiert: bestimmt Kanaele und Abstimmung.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamKind {
    /// Mono, auf Sprache abgestimmt, mit FEC.
    Voice,
    /// Stereo, auf Musik abgestimmt, ohne FEC.
    Music,
}

impl StreamKind {
    #[must_use]
    pub const fn channels(self) -> usize {
        match self {
            Self::Voice => 1,
            Self::Music => MUSIC_CHANNELS,
        }
    }

    /// Werte eines Frames ueber alle Kanaele.
    #[must_use]
    pub const fn frame_values(self) -> usize {
        FRAME_SAMPLES * self.channels()
    }
}

/// Was beim Kodieren oder Dekodieren schiefgehen kann.
#[derive(Debug, Clone, thiserror::Error, PartialEq, Eq)]
pub enum CodecError {
    #[error("Ein Frame hat {expected} Werte, nicht {actual}.")]
    FrameLength { expected: usize, actual: usize },

    #[error("Opus: {0}")]
    Opus(#[from] rusty_opus::Error),
}

/// Kodiert je Aufruf genau einen 20-ms-Frame.
pub trait FrameEncoder: Send + Debug {
    /// `pcm` ist ein voller Frame (-1..1, interleaved); liefert die Laenge
    /// des Pakets in `packet`.
    fn encode(&mut self, pcm: &[f32], packet: &mut [u8]) -> Result<usize, CodecError>;
}

/// Dekodiert je Aufruf genau einen 20-ms-Frame. Alle Methoden liefern die
/// Zahl der Abtastzeitpunkte je Kanal.
pub trait FrameDecoder: Send + Debug {
    fn decode(&mut self, packet: &[u8], pcm: &mut [f32]) -> Result<usize, CodecError>;

    /// Einen verlorenen Frame aus dem FEC-Anteil des Pakets danach
    /// wiederherstellen (`next` ist das FOLGENDE Paket). Hat es keinen,
    /// schaetzt der Codec wie bei `conceal`. Danach wird `next` noch normal
    /// dekodiert.
    fn recover(&mut self, next: &[u8], pcm: &mut [f32]) -> Result<usize, CodecError>;

    /// Packet Loss Concealment: einen fehlenden Frame aus dem Verlauf
    /// schaetzen.
    fn conceal(&mut self, pcm: &mut [f32]) -> Result<usize, CodecError>;
}

/// Baut Encoder und Decoder. Angelegt wird ausserhalb der Audio-Threads.
pub trait VoiceCodec: Send + Sync + Debug {
    fn encoder(&self, kind: StreamKind, bitrate: u32) -> Result<Box<dyn FrameEncoder>, CodecError>;

    fn decoder(&self, kind: StreamKind) -> Result<Box<dyn FrameDecoder>, CodecError>;
}

/// Opus aus rusty-opus.
#[derive(Debug, Clone, Copy, Default)]
pub struct Opus;

impl VoiceCodec for Opus {
    fn encoder(&self, kind: StreamKind, bitrate: u32) -> Result<Box<dyn FrameEncoder>, CodecError> {
        Ok(Box::new(OpusFrameEncoder::new(kind, bitrate)?))
    }

    fn decoder(&self, kind: StreamKind) -> Result<Box<dyn FrameDecoder>, CodecError> {
        Ok(Box::new(OpusFrameDecoder::new(kind)?))
    }
}

/// Die Abtastrate in der Form, die rusty-opus erwartet.
#[allow(clippy::cast_possible_wrap)] // 48 000 passt in i32.
const OPUS_RATE: i32 = SAMPLE_RATE as i32;

struct OpusFrameEncoder {
    kind: StreamKind,
    encoder: OpusEncoder,
}

impl Debug for OpusFrameEncoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpusFrameEncoder")
            .field("kind", &self.kind)
            .field("bitrate", &self.encoder.bitrate_bps)
            .finish_non_exhaustive()
    }
}

impl OpusFrameEncoder {
    fn new(kind: StreamKind, bitrate: u32) -> Result<Self, CodecError> {
        let application = match kind {
            StreamKind::Voice => Application::Voip,
            StreamKind::Music => Application::Audio,
        };
        let mut encoder = OpusEncoder::new(OPUS_RATE, kind.channels(), application)?;
        encoder.bitrate_bps = i32::try_from(bitrate).unwrap_or(i32::MAX);
        match kind {
            StreamKind::Voice => {
                encoder.use_inband_fec = true;
                encoder.packet_loss_perc = EXPECTED_LOSS_PERCENT;
                encoder.signal_type = Some(SignalType::Voice);
            }
            StreamKind::Music => {
                // Musik ist ein Dauerstrom mit variabler Bitrate; die
                // Sprachpausen-Erkennung (DTX) wuerde nur leise Stellen
                // verschlucken und bleibt aus.
                encoder.use_cbr = false;
                encoder.signal_type = Some(SignalType::Music);
            }
        }
        Ok(Self { kind, encoder })
    }
}

impl FrameEncoder for OpusFrameEncoder {
    fn encode(&mut self, pcm: &[f32], packet: &mut [u8]) -> Result<usize, CodecError> {
        check_frame(self.kind, pcm.len())?;
        Ok(self.encoder.encode(pcm, FRAME_SAMPLES, packet)?)
    }
}

struct OpusFrameDecoder {
    kind: StreamKind,
    decoder: OpusDecoder,
}

impl Debug for OpusFrameDecoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpusFrameDecoder")
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

impl OpusFrameDecoder {
    fn new(kind: StreamKind) -> Result<Self, CodecError> {
        let mut decoder = OpusDecoder::new(OPUS_RATE, kind.channels())?;
        // rusty-opus legt beim ersten Dekodieren Puffer an; ein geschaetzter
        // Frame vorweg holt das hierher, aus dem Audio-Thread heraus. Ein
        // frischer Decoder schaetzt Stille, am Verlauf aendert das nichts.
        let mut warm_up = [0f32; MUSIC_FRAME_VALUES];
        decoder.decode(&[], FRAME_SAMPLES, &mut warm_up[..kind.frame_values()])?;
        Ok(Self { kind, decoder })
    }
}

impl FrameDecoder for OpusFrameDecoder {
    fn decode(&mut self, packet: &[u8], pcm: &mut [f32]) -> Result<usize, CodecError> {
        check_frame(self.kind, pcm.len())?;
        Ok(self.decoder.decode(packet, FRAME_SAMPLES, pcm)?)
    }

    fn recover(&mut self, next: &[u8], pcm: &mut [f32]) -> Result<usize, CodecError> {
        check_frame(self.kind, pcm.len())?;
        // Bekannte Grenze (echo-248): rusty-opus 1.0.2 kopiert hier den
        // SILK-Ausgang in einen frischen Vec, bevor es ihn resampelt; ein bis
        // zwei kleine Allokationen je Luecke auf dem Render-Thread. Mit der
        // API des Crates geht es nicht ohne: die Puffer sind privat, und das
        // FEC-Stueck haengt am Zustand genau dieses Decoders, der kann also
        // auch nicht auf der Netz-Seite vorab rechnen. Der Normalfall
        // (`decode`) allokiert nicht; tests/realtime.rs haelt beides fest.
        Ok(self.decoder.decode_fec(next, FRAME_SAMPLES, pcm)?)
    }

    fn conceal(&mut self, pcm: &mut [f32]) -> Result<usize, CodecError> {
        check_frame(self.kind, pcm.len())?;
        // Wie oben (echo-248): im Hybrid-Modus, den Sprache mit 32 kbit/s
        // nutzt, legt die Schaetzung von rusty-opus je Frame einen Vec fuer
        // das CELT-Hochband an.
        Ok(self.decoder.decode(&[], FRAME_SAMPLES, pcm)?)
    }
}

fn check_frame(kind: StreamKind, actual: usize) -> Result<(), CodecError> {
    let expected = kind.frame_values();
    if actual == expected {
        Ok(())
    } else {
        Err(CodecError::FrameLength { expected, actual })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::f32::consts::PI;

    use proptest::prelude::*;

    use super::*;

    /// Ein Sinus von 440 Hz, interleaved fuer `kind`.
    #[allow(clippy::cast_precision_loss)]
    pub(crate) fn tone(kind: StreamKind, amplitude: f32, frame_index: usize) -> Vec<f32> {
        let channels = kind.channels();
        (0..kind.frame_values())
            .map(|i| {
                let t = (frame_index * FRAME_SAMPLES + i / channels) as f32 / 48_000.0;
                amplitude * (2.0 * PI * 440.0 * t).sin()
            })
            .collect()
    }

    /// Kodiert `frames` Frames Sinus mit einem frischen Encoder.
    pub(crate) fn encoded_tone(kind: StreamKind, frames: usize) -> Vec<Vec<u8>> {
        let bitrate = match kind {
            StreamKind::Voice => VOICE_BITRATE,
            StreamKind::Music => MUSIC_BITRATE,
        };
        let mut encoder = Opus.encoder(kind, bitrate).unwrap();
        let mut packet = [0u8; MAX_PACKET_BYTES];
        (0..frames)
            .map(|f| {
                let len = encoder.encode(&tone(kind, 0.25, f), &mut packet).unwrap();
                packet[..len].to_vec()
            })
            .collect()
    }

    #[test]
    fn voice_packets_stay_near_the_bitrate() {
        let packets = encoded_tone(StreamKind::Voice, 100);
        let bytes: usize = packets.iter().skip(10).map(Vec::len).sum();
        let per_frame = bytes / 90;
        // 24 kbit/s sind 60 Byte je 20 ms; Opus schwankt, FEC kostet mit.
        let budget = (VOICE_BITRATE / 8 * FRAME_MS / 1000) as usize;
        assert!(
            per_frame <= budget + budget / 4,
            "{per_frame} Byte je Frame"
        );
    }

    fn rms(samples: &[f32]) -> f32 {
        let sum: f32 = samples.iter().map(|s| s * s).sum();
        #[allow(clippy::cast_precision_loss)]
        (sum / samples.len() as f32).sqrt()
    }

    #[test]
    fn voice_round_trips_a_tone() {
        let mut decoder = Opus.decoder(StreamKind::Voice).unwrap();
        let mut pcm = vec![0f32; FRAME_SAMPLES];
        let mut loudness = 0f32;
        for packet in encoded_tone(StreamKind::Voice, 10) {
            assert!(packet.len() < 400, "32 kbit/s sind 80 Byte je Frame");
            assert_eq!(decoder.decode(&packet, &mut pcm).unwrap(), FRAME_SAMPLES);
            loudness = rms(&pcm);
        }
        // Ein Sinus mit 0,25 hat einen Effektivwert von 0,177.
        assert!((0.12..0.24).contains(&loudness), "{loudness}");
    }

    #[test]
    fn music_round_trips_in_stereo() {
        let mut decoder = Opus.decoder(StreamKind::Music).unwrap();
        let mut pcm = vec![0f32; MUSIC_FRAME_VALUES];
        for packet in encoded_tone(StreamKind::Music, 5) {
            assert_eq!(decoder.decode(&packet, &mut pcm).unwrap(), FRAME_SAMPLES);
        }
        assert!(rms(&pcm) > 0.1);
        assert!((pcm[100] - pcm[101]).abs() < 0.05, "beide Kanaele gleich");
    }

    #[test]
    fn a_lost_frame_is_recovered_or_concealed() {
        let packets = encoded_tone(StreamKind::Voice, 12);
        let mut decoder = Opus.decoder(StreamKind::Voice).unwrap();
        let mut pcm = vec![0f32; FRAME_SAMPLES];
        for packet in &packets[..8] {
            decoder.decode(packet, &mut pcm).unwrap();
        }

        assert_eq!(
            decoder.recover(&packets[9], &mut pcm).unwrap(),
            FRAME_SAMPLES
        );
        assert!(
            rms(&pcm) > 0.05,
            "FEC oder Schaetzung bringt den Ton weiter"
        );
        decoder.decode(&packets[9], &mut pcm).unwrap();

        assert_eq!(decoder.conceal(&mut pcm).unwrap(), FRAME_SAMPLES);
        assert!(rms(&pcm) > 0.01, "PLC setzt den Ton fort");
        assert!(rms(&pcm) < 0.5);
    }

    #[test]
    fn wrong_frame_lengths_are_errors_not_panics() {
        let mut encoder = Opus.encoder(StreamKind::Voice, VOICE_BITRATE).unwrap();
        let mut packet = [0u8; MAX_PACKET_BYTES];
        assert_eq!(
            encoder.encode(&[0.0; 100], &mut packet),
            Err(CodecError::FrameLength {
                expected: FRAME_SAMPLES,
                actual: 100
            })
        );

        let mut decoder = Opus.decoder(StreamKind::Music).unwrap();
        let mut short = [0f32; FRAME_SAMPLES];
        assert!(decoder.decode(&[0], &mut short).is_err());
        assert!(decoder.recover(&[0], &mut short).is_err());
        assert!(decoder.conceal(&mut short).is_err());
        assert!(format!("{encoder:?}{decoder:?}").contains("Opus"));
        assert!(
            CodecError::FrameLength {
                expected: 1,
                actual: 2
            }
            .to_string()
            .contains('1')
        );
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(32))]

        #[test]
        fn any_frame_encodes_and_decodes_to_a_full_frame(
            samples in proptest::collection::vec(-1f32..=1.0, FRAME_SAMPLES),
            music: bool,
        ) {
            let kind = if music { StreamKind::Music } else { StreamKind::Voice };
            let pcm: Vec<f32> = samples.iter().flat_map(|&s| std::iter::repeat_n(s, kind.channels())).collect();
            let mut encoder = Opus.encoder(kind, VOICE_BITRATE).unwrap();
            let mut decoder = Opus.decoder(kind).unwrap();
            let mut packet = [0u8; MAX_PACKET_BYTES];
            let len = encoder.encode(&pcm, &mut packet).unwrap();
            prop_assert!(len > 0 && len <= MAX_PACKET_BYTES);
            let mut out = vec![0f32; kind.frame_values()];
            prop_assert_eq!(decoder.decode(&packet[..len], &mut out).unwrap(), FRAME_SAMPLES);
            prop_assert!(out.iter().all(|s| s.is_finite()));
        }

        #[test]
        fn garbage_packets_never_panic(packet in proptest::collection::vec(any::<u8>(), 1..200)) {
            let mut decoder = Opus.decoder(StreamKind::Voice).unwrap();
            let mut out = vec![0f32; FRAME_SAMPLES];
            let _ = decoder.decode(&packet, &mut out);
            let _ = decoder.recover(&packet, &mut out);
        }
    }
}
