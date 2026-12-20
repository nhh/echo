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

/// Ob diese Maschine ein Hardware-H.265-Encode-Geraet bereitstellt.
#[must_use]
pub fn hardware_h265_available() -> bool {
    shared_video_device().is_ok_and(|device| device.encode_capabilities().h265.is_some())
}

/// Ob diese Maschine ein Hardware-H.265-Decode-Geraet bereitstellt.
#[must_use]
pub fn hardware_h265_decode_available() -> bool {
    shared_video_device().is_ok_and(|device| device.decode_capabilities().h265.is_some())
}

/// Ob diese Maschine ein Hardware-H.264-Encode-Geraet bereitstellt.
#[must_use]
pub fn hardware_h264_available() -> bool {
    shared_video_device().is_ok_and(|device| device.encode_capabilities().h264.is_some())
}

/// Ob diese Maschine ein Hardware-H.264-Decode-Geraet bereitstellt.
#[must_use]
pub fn hardware_h264_decode_available() -> bool {
    shared_video_device().is_ok_and(|device| device.decode_capabilities().h264.is_some())
}
