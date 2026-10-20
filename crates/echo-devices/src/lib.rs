//! Die Geraete von echo: Mikrofon und Lautsprecher ueber WASAPI, der Ton
//! einzelner Programme ueber Process Loopback und die Push-to-Talk-Taste.
//!
//! Das Crate rechnet nicht mit Ton; es holt Bytes vom Geraet und gibt sie
//! weiter (an `echo-media`). Alles, was sich entscheiden laesst, ohne ein
//! Geraet zu fragen (Geraetewahl, Formatabgleich, Puffergroessen,
//! Programmliste, Tastenflanken), steht in plattformfreien Funktionen und
//! ist getestet. Die Aufrufe ans Betriebssystem stehen in den Modulen `win`
//! und sind duenn. Unter Linux baut das Crate und liefert
//! `DeviceError::Unsupported`.

mod error;

pub mod audio;
pub mod hotkey;

pub use error::DeviceError;
