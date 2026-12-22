//! Der Server von echo: QUIC mit eigenem TLS-Provider, Kanaele, Chat,
//! Moderation, Sprache als Datagramm (SFU: der Server dekodiert nie).
//! Daten und Konfiguration liegen in den sqlar-Archiven des C#-Vorgaengers.
//!
//! Kern (echo-232), Dateien, Datenverbindung und Chatbilder (echo-235),
//! Tafeln (echo-236) und die Streams fuer Radio, Kino und Bildschirm
//! (echo-238) stehen.

mod archives;
mod boards;
mod channel_files;
mod channels;
mod client;
mod clients;
mod connection;
mod files;
mod held_images;
mod media;
mod paths;
mod rate_limit;
mod server;
mod state;
mod stores;
mod streams;
mod ticks;
mod transfer;
mod transfers;
mod vpn;

pub use connection::SERVER_VERSION;
pub use paths::ServerPaths;
pub use server::{DEFAULT_IDLE_TIMEOUT, EchoServer, Log, ServerError, ServerOptions};
pub use stores::ServerSettings;
pub use vpn::{SubnetError, VpnSubnet};
