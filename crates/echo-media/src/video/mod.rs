//! Bild fuer "Bildschirm teilen" (echo-264), ohne Geraet: BGRA vom
//! Bildschirm wird auf die Stufe verkleinert, nach I420 gewandelt und mit
//! rusty_h264 (Constrained Baseline, echo-234) kodiert; beim Zuschauer
//! zurueck nach BGRA fuer die Oberflaeche.

mod codec;
mod convert;
mod quality;

pub use codec::{
    DecodedPicture, EncodedPicture, VideoDecoder, VideoEncoder, VideoError, is_keyframe,
};
pub use convert::{Bgra, I420, bgra_to_i420, i420_to_bgra};
pub use quality::{FRAME_RATES, KEYFRAME_INTERVAL, STANDARD_FPS, VideoQuality, VideoSize, bitrate};
