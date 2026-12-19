//! Hardware-beschleunigter H.264-Encoder fuer Bildschirm- und Game-Streaming
//! (Vulkan Video unter Windows/Linux, Apple VideoToolbox unter macOS) mit
//! automatischem, nahtlosem Fallback auf `rusty_h264` (CPU).
//!
//! Beide Pfade erzeugen Standard-Annex-B-H.264 mit inline SPS/PPS vor jedem
//! Keyframe (ohne B-Frames), sodass Empfaenger unveraendert mit `rusty_h264`
//! dekodieren koennen.

use std::num::NonZeroU32;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use echo_media::video::{
    I420, KEYFRAME_INTERVAL, VideoEncoder, VideoError, VideoSize, bitrate, i420_to_nv12_into,
    is_keyframe,
};
use gpu_video::parameters::{
    ColorRange, ColorSpace, EncoderOutputParameters, EncoderParametersH264, EncoderPreset,
    EncoderUsage, ProfileH264, RateControl, VideoAdapterDescriptor, VideoDeviceDescriptor,
    VideoInstanceDescriptor, VideoParameters,
};
use gpu_video::{BytesEncoderH264, EncodedOutputChunk, InputFrame, RawFrameRef, VideoDevice};

/// Maximale Wartezeit auf einen synchron eingereichten Hardware-Encode-Chunk.
const CHUNK_TIMEOUT: Duration = Duration::from_secs(2);

/// Pufferfenster fuer die Hardware-Bitratensteuerung (kurz fuer niedrige Latenz).
const RATE_CONTROL_WINDOW: Duration = Duration::from_secs(1);

/// Welcher H.264-Encoder-Pfad aktiv ist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EncoderBackend {
    /// GPU-ASIC ueber Vulkan Video (Windows/Linux) oder VideoToolbox (macOS).
    Hardware,
    /// Software-Fallback ueber `rusty_h264` (CPU).
    Software,
}

/// Prozessweit einmalig geoeffnetes `gpu_video::VideoDevice`, damit Qualitaets-
/// und FPS-Wechsel sofort und ohne erneute Vulkan-/Adapter-Initialisierung
/// stattfinden.
fn shared_video_device() -> Result<Arc<VideoDevice>, String> {
    static DEVICE: OnceLock<Result<Arc<VideoDevice>, String>> = OnceLock::new();
    DEVICE
        .get_or_init(|| {
            let instance = gpu_video::VideoInstance::new(&VideoInstanceDescriptor {
                enable_validations: false,
                ..Default::default()
            })
            .map_err(|e| e.to_string())?;
            let adapter = instance
                .create_adapter(&VideoAdapterDescriptor::default())
                .map_err(|e| e.to_string())?;
            let device = adapter
                .create_device(&VideoDeviceDescriptor::default())
                .map_err(|e| e.to_string())?;
            if device.encode_capabilities().h264.is_none() {
                return Err("GPU unterstuetzt kein Hardware-H.264-Encoding".into());
            }
            Ok(Arc::new(device))
        })
        .clone()
}

/// Ob diese Maschine ein Hardware-H.264-Encode-Geraet bereitstellt.
#[must_use]
pub fn hardware_h264_available() -> bool {
    shared_video_device().is_ok()
}

/// Ein einzelner Hardware-H.264-Encoder fuer feste Groesse und Bildrate.
pub struct HardwareVideoEncoder {
    encoder: BytesEncoderH264,
    chunks: Receiver<EncodedOutputChunk<Vec<u8>>>,
    size: VideoSize,
    fps: u32,
    frame_index: u64,
    force_keyframe: bool,
    last_chunk: Vec<u8>,
}

impl std::fmt::Debug for HardwareVideoEncoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HardwareVideoEncoder")
            .field("size", &self.size)
            .field("fps", &self.fps)
            .finish_non_exhaustive()
    }
}

impl HardwareVideoEncoder {
    /// Versucht einen Low-Latency-Hardware-H.264-Encoder fuer `size` und `fps`
    /// zu oeffnen.
    pub fn new(size: VideoSize, fps: u32) -> Result<Self, String> {
        let fps = fps.max(1);
        let width = NonZeroU32::new(size.width).ok_or("Breite muss > 0 sein")?;
        let height = NonZeroU32::new(size.height).ok_or("Hoehe muss > 0 sein")?;
        let device = shared_video_device()?;
        let target_bps = u64::from(bitrate(size, fps));
        let max_bps = target_bps.saturating_mul(3) / 2;
        let idr_frames = u32::try_from(KEYFRAME_INTERVAL.as_secs())
            .unwrap_or(10)
            .saturating_mul(fps)
            .max(1);
        let idr_period = NonZeroU32::new(idr_frames);

        // VBR bevorzugt, CBR / Default als Fallback fuer strikte Treiber.
        let rate_controls = [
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
        ];

        let mut last_err = String::from("Kein unterstuetzter Hardware-Encode-Modus");
        for rate_control in rate_controls {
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
                        encoder,
                        chunks: rx,
                        size,
                        fps,
                        frame_index: 0,
                        force_keyframe: true,
                        last_chunk: Vec::new(),
                    });
                }
                Err(e) => last_err = e.to_string(),
            }
        }
        Err(last_err)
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
    /// Annex-B-H.264-Bytes samt Keyframe-Flag.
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
        self.encoder
            .encode(&frame, force_idr)
            .map_err(|e| VideoError::Encode(e.to_string()))?;

        // Falls ein Treiber trotz `max_in_flight_submissions: Some(0)` einen
        // Takt puffert, erzwingt `flush` die sofortige Ausgabe ohne Latenzstau.
        let chunk = match self.chunks.try_recv() {
            Ok(chunk) => chunk,
            Err(mpsc::TryRecvError::Empty) => {
                self.encoder
                    .flush()
                    .map_err(|e| VideoError::Encode(e.to_string()))?;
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
        let keyframe = chunk.is_keyframe || is_keyframe(&self.last_chunk);
        Ok((&self.last_chunk, keyframe))
    }
}

fn tune_low_latency(
    params: &mut EncoderOutputParameters<ProfileH264>,
    idr_period: Option<NonZeroU32>,
) {
    params.idr_period = idr_period;
    params.preset = EncoderPreset::LowLatency;
    params.usage_flags = Some(EncoderUsage::Streaming);
    // SPS/PPS inline vor jedem IDR, damit neue Zuschauer sofort einsteigen.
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

/// Einheitlicher Bildschirm-/Game-Encoder: nutzt Hardware-H.264 wenn
/// verfuegbar und faellt bei fehlender GPU oder Laufzeitfehler nahtlos auf
/// `rusty_h264` (CPU) zurueck.
pub struct ScreenEncoder {
    active: ActiveEncoder,
    size: VideoSize,
    fps: u32,
}

impl std::fmt::Debug for ScreenEncoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScreenEncoder")
            .field("backend", &self.backend())
            .field("size", &self.size)
            .field("fps", &self.fps)
            .finish_non_exhaustive()
    }
}

impl ScreenEncoder {
    /// Oeffnet fuer `size` und `fps` nach Moeglichkeit den Hardware-Encoder,
    /// sonst direkt `rusty_h264`.
    pub fn new(size: VideoSize, fps: u32) -> Result<Self, VideoError> {
        let fps = fps.max(1);
        if let Ok(encoder) = HardwareVideoEncoder::new(size, fps) {
            let cap = (size.width as usize) * (size.height as usize) * 3 / 2;
            return Ok(Self {
                active: ActiveEncoder::Hardware {
                    encoder,
                    nv12: Vec::with_capacity(cap),
                },
                size,
                fps,
            });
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

    #[must_use]
    pub fn backend(&self) -> EncoderBackend {
        match self.active {
            ActiveEncoder::Hardware { .. } => EncoderBackend::Hardware,
            ActiveEncoder::Software(_) => EncoderBackend::Software,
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

    /// Kodiert ein `I420`-Bild; bei einem Hardware-Laufzeitfehler wird
    /// automatisch und ohne Stream-Abbruch auf Software umgeschaltet.
    pub fn encode_i420(&mut self, picture: &I420) -> Result<(&[u8], bool), VideoError> {
        let hw_failed = match &mut self.active {
            ActiveEncoder::Hardware { encoder, nv12 } => {
                i420_to_nv12_into(picture, nv12);
                encoder.encode_nv12(nv12).is_err()
            }
            ActiveEncoder::Software(_) => false,
        };

        if hw_failed {
            let sw = VideoEncoder::new(self.size, self.fps)?;
            self.active = ActiveEncoder::Software(Box::new(sw));
        }

        match &mut self.active {
            ActiveEncoder::Hardware { encoder, .. } => {
                let keyframe = is_keyframe(&encoder.last_chunk);
                Ok((&encoder.last_chunk, keyframe))
            }
            ActiveEncoder::Software(encoder) => encoder.encode_borrowed(picture),
        }
    }
}

#[cfg(test)]
mod tests {
    use echo_media::video::{Bgra, VideoDecoder, bgra_to_i420};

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
    fn screen_encoder_produces_decodable_h264_on_hardware_or_fallback() {
        let size = VideoSize {
            width: 640,
            height: 360,
        };
        let mut encoder = ScreenEncoder::new(size, 60).expect("Encoder startet");
        assert_eq!(
            encoder.backend() == EncoderBackend::Hardware,
            hardware_h264_available()
        );
        let mut decoder = VideoDecoder::default();

        for i in 0..5u8 {
            if i == 3 {
                encoder.request_keyframe();
            }
            let frame = test_picture(size.width, size.height, i * 30);
            let (annex_b, keyframe) = encoder.encode_i420(&frame).expect("Encode klappt");
            assert_ne!(annex_b, b"");
            if i == 0 || i == 3 {
                assert!(
                    keyframe,
                    "Frame {i} muss Keyframe sein ({:?})",
                    encoder.backend()
                );
            }
            let picture = decoder
                .decode(annex_b)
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
        let (data, keyframe) = encoder.encode_i420(&frame).expect("Encode");
        assert_ne!(data, b"");
        assert!(keyframe);
    }
}
