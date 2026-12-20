//! Bild fuer "Bildschirm teilen" (echo-264), ohne Geraet: BGRA vom
//! Bildschirm wird auf die Stufe verkleinert, nach I420 gewandelt und mit
//! rusty_h264 (Constrained Baseline, echo-234) kodiert; beim Zuschauer
//! zurueck nach BGRA fuer die Oberflaeche.

mod codec;
mod convert;
mod flow;
mod quality;

pub use codec::{
    DecodedPicture, EncodedPicture, VideoDecoder, VideoEncoder, VideoError, is_keyframe,
    is_keyframe_h265,
};
pub use convert::{
    Bgra, I420, bgra_to_i420, i420_to_bgra, i420_to_bgra_into, i420_to_nv12_into, nv12_to_bgra_into,
};
pub use flow::{DROP_KEYFRAME_COOLDOWN, KEYFRAME_RETRY, KeyframeCooldown, KeyframeGate};
pub use quality::{FRAME_RATES, KEYFRAME_INTERVAL, STANDARD_FPS, VideoQuality, VideoSize, bitrate};
