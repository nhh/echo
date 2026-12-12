//! Ton vom und zum Geraet: Mikrofon und Lautsprecher ueber cpal auf allen
//! Plattformen, der Ton eines Programms ueber Process Loopback (nur
//! Windows). Je Strom ein eigener Thread:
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

mod cpal;
mod devices;
mod frames;
mod loopback;
mod programs;
mod sinks;
mod timing;
mod worker;

#[cfg(not(windows))]
mod unsupported;
#[cfg(windows)]
mod win;

pub use devices::{
    AudioDevice, DeviceEvent, Direction, OpenedDevice, choose_device, should_reopen,
};
pub use frames::FrameCollector;
pub use loopback::{LoopbackTarget, loopback_params};
pub use programs::{AudioProgram, SessionInfo, collect_programs, session_name};
pub use sinks::{CaptureSink, RenderSource, VoiceCapture};
pub use timing::{LOOPBACK_BUFFER, WAKE_UP, frames_in, to_hundred_ns};

pub use cpal::{CaptureStream, DeviceWatcher, RenderStream, list_devices};
#[cfg(not(windows))]
pub use unsupported::{LoopbackCapture, list_programs};
#[cfg(windows)]
pub use win::{LoopbackCapture, list_programs};
