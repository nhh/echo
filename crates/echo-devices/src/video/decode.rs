//! Hardware-beschleunigter H.265/H.264-Decoder fuer Bildschirm-, Game- und
//! Kino-Streams (Vulkan Video unter Windows/Linux, Apple VideoToolbox unter
//! macOS) mit automatischem, nahtlosem Fallback fuer H.264 auf `rusty_h264`
//! (CPU).
//!
//! Reihenfolge: `gpu265 -> gpu264 -> cpu264` (bewusst kein `cpu265`).

use std::sync::mpsc::{self, Receiver};

use echo_media::video::{DecodedPicture, VideoDecoder, VideoError, nv12_to_bgra_into};
use echo_protocol::VideoCodec;
use gpu_video::parameters::{
    CorruptedStateHandling, DecoderParameters, DecoderParametersH265, DecoderUsage,
    InputBytestreamFormatH264, InputBytestreamFormatH265,
};
use gpu_video::{
    BytesDecoderH264, BytesDecoderH265, DecoderEvent, EncodedInputChunk, OutputFrame, RawFrameData,
};

use super::gpu::{
    VideoBackend, hardware_h264_decode_available, hardware_h265_decode_available,
    shared_video_device,
};

enum HardwareCodecDecoder {
    H265(BytesDecoderH265),
    H264(BytesDecoderH264),
}

impl HardwareCodecDecoder {
    fn codec(&self) -> VideoCodec {
        match self {
            Self::H265(_) => VideoCodec::H265,
            Self::H264(_) => VideoCodec::H264,
        }
    }

    fn signal_data_loss(&mut self) {
        match self {
            Self::H265(dec) => {
                let _ = dec.process_event(DecoderEvent::SignalDataLoss);
            }
            Self::H264(dec) => {
                let _ = dec.process_event(DecoderEvent::SignalDataLoss);
            }
        }
    }

    fn decode_unit(&mut self, annex_b: &[u8], pts: u64) -> Result<(), VideoError> {
        let chunk = EncodedInputChunk {
            data: annex_b,
            pts: Some(pts),
        };
        match self {
            Self::H265(dec) => {
                dec.decode(chunk)
                    .map_err(|e| VideoError::Decode(e.to_string()))?;
                dec.process_event(DecoderEvent::SignalFrameEnd)
                    .map_err(|e| VideoError::Decode(e.to_string()))
            }
            Self::H264(dec) => {
                dec.decode(chunk)
                    .map_err(|e| VideoError::Decode(e.to_string()))?;
                dec.process_event(DecoderEvent::SignalFrameEnd)
                    .map_err(|e| VideoError::Decode(e.to_string()))
            }
        }
    }
}

/// Ein einzelner Hardware-Decoder (H.265 oder H.264) mit synchroner
/// 1-in-1-out-Ausgabe fuer minimale Streaming-Latenz.
pub struct HardwareVideoDecoder {
    decoder: HardwareCodecDecoder,
    frames: Receiver<OutputFrame<RawFrameData>>,
    frame_index: u64,
}

impl std::fmt::Debug for HardwareVideoDecoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HardwareVideoDecoder")
            .field("codec", &self.codec())
            .field("frame_index", &self.frame_index)
            .finish_non_exhaustive()
    }
}

impl HardwareVideoDecoder {
    /// Versucht einen Low-Latency-Hardware-H.265-Decoder zu oeffnen.
    pub fn new_h265() -> Result<Self, String> {
        Self::open(VideoCodec::H265)
    }

    /// Versucht einen Low-Latency-Hardware-H.264-Decoder zu oeffnen.
    pub fn new_h264() -> Result<Self, String> {
        Self::open(VideoCodec::H264)
    }

    fn open(codec: VideoCodec) -> Result<Self, String> {
        let device = shared_video_device()?;
        let caps = device.decode_capabilities();
        let (tx, frames) = mpsc::channel();
        let deliver = move |frame| {
            let _ = tx.send(frame);
        };
        // Strict, Annex B, Streaming und synchrones 1-in-1-out (keine
        // Submission in der Schwebe) fuer minimale Streaming-Latenz.
        let handling = CorruptedStateHandling::Strict;
        let usage_flags = DecoderUsage::Streaming;
        let decoder = match codec {
            VideoCodec::H265 => {
                if caps.h265.is_none() {
                    return Err("GPU unterstuetzt kein Hardware-H.265-Decoding".into());
                }
                let params = DecoderParametersH265 {
                    corrupted_state_handling: handling,
                    bytestream_format: InputBytestreamFormatH265::AnnexB,
                    usage_flags,
                    max_in_flight_submissions: 0,
                };
                HardwareCodecDecoder::H265(
                    device
                        .create_bytes_decoder_h265(params, deliver)
                        .map_err(|e| e.to_string())?,
                )
            }
            VideoCodec::H264 => {
                if caps.h264.is_none() {
                    return Err("GPU unterstuetzt kein Hardware-H.264-Decoding".into());
                }
                let params = DecoderParameters {
                    corrupted_state_handling: handling,
                    bytestream_format: InputBytestreamFormatH264::AnnexB,
                    usage_flags,
                    max_in_flight_submissions: 0,
                };
                HardwareCodecDecoder::H264(
                    device
                        .create_bytes_decoder_h264(params, deliver)
                        .map_err(|e| e.to_string())?,
                )
            }
        };
        Ok(Self {
            decoder,
            frames,
            frame_index: 0,
        })
    }

    #[must_use]
    pub fn codec(&self) -> VideoCodec {
        self.decoder.codec()
    }

    /// Meldet dem Hardware-Decoder Paketverlust, damit er auf das naechste IDR
    /// wartet statt Artefakte zu zeigen.
    pub fn signal_data_loss(&mut self) {
        self.decoder.signal_data_loss();
    }

    /// Dekodiert eine Access Unit (Annex B) direkt in den wiederverwendbaren
    /// BGRA-Puffer `bgra`.
    pub fn decode_into(
        &mut self,
        annex_b: &[u8],
        bgra: &mut Vec<u8>,
    ) -> Result<Option<(u32, u32)>, VideoError> {
        let pts = self.frame_index;
        self.frame_index = self.frame_index.wrapping_add(1);

        self.decoder.decode_unit(annex_b, pts)?;

        // Falls mehrere Bilder bereitlagen (z. B. nach Reorder-Flush), zeigen
        // wir im Live-Stream immer das neueste Bild.
        let mut latest = None;
        while let Ok(frame) = self.frames.try_recv() {
            latest = Some(frame);
        }
        let Some(frame) = latest else {
            return Ok(None);
        };
        let width = frame.data.width;
        let height = frame.data.height;
        nv12_to_bgra_into(width as usize, height as usize, &frame.data.frame, bgra);
        if bgra.is_empty() {
            return Ok(None);
        }
        Ok(Some((width, height)))
    }
}

enum ActiveDecoder {
    /// Noch kein Frame erhalten; der passende Hardware-/Software-Decoder wird
    /// beim ersten Paket fuer dessen `VideoCodec` geoeffnet.
    Uninitialized,
    Hardware(Box<HardwareVideoDecoder>),
    Software(Box<VideoDecoder>),
}

/// Einheitlicher Stream-Decoder: nutzt `gpu265` fuer H.265-Streams und
/// `gpu264 -> cpu264` fuer H.264-Streams (bewusst kein `cpu265`).
pub struct ScreenDecoder {
    active: ActiveDecoder,
    force_software: bool,
    /// Der H.265-ASIC liess sich nicht oeffnen; bis `reset` nicht bei jedem
    /// Paket erneut versuchen (Treiberaufruf im Decode-Pfad).
    h265_unavailable: bool,
}

impl std::fmt::Debug for ScreenDecoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScreenDecoder")
            .field("backend", &self.backend())
            .field("force_software", &self.force_software)
            .finish_non_exhaustive()
    }
}

impl Default for ScreenDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl ScreenDecoder {
    /// Oeffnet einen Stream-Decoder, der automatisch Hardware-Decoding
    /// (`gpu265` / `gpu264`) bevorzugt und bei H.264 auf `cpu264` zurueckfaellt.
    #[must_use]
    pub fn new() -> Self {
        Self {
            active: ActiveDecoder::Uninitialized,
            force_software: false,
            h265_unavailable: false,
        }
    }

    /// Erzeugt gezielt den CPU-Decoder (`rusty_h264`), etwa fuer Tests oder
    /// als Fallback.
    #[must_use]
    pub fn new_software() -> Self {
        Self {
            active: ActiveDecoder::Software(Box::default()),
            force_software: true,
            h265_unavailable: false,
        }
    }

    #[must_use]
    pub fn backend(&self) -> VideoBackend {
        match self.active {
            ActiveDecoder::Hardware(_) => VideoBackend::Hardware,
            ActiveDecoder::Software(_) => VideoBackend::Software,
            ActiveDecoder::Uninitialized => {
                if !self.force_software
                    && (hardware_h265_decode_available() || hardware_h264_decode_available())
                {
                    VideoBackend::Hardware
                } else {
                    VideoBackend::Software
                }
            }
        }
    }

    /// Setzt den Decoder fuer einen neuen Stream (auch bei Codec-Wechsel
    /// zwischen H.265 und H.264) zurueck, ohne das geteilte GPU-Geraet neu zu
    /// initialisieren.
    pub fn reset(&mut self) {
        self.h265_unavailable = false;
        self.active = if self.force_software {
            ActiveDecoder::Software(Box::default())
        } else {
            ActiveDecoder::Uninitialized
        };
    }

    /// Meldet dem Decoder Paketverlust im Datenstrom.
    pub fn signal_data_loss(&mut self) {
        match &mut self.active {
            ActiveDecoder::Hardware(decoder) => decoder.signal_data_loss(),
            // `rusty_h264` kennt kein Verlustsignal; angefangene NAL-Reste aus
            // abgeschnittenen Paketen wuerden das naechste IDR verderben.
            ActiveDecoder::Software(decoder) => **decoder = VideoDecoder::default(),
            ActiveDecoder::Uninitialized => {}
        }
    }

    /// Dekodiert eine Access Unit fuer `codec` in ein neues `DecodedPicture`.
    pub fn decode(
        &mut self,
        codec: VideoCodec,
        annex_b: &[u8],
    ) -> Result<Option<DecodedPicture>, VideoError> {
        let mut bgra = Vec::new();
        let Some((width, height)) = self.decode_into(codec, annex_b, &mut bgra)? else {
            return Ok(None);
        };
        Ok(Some(DecodedPicture {
            width,
            height,
            bgra,
        }))
    }

    /// Dekodiert eine Access Unit fuer `codec` direkt in den wiederverwendbaren
    /// BGRA-Puffer `bgra`. H.265 nutzt ausschliesslich `gpu265`; H.264 nutzt
    /// `gpu264` und schaltet bei einem Hardware-Fehler automatisch auf `cpu264`
    /// um.
    pub fn decode_into(
        &mut self,
        codec: VideoCodec,
        annex_b: &[u8],
        bgra: &mut Vec<u8>,
    ) -> Result<Option<(u32, u32)>, VideoError> {
        match codec {
            VideoCodec::H265 => self.decode_h265_into(annex_b, bgra),
            VideoCodec::H264 => self.decode_h264_into(annex_b, bgra),
        }
    }

    fn decode_h265_into(
        &mut self,
        annex_b: &[u8],
        bgra: &mut Vec<u8>,
    ) -> Result<Option<(u32, u32)>, VideoError> {
        if self.force_software || self.h265_unavailable {
            return Err(VideoError::Decode(
                "H.265 wird nur per Hardware dekodiert (kein CPU-Fallback)".into(),
            ));
        }
        if let ActiveDecoder::Hardware(decoder) = &mut self.active
            && decoder.codec() == VideoCodec::H265
        {
            return decoder.decode_into(annex_b, bgra);
        }
        let mut decoder = match HardwareVideoDecoder::new_h265() {
            Ok(decoder) => Box::new(decoder),
            Err(error) => {
                self.h265_unavailable = true;
                return Err(VideoError::Decode(error));
            }
        };
        let result = decoder.decode_into(annex_b, bgra);
        self.active = ActiveDecoder::Hardware(decoder);
        result
    }

    fn decode_h264_into(
        &mut self,
        annex_b: &[u8],
        bgra: &mut Vec<u8>,
    ) -> Result<Option<(u32, u32)>, VideoError> {
        let needs_init = match &self.active {
            ActiveDecoder::Uninitialized => true,
            ActiveDecoder::Hardware(dec) => dec.codec() != VideoCodec::H264,
            ActiveDecoder::Software(_) => false,
        };
        if needs_init
            && !self.force_software
            && let Ok(decoder) = HardwareVideoDecoder::new_h264()
        {
            self.active = ActiveDecoder::Hardware(Box::new(decoder));
        }
        if let ActiveDecoder::Hardware(decoder) = &mut self.active
            && decoder.codec() == VideoCodec::H264
            && let Ok(size) = decoder.decode_into(annex_b, bgra)
        {
            return Ok(size);
        }
        // gpu264 fehlt oder ist gescheitert: ab hier dekodiert cpu264.
        if let ActiveDecoder::Software(decoder) = &mut self.active {
            return decoder.decode_into(annex_b, bgra);
        }
        let mut decoder = Box::<VideoDecoder>::default();
        let result = decoder.decode_into(annex_b, bgra);
        self.active = ActiveDecoder::Software(decoder);
        result
    }
}

#[cfg(test)]
mod tests {
    use echo_media::video::{Bgra, I420, VideoSize, bgra_to_i420};

    use super::super::encode::ScreenEncoder;
    use super::super::gpu::{hardware_h264_decode_available, hardware_h265_decode_available};
    use super::*;

    fn test_picture(width: u32, height: u32, shade: u8) -> I420 {
        let mut bgra = vec![0u8; (width * height * 4) as usize];
        for (idx, px) in bgra.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            #[allow(clippy::cast_possible_truncation)]
            let x = (idx % width as usize) as u8;
            px[0] = shade.wrapping_add(x);
            px[1] = 100;
            px[2] = 200u8.wrapping_sub(shade);
            px[3] = 255;
        }
        let mut yuv = I420::black(width as usize, height as usize);
        bgra_to_i420(
            &Bgra {
                width,
                height,
                data: &bgra,
            },
            &mut yuv,
        );
        yuv
    }

    #[test]
    fn screen_decoder_decodes_preferred_codec_roundtrip_gpu265_or_h264() {
        let size = VideoSize {
            width: 640,
            height: 360,
        };
        let mut encoder = ScreenEncoder::new(size, 60).expect("Encoder startet");
        let mut decoder = ScreenDecoder::new();

        let mut bgra = Vec::new();
        let mut first_ptr = None;
        for i in 0..5u8 {
            if i == 3 {
                decoder.signal_data_loss();
                encoder.request_keyframe();
            }
            let frame = test_picture(size.width, size.height, i * 30);
            let chunk = encoder.encode_i420(&frame).expect("Encode klappt");
            let dims = decoder
                .decode_into(chunk.codec, chunk.data, &mut bgra)
                .expect("Decode klappt")
                .expect("ein Bild je Frame");
            assert_eq!(dims, (size.width, size.height));
            assert_eq!(bgra.len(), (size.width * size.height * 4) as usize);
            let center = ((size.height / 2) * size.width + (size.width / 2)) as usize * 4;
            assert_eq!(bgra[center + 3], 255);
            assert!(
                bgra[center] != 0 || bgra[center + 1] != 0 || bgra[center + 2] != 0,
                "dekodiertes Bild darf nicht komplett schwarz sein"
            );
            // Puffer-Wiederverwendung (null Reallokation nach Frame 0).
            if let Some(ptr) = first_ptr {
                assert_eq!(bgra.as_ptr(), ptr);
            } else {
                first_ptr = Some(bgra.as_ptr());
            }
        }

        if encoder.codec() == VideoCodec::H265 {
            assert!(hardware_h265_decode_available());
            assert_eq!(decoder.backend(), VideoBackend::Hardware);
        } else {
            assert_eq!(
                decoder.backend() == VideoBackend::Hardware,
                hardware_h264_decode_available()
            );
        }
    }

    #[test]
    fn screen_decoder_switches_between_h265_and_h264_and_decodes_software_h264() {
        let size = VideoSize {
            width: 320,
            height: 180,
        };
        let mut decoder = ScreenDecoder::new();
        let frame = test_picture(size.width, size.height, 42);

        // Erst H.265 (falls GPU verfuegbar), dann nahtloser Wechsel auf H.264.
        let mut enc_default = ScreenEncoder::new(size, 30).expect("Default-Encoder");
        let chunk = enc_default.encode_i420(&frame).expect("Encode 1");
        let pic1 = decoder
            .decode(chunk.codec, chunk.data)
            .expect("Decode 1")
            .expect("Bild 1");
        assert_eq!((pic1.width, pic1.height), (size.width, size.height));

        // Wechsel auf Software-H.264 im selben ScreenDecoder:
        let mut enc_sw = ScreenEncoder::new_software(size, 30).expect("Software-Encoder");
        let chunk_h264 = enc_sw.encode_i420(&frame).expect("Encode H.264");
        assert_eq!(chunk_h264.codec, VideoCodec::H264);
        let pic2 = decoder
            .decode(chunk_h264.codec, chunk_h264.data)
            .expect("Decode H.264 nach Codec-Wechsel")
            .expect("Bild 2");
        assert_eq!((pic2.width, pic2.height), (size.width, size.height));

        // Expliziter Software-Decoder dekodiert H.264 und lehnt H.265 ab (kein cpu265).
        let mut sw_decoder = ScreenDecoder::new_software();
        assert_eq!(sw_decoder.backend(), VideoBackend::Software);
        let pic3 = sw_decoder
            .decode(VideoCodec::H264, chunk_h264.data)
            .expect("Software-Decode")
            .expect("Bild 3");
        assert_eq!((pic3.width, pic3.height), (size.width, size.height));
        assert!(sw_decoder.decode(VideoCodec::H265, &[0, 0, 0, 1]).is_err());
    }

    #[test]
    fn screen_decoder_survives_mismatched_codec_garbage_truncated_h265_and_1080p60() {
        // 1. 1080p60 (non-mod-16 height!) durch gpu265 -> gpu265 (oder Fallback).
        let hd = VideoSize {
            width: 1920,
            height: 1080,
        };
        let mut enc_hd = ScreenEncoder::new(hd, 60).expect("1080p60-Encoder");
        let mut decoder = ScreenDecoder::new();
        let frame_hd = test_picture(hd.width, hd.height, 88);
        let chunk_hd = enc_hd.encode_i420(&frame_hd).expect("1080p60-Encode");
        let chunk_hd_data = chunk_hd.data.to_vec();
        let chunk_hd_codec = chunk_hd.codec;

        // 2. Falsch getaggter Codec + abgeschnittener Muell duerfen nicht panicken.
        let wrong_codec = match chunk_hd_codec {
            VideoCodec::H265 => VideoCodec::H264,
            VideoCodec::H264 => VideoCodec::H265,
        };
        let _ = decoder.decode(wrong_codec, &chunk_hd_data);
        let half = (chunk_hd_data.len() / 3).max(1);
        let _ = decoder.decode(chunk_hd_codec, &chunk_hd_data[..half]);
        let _ = decoder.decode(chunk_hd_codec, &[0, 0, 0, 1, 0x02, 0x01, 0xff, 0x00]);

        // 3. Nach signal_data_loss + sauberem 1080p-IDR muss der Decoder exakt recovern!
        decoder.signal_data_loss();
        let recovered = decoder
            .decode(chunk_hd_codec, &chunk_hd_data)
            .expect("Recovery nach Paketverlust + Muell muss klappen")
            .expect("1080p-Bild erwartet");
        assert_eq!((recovered.width, recovered.height), (1920, 1080));
    }

    /// Derselbe Ablauf ueber `cpu264`, damit der Software-Pfad (CI ohne GPU,
    /// Zuschauer ohne Video-ASIC) auch auf Maschinen mit GPU geprueft wird.
    #[test]
    fn software_decoder_recovers_after_truncated_packets_and_data_loss() {
        let size = VideoSize {
            width: 640,
            height: 360,
        };
        let mut encoder = ScreenEncoder::new_software(size, 30).expect("Software-Encoder");
        let chunk = encoder
            .encode_i420(&test_picture(size.width, size.height, 42))
            .expect("Encode");
        let idr = chunk.data.to_vec();
        let mut decoder = ScreenDecoder::new_software();

        let _ = decoder.decode(VideoCodec::H264, &idr[..idr.len() / 3]);
        let _ = decoder.decode(VideoCodec::H264, &[0, 0, 0, 1, 0x65, 0xff, 0x00]);
        decoder.signal_data_loss();

        let recovered = decoder
            .decode(VideoCodec::H264, &idr)
            .expect("Recovery nach Verlust")
            .expect("Bild nach Recovery");
        assert_eq!(
            (recovered.width, recovered.height),
            (size.width, size.height)
        );
    }
}
