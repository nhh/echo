//! Die Oberflaeche des echo-Clients ohne Fenster: eine Zeichenliste mit
//! zwei Backends (vello auf der GPU, vello_cpu ohne GPU), Text mit
//! harfrust und skrifa, Fluent-2-Tokens in Hell und Dunkel, Symbole als
//! Pfade und Immediate-Mode-Widgets.
//!
//! Kennt weder Fenster noch Netzwerk: den Host (winit, wgpu-Oberflaeche)
//! besitzt `echo-client`, der je Frame Eingabe als [`input::InputState`]
//! hereinreicht und die [`gfx::DrawList`] danach abspielt.

#![forbid(unsafe_code)]

pub mod gallery;
pub mod gfx;
pub mod icons;
pub mod input;
pub mod layout;
pub mod text;
pub mod tokens;
mod ui;
mod units;
pub mod widgets;

pub use ui::{Align, Id, Ui, contains, ease};
