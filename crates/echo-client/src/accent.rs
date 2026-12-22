//! Die Akzentfarbe (echo-366): der Nutzer waehlt einen Farbton, daraus
//! entsteht der Hintergrund von Chat, Timeline und Dateien im Dunkeln.
//! Nur der Ton kommt von der Farbe; die Helligkeit liegt fest, damit Text
//! auf jeder Wahl gleich gut lesbar bleibt.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// Eine gewaehlte Farbe; in den Einstellungen steht sie als `#rrggbb`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Accent(pub [u8; 3]);

/// Der Text ist keine Farbe der Form `#rrggbb`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("#rrggbb: {0}")]
pub struct AccentError(String);

impl FromStr for Accent {
    type Err = AccentError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let error = || AccentError(text.to_owned());
        let digits = text
            .strip_prefix('#')
            .filter(|d| d.len() == 6 && d.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or_else(error)?;
        let [_, r, g, b] = u32::from_str_radix(digits, 16)
            .map_err(|_| error())?
            .to_be_bytes();
        Ok(Self([r, g, b]))
    }
}

impl TryFrom<String> for Accent {
    type Error = AccentError;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl fmt::Display for Accent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [r, g, b] = self.0;
        write!(f, "#{r:02x}{g:02x}{b:02x}")
    }
}

impl From<Accent> for String {
    fn from(accent: Accent) -> Self {
        accent.to_string()
    }
}

/// Die Schnellauswahl; die Kirschfarbe zuerst. Elf Felder fuellen eine
/// Zeile der Farbauswahl von gpui-kit genau.
pub const QUICK: [Accent; 11] = [
    Accent([0x8b, 0x1a, 0x32]),
    Accent([0xb4, 0x53, 0x2a]),
    Accent([0xa6, 0x7c, 0x16]),
    Accent([0x2f, 0x7d, 0x4f]),
    Accent([0x1f, 0x7a, 0x80]),
    Accent([0x2f, 0x62, 0xc4]),
    Accent([0x6d, 0x43, 0xb8]),
    Accent([0xa8, 0x32, 0x79]),
    Accent([0x5b, 0x64, 0x72]),
    Accent([0xb5, 0xb8, 0xbf]),
    Accent([0xf2, 0xf3, 0xf5]),
];

/// Helligkeit (CIE L*) des Hintergrunds: im Schatten, in der Mitte eines
/// Lichtflecks und dazwischen, wo nur eine Flaeche moeglich ist.
const SHADOW_LIGHTNESS: f32 = 5.5;
const PEAK_LIGHTNESS: f32 = 13.5;
const FLAT_LIGHTNESS: f32 = 10.0;
/// So weit darf ein Farbkanal ueber dem Grau gleicher Helligkeit liegen;
/// sonst wuerde Blau viel bunter als Kirsche.
const MAX_CHANNEL: f32 = 2.3;
/// Anteil der gewaehlten Farbe am Ton; der Rest kommt von `NEUTRAL`
/// (echo-370). Gegen reines Grau gemischt wuerde Kirsche braun, weil die
/// Flaechen daneben kuehl sind.
const INTENSITY: f32 = 0.55;
/// Der Hintergrund des Inhalts ohne Akzent.
pub const NEUTRAL: [u8; 3] = [0x21, 0x23, 0x28];

/// Leuchtdichte der Kanaele nach Rec. 709.
const LUMA: [f32; 3] = [0.2126, 0.7152, 0.0722];

fn to_linear(channel: u8) -> f32 {
    let c = f32::from(channel) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// sRGB von 0 bis 255, noch ohne Rundung.
fn to_srgb(linear: f32) -> f32 {
    let c = if linear <= 0.003_130_8 {
        linear * 12.92
    } else {
        1.055 * linear.powf(1.0 / 2.4) - 0.055
    };
    c * 255.0
}

/// Leuchtdichte zu einer Helligkeit L*.
fn luminance_of(lightness: f32) -> f32 {
    /// Darunter ist L* linear (24/116 hoch drei, skaliert).
    const LINEAR_BELOW: f32 = 8.0;
    if lightness <= LINEAR_BELOW {
        lightness / 903.3
    } else {
        ((lightness + 16.0) / 116.0).powi(3)
    }
}

/// Der gedaempfte Ton des Hintergrunds bei Leuchtdichte 1, in linearem RGB.
fn tint(accent: Accent) -> [f32; 3] {
    let neutral = pure_tint(Accent(NEUTRAL));
    let chosen = pure_tint(accent);
    std::array::from_fn(|i| neutral[i] + (chosen[i] - neutral[i]) * INTENSITY)
}

/// Der volle Ton der Farbe bei Leuchtdichte 1, in linearem RGB.
fn pure_tint(accent: Accent) -> [f32; 3] {
    let linear = accent.0.map(to_linear);
    let luminance: f32 = linear.iter().zip(LUMA).map(|(c, l)| c * l).sum();
    if luminance <= 0.0 {
        return [1.0; 3];
    }
    let pure = linear.map(|c| c / luminance);
    let excess = pure.iter().copied().fold(1.0, f32::max) - 1.0;
    let share = if excess > MAX_CHANNEL - 1.0 {
        (MAX_CHANNEL - 1.0) / excess
    } else {
        1.0
    };
    pure.map(|c| 1.0 + (c - 1.0) * share)
}

fn shade(tint: [f32; 3], lightness: f32) -> [f32; 3] {
    let luminance = luminance_of(lightness);
    tint.map(|c| to_srgb(c * luminance))
}

/// Eine einzelne Farbe, bis der Verlauf gerechnet ist.
#[must_use]
pub fn flat(accent: Accent) -> [u8; 3] {
    shade(tint(accent), FLAT_LIGHTNESS).map(to_byte)
}

/// Der Verlauf aus drei weichen Lichtflecken als BGRA, wie GPUI ihn
/// erwartet. Leichtes Rauschen nimmt den dunklen Stufen die Kanten.
#[must_use]
pub fn gradient(accent: Accent, width: u32, height: u32) -> Vec<u8> {
    let shades = shades(accent);
    let glows = GLOWS.map(|glow| glow.falloff(width, height));
    let mut noise = Noise::default();
    let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
    for y in 0..height as usize {
        for x in 0..width as usize {
            let light: f32 = glows.iter().map(|(cols, rows)| cols[x] * rows[y]).sum();
            let [r, g, b] = shades[shade_index(light)];
            let grain = noise.next();
            pixels.extend([
                to_byte(b + grain),
                to_byte(g + grain),
                to_byte(r + grain),
                u8::MAX,
            ]);
        }
    }
    pixels
}

/// Die Farben von Schatten bis Lichtfleck; 256 Stufen sind feiner als die
/// des Bildes, also ohne sichtbaren Sprung.
fn shades(accent: Accent) -> Vec<[f32; 3]> {
    let tint = tint(accent);
    (0..=u8::MAX)
        .map(|i| {
            let light = f32::from(i) / f32::from(u8::MAX);
            shade(
                tint,
                SHADOW_LIGHTNESS + (PEAK_LIGHTNESS - SHADOW_LIGHTNESS) * light,
            )
        })
        .collect()
}

fn shade_index(light: f32) -> usize {
    usize::from(to_byte(light * f32::from(u8::MAX)))
}

// Auf 0 bis 255 begrenzt, passt also immer.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn to_byte(channel: f32) -> u8 {
    channel.round().clamp(0.0, 255.0) as u8
}

/// Ein weicher Lichtfleck; Ort und Radius als Anteil der Flaeche.
struct Glow {
    x: f32,
    y: f32,
    /// Streuung, bezogen auf die laengere Seite.
    sigma: f32,
    strength: f32,
}

const GLOWS: [Glow; 3] = [
    Glow {
        x: 0.85,
        y: 0.1,
        sigma: 0.3,
        strength: 1.0,
    },
    Glow {
        x: 0.1,
        y: 0.8,
        sigma: 0.3,
        strength: 0.8,
    },
    Glow {
        x: 0.6,
        y: 1.0,
        sigma: 0.2,
        strength: 0.4,
    },
];

impl Glow {
    /// Die Glocke je Spalte und je Zeile; ihr Produkt ist der Fleck, das
    /// spart eine Potenz je Pixel.
    // Seiten eines Fensters sind in f32 genau.
    #[allow(clippy::cast_precision_loss)]
    fn falloff(&self, width: u32, height: u32) -> (Vec<f32>, Vec<f32>) {
        let sigma = self.sigma * width.max(height) as f32;
        let bell = |side: u32, at: f32| {
            (0..side)
                .map(|i| {
                    let distance = (i as f32 - at * side as f32) / sigma;
                    (-0.5 * distance * distance).exp()
                })
                .collect::<Vec<f32>>()
        };
        let columns = bell(width, self.x)
            .into_iter()
            .map(|v| v * self.strength)
            .collect();
        (columns, bell(height, self.y))
    }
}

/// Rauschen mit festem Startwert: derselbe Hintergrund sieht immer gleich
/// aus.
struct Noise(u32);

impl Default for Noise {
    fn default() -> Self {
        Self(0x9e37_79b9)
    }
}

impl Noise {
    /// Groesster Ausschlag in Stufen von sRGB; Dreiecksverteilung.
    const AMPLITUDE: f32 = 2.5;

    fn next(&mut self) -> f32 {
        // xorshift32
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        let [a, b, ..] = self.0.to_le_bytes();
        (f32::from(a) - f32::from(b)) / 255.0 * Self::AMPLITUDE
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    const TEXT_MUTED: [u8; 3] = [0xb5, 0xb8, 0xbf];
    /// Die hellste Flaeche mit Hinweistext: eine ausgewaehlte Zeile.
    const VEIL: f32 = 0.16;
    const AA: f32 = 4.5;

    fn luminance(rgb: [u8; 3]) -> f32 {
        rgb.map(to_linear)
            .iter()
            .zip(LUMA)
            .map(|(c, l)| c * l)
            .sum()
    }

    fn lightness(rgb: [u8; 3]) -> f32 {
        let y = luminance(rgb);
        if y <= 0.008_856 {
            y * 903.3
        } else {
            116.0 * y.cbrt() - 16.0
        }
    }

    fn pixels(accent: Accent, width: u32, height: u32) -> Vec<[u8; 3]> {
        gradient(accent, width, height)
            .as_chunks::<4>()
            .0
            .iter()
            .map(|[b, g, r, _]| [*r, *g, *b])
            .collect()
    }

    #[test]
    fn colors_read_and_write_as_hex() {
        assert_eq!("#8B1a32".parse(), Ok(QUICK[0]));
        assert_eq!(QUICK[0].to_string(), "#8b1a32");
        for bad in ["", "8b1a32", "#8b1a3", "#8b1a3g", "#+b1a32", "#8b1a32ff"] {
            assert!(bad.parse::<Accent>().is_err(), "{bad}");
        }
    }

    #[test]
    fn the_tint_survives_and_neutral_stays_neutral() {
        let [r, g, b] = flat(QUICK[0]);
        assert!(r > g + 10 && r > b + 5, "{r} {g} {b}");
        let full = shade(pure_tint(Accent(NEUTRAL)), FLAT_LIGHTNESS).map(to_byte);
        assert_eq!(flat(Accent(NEUTRAL)), full);
    }

    #[test]
    fn an_empty_area_has_no_pixels() {
        assert!(gradient(QUICK[0], 0, 0).is_empty());
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(48))]

        #[test]
        fn every_color_gives_the_same_dark_background(rgb: [u8; 3]) {
            let accent = Accent(rgb);
            let area = pixels(accent, 96, 60);
            prop_assert_eq!(area.len(), 96 * 60);
            let mean = area.iter().map(|p| lightness(*p)).sum::<f32>() / f32::from(u16::try_from(area.len()).unwrap());
            prop_assert!((8.5..=11.5).contains(&mean), "Mittel {}", mean);
            // Zwei Stufen Luft fuer das Rauschen.
            let peak = area.iter().map(|p| lightness(*p)).fold(0.0, f32::max);
            prop_assert!(peak <= PEAK_LIGHTNESS + 2.0, "Spitze {}", peak);
            prop_assert!((lightness(flat(accent)) - FLAT_LIGHTNESS).abs() < 1.0);
        }

        #[test]
        fn hints_stay_readable_on_every_color(rgb: [u8; 3]) {
            let brightest = shade(tint(Accent(rgb)), PEAK_LIGHTNESS).map(|c| {
                to_byte(c + Noise::AMPLITUDE + (255.0 - c) * VEIL)
            });
            let contrast = (luminance(TEXT_MUTED) + 0.05) / (luminance(brightest) + 0.05);
            prop_assert!(contrast >= AA, "{:?}: {}", brightest, contrast);
        }

        #[test]
        fn hex_round_trips(rgb: [u8; 3]) {
            let accent = Accent(rgb);
            prop_assert_eq!(accent.to_string().parse(), Ok(accent));
        }
    }
}
