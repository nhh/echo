//! Die Geraete von echo: Mikrofon und Lautsprecher ueber WASAPI, der Ton
//! einzelner Programme ueber Process Loopback, die Push-to-Talk-Taste und
//! die Bildschirmaufnahme ueber Windows Graphics Capture.
//!
//! Das Crate rechnet nicht mit Ton oder Bild; es holt Bytes vom Geraet und
//! gibt sie weiter (an `echo-media` oder an einen `FrameSink`). Alles, was
//! sich entscheiden laesst, ohne ein Geraet zu fragen (Geraetewahl,
//! Formatabgleich, Puffergroessen, Programmliste, Tastenflanken,
//! Bildtakt), steht in plattformfreien Funktionen und ist getestet. Die
//! Aufrufe ans Betriebssystem stehen in den Modulen `win` und sind duenn.
//! Unter Linux baut das Crate und liefert `DeviceError::Unsupported`.

mod error;

pub mod audio;
pub mod hotkey;
pub mod selftest;
pub mod tunnel;
pub mod video;
pub mod window;

pub use error::{DeviceError, OsContext};
