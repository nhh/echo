//! Filmton-Pipeline in reinem Rust:
//! - AC-3 / E-AC-3 ueber den eigenen [`DolbyFrames`]-Decoder
//! - DTS / DTS-HD (Core) ueber den eigenen [`DtsFrames`]-Decoder
//! - AAC (LC, Main, LTP, HE-AAC v1/v2, Mono bis 7.1) ueber `rusty_aac`
//! - Opus ueber `rusty-opus`
//! - MP3, FLAC, Vorbis, ALAC, PCM ueber `symphonia`
//! - ITU-R 5.1/7.1 -> Stereo-Downmix mit Dialog-Klarheit & Soft-Limiter
//! - Resampling auf 48 kHz ueber `rubato`
//! - Paketierung in 20-ms-Stereo-Opus fuer das echo-Netzprotokoll.

use std::collections::VecDeque;

use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Resampler};
use rusty_aac::{AacDecoder, AudioSpecificConfig as AacConfig};
use symphonia::core::codecs::audio::{
    AudioCodecParameters, AudioDecoder, AudioDecoderOptions, well_known as sym_codec,
};
use symphonia::core::packet::Packet as SymPacket;
use symphonia::core::units::{Duration as SymDuration, Timestamp as SymTimestamp};

use super::{AudioCodec, AudioTrackInfo, CinemaError};
use crate::Speaker;
use crate::codec::{DolbyFrames, DtsFrames, FrameDecoder as RawFrameDecoder};
use crate::dsp::SAMPLE_RATE;
use crate::voice::{
    FRAME_MS, FrameDecoder as VoiceFrameDecoder, FrameEncoder, MAX_PACKET_BYTES, MUSIC_BITRATE,
    MUSIC_CHANNELS, MUSIC_FRAME_VALUES, Opus, StreamKind, VoiceCodec,
};

/// ITU-R BS.775 Gewichte: Center leicht angehoben (+1 dB gegen leise Dialoge),
/// Surround bei -3 dB.
const CENTER_GAIN: f32 = 0.794;
const SURROUND_GAIN: f32 = 0.707;
const LFE_GAIN: f32 = 0.25;

/// Chunk-Groesse fuer den FFT-Resampler in Eingabe-Frames.
const RESAMPLE_CHUNK: usize = 1024;

/// Ein fertiges 20-ms-Opus-Paket samt lokalem Stereo-PCM fuer die Host-Ausgabe.
#[derive(Debug, Clone)]
pub struct EncodedAudioFrame {
    pub pts_ms: u64,
    pub opus: Vec<u8>,
}

/// Dekodiert beliebige Filmtonspuren und liefert 20-ms-Stereo-Opus bei 48 kHz.
pub struct CinemaAudioPipeline {
    decoder: AudioBackend,
    resampler: StereoResampler,
    encoder: Box<dyn FrameEncoder>,
    /// Gestaute Stereo-48-kHz-Werte bis zum naechsten 20-ms-Rahmen.
    pcm_queue: VecDeque<f32>,
    /// PTS des ersten noch nicht ausgegebenen Stereo-Samples in `pcm_queue`.
    queue_pts_ms: Option<u64>,
    /// Ausgabewarteschlange fertiger Opus-Pakete.
    ready: VecDeque<EncodedAudioFrame>,
    /// Zwischenspeicher fuer Downmix und Encoder.
    stereo_scratch: Vec<f32>,
    opus_scratch: [u8; MAX_PACKET_BYTES],
}

enum AudioBackend {
    Dolby {
        decoder: Box<DolbyFrames>,
        buf: Vec<u8>,
        pcm: Vec<f32>,
    },
    Dts {
        decoder: Box<DtsFrames>,
        buf: Vec<u8>,
        pcm: Vec<f32>,
    },
    Aac {
        decoder: Box<AacDecoder>,
        extradata: Vec<u8>,
        sample_rate: u32,
        channels: u16,
    },
    Opus {
        decoder: Box<dyn VoiceFrameDecoder>,
        channels: usize,
        pcm: Vec<f32>,
    },
    Symphonia {
        decoder: Box<dyn AudioDecoder>,
        pcm: Vec<f32>,
    },
}

impl std::fmt::Debug for CinemaAudioPipeline {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CinemaAudioPipeline")
            .field("queued_samples", &self.pcm_queue.len())
            .field("ready_frames", &self.ready.len())
            .finish_non_exhaustive()
    }
}

impl CinemaAudioPipeline {
    pub fn new(track: &AudioTrackInfo) -> Result<Self, CinemaError> {
        let rate = track.sample_rate.max(8_000);
        let decoder = AudioBackend::new(track)?;
        let resampler = StereoResampler::new(rate)?;
        let encoder = Opus
            .encoder(StreamKind::Music, MUSIC_BITRATE)
            .map_err(|e| CinemaError::Codec(e.to_string()))?;
        Ok(Self {
            decoder,
            resampler,
            encoder,
            pcm_queue: VecDeque::with_capacity(MUSIC_FRAME_VALUES * 4),
            queue_pts_ms: None,
            ready: VecDeque::new(),
            stereo_scratch: Vec::with_capacity(MUSIC_FRAME_VALUES * 4),
            opus_scratch: [0u8; MAX_PACKET_BYTES],
        })
    }

    /// Nach einem Sprung oder Spurwechsel alle Puffer leeren.
    pub fn reset(&mut self) {
        self.decoder.reset();
        self.resampler.reset();
        self.pcm_queue.clear();
        self.queue_pts_ms = None;
        self.ready.clear();
    }

    /// Schiebt ein Container-Audiopaket hinein und erzeugt 20-ms-Opus-Rahmen.
    pub fn push(&mut self, packet: &[u8], pts_ms: u64) -> Result<(), CinemaError> {
        self.stereo_scratch.clear();
        let actual_rate = self
            .decoder
            .decode_stereo(packet, &mut self.stereo_scratch)?;
        if self.stereo_scratch.is_empty() {
            return Ok(());
        }
        if let Some(rate) = actual_rate
            && rate != self.resampler.input_rate()
        {
            self.resampler = StereoResampler::new(rate)?;
        }
        if self.queue_pts_ms.is_none() {
            self.queue_pts_ms = Some(pts_ms);
        }
        self.resampler
            .push(&self.stereo_scratch, &mut self.pcm_queue)?;
        self.encode_available()
    }

    /// Holt das naechste fertige 20-ms-Opus-Paket.
    pub fn next_frame(&mut self) -> Option<EncodedAudioFrame> {
        self.ready.pop_front()
    }

    fn encode_available(&mut self) -> Result<(), CinemaError> {
        let mut frame = [0.0f32; MUSIC_FRAME_VALUES];
        while self.pcm_queue.len() >= MUSIC_FRAME_VALUES {
            for sample in &mut frame {
                *sample = self.pcm_queue.pop_front().unwrap_or(0.0);
            }
            let len = self
                .encoder
                .encode(&frame, &mut self.opus_scratch)
                .map_err(|e| CinemaError::Codec(e.to_string()))?;
            let pts_ms = self.queue_pts_ms.unwrap_or(0);
            self.queue_pts_ms = Some(pts_ms.saturating_add(u64::from(FRAME_MS)));
            self.ready.push_back(EncodedAudioFrame {
                pts_ms,
                opus: self.opus_scratch[..len].to_vec(),
            });
        }
        Ok(())
    }
}

impl AudioBackend {
    fn new(track: &AudioTrackInfo) -> Result<Self, CinemaError> {
        match track.codec {
            AudioCodec::Ac3 | AudioCodec::Eac3 => {
                let dec = DolbyFrames::default();
                let max = dec.max_samples() * 6;
                Ok(Self::Dolby {
                    decoder: Box::new(dec),
                    buf: Vec::with_capacity(8192),
                    pcm: vec![0.0; max],
                })
            }
            AudioCodec::Dts => {
                let dec = DtsFrames::default();
                let max = dec.max_samples() * 6;
                Ok(Self::Dts {
                    decoder: Box::new(dec),
                    buf: Vec::with_capacity(16384),
                    pcm: vec![0.0; max],
                })
            }
            AudioCodec::Aac => {
                let rate = track.sample_rate.max(8_000);
                let decoder = build_aac_decoder(&track.extradata, rate, track.channels);
                Ok(Self::Aac {
                    decoder: Box::new(decoder),
                    extradata: track.extradata.clone(),
                    sample_rate: rate,
                    channels: track.channels,
                })
            }
            AudioCodec::Opus => {
                let kind = if track.channels <= 1 {
                    StreamKind::Voice
                } else {
                    StreamKind::Music
                };
                let channels = if kind == StreamKind::Voice { 1 } else { 2 };
                let decoder = Opus
                    .decoder(kind)
                    .map_err(|e| CinemaError::Codec(format!("Opus: {e}")))?;
                Ok(Self::Opus {
                    decoder,
                    channels,
                    pcm: vec![0.0; 5760 * channels],
                })
            }
            AudioCodec::Mp3
            | AudioCodec::Flac
            | AudioCodec::Vorbis
            | AudioCodec::Alac
            | AudioCodec::PcmS16Le
            | AudioCodec::PcmS24Le
            | AudioCodec::PcmF32Le => {
                let codec_id = symphonia_codec_id(track.codec);
                let mut params = AudioCodecParameters::new();
                params
                    .for_codec(codec_id)
                    .with_sample_rate(track.sample_rate.max(8_000));
                if let Some(ch) = symphonia_channels(track.channels) {
                    params.with_channels(ch);
                }
                if !track.extradata.is_empty() {
                    params.with_extra_data(track.extradata.clone().into_boxed_slice());
                }
                let decoder = symphonia::default::get_codecs()
                    .make_audio_decoder(&params, &AudioDecoderOptions::default())
                    .map_err(|e| CinemaError::Codec(format!("symphonia: {e}")))?;
                Ok(Self::Symphonia {
                    decoder,
                    pcm: Vec::with_capacity(8192),
                })
            }
        }
    }

    fn reset(&mut self) {
        match self {
            Self::Dolby { decoder, buf, .. } => {
                decoder.reset();
                buf.clear();
            }
            Self::Dts { decoder, buf, .. } => {
                decoder.reset();
                buf.clear();
            }
            Self::Aac {
                decoder,
                extradata,
                sample_rate,
                channels,
            } => {
                **decoder = build_aac_decoder(extradata, *sample_rate, *channels);
            }
            Self::Opus {
                decoder, channels, ..
            } => {
                let kind = if *channels <= 1 {
                    StreamKind::Voice
                } else {
                    StreamKind::Music
                };
                if let Ok(fresh) = Opus.decoder(kind) {
                    *decoder = fresh;
                }
            }
            Self::Symphonia { decoder, .. } => decoder.reset(),
        }
    }

    /// Dekodiert `packet`, mischt nach Stereo herunter und gibt bei Bedarf
    /// die tatsaechliche Sample-Rate aus dem Rahmenkopf zurueck.
    fn decode_stereo(
        &mut self,
        packet: &[u8],
        out: &mut Vec<f32>,
    ) -> Result<Option<u32>, CinemaError> {
        match self {
            Self::Dolby { decoder, buf, pcm } => {
                Ok(decode_framed(decoder.as_mut(), buf, pcm, packet, out))
            }
            Self::Dts { decoder, buf, pcm } => {
                Ok(decode_framed(decoder.as_mut(), buf, pcm, packet, out))
            }
            Self::Aac { decoder, .. } => {
                let Ok(decoded) = decoder.decode(packet, None) else {
                    return Ok(None);
                };
                if decoded.samples.is_empty() || decoded.channels == 0 {
                    return Ok(None);
                }
                downmix_by_count(&decoded.samples, usize::from(decoded.channels), out);
                Ok(Some(decoded.sample_rate))
            }
            Self::Opus {
                decoder,
                channels,
                pcm,
            } => {
                let samples = decoder
                    .decode(packet, pcm)
                    .map_err(|e| CinemaError::Codec(format!("Opus: {e}")))?;
                let slice = &pcm[..samples * *channels];
                downmix_by_count(slice, *channels, out);
                Ok(Some(SAMPLE_RATE))
            }
            Self::Symphonia { decoder, pcm } => {
                let pkt = SymPacket::new(0, SymTimestamp::ZERO, SymDuration::ZERO, packet);
                let Ok(decoded) = decoder.decode(&pkt) else {
                    // Einzelne kaputte Rahmen ueberspringen statt den Film abzubrechen.
                    return Ok(None);
                };
                let rate = decoded.spec().rate();
                let channels = decoded.num_planes();
                pcm.clear();
                decoded.copy_to_vec_interleaved(pcm);
                downmix_by_count(pcm, channels, out);
                Ok(Some(rate))
            }
        }
    }
}

/// Liest AC-3/E-AC-3/DTS-Rahmen aus einem Paket (inkl. Ueberspringen von
/// DTS-HD-Erweiterungsdaten) und mischt nach Stereo.
fn decode_framed<D: RawFrameDecoder>(
    decoder: &mut D,
    buf: &mut Vec<u8>,
    pcm: &mut Vec<f32>,
    packet: &[u8],
    out: &mut Vec<f32>,
) -> Option<u32> {
    buf.extend_from_slice(packet);
    let mut rate = None;
    let header_len = decoder.header_bytes();
    let mut pos = 0;

    while pos + header_len <= buf.len() {
        let Some(info) = decoder.read_frame(&buf[pos..]) else {
            pos += 1;
            continue;
        };
        if pos + info.frame_bytes > buf.len() {
            break;
        }
        let frame = &buf[pos..pos + info.frame_bytes];
        pos += info.frame_bytes;
        if !info.playable {
            continue;
        }
        let needed = info.samples * info.speakers.len();
        if pcm.len() < needed {
            pcm.resize(needed, 0.0);
        }
        if decoder.decode(frame, &mut pcm[..needed]).is_ok() {
            downmix_to_stereo(&pcm[..needed], &info.speakers, out);
            rate = Some(info.sample_rate);
        }
    }
    if pos > 0 {
        buf.drain(..pos);
    }
    // Schutz vor endlosem Wachstum bei unverstaendlichen Daten.
    if buf.len() > 65_536 {
        buf.clear();
    }
    rate
}

fn build_aac_decoder(extradata: &[u8], sample_rate: u32, channels: u16) -> AacDecoder {
    if !extradata.is_empty()
        && let Ok(dec) = AacDecoder::with_config_bytes(extradata)
    {
        return dec;
    }
    // ISO/IEC 14496-3 channelConfiguration: 1..=6 direkt, 7.1 (8 Kanaele) = 7.
    let chan_cfg = match channels {
        8 => 7,
        n => n.clamp(1, 6),
    };
    AacDecoder::with_config(AacConfig {
        object_type: 2, // AAC-LC
        sample_rate: sample_rate.max(8_000),
        channels: chan_cfg,
    })
}

fn symphonia_codec_id(codec: AudioCodec) -> symphonia::core::codecs::audio::AudioCodecId {
    match codec {
        AudioCodec::Mp3 => sym_codec::CODEC_ID_MP3,
        AudioCodec::Flac => sym_codec::CODEC_ID_FLAC,
        AudioCodec::Vorbis => sym_codec::CODEC_ID_VORBIS,
        AudioCodec::Alac => sym_codec::CODEC_ID_ALAC,
        AudioCodec::PcmS16Le => sym_codec::CODEC_ID_PCM_S16LE,
        AudioCodec::PcmS24Le => sym_codec::CODEC_ID_PCM_S24LE,
        AudioCodec::PcmF32Le
        | AudioCodec::Aac
        | AudioCodec::Ac3
        | AudioCodec::Eac3
        | AudioCodec::Dts
        | AudioCodec::Opus => sym_codec::CODEC_ID_PCM_F32LE,
    }
}

fn symphonia_channels(channels: u16) -> Option<symphonia::core::audio::Channels> {
    use symphonia::core::audio::{Channels, Position};
    let positions: &[Position] = match channels {
        1 => &[Position::FRONT_CENTER],
        2 => &[Position::FRONT_LEFT, Position::FRONT_RIGHT],
        6 => &[
            Position::FRONT_LEFT,
            Position::FRONT_RIGHT,
            Position::FRONT_CENTER,
            Position::LFE1,
            Position::SIDE_LEFT,
            Position::SIDE_RIGHT,
        ],
        _ => return None,
    };
    Some(Channels::Positioned(positions.iter().copied().collect()))
}

/// ITU-R-Downmix anhand der bekannten Lautsprecher-Anordnung (AC-3/DTS).
pub fn downmix_to_stereo(interleaved: &[f32], layout: &[Speaker], out: &mut Vec<f32>) {
    let ch = layout.len();
    if ch == 0 {
        return;
    }
    if layout == [Speaker::Left, Speaker::Right] {
        out.extend(interleaved.iter().map(|&s| soft_limit(s)));
        return;
    }
    out.reserve((interleaved.len() / ch) * MUSIC_CHANNELS);
    for frame in interleaved.chunks_exact(ch) {
        let (mut l, mut r) = (0.0f32, 0.0f32);
        for (&sample, &speaker) in frame.iter().zip(layout) {
            match speaker {
                Speaker::Left => l += sample,
                Speaker::Right => r += sample,
                Speaker::Centre => {
                    l += sample * CENTER_GAIN;
                    r += sample * CENTER_GAIN;
                }
                Speaker::Surround => {
                    l += sample * SURROUND_GAIN;
                    r += sample * SURROUND_GAIN;
                }
                Speaker::SurroundLeft => l += sample * SURROUND_GAIN,
                Speaker::SurroundRight => r += sample * SURROUND_GAIN,
                Speaker::LowFrequency => {
                    l += sample * LFE_GAIN;
                    r += sample * LFE_GAIN;
                }
            }
        }
        out.push(soft_limit(l));
        out.push(soft_limit(r));
    }
}

/// Downmix fuer Decoder ohne explizite Lautsprecher-Liste (Standard-SMPTE-Reihenfolge).
pub fn downmix_by_count(interleaved: &[f32], channels: usize, out: &mut Vec<f32>) {
    match channels {
        0 => {}
        1 => {
            out.reserve(interleaved.len() * 2);
            for &s in interleaved {
                let v = soft_limit(s);
                out.push(v);
                out.push(v);
            }
        }
        2 => {
            out.extend(interleaved.iter().map(|&s| soft_limit(s)));
        }
        6 => {
            const LAYOUT_5_1: [Speaker; 6] = [
                Speaker::Left,
                Speaker::Right,
                Speaker::Centre,
                Speaker::LowFrequency,
                Speaker::SurroundLeft,
                Speaker::SurroundRight,
            ];
            downmix_to_stereo(interleaved, &LAYOUT_5_1, out);
        }
        n => {
            out.reserve((interleaved.len() / n) * 2);
            for frame in interleaved.chunks_exact(n) {
                let mut l = frame[0];
                let mut r = frame[1];
                if n >= 3 {
                    l += frame[2] * CENTER_GAIN;
                    r += frame[2] * CENTER_GAIN;
                }
                if n >= 6 {
                    l += frame[4] * SURROUND_GAIN;
                    r += frame[5] * SURROUND_GAIN;
                }
                if n >= 8 {
                    l += frame[6] * SURROUND_GAIN;
                    r += frame[7] * SURROUND_GAIN;
                }
                out.push(soft_limit(l));
                out.push(soft_limit(r));
            }
        }
    }
}

/// Sanfter Begrenzer ab 0,85, damit laute Effekte im 5.1-Downmix nicht hart
/// abschneiden, waehrend normale Dialoge linear bleiben.
#[inline]
fn soft_limit(x: f32) -> f32 {
    const KNEE: f32 = 0.85;
    let abs = x.abs();
    if abs <= KNEE {
        x
    } else {
        let excess = (abs - KNEE) / (1.0 - KNEE);
        x.signum() * (KNEE + (1.0 - KNEE) * excess.tanh())
    }
}

/// Resampler von beliebiger Eingaberate auf 48 kHz Stereo (`SAMPLE_RATE`).
struct StereoResampler {
    input_rate: u32,
    fft: Option<Fft<f32>>,
    pending: Vec<f32>,
    out_buf: Vec<f32>,
}

impl StereoResampler {
    fn new(input_rate: u32) -> Result<Self, CinemaError> {
        let rate = input_rate.max(8_000);
        if rate == SAMPLE_RATE {
            return Ok(Self {
                input_rate: rate,
                fft: None,
                pending: Vec::new(),
                out_buf: Vec::new(),
            });
        }
        let fft = Fft::<f32>::new(
            rate as usize,
            SAMPLE_RATE as usize,
            RESAMPLE_CHUNK,
            MUSIC_CHANNELS,
            FixedSync::Input,
        )
        .map_err(|e| CinemaError::Codec(format!("resampler: {e}")))?;
        let out_frames = fft.output_frames_max();
        Ok(Self {
            input_rate: rate,
            fft: Some(fft),
            pending: Vec::with_capacity(RESAMPLE_CHUNK * MUSIC_CHANNELS * 2),
            out_buf: vec![0.0; out_frames * MUSIC_CHANNELS],
        })
    }

    fn input_rate(&self) -> u32 {
        self.input_rate
    }

    fn reset(&mut self) {
        self.pending.clear();
        if let Some(fft) = &mut self.fft {
            fft.reset();
        }
    }

    fn push(&mut self, stereo: &[f32], out: &mut VecDeque<f32>) -> Result<(), CinemaError> {
        let Some(fft) = &mut self.fft else {
            out.extend(stereo.iter().copied());
            return Ok(());
        };
        self.pending.extend_from_slice(stereo);
        let need_frames = fft.input_frames_next();
        let need_values = need_frames * MUSIC_CHANNELS;
        while self.pending.len() >= need_values {
            let chunk = &self.pending[..need_values];
            let in_adapter = InterleavedSlice::new(chunk, MUSIC_CHANNELS, need_frames)
                .map_err(|e| CinemaError::Codec(format!("resampler input: {e}")))?;
            let max_out = fft.output_frames_max();
            if self.out_buf.len() < max_out * MUSIC_CHANNELS {
                self.out_buf.resize(max_out * MUSIC_CHANNELS, 0.0);
            }
            let mut out_adapter =
                InterleavedSlice::new_mut(&mut self.out_buf, MUSIC_CHANNELS, max_out)
                    .map_err(|e| CinemaError::Codec(format!("resampler output: {e}")))?;
            let (_, written) = fft
                .process_into_buffer(&in_adapter, &mut out_adapter, None)
                .map_err(|e| CinemaError::Codec(format!("resampler: {e}")))?;
            out.extend(self.out_buf[..written * MUSIC_CHANNELS].iter().copied());
            self.pending.drain(..need_values);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downmix_centers_mono_and_folds_5_1_without_clipping() {
        let mut out = Vec::new();
        downmix_by_count(&[0.5, -0.5], 1, &mut out);
        assert_eq!(out, vec![0.5, 0.5, -0.5, -0.5]);

        out.clear();
        // Sehr lautes 5.1-Signal: Soft-Limiter haelt alles bei <= 1.0.
        let loud = [0.9, 0.9, 0.9, 0.9, 0.9, 0.9];
        downmix_by_count(&loud, 6, &mut out);
        assert_eq!(out.len(), 2);
        assert!(out[0] > 0.85 && out[0] <= 1.0);
        assert!((out[0] - out[1]).abs() < 1e-6);

        out.clear();
        // Signal leicht im Knie: bleibt weich unter 1.0.
        let knee = [0.5, 0.5, 0.5, 0.0, 0.2, 0.2];
        downmix_by_count(&knee, 6, &mut out);
        assert!(out[0] > 0.85 && out[0] < 1.0);
    }

    #[test]
    fn resampler_converts_44100_to_48000_and_encodes_opus() {
        let track = AudioTrackInfo {
            track_id: 2,
            codec: AudioCodec::PcmS16Le,
            language: Some("deu".into()),
            title: Some("Deutsch".into()),
            channels: 2,
            sample_rate: 44_100,
            extradata: Vec::new(),
        };
        let mut pipeline = CinemaAudioPipeline::new(&track).unwrap();
        // ~100 ms 44,1-kHz-Stereo-Sinus als S16LE.
        let mut pcm_bytes = Vec::with_capacity(4410 * 4);
        for i in 0..4410 {
            #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
            let v = ((i as f32 * 0.05).sin() * 12_000.0) as i16;
            pcm_bytes.extend_from_slice(&v.to_le_bytes());
            pcm_bytes.extend_from_slice(&v.to_le_bytes());
        }
        pipeline.push(&pcm_bytes, 1_000).unwrap();
        let mut frames = Vec::new();
        while let Some(f) = pipeline.next_frame() {
            frames.push(f);
        }
        assert!(frames.len() >= 3, "mindestens 60 ms Opus aus 100 ms PCM");
        assert_eq!(frames[0].pts_ms, 1_000);
        assert_eq!(frames[1].pts_ms, 1_020);
        assert!(!frames[0].opus.is_empty());
    }

    #[test]
    fn decodes_aac_5_1_to_audible_stereo_opus() {
        let mut enc = rusty_aac::AacEncoder::new(rusty_aac::AacEncoderConfig::default());
        let total_frames = 4096usize;
        let mut pcm_51 = Vec::with_capacity(total_frames * 6);
        for i in 0..total_frames {
            #[allow(clippy::cast_precision_loss)]
            let tone = (i as f32 * 440.0 * std::f32::consts::TAU / 48_000.0).sin() * 0.4;
            // SMPTE 5.1: L, R, C, LFE, SL, SR
            pcm_51.extend_from_slice(&[tone, tone, tone, 0.0, tone * 0.3, tone * 0.3]);
        }
        enc.push_pcm(&pcm_51, 6, 48_000).unwrap();
        enc.finish();
        let asc = rusty_aac::audio_specific_config_bytes(48_000, 6);

        let track = AudioTrackInfo {
            track_id: 2,
            codec: AudioCodec::Aac,
            language: Some("deu".into()),
            title: Some("Deutsch AAC 5.1".into()),
            channels: 6,
            sample_rate: 48_000,
            extradata: asc,
        };
        let mut pipeline = CinemaAudioPipeline::new(&track).unwrap();
        let mut opus_packets = Vec::new();
        let mut pts = 0u64;
        while let Ok(pkt) = enc.next_packet() {
            pipeline.push(&pkt.data, pts).unwrap();
            pts += 21;
            while let Some(frame) = pipeline.next_frame() {
                opus_packets.push(frame);
            }
        }
        assert!(
            opus_packets.len() >= 3,
            "AAC 5.1 muss Opus-Rahmen liefern, bekam {}",
            opus_packets.len()
        );

        let mut dec = Opus.decoder(StreamKind::Music).unwrap();
        let mut decoded = [0.0f32; MUSIC_FRAME_VALUES];
        let mut peak = 0.0f32;
        for frame in &opus_packets {
            let n = dec.decode(&frame.opus, &mut decoded).unwrap();
            for &s in &decoded[..n * MUSIC_CHANNELS] {
                peak = peak.max(s.abs());
            }
        }
        assert!(peak > 0.15, "AAC 5.1 darf nicht stumm sein (peak={peak})");
    }
}
