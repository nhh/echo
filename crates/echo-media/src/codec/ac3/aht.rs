//! Die Adaptive Hybrid Transform aus E-AC-3 (A/52 Anhang E, Abschnitt 3.4).

use super::eac3_tables::{
    FIRST_SCALAR_POINTER, HIGH_EFFICIENCY_BITS, REMAP_GAIN_FOUR_A, REMAP_GAIN_FOUR_NEGATIVE_B,
    REMAP_GAIN_ONE, REMAP_GAIN_TWO_A, REMAP_GAIN_TWO_NEGATIVE_B, VECTORS,
};
use super::tables::BINS;
use crate::codec::bits::BitReader;
use crate::codec::{index_f64, small_f32};
use std::sync::LazyLock;

/// Werte je Koeffizient: einer je Block eines Rahmens.
pub(crate) const VALUES: usize = 6;

const GAQ_NONE: u32 = 0;
const GAQ_THREE: u32 = 3;

/// GAQ gilt bei den Modi 1 bis hebap 11, sonst bis hebap 16.
const SMALL_GAQ_END: u8 = 12;
const LARGE_GAQ_END: u8 = 17;

/// Der groesste Code einer Dreiergruppe von Verstaerkungen (3^3 - 1).
const MAX_GAIN_GROUP: u32 = 26;

/// Die Bruchzahlen der Tabellen haben 15 Nachkommabits.
const FRACTION: f32 = 32768.0;

/// Die inverse DCT ueber die sechs Bloecke als Matrix.
static INVERSE_DCT: LazyLock<[[f32; VALUES]; VALUES]> = LazyLock::new(make_inverse_dct);

/// Ein Kanal, dessen Exponenten fuer alle sechs Bloecke gelten, schickt je
/// Koeffizient sechs Werte auf einmal, als DCT ueber die Bloecke. Kleine
/// Bitzahlen sind Vektoren aus einem Codebuch (VQ), groessere einzelne Werte
/// mit Verstaerkung (GAQ).
///
/// Liest die Werte aller sechs Bloecke fuer `[start, end)` nach
/// `target[bin * 6 + block]`, noch ohne Exponent. Werte aus einem kaputten
/// Rahmen bleiben in ihren Grenzen; ob der Rahmen taugt, sagt danach
/// `BitReader::overrun` oder die Pruefsumme davor.
pub(crate) fn read(
    bits: &mut BitReader,
    hebap: &[u8; BINS],
    start: usize,
    end: usize,
    target: &mut [f32],
) {
    let mode = bits.read(2);
    let gaq_end = if mode < 2 {
        SMALL_GAQ_END
    } else {
        LARGE_GAQ_END
    };
    let mut gains = [0u32; BINS + 2];
    let gain_count = read_gains(bits, hebap, start, end, mode, gaq_end, &mut gains);
    let mut gain = 0;
    let mut values = [0.0f32; VALUES];
    let end = end.min(BINS);
    for (bin, &pointer) in hebap.iter().enumerate().take(end).skip(start) {
        if pointer == 0 {
            values = [0.0; VALUES];
        } else if pointer < FIRST_SCALAR_POINTER {
            let index = bits.read_index(HIGH_EFFICIENCY_BITS[usize::from(pointer)]);
            let vector = VECTORS[usize::from(pointer) - 1];
            for (j, value) in values.iter_mut().enumerate() {
                *value = f32::from(vector.get(index * VALUES + j).copied().unwrap_or(0)) / FRACTION;
            }
        } else {
            let log_gain = if mode != GAQ_NONE && pointer < gaq_end && gain < gain_count {
                gain += 1;
                gains[gain - 1]
            } else {
                0
            };
            for value in &mut values {
                *value = scalar(bits, pointer, log_gain);
            }
        }

        if let Some(out) = target.get_mut(bin * VALUES..(bin + 1) * VALUES) {
            idct(&values, out);
        }
    }
}

/// Die Verstaerkungen der GAQ-Koeffizienten: je ein Bit (Gk 1 oder 2 bzw.
/// 1 oder 4) oder drei zu drei Stufen in fuenf Bits. Gespeichert als
/// log2(Gk).
fn read_gains(
    bits: &mut BitReader,
    hebap: &[u8; BINS],
    start: usize,
    end: usize,
    mode: u32,
    gaq_end: u8,
    gains: &mut [u32; BINS + 2],
) -> usize {
    if mode == GAQ_NONE {
        return 0;
    }

    let mut count = 0;
    let mut in_group = GAQ_THREE - 1;
    for &pointer in &hebap[start.min(BINS)..end.min(BINS)] {
        if !(FIRST_SCALAR_POINTER..gaq_end).contains(&pointer) {
            continue;
        }

        if mode == GAQ_THREE {
            in_group += 1;
            if in_group == GAQ_THREE {
                let code = bits.read(5).min(MAX_GAIN_GROUP);
                gains[count] = code / 9;
                gains[count + 1] = code % 9 / 3;
                gains[count + 2] = code % 3;
                count += 3;
                in_group = 0;
            }
        } else {
            gains[count] = if bits.read_flag() { mode } else { 0 };
            count += 1;
        }
    }

    count
}

/// Ein GAQ-Wert (Tabellen E3.5 und E3.6). Mit Verstaerkung ist der
/// kleinste Code ein Zeichen fuer einen grossen Wert, der dahinter folgt.
/// `pointer` liegt in 8..=19, `log_gain` in 0..=2.
fn scalar(bits: &mut BitReader, pointer: u8, log_gain: u32) -> f32 {
    let row = usize::from(pointer - FIRST_SCALAR_POINTER);
    let width = HIGH_EFFICIENCY_BITS[usize::from(pointer)];
    let small_width = width - log_gain;
    let code = bits.read_signed(small_width);
    if log_gain > 0 && code == -(1 << (small_width - 1)) {
        let large_width = width - (2 - log_gain);
        let x = small_f32(bits.read_signed(large_width)) / small_f32(1 << (large_width - 1));
        let (remap_a, remap_b) = if log_gain == 1 {
            (&REMAP_GAIN_TWO_A, &REMAP_GAIN_TWO_NEGATIVE_B)
        } else {
            (&REMAP_GAIN_FOUR_A, &REMAP_GAIN_FOUR_NEGATIVE_B)
        };
        let a = small_f32(remap_a[row]) / FRACTION;
        let b = if x >= 0.0 {
            1.0 / small_f32(1 << log_gain)
        } else {
            small_f32(remap_b[row]) / FRACTION
        };
        return x + (a * x) + b;
    }

    let mut value = small_f32(code) / small_f32(1 << (width - 1));
    if log_gain == 0 {
        // Ohne Verstaerkung wird der symmetrische Quantisierer entzerrt.
        value += small_f32(REMAP_GAIN_ONE[row]) / FRACTION * value;
    }

    value
}

/// Abschnitt 3.4.5: C(m) = sqrt(2) * Summe R(j) X(j) cos(pi j (2m+1) / 12),
/// R(0) = 1/sqrt(2), sonst 1.
fn idct(x: &[f32; VALUES], c: &mut [f32]) {
    let table = &*INVERSE_DCT;
    for (m, out) in c.iter_mut().enumerate() {
        let mut sum = 0.0f32;
        for j in 0..VALUES {
            sum += table[m][j] * x[j];
        }
        *out = sum;
    }
}

/// In `f64` wie im C#-Vorgaenger, erst am Ende zu `f32`.
#[allow(clippy::cast_possible_truncation)]
fn make_inverse_dct() -> [[f32; VALUES]; VALUES] {
    let sqrt2 = 2.0f64.sqrt();
    let mut table = [[0.0; VALUES]; VALUES];
    for (m, row) in table.iter_mut().enumerate() {
        for (j, value) in row.iter_mut().enumerate() {
            let r = if j == 0 { 1.0 / sqrt2 } else { 1.0 };
            let (j, m) = (index_f64(j), index_f64(m));
            *value =
                (sqrt2 * r * (std::f64::consts::PI * j * ((2.0 * m) + 1.0) / 12.0).cos()) as f32;
        }
    }
    table
}

#[cfg(test)]
// Tests vergleichen bitgenau und rechnen Testsignale aus Indizes.
#[allow(
    clippy::float_cmp,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation
)]
mod tests {
    use super::*;

    #[test]
    fn the_inverse_dct_is_orthonormal() {
        let table = &*INVERSE_DCT;
        for a in 0..VALUES {
            for b in 0..VALUES {
                let dot: f32 = (0..VALUES).map(|m| table[m][a] * table[m][b]).sum();
                let expected = if a == b { VALUES as f32 } else { 0.0 };
                assert!((dot - expected).abs() < 1e-5, "{a} {b}: {dot}");
            }
        }
    }

    #[test]
    fn vectors_gains_and_scalars_are_read() {
        // hebap 1 (Vektor, 2 Bit), 8 (skalar, 3 Bit), 0 (nichts) und 19 (16 Bit).
        let mut hebap = [0u8; BINS];
        hebap[0] = 1;
        hebap[1] = 8;
        hebap[3] = 19;
        let mut bits = BitReader::default();
        // Modus 1: ein Bit Verstaerkung fuer hebap 8, dann Vektor 3, sechs
        // Werte zu 2 Bit (Verstaerkung 2) und sechs zu 16 Bit.
        bits.reset(&[
            0b0111_1010,
            0b1010_1010,
            0x80,
            0,
            0x40,
            0,
            0x40,
            0,
            0x40,
            0,
            0x40,
            0,
            0x40,
            0,
            0x40,
            0,
        ]);
        let mut target = [0.0f32; BINS * VALUES];
        read(&mut bits, &hebap, 0, 4, &mut target);
        assert!(target[..6].iter().any(|&v| v != 0.0));
        assert!(target[12..18].iter().all(|&v| v == 0.0));
        assert!(!bits.overrun());
    }

    #[test]
    fn a_large_value_follows_its_escape_code() {
        let mut bits = BitReader::default();
        // hebap 8 hat 3 Bit; mit log2(Gk) = 1 kommen 2 Bit, 0b10 ist das
        // Zeichen, dahinter 2 Bit (3 - (2 - 1)) fuer den grossen Wert.
        bits.reset(&[0b1001_0000]);
        let value = scalar(&mut bits, 8, 1);
        assert!(value > 0.0);
        bits.reset(&[0b1011_0000]);
        assert!(scalar(&mut bits, 8, 1) < 0.0);
        bits.reset(&[0b1000_0000]);
        assert!(scalar(&mut bits, 8, 2) >= 0.0);
    }

    #[test]
    fn three_gains_share_five_bits() {
        let mut hebap = [0u8; BINS];
        hebap[..4].fill(10);
        let mut bits = BitReader::default();
        bits.reset(&[0xff, 0xff]);
        let mut gains = [0u32; BINS + 2];
        let count = read_gains(&mut bits, &hebap, 0, 4, 3, LARGE_GAQ_END, &mut gains);
        assert_eq!(count, 6);
        assert_eq!(&gains[..3], &[2, 2, 2]);
    }
}
