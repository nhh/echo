//! Hardware-beschleunigter H.264-Decoder fuer Bildschirm-, Game- und
//! Kino-Streams (Vulkan Video unter Windows/Linux, Apple VideoToolbox unter
//! macOS) mit automatischem, nahtlosem Fallback auf `rusty_h264` (CPU).
//!
//! Reihenfolge: `gpu264 -> cpu264` (vorbereitet fuer `gpu265`, sobald
//! `gpu-video` Hardware-H.265-Decode unterstuetzt; bewusst kein `cpu265`).

use std::sync::mpsc::{self, Receiver};

use echo_media::video::{DecodedPicture, VideoDecoder, VideoError, nv12_to_bgra_into};
use echo_protocol::VideoCodec;
use gpu_video::parameters::{
    CorruptedStateHandling, DecoderParameters, DecoderUsage, InputBytestreamFormatH264,
};
use gpu_video::{BytesDecoderH264, DecoderEvent, EncodedInputChunk, OutputFrame, RawFrameData};

use super::gpu::shared_video_device;

/// Welcher Decoder-Pfad aktiv ist (`gpu264 -> cpu264`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecoderBackend {
    /// GPU-ASIC ueber Vulkan Video (Windows/Linux) oder VideoToolbox (macOS).
    Hardware,
    /// Software-Fallback ueber `rusty_h264` (CPU).
    Software,
}

/// Ein einzelner Hardware-H.264-Decoder mit synchroner 1-in-1-out-Ausgabe fuer
/// minimale Streaming-Latenz.
pub struct HardwareVideoDecoder {
    decoder: BytesDecoderH264,
    frames: Receiver<OutputFrame<RawFrameData>>,
    frame_index: u64,
}

impl std::fmt::Debug for HardwareVideoDecoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HardwareVideoDecoder")
            .field("frame_index", &self.frame_index)
            .finish_non_exhaustive()
    }
}

impl HardwareVideoDecoder {
    /// Versucht einen Low-Latency-Hardware-H.264-Decoder zu oeffnen.
    pub fn new() -> Result<Self, String> {
        let device = shared_video_device()?;
        if device.decode_capabilities().h264.is_none() {
            return Err("GPU unterstuetzt kein Hardware-H.264-Decoding".into());
        }
        let (tx, rx) = mpsc::channel();
        let params = DecoderParameters {
            corrupted_state_handling: CorruptedStateHandling::Strict,
            bytestream_format: InputBytestreamFormatH264::AnnexB,
            usage_flags: DecoderUsage::Streaming,
            // Synchrones 1-in-1-out fuer minimale Streaming-Latenz.
            max_in_flight_submissions: 0,
        };
        let decoder = device
            .create_bytes_decoder_h264(params, move |frame| {
                let _ = tx.send(frame);
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            decoder,
            frames: rx,
            frame_index: 0,
        })
    }

    /// Meldet dem Hardware-Decoder Paketverlust, damit er auf das naechste IDR
    /// wartet statt Artefakte zu zeigen.
    pub fn signal_data_loss(&mut self) {
        let _ = self.decoder.process_event(DecoderEvent::SignalDataLoss);
    }

    /// Dekodiert eine H.264-Access-Unit (Annex B) direkt in den
    /// wiederverwendbaren BGRA-Puffer `bgra`.
    pub fn decode_into(
        &mut self,
        annex_b: &[u8],
        bgra: &mut Vec<u8>,
    ) -> Result<Option<(u32, u32)>, VideoError> {
        let pts = self.frame_index;
        self.frame_index = self.frame_index.wrapping_add(1);

        self.decoder
            .decode(EncodedInputChunk {
                data: annex_b,
                pts: Some(pts),
            })
            .map_err(|e| VideoError::Decode(e.to_string()))?;
        self.decoder
            .process_event(DecoderEvent::SignalFrameEnd)
            .map_err(|e| VideoError::Decode(e.to_string()))?;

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
    Hardware(Box<HardwareVideoDecoder>),
    Software(Box<VideoDecoder>),
}

/// Einheitlicher Stream-Decoder: nutzt Hardware-H.264 (`gpu264`) wenn
/// verfuegbar und faellt bei fehlender GPU oder Laufzeitfehler nahtlos auf
/// `rusty_h264` (`cpu264`) zurueck.
pub struct ScreenDecoder {
    active: ActiveDecoder,
}

impl std::fmt::Debug for ScreenDecoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScreenDecoder")
            .field("backend", &self.backend())
            .finish_non_exhaustive()
    }
}

impl Default for ScreenDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl ScreenDecoder {
    /// Oeffnet nach Moeglichkeit den Hardware-H.264-Decoder (`gpu264`), sonst
    /// direkt `rusty_h264` (`cpu264`).
    #[must_use]
    pub fn new() -> Self {
        if let Ok(decoder) = HardwareVideoDecoder::new() {
            return Self {
                active: ActiveDecoder::Hardware(Box::new(decoder)),
            };
        }
        Self::new_software()
    }

    /// Erzeugt gezielt den CPU-Decoder (`rusty_h264`), etwa fuer Tests oder
    /// als Fallback.
    #[must_use]
    pub fn new_software() -> Self {
        Self {
            active: ActiveDecoder::Software(Box::default()),
        }
    }

    #[must_use]
    pub fn backend(&self) -> DecoderBackend {
        match self.active {
            ActiveDecoder::Hardware(_) => DecoderBackend::Hardware,
            ActiveDecoder::Software(_) => DecoderBackend::Software,
        }
    }

    /// Setzt den Decoder fuer einen neuen Stream zurueck, ohne das geteilte
    /// GPU-Geraet neu zu initialisieren.
    pub fn reset(&mut self) {
        *self = match self.active {
            ActiveDecoder::Hardware(_) => Self::new(),
            ActiveDecoder::Software(_) => Self::new_software(),
        };
    }

    /// Meldet dem Decoder Paketverlust im Datenstrom.
    pub fn signal_data_loss(&mut self) {
        if let ActiveDecoder::Hardware(decoder) = &mut self.active {
            decoder.signal_data_loss();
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
    /// BGRA-Puffer `bgra`. Bei einem Hardware-Fehler wird automatisch auf
    /// `cpu264` umgeschaltet.
    pub fn decode_into(
        &mut self,
        codec: VideoCodec,
        annex_b: &[u8],
        bgra: &mut Vec<u8>,
    ) -> Result<Option<(u32, u32)>, VideoError> {
        if codec != VideoCodec::H264 {
            return Err(VideoError::Decode(format!(
                "Codec {codec:?} wird auf dieser Maschine noch nicht per Hardware dekodiert"
            )));
        }

        let hw_failed = match &mut self.active {
            ActiveDecoder::Hardware(decoder) => match decoder.decode_into(annex_b, bgra) {
                Ok(result) => return Ok(result),
                Err(_) => true,
            },
            ActiveDecoder::Software(_) => false,
        };

        if hw_failed {
            self.active = ActiveDecoder::Software(Box::default());
        }

        match &mut self.active {
            ActiveDecoder::Software(decoder) => decoder.decode_into(annex_b, bgra),
            ActiveDecoder::Hardware(_) => unreachable!("fallback wechselt immer auf Software"),
        }
    }
}

#[cfg(test)]
mod tests {
    use echo_media::video::{Bgra, I420, VideoSize, bgra_to_i420};

    use super::super::encode::ScreenEncoder;
    use super::super::gpu::hardware_h264_decode_available;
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
    fn screen_decoder_decodes_hardware_encoded_h264_on_hardware_or_fallback() {
        let size = VideoSize {
            width: 640,
            height: 360,
        };
        let mut encoder = ScreenEncoder::new(size, 60).expect("Encoder startet");
        let mut decoder = ScreenDecoder::new();
        assert_eq!(
            decoder.backend() == DecoderBackend::Hardware,
            hardware_h264_decode_available()
        );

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
            // Alpha muss deckend sein und mindestens ein Pixel echte Farbe tragen.
            let center = ((size.height / 2) * size.width + (size.width / 2)) as usize * 4;
            assert_eq!(bgra[center + 3], 255);
            assert!(
                bgra[center + 1].abs_diff(100) <= 20,
                "Gruen-Kanal weicht stark ab: {}",
                bgra[center + 1]
            );
            if let Some(ptr) = first_ptr {
                assert_eq!(bgra.as_ptr(), ptr, "BGRA-Puffer wird wiederverwendet");
            } else {
                first_ptr = Some(bgra.as_ptr());
            }
        }
    }

    #[test]
    fn screen_decoder_decodes_software_encoded_h264() {
        let size = VideoSize {
            width: 320,
            height: 180,
        };
        let mut encoder = ScreenEncoder::new_software(size, 30).expect("Software-Encoder");
        let mut decoder = ScreenDecoder::new();

        for i in 0..4u8 {
            let frame = test_picture(size.width, size.height, i * 40);
            let chunk = encoder.encode_i420(&frame).expect("Encode klappt");
            let picture = decoder
                .decode(chunk.codec, chunk.data)
                .expect("Decode klappt")
                .expect("ein Bild je Frame");
            assert_eq!((picture.width, picture.height), (size.width, size.height));
        }
    }

    #[test]
    fn software_decoder_path_and_unsupported_codec_rejection_work() {
        let size = VideoSize {
            width: 320,
            height: 180,
        };
        let mut encoder = ScreenEncoder::new_software(size, 30).expect("Software-Encoder");
        let mut decoder = ScreenDecoder::new_software();
        assert_eq!(decoder.backend(), DecoderBackend::Software);

        let frame = test_picture(size.width, size.height, 25);
        let chunk = encoder.encode_i420(&frame).expect("Encode klappt");
        let picture = decoder
            .decode(VideoCodec::H264, chunk.data)
            .expect("CPU-Decode")
            .expect("Bild");
        assert_eq!((picture.width, picture.height), (size.width, size.height));

        assert!(decoder.decode(VideoCodec::H265, chunk.data).is_err());
        decoder.reset();
        assert_eq!(decoder.backend(), DecoderBackend::Software);
    }
}
