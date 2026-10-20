//! Die festen Tabellen aus ATSC A/52:2018, Abschnitt 5 und 7. `LOG_ADD`,
//! `HEARING_THRESHOLD` und `BIT_ALLOCATION_POINTER` sind per Skript aus den
//! Tabellen des C#-Vorgaengers gezogen (dort per Skript aus dem Text der
//! Norm) und nicht abgetippt; `BAND_OF` wird aus der Bandaufteilung
//! errechnet, das Fenster aus seiner Formel.

use crate::codec::index_f64;
use std::sync::LazyLock;

pub(crate) const SYNC_WORD: u16 = 0x0B77;
pub(crate) const BLOCKS: usize = 6;
pub(crate) const BLOCK_SAMPLES: usize = 256;
pub(crate) const MAX_FULL_CHANNELS: usize = 5;

/// Koeffizienten je Block und Kanal.
pub(crate) const BINS: usize = 256;

/// Die Kopplung beginnt fruehestens bei Koeffizient 37 und rechnet in
/// Unterbaendern zu je 12 (Tabelle 7.24).
pub(crate) const COUPLING_FIRST_BIN: usize = 37;
pub(crate) const COUPLING_SUBBAND_BINS: usize = 12;

/// Tabelle 5.6: fscod 0..2; 3 ist reserviert.
pub(crate) const SAMPLE_RATES: [u32; 3] = [48000, 44100, 32000];

/// Tabelle 5.18, Nennbitrate in kbit/s je frmsizecod / 2.
pub(crate) const BIT_RATES: [u32; 19] = [
    32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 448, 512, 576, 640,
];

/// Tabelle 5.8: Vollbandkanaele je acmod; acmod 0 ist 1+1 (zweimal Mono).
pub(crate) const FULL_CHANNELS: [usize; 8] = [2, 1, 2, 3, 3, 4, 4, 5];

/// Tabellen 7.6 bis 7.11.
pub(crate) const SLOW_DECAY: [i32; 4] = [0x0f, 0x11, 0x13, 0x15];
pub(crate) const FAST_DECAY: [i32; 4] = [0x3f, 0x53, 0x67, 0x7b];
pub(crate) const SLOW_GAIN: [i32; 4] = [0x540, 0x4d8, 0x478, 0x410];
pub(crate) const DB_PER_BIT: [i32; 4] = [0x000, 0x700, 0x900, 0xb00];

/// Der letzte Wert ist 0xf800 als 16-Bit-Zweierkomplement (-2048): kein Boden.
pub(crate) const FLOOR: [i32; 8] = [0x2f0, 0x2b0, 0x270, 0x230, 0x1f0, 0x170, 0x0f0, -2048];
pub(crate) const FAST_GAIN: [i32; 8] = [0x080, 0x100, 0x180, 0x200, 0x280, 0x300, 0x380, 0x400];

/// Tabelle 7.12: erster Koeffizient und Breite der 50 Baender.
pub(crate) const BAND_START: [usize; 50] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25,
    26, 27, 28, 31, 34, 37, 40, 43, 46, 49, 55, 61, 67, 73, 79, 85, 97, 109, 121, 133, 157, 181,
    205, 229,
];

pub(crate) const BAND_SIZE: [usize; 50] = [
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 3, 3, 3, 3,
    3, 3, 3, 6, 6, 6, 6, 6, 6, 12, 12, 12, 12, 24, 24, 24, 24, 24,
];

/// Tabelle 7.13: zu welchem Band ein Koeffizient gehoert.
pub(crate) const BAND_OF: [usize; BINS] = make_band_of();

/// Tabelle 7.14.
pub(crate) const LOG_ADD: [i32; 256] = [
    0x0040, 0x003f, 0x003e, 0x003d, 0x003c, 0x003b, 0x003a, 0x0039, 0x0038, 0x0037, 0x0036, 0x0035,
    0x0034, 0x0034, 0x0033, 0x0032, 0x0031, 0x0030, 0x002f, 0x002f, 0x002e, 0x002d, 0x002c, 0x002c,
    0x002b, 0x002a, 0x0029, 0x0029, 0x0028, 0x0027, 0x0026, 0x0026, 0x0025, 0x0024, 0x0024, 0x0023,
    0x0023, 0x0022, 0x0021, 0x0021, 0x0020, 0x0020, 0x001f, 0x001e, 0x001e, 0x001d, 0x001d, 0x001c,
    0x001c, 0x001b, 0x001b, 0x001a, 0x001a, 0x0019, 0x0019, 0x0018, 0x0018, 0x0017, 0x0017, 0x0016,
    0x0016, 0x0015, 0x0015, 0x0015, 0x0014, 0x0014, 0x0013, 0x0013, 0x0013, 0x0012, 0x0012, 0x0012,
    0x0011, 0x0011, 0x0011, 0x0010, 0x0010, 0x0010, 0x000f, 0x000f, 0x000f, 0x000e, 0x000e, 0x000e,
    0x000d, 0x000d, 0x000d, 0x000d, 0x000c, 0x000c, 0x000c, 0x000c, 0x000b, 0x000b, 0x000b, 0x000b,
    0x000a, 0x000a, 0x000a, 0x000a, 0x000a, 0x0009, 0x0009, 0x0009, 0x0009, 0x0009, 0x0008, 0x0008,
    0x0008, 0x0008, 0x0008, 0x0008, 0x0007, 0x0007, 0x0007, 0x0007, 0x0007, 0x0007, 0x0006, 0x0006,
    0x0006, 0x0006, 0x0006, 0x0006, 0x0006, 0x0006, 0x0005, 0x0005, 0x0005, 0x0005, 0x0005, 0x0005,
    0x0005, 0x0005, 0x0004, 0x0004, 0x0004, 0x0004, 0x0004, 0x0004, 0x0004, 0x0004, 0x0004, 0x0004,
    0x0004, 0x0003, 0x0003, 0x0003, 0x0003, 0x0003, 0x0003, 0x0003, 0x0003, 0x0003, 0x0003, 0x0003,
    0x0003, 0x0003, 0x0003, 0x0002, 0x0002, 0x0002, 0x0002, 0x0002, 0x0002, 0x0002, 0x0002, 0x0002,
    0x0002, 0x0002, 0x0002, 0x0002, 0x0002, 0x0002, 0x0002, 0x0002, 0x0002, 0x0002, 0x0001, 0x0001,
    0x0001, 0x0001, 0x0001, 0x0001, 0x0001, 0x0001, 0x0001, 0x0001, 0x0001, 0x0001, 0x0001, 0x0001,
    0x0001, 0x0001, 0x0001, 0x0001, 0x0001, 0x0001, 0x0001, 0x0001, 0x0001, 0x0001, 0x0001, 0x0001,
    0x0001, 0x0001, 0x0001, 0x0001, 0x0001, 0x0001, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000,
    0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000,
    0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000,
    0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000,
    0x0000, 0x0000, 0x0000, 0x0000,
];

/// Tabelle 7.15, je fscod.
pub(crate) const HEARING_THRESHOLD: [[i32; 50]; 3] = [
    [
        0x04d0, 0x04d0, 0x0440, 0x0400, 0x03e0, 0x03c0, 0x03b0, 0x03b0, 0x03a0, 0x03a0, 0x03a0,
        0x03a0, 0x03a0, 0x0390, 0x0390, 0x0390, 0x0380, 0x0380, 0x0370, 0x0370, 0x0360, 0x0360,
        0x0350, 0x0350, 0x0340, 0x0340, 0x0330, 0x0320, 0x0310, 0x0300, 0x02f0, 0x02f0, 0x02f0,
        0x02f0, 0x0300, 0x0310, 0x0340, 0x0390, 0x03e0, 0x0420, 0x0460, 0x0490, 0x04a0, 0x0460,
        0x0440, 0x0440, 0x0520, 0x0800, 0x0840, 0x0840,
    ],
    [
        0x04f0, 0x04f0, 0x0460, 0x0410, 0x03e0, 0x03d0, 0x03c0, 0x03b0, 0x03b0, 0x03a0, 0x03a0,
        0x03a0, 0x03a0, 0x03a0, 0x0390, 0x0390, 0x0390, 0x0380, 0x0380, 0x0380, 0x0370, 0x0370,
        0x0360, 0x0360, 0x0350, 0x0350, 0x0340, 0x0340, 0x0320, 0x0310, 0x0300, 0x02f0, 0x02f0,
        0x02f0, 0x02f0, 0x0300, 0x0320, 0x0350, 0x0390, 0x03e0, 0x0420, 0x0450, 0x04a0, 0x0490,
        0x0460, 0x0440, 0x0480, 0x0630, 0x0840, 0x0840,
    ],
    [
        0x0580, 0x0580, 0x04b0, 0x0450, 0x0420, 0x03f0, 0x03e0, 0x03d0, 0x03c0, 0x03b0, 0x03b0,
        0x03b0, 0x03a0, 0x03a0, 0x03a0, 0x03a0, 0x03a0, 0x03a0, 0x03a0, 0x03a0, 0x0390, 0x0390,
        0x0390, 0x0390, 0x0380, 0x0380, 0x0380, 0x0370, 0x0360, 0x0350, 0x0340, 0x0330, 0x0320,
        0x0310, 0x0300, 0x02f0, 0x02f0, 0x02f0, 0x0300, 0x0310, 0x0330, 0x0350, 0x03c0, 0x0410,
        0x0470, 0x04a0, 0x0460, 0x0440, 0x0450, 0x04e0,
    ],
];

/// Tabelle 7.16.
pub(crate) const BIT_ALLOCATION_POINTER: [u8; 64] = [
    0, 1, 1, 1, 1, 1, 2, 2, 3, 3, 3, 4, 4, 5, 5, 6, 6, 6, 6, 7, 7, 7, 7, 8, 8, 8, 8, 9, 9, 9, 9,
    10, 10, 10, 10, 11, 11, 11, 11, 12, 12, 12, 12, 13, 13, 13, 13, 14, 14, 14, 14, 14, 14, 14, 14,
    15, 15, 15, 15, 15, 15, 15, 15, 15,
];

/// Tabelle 7.18: Bits der unsymmetrisch quantisierten Mantissen, bap 6 bis 15.
pub(crate) const ASYMMETRIC_BITS: [u32; 16] = [0, 0, 0, 0, 0, 0, 5, 6, 7, 8, 9, 10, 11, 12, 14, 16];

/// Grenzen der Rematrix-Baender (Tabellen 7.25 bis 7.28); das letzte endet
/// bei 253 oder dort, wo die Kopplung beginnt.
pub(crate) const REMATRIX_BANDS: [usize; 5] = [13, 25, 37, 61, 253];

/// Tabelle 7.33, das Kaiser-Bessel-abgeleitete Fenster mit alpha = 5.
/// Errechnet stimmt es auf 5e-6 mit den gedruckten Werten ueberein.
pub(crate) static WINDOW: LazyLock<[f32; 256]> = LazyLock::new(make_window);

/// Die Wortzahl (16 Bit) eines Rahmens, Tabelle 5.18. Bei 44,1 kHz
/// fuellt das niedrigste Bit von frmsizecod auf. `frmsizecod` muss unter
/// 38 liegen.
pub(crate) fn frame_words(fscod: usize, frmsizecod: usize) -> usize {
    let kbps = BIT_RATES[frmsizecod >> 1] as usize;
    match fscod {
        0 => kbps * 2,
        1 => (kbps * 2 * 48000 / 44100) + (frmsizecod & 1),
        _ => kbps * 3,
    }
}

const fn make_band_of() -> [usize; BINS] {
    let mut bands = [0; BINS];
    let mut band = 0;
    while band < BAND_START.len() {
        let mut bin = BAND_START[band];
        while bin < BAND_START[band] + BAND_SIZE[band] {
            bands[bin] = band;
            bin += 1;
        }
        band += 1;
    }
    bands
}

/// Gerechnet wie im C#-Vorgaenger in `f64` und erst am Ende zu `f32`, damit
/// das Fenster bitgleich ist.
#[allow(clippy::cast_possible_truncation)]
fn make_window() -> [f32; 256] {
    const ALPHA: f64 = 5.0;
    const N: usize = 256;
    let mut kernel = [0.0f64; N + 1];
    for (k, value) in kernel.iter_mut().enumerate() {
        let r = (2.0 * index_f64(k) / index_f64(N)) - 1.0;
        *value = bessel_i0(std::f64::consts::PI * ALPHA * (1.0 - (r * r)).sqrt());
    }

    let total: f64 = kernel.iter().sum();
    let mut window = [0.0f32; N];
    let mut sum = 0.0;
    for (k, value) in window.iter_mut().enumerate() {
        sum += kernel[k];
        *value = (sum / total).sqrt() as f32;
    }
    window
}

/// Modifizierte Besselfunktion erster Art, Ordnung 0, als Reihe.
fn bessel_i0(x: f64) -> f64 {
    let mut sum = 1.0;
    let mut term = 1.0;
    for k in 1..50 {
        let k = f64::from(k);
        term *= x / 2.0 / k * (x / 2.0 / k);
        sum += term;
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_bin_has_its_band() {
        assert_eq!(BAND_OF[0], 0);
        assert_eq!(BAND_OF[28], 28);
        assert_eq!(BAND_OF[30], 28);
        assert_eq!(BAND_OF[252], 49);
    }

    #[test]
    fn the_window_reconstructs_perfectly() {
        // Princen-Bradley: zwei ueberlappende Haelften ergeben zusammen 1.
        for k in 0..128 {
            let power = WINDOW[k] * WINDOW[k] + WINDOW[255 - k] * WINDOW[255 - k];
            assert!((power - 1.0).abs() < 1e-6, "{k}: {power}");
        }
        assert!(WINDOW.windows(2).all(|w| w[0] <= w[1]));
    }

    #[test]
    fn frame_sizes_follow_table_5_18() {
        assert_eq!(frame_words(0, 0), 64);
        assert_eq!(frame_words(1, 1), 70);
        assert_eq!(frame_words(2, 37), 1920);
    }
}
