//! Bildschirmaufnahme ueber Windows Graphics Capture (`windows-capture`):
//! ein Bildschirm oder ein einzelnes Fenster, auf Wunsch mit Mauszeiger.
//! Heraus kommen BGRA-Bilder ohne Zeilenpolster an einen `FrameSink`; ein
//! Codec ist hier nicht.
//!
//! Anders als der Vorgaenger (DXGI Desktop Duplication, echo-69) kann
//! Graphics Capture auch einzelne Fenster und den Mauszeiger; die
//! WinRT-Projektion kostet in Rust keine 20 MB.

mod decode;
mod encode;
mod frame;
mod gpu;
mod pacing;
mod sources;

#[cfg(not(windows))]
mod unsupported;
#[cfg(windows)]
mod win;

pub use decode::{DecoderBackend, HardwareVideoDecoder, ScreenDecoder};
pub use encode::{EncodedChunk, EncoderBackend, HardwareVideoEncoder, ScreenEncoder};
pub use frame::{BYTES_PER_PIXEL, BgraFrame, FrameSink, pack_rows};
pub use gpu::{
    hardware_h264_available, hardware_h264_decode_available, hardware_h265_available,
    hardware_h265_decode_available,
};
pub use pacing::{FramePacer, ticks_to_duration};
pub use sources::{
    CaptureOptions, MonitorInfo, Rect, ScreenSource, WindowInfo, capturable_windows, find_monitor,
    screen_label,
};

#[cfg(not(windows))]
pub use unsupported::{ScreenCapture, list_monitors, list_windows};
#[cfg(windows)]
pub use win::{ScreenCapture, list_monitors, list_windows};
