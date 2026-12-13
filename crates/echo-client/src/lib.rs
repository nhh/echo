//! Der Client von echo als Bibliothek: der Kern ohne Oberflaeche
//! (`client`), die Ansichten auf gpui-kit (`ui`), die Verbindung (`link`)
//! und `--shot`. Die Exe in `main.rs` liest nur die Kommandozeile.

#![forbid(unsafe_code)]

pub mod channels;
pub mod chat;
pub mod chat_images;
pub mod client;
pub mod demo;
pub mod dock;
pub mod emoji;
pub mod files;
pub mod link;
pub mod min_delay;
pub mod paths;
pub mod people;
pub mod screen;
pub mod selftest;
pub mod settings;
pub mod shot;
pub mod start;
pub mod timeline;
pub mod tree;
pub mod ui;
pub mod voice;
