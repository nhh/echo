//! Prozessweit geteiltes `gpu_video::VideoDevice` fuer Hardware-Encoding und
//! -Decoding (Vulkan Video unter Windows/Linux, Apple VideoToolbox unter
//! macOS).
//!
//! Das Geraet wird ohne Encoder- oder Decoder-Zwang einmalig initialisiert,
//! damit auch GPUs, die nur Hardware-Decode oder nur Hardware-Encode bieten,
//! ihren jeweiligen ASIC nutzen koennen.

use std::sync::{Arc, OnceLock};

use gpu_video::VideoDevice;
use gpu_video::parameters::{
    VideoAdapterDescriptor, VideoDeviceDescriptor, VideoInstanceDescriptor,
};

/// Prozessweit einmalig geoeffnetes `gpu_video::VideoDevice`, damit Qualitaets-,
/// FPS- und Stream-Wechsel sofort ohne erneute Vulkan-/Adapter-Initialisierung
/// stattfinden.
pub(super) fn shared_video_device() -> Result<Arc<VideoDevice>, String> {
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
            Ok(Arc::new(device))
        })
        .clone()
}

/// Welcher Pfad einen Stream kodiert oder dekodiert.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoBackend {
    /// GPU-ASIC ueber Vulkan Video (Windows/Linux) oder VideoToolbox (macOS).
    Hardware,
    /// Software in reinem Rust (`rusty_h264`, CPU).
    Software,
}

/// Was der ASIC kann; einmal abgefragt, weil sich das zur Laufzeit nicht
/// aendert und die Abfrage im Decode-Pfad je Paket anfiele.
#[derive(Debug, Clone, Copy, Default)]
#[allow(clippy::struct_excessive_bools)]
struct Capabilities {
    encode_h265: bool,
    encode_h264: bool,
    decode_h265: bool,
    decode_h264: bool,
}

fn capabilities() -> Capabilities {
    static CAPS: OnceLock<Capabilities> = OnceLock::new();
    *CAPS.get_or_init(|| {
        shared_video_device().map_or_else(
            |_| Capabilities::default(),
            |device| {
                let encode = device.encode_capabilities();
                let decode = device.decode_capabilities();
                Capabilities {
                    encode_h265: encode.h265.is_some(),
                    encode_h264: encode.h264.is_some(),
                    decode_h265: decode.h265.is_some(),
                    decode_h264: decode.h264.is_some(),
                }
            },
        )
    })
}

/// Ob diese Maschine ein Hardware-H.265-Encode-Geraet bereitstellt.
#[must_use]
pub fn hardware_h265_available() -> bool {
    capabilities().encode_h265
}

/// Ob diese Maschine ein Hardware-H.265-Decode-Geraet bereitstellt.
#[must_use]
pub fn hardware_h265_decode_available() -> bool {
    capabilities().decode_h265
}

/// Ob diese Maschine ein Hardware-H.264-Encode-Geraet bereitstellt.
#[must_use]
pub fn hardware_h264_available() -> bool {
    capabilities().encode_h264
}

/// Ob diese Maschine ein Hardware-H.264-Decode-Geraet bereitstellt.
#[must_use]
pub fn hardware_h264_decode_available() -> bool {
    capabilities().decode_h264
}
