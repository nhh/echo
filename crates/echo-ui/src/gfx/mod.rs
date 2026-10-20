//! Grafik-Unterbau: eine aufgezeichnete Zeichenliste ([`DrawList`]), die
//! auf zwei Backends abgespielt wird: `vello` auf der GPU (Feature `gpu`,
//! Modul `gpu`) und `vello_cpu` ohne GPU ([`cpu`], fuer `--shot` und Tests).
//! Die Liste selbst kennt kein Backend und keinen GPU-Typ.

pub mod cpu;
mod draw_list;
#[cfg(feature = "gpu")]
pub mod gpu;
mod image;

pub use draw_list::{Brush, Cmd, DrawList, ImageBrush, PlacedGlyph, RecordShape, Shape};
pub use image::{Image, ImageError};

/// Farbe im sRGB-Raum mit geradem (nicht vormultipliziertem) Alpha.
pub type Color = peniko::Color;

/// Eine deckende Farbe aus `0xRRGGBB`.
#[must_use]
pub const fn rgb(hex: u32) -> Color {
    let [_, r, g, b] = hex.to_be_bytes();
    Color::from_rgb8(r, g, b)
}

/// Eine Farbe aus Kanaelen 0..=255.
#[must_use]
pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color {
    Color::from_rgba8(r, g, b, a)
}

/// Durchsichtig: Anfang von Uebergaengen aus dem Nichts.
pub const TRANSPARENT: Color = rgba(0, 0, 0, 0);

/// Mischt zwei Farben linear je Kanal (wie `UiContext.Lerp` in skiasilk).
#[must_use]
pub fn lerp(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    let mut c = a.components;
    for (v, w) in c.iter_mut().zip(b.components) {
        *v += (w - *v) * t;
    }
    Color::new(c)
}

/// Dieselbe Farbe mit Alpha 0..=255 (wie `WithAlpha`).
#[must_use]
pub fn with_alpha(c: Color, alpha: u8) -> Color {
    c.with_alpha(f32::from(alpha) / 255.0)
}

/// Multipliziert die Deckkraft einer Farbe (Ein- und Ausblenden).
#[must_use]
pub fn fade(c: Color, opacity: f32) -> Color {
    if opacity >= 1.0 {
        c
    } else {
        c.multiply_alpha(opacity.max(0.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_mix_and_fade() {
        assert_eq!(rgb(0x0F_6CBD), Color::from_rgb8(0x0F, 0x6C, 0xBD));
        let mid = lerp(rgb(0x00_0000), rgb(0xFF_FFFF), 0.5);
        assert!((mid.components[0] - 0.5).abs() < 1e-6);
        assert_eq!(lerp(rgb(0x10_2030), rgb(0xFF_FFFF), 2.0), rgb(0xFF_FFFF));
        assert!((with_alpha(rgb(0xFF_0000), 51).components[3] - 0.2).abs() < 1e-6);
        assert!((fade(rgb(0xFF_0000), 0.5).components[3] - 0.5).abs() < 1e-6);
        assert_eq!(fade(rgb(0xFF_0000), 1.0), rgb(0xFF_0000));
        assert!(fade(rgb(0xFF_0000), -1.0).components[3].abs() < 1e-6);
    }
}
