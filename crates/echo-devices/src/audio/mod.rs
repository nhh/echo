//! Ton vom und zum Geraet ueber WASAPI im Shared Mode, ereignisgesteuert,
//! je Strom ein eigener Thread mit MMCSS-Prioritaet:
//!
//! ```text
//! Mikrofon  -> CaptureStream  -> CaptureSink (VoiceCapture -> CapturePipeline)
//! Lautsprecher <- RenderStream <- RenderSource (PlaybackPipeline)
//! Programm  -> LoopbackCapture -> 20-ms-Frames 48 kHz stereo
//! ```
//!
//! Die Threads allokieren nach dem Anlaufen nicht und nehmen keinen Lock
//! (CLAUDE.md 4); was sie melden, geht ueber Rueckrufe, die der Aufrufer
//! in einen Kanal legt.

mod devices;
mod format;
mod frames;
mod loopback;
mod programs;
mod sinks;
mod timing;

#[cfg(not(windows))]
mod unsupported;
#[cfg(windows)]
mod win;

pub use devices::{
    AudioDevice, DeviceEvent, Direction, OpenedDevice, choose_device, should_reopen,
};
pub use format::{MixFormat, Negotiated, negotiate};
pub use frames::FrameCollector;
pub use loopback::{LoopbackTarget, loopback_params};
pub use programs::{AudioProgram, SessionInfo, collect_programs, session_name};
pub use sinks::{CaptureSink, RenderSource, VoiceCapture};
pub use timing::{
    CAPTURE_BUFFER, LOOPBACK_BUFFER, RENDER_LATENCY, WAKE_UP, frames_in, scratch_bytes,
    to_hundred_ns,
};

#[cfg(not(windows))]
pub use unsupported::{
    CaptureStream, DeviceWatcher, LoopbackCapture, RenderStream, list_devices, list_programs,
};
#[cfg(windows)]
pub use win::{
    CaptureStream, DeviceWatcher, LoopbackCapture, RenderStream, list_devices, list_programs,
};
