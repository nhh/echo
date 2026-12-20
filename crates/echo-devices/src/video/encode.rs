//! Hardware-beschleunigter H.265/H.264-Encoder fuer Bildschirm- und
//! Game-Streaming (Vulkan Video unter Windows/Linux, Apple VideoToolbox unter
//! macOS) mit automatischem, nahtlosem Fallback.
//!
//! Reihenfolge: `gpu265 -> gpu264 -> cpu264` (bewusst kein `cpu265`). Alle
//! Pfade erzeugen Standard-Annex-B-Bitstroeme mit inline Parameter-Sets
//! (VPS/SPS/PPS bzw. SPS/PPS) vor jedem Keyframe und ohne B-Frames fuer
//! minimale Live-Latenz.

use std::num::NonZeroU32;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use echo_media::video::{
    I420, KEYFRAME_INTERVAL, VideoEncoder, VideoError, VideoSize, bitrate, i420_to_nv12_into,
    is_keyframe, is_keyframe_h265,
};
use echo_protocol::VideoCodec;
use gpu_video::parameters::{
    ColorRange, ColorSpace, EncoderOutputParameters, EncoderParametersH264, EncoderParametersH265,
    EncoderPreset, EncoderUsage, RateControl, VideoParameters,
};
use gpu_video::{BytesEncoderH264, BytesEncoderH265, EncodedOutputChunk, InputFrame, RawFrameRef};

use super::gpu::shared_video_device;

/// Maximale Wartezeit auf einen synchron eingereichten Hardware-Encode-Chunk.
const CHUNK_TIMEOUT: Duration = Duration::from_secs(2);

/// Pufferfenster fuer die Hardware-Bitratensteuerung (kurz fuer niedrige Latenz).
const RATE_CONTROL_WINDOW: Duration = Duration::from_secs(1);

/// Welcher Encoder-Pfad aktiv ist (`gpu265 -> gpu264 -> cpu264`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EncoderBackend {
    /// GPU-ASIC ueber Vulkan Video (Windows/Linux) oder VideoToolbox (macOS).
    Hardware,
    /// Software-Fallback ueber `rusty_h264` (CPU).
    Software,
}

enum HardwareCodecEncoder {
    H265(BytesEncoderH265),
    H264(BytesEncoderH264),
}

impl HardwareCodecEncoder {
    fn codec(&self) -> VideoCodec {
        match self {
            Self::H265(_) => VideoCodec::H265,
            Self::H264(_) => VideoCodec::H264,
        }
    }

    fn encode(
        &mut self,
        frame: &InputFrame<RawFrameRef<'_>>,
        force_idr: bool,
    ) -> Result<(), VideoError> {
        match self {
            Self::H265(enc) => enc
                .encode(frame, force_idr)
                .map_err(|e| VideoError::Encode(e.to_string())),
            Self::H264(enc) => enc
                .encode(frame, force_idr)
                .map_err(|e| VideoError::Encode(e.to_string())),
        }
    }

    fn flush(&mut self) -> Result<(), VideoError> {
        match self {
            Self::H265(enc) => enc.flush().map_err(|e| VideoError::Encode(e.to_string())),
            Self::H264(enc) => enc.flush().map_err(|e| VideoError::Encode(e.to_string())),
        }
    }
}

/// Ein einzelner Hardware-Video-Encoder (H.265 oder H.264) fuer feste Groesse
/// und Bildrate.
pub struct HardwareVideoEncoder {
    encoder: HardwareCodecEncoder,
    chunks: Receiver<EncodedOutputChunk<Vec<u8>>>,
    size: VideoSize,
    fps: u32,
    frame_index: u64,
    force_keyframe: bool,
    last_chunk: Vec<u8>,
    last_keyframe: bool,
}

impl std::fmt::Debug for HardwareVideoEncoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HardwareVideoEncoder")
            .field("codec", &self.codec())
            .field("size", &self.size)
            .field("fps", &self.fps)
            .finish_non_exhaustive()
    }
}

impl HardwareVideoEncoder {
    /// Versucht einen Low-Latency-Hardware-Encoder in der Reihenfolge
    /// `gpu265 -> gpu264` zu oeffnen.
    pub fn new(size: VideoSize, fps: u32) -> Result<Self, String> {
        Self::new_h265(size, fps).or_else(|_| Self::new_h264(size, fps))
    }

    /// Versucht gezielt einen Low-Latency-Hardware-H.265-Encoder zu oeffnen.
    pub fn new_h265(size: VideoSize, fps: u32) -> Result<Self, String> {
        let fps = fps.max(1);
        let width = NonZeroU32::new(size.width).ok_or("Breite muss > 0 sein")?;
        let height = NonZeroU32::new(size.height).ok_or("Hoehe muss > 0 sein")?;
        let device = shared_video_device()?;
        if device.encode_capabilities().h265.is_none() {
            return Err("GPU unterstuetzt kein Hardware-H.265-Encoding".into());
        }
        let idr_period = idr_period_for_fps(fps);
        let mut last_err = String::from("Kein unterstuetzter Hardware-H.265-Encode-Modus");
        for rate_control in rate_control_candidates(size, fps) {
            let Ok(mut output_parameters) =
                device.encoder_output_parameters_h265_low_latency(rate_control)
            else {
                continue;
            };
            tune_low_latency(&mut output_parameters, idr_period);

            let (tx, rx) = mpsc::channel();
            let params = EncoderParametersH265 {
                input_parameters: VideoParameters {
                    width,
                    height,
                    target_framerate: fps.into(),
                },
                output_parameters,
                // Synchrones 1-in-1-out fuer minimale Streaming-Latenz.
                max_in_flight_submissions: Some(0),
            };
            match device.create_bytes_encoder_h265(params, move |chunk| {
                let _ = tx.send(chunk);
            }) {
                Ok(encoder) => {
                    return Ok(Self {
                        encoder: HardwareCodecEncoder::H265(encoder),
                        chunks: rx,
                        size,
                        fps,
                        frame_index: 0,
                        force_keyframe: true,
                        last_chunk: Vec::new(),
                        last_keyframe: false,
                    });
                }
                Err(e) => last_err = e.to_string(),
            }
        }
        Err(last_err)
    }

    /// Versucht gezielt einen Low-Latency-Hardware-H.264-Encoder zu oeffnen.
    pub fn new_h264(size: VideoSize, fps: u32) -> Result<Self, String> {
        let fps = fps.max(1);
        let width = NonZeroU32::new(size.width).ok_or("Breite muss > 0 sein")?;
        let height = NonZeroU32::new(size.height).ok_or("Hoehe muss > 0 sein")?;
        let device = shared_video_device()?;
        if device.encode_capabilities().h264.is_none() {
            return Err("GPU unterstuetzt kein Hardware-H.264-Encoding".into());
        }
        let idr_period = idr_period_for_fps(fps);
        let mut last_err = String::from("Kein unterstuetzter Hardware-H.264-Encode-Modus");
        for rate_control in rate_control_candidates(size, fps) {
            let Ok(mut output_parameters) =
                device.encoder_output_parameters_h264_low_latency(rate_control)
            else {
                continue;
            };
            tune_low_latency(&mut output_parameters, idr_period);

            let (tx, rx) = mpsc::channel();
            let params = EncoderParametersH264 {
                input_parameters: VideoParameters {
                    width,
                    height,
                    target_framerate: fps.into(),
                },
                output_parameters,
                // Synchrones 1-in-1-out fuer minimale Streaming-Latenz.
                max_in_flight_submissions: Some(0),
            };
            match device.create_bytes_encoder_h264(params, move |chunk| {
                let _ = tx.send(chunk);
            }) {
                Ok(encoder) => {
                    return Ok(Self {
                        encoder: HardwareCodecEncoder::H264(encoder),
                        chunks: rx,
                        size,
                        fps,
                        frame_index: 0,
                        force_keyframe: true,
                        last_chunk: Vec::new(),
                        last_keyframe: false,
                    });
                }
                Err(e) => last_err = e.to_string(),
            }
        }
        Err(last_err)
    }

    #[must_use]
    pub fn codec(&self) -> VideoCodec {
        self.encoder.codec()
    }

    #[must_use]
    pub fn size(&self) -> VideoSize {
        self.size
    }

    #[must_use]
    pub fn fps(&self) -> u32 {
        self.fps
    }

    pub fn request_keyframe(&mut self) {
        self.force_keyframe = true;
    }

    /// Kodiert ein NV12-Bild (`w * h * 3 / 2` Bytes) und liefert die fertigen
    /// Annex-B-Bytes samt Keyframe-Flag.
    pub fn encode_nv12(&mut self, nv12: &[u8]) -> Result<(&[u8], bool), VideoError> {
        let force_idr = std::mem::take(&mut self.force_keyframe);
        let pts = self.frame_index;
        self.frame_index = self.frame_index.wrapping_add(1);

        let frame = InputFrame {
            data: RawFrameRef {
                frame: nv12,
                width: self.size.width,
                height: self.size.height,
            },
            pts: Some(pts),
        };
        self.encoder.encode(&frame, force_idr)?;

        // Falls ein Treiber trotz `max_in_flight_submissions: Some(0)` einen
        // Takt puffert, erzwingt `flush` die sofortige Ausgabe ohne Latenzstau.
        let chunk = match self.chunks.try_recv() {
            Ok(chunk) => chunk,
            Err(mpsc::TryRecvError::Empty) => {
                self.encoder.flush()?;
                self.chunks
                    .recv_timeout(CHUNK_TIMEOUT)
                    .map_err(|e| VideoError::Encode(e.to_string()))?
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                return Err(VideoError::Encode(
                    "Hardware-Encoder-Kanal geschlossen".into(),
                ));
            }
        };

        self.last_chunk = chunk.data;
        let detected = match self.codec() {
            VideoCodec::H265 => is_keyframe_h265(&self.last_chunk),
            VideoCodec::H264 => is_keyframe(&self.last_chunk),
        };
        self.last_keyframe = chunk.is_keyframe || detected;
        Ok((&self.last_chunk, self.last_keyframe))
    }
}

fn idr_period_for_fps(fps: u32) -> Option<NonZeroU32> {
    let idr_frames = u32::try_from(KEYFRAME_INTERVAL.as_secs())
        .unwrap_or(10)
        .saturating_mul(fps)
        .max(1);
    NonZeroU32::new(idr_frames)
}

fn rate_control_candidates(size: VideoSize, fps: u32) -> [RateControl; 3] {
    let target_bps = u64::from(bitrate(size, fps));
    let max_bps = target_bps.saturating_mul(3) / 2;
    // VBR bevorzugt, CBR / Default als Fallback fuer strikte Treiber.
    [
        RateControl::VariableBitrate {
            average_bitrate: target_bps,
            max_bitrate: max_bps,
            virtual_buffer_size: RATE_CONTROL_WINDOW,
        },
        RateControl::ConstantBitrate {
            bitrate: target_bps,
            virtual_buffer_size: RATE_CONTROL_WINDOW,
        },
        RateControl::EncoderDefault,
    ]
}

fn tune_low_latency<P>(params: &mut EncoderOutputParameters<P>, idr_period: Option<NonZeroU32>) {
    params.idr_period = idr_period;
    params.preset = EncoderPreset::LowLatency;
    params.usage_flags = Some(EncoderUsage::Streaming);
    // Parameter-Sets inline vor jedem IDR, damit neue Zuschauer sofort einsteigen.
    params.inline_stream_params = Some(true);
    // Passt zum BT.601-Limited-Farbraum aus `echo_media::video::convert`.
    params.color_space = Some(ColorSpace::BT601Pal);
    params.color_range = Some(ColorRange::Limited);
}

enum ActiveEncoder {
    Hardware {
        encoder: HardwareVideoEncoder,
        nv12: Vec<u8>,
    },
    Software(Box<VideoEncoder>),
}

/// Ein geliehenes kodiertes Bild aus dem Puffer des Encoders (null Allokation).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EncodedChunk<'a> {
    pub data: &'a [u8],
    pub keyframe: bool,
    pub codec: VideoCodec,
}

/// Einheitlicher Bildschirm-/Game-Encoder in der Reihenfolge
/// `gpu265 -> gpu264 -> cpu264`: nutzt Hardware-H.265 wenn verfuegbar, sonst
/// Hardware-H.264, und faellt bei fehlender GPU oder Laufzeitfehler nahtlos
/// auf `rusty_h264` (CPU) zurueck.
pub struct ScreenEncoder {
    active: ActiveEncoder,
    size: VideoSize,
    fps: u32,
}

impl std::fmt::Debug for ScreenEncoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScreenEncoder")
            .field("backend", &self.backend())
            .field("codec", &self.codec())
            .field("size", &self.size)
            .field("fps", &self.fps)
            .finish_non_exhaustive()
    }
}

impl ScreenEncoder {
    /// Oeffnet fuer `size` und `fps` in der Reihenfolge `gpu265 -> gpu264 -> cpu264`.
    pub fn new(size: VideoSize, fps: u32) -> Result<Self, VideoError> {
        let fps = fps.max(1);
        if let Ok(encoder) = HardwareVideoEncoder::new(size, fps) {
            return Ok(Self::from_hardware(encoder, size, fps));
        }
        Self::new_software(size, fps)
    }

    /// Oeffnet fuer `size` und `fps` gezielt H.264 (`gpu264 -> cpu264`).
    pub fn new_h264(size: VideoSize, fps: u32) -> Result<Self, VideoError> {
        let fps = fps.max(1);
        if let Ok(encoder) = HardwareVideoEncoder::new_h264(size, fps) {
            return Ok(Self::from_hardware(encoder, size, fps));
        }
        Self::new_software(size, fps)
    }

    /// Erzeugt gezielt den CPU-Encoder (`rusty_h264`), etwa fuer Tests oder
    /// als Fallback.
    pub fn new_software(size: VideoSize, fps: u32) -> Result<Self, VideoError> {
        let fps = fps.max(1);
        let encoder = VideoEncoder::new(size, fps)?;
        Ok(Self {
            active: ActiveEncoder::Software(Box::new(encoder)),
            size,
            fps,
        })
    }

    fn from_hardware(encoder: HardwareVideoEncoder, size: VideoSize, fps: u32) -> Self {
        let cap = (size.width as usize) * (size.height as usize) * 3 / 2;
        Self {
            active: ActiveEncoder::Hardware {
                encoder,
                nv12: Vec::with_capacity(cap),
            },
            size,
            fps,
        }
    }

    #[must_use]
    pub fn backend(&self) -> EncoderBackend {
        match self.active {
            ActiveEncoder::Hardware { .. } => EncoderBackend::Hardware,
            ActiveEncoder::Software(_) => EncoderBackend::Software,
        }
    }

    #[must_use]
    pub fn codec(&self) -> VideoCodec {
        match &self.active {
            ActiveEncoder::Hardware { encoder, .. } => encoder.codec(),
            ActiveEncoder::Software(_) => VideoCodec::H264,
        }
    }

    #[must_use]
    pub fn size(&self) -> VideoSize {
        self.size
    }

    #[must_use]
    pub fn fps(&self) -> u32 {
        self.fps
    }

    pub fn request_keyframe(&mut self) {
        match &mut self.active {
            ActiveEncoder::Hardware { encoder, .. } => encoder.request_keyframe(),
            ActiveEncoder::Software(encoder) => encoder.request_keyframe(),
        }
    }

    /// Kodiert ein `I420`-Bild; bei einem Hardware-Laufzeitfehler wird entlang
    /// der Kette `gpu265 -> gpu264 -> cpu264` ohne Stream-Abbruch umgeschaltet.
    pub fn encode_i420(&mut self, picture: &I420) -> Result<EncodedChunk<'_>, VideoError> {
        let failed_codec = match &mut self.active {
            ActiveEncoder::Hardware { encoder, nv12 } => {
                i420_to_nv12_into(picture, nv12);
                encoder.encode_nv12(nv12).err().map(|_| encoder.codec())
            }
            ActiveEncoder::Software(_) => None,
        };

        if let Some(failed) = failed_codec {
            let mut switched_to_h264 = false;
            if failed == VideoCodec::H265
                && let Ok(mut h264) = HardwareVideoEncoder::new_h264(self.size, self.fps)
            {
                let mut nv12 = Vec::with_capacity(
                    (self.size.width as usize) * (self.size.height as usize) * 3 / 2,
                );
                i420_to_nv12_into(picture, &mut nv12);
                if h264.encode_nv12(&nv12).is_ok() {
                    self.active = ActiveEncoder::Hardware {
                        encoder: h264,
                        nv12,
                    };
                    switched_to_h264 = true;
                }
            }
            if !switched_to_h264 {
                let sw = VideoEncoder::new(self.size, self.fps)?;
                self.active = ActiveEncoder::Software(Box::new(sw));
            }
        }

        match &mut self.active {
            ActiveEncoder::Hardware { encoder, .. } => Ok(EncodedChunk {
                data: &encoder.last_chunk,
                keyframe: encoder.last_keyframe,
                codec: encoder.codec(),
            }),
            ActiveEncoder::Software(encoder) => {
                let (data, keyframe) = encoder.encode_borrowed(picture)?;
                Ok(EncodedChunk {
                    data,
                    keyframe,
                    codec: VideoCodec::H264,
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use echo_media::video::{Bgra, VideoDecoder, bgra_to_i420};

    use super::super::gpu::{hardware_h264_available, hardware_h265_available};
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
    fn screen_encoder_selects_gpu265_then_gpu264_then_cpu264() {
        let size = VideoSize {
            width: 640,
            height: 360,
        };
        let mut encoder = ScreenEncoder::new(size, 60).expect("Encoder startet");
        if hardware_h265_available() {
            assert_eq!(encoder.backend(), EncoderBackend::Hardware);
            assert_eq!(encoder.codec(), VideoCodec::H265);
        } else if hardware_h264_available() {
            assert_eq!(encoder.backend(), EncoderBackend::Hardware);
            assert_eq!(encoder.codec(), VideoCodec::H264);
        } else {
            assert_eq!(encoder.backend(), EncoderBackend::Software);
            assert_eq!(encoder.codec(), VideoCodec::H264);
        }

        let expected_codec = encoder.codec();
        for i in 0..5u8 {
            if i == 3 {
                encoder.request_keyframe();
            }
            let frame = test_picture(size.width, size.height, i * 30);
            let chunk = encoder.encode_i420(&frame).expect("Encode klappt");
            assert_ne!(chunk.data, b"");
            assert_eq!(chunk.codec, expected_codec);
            let keyframe = chunk.keyframe;
            if i == 0 || i == 3 {
                assert!(
                    keyframe,
                    "Frame {i} muss Keyframe sein ({:?}/{:?})",
                    encoder.backend(),
                    encoder.codec()
                );
            }
        }
    }

    #[test]
    fn screen_encoder_h264_produces_decodable_stream_on_hardware_or_fallback() {
        let size = VideoSize {
            width: 640,
            height: 360,
        };
        let mut encoder = ScreenEncoder::new_h264(size, 60).expect("H.264-Encoder startet");
        assert_eq!(
            encoder.backend() == EncoderBackend::Hardware,
            hardware_h264_available()
        );
        assert_eq!(encoder.codec(), VideoCodec::H264);
        let mut decoder = VideoDecoder::default();

        for i in 0..5u8 {
            if i == 3 {
                encoder.request_keyframe();
            }
            let frame = test_picture(size.width, size.height, i * 30);
            let chunk = encoder.encode_i420(&frame).expect("Encode klappt");
            assert_ne!(chunk.data, b"");
            assert_eq!(chunk.codec, VideoCodec::H264);
            if i == 0 || i == 3 {
                assert!(chunk.keyframe);
            }
            let picture = decoder
                .decode(chunk.data)
                .expect("rusty_h264 dekodiert Bitstream")
                .expect("ein Bild je Frame");
            assert_eq!((picture.width, picture.height), (size.width, size.height));
        }
    }

    #[test]
    fn software_encoder_path_still_works_explicitly() {
        let size = VideoSize {
            width: 320,
            height: 180,
        };
        let mut encoder = ScreenEncoder::new_software(size, 30).expect("Software-Encoder");
        assert_eq!(encoder.backend(), EncoderBackend::Software);
        let frame = test_picture(size.width, size.height, 42);
        let chunk = encoder.encode_i420(&frame).expect("Encode");
        assert_ne!(chunk.data, b"");
        assert!(chunk.keyframe);
        assert_eq!(chunk.codec, VideoCodec::H264);
    }
}
