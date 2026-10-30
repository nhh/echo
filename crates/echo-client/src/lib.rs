//! Der Client von echo als Bibliothek: Oberflaeche (`app`), Verbindung
//! (`link`), Fenster (`host`) und `--shot`. Die Exe in `main.rs` liest nur
//! die Kommandozeile und ruft [`start`].

#![forbid(unsafe_code)]

pub mod app;
pub mod demo;
pub mod host;
pub mod link;
pub mod paths;
pub mod selftest;
pub mod settings;
pub mod shot;
pub mod start;
mod units;
pub mod voice;
