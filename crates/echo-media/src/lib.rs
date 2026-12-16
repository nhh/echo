//! Ton und Bild fuer echo, ohne ein Geraet anzufassen: Sprache (Codec,
//! Jitter-Puffer, Mischer, Sprachaktivierung), Decoder fuer Filmton, Filmdateien
//! und Video im Netz. Geraete (WASAPI, Bildschirmaufnahme) liegen nicht hier;
//! dieses Crate rechnet nur mit Samples und Bildern, die man ihm gibt.

pub mod cinema;
pub mod codec;
pub mod dsp;
mod speaker;
pub mod video;
pub mod voice;

pub use speaker::Speaker;
