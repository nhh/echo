//! Die inverse Transformation aus A/52, Abschnitt 7.9.4.

use super::tables::WINDOW;
use crate::codec::index_f64;
use std::f64::consts::PI;

const N: usize = 512;
const HALF: usize = N / 2;
const QUARTER: usize = N / 4;
const EIGHTH: usize = N / 8;

/// 256 Koeffizienten werden zu 256 neuen Abtastwerten, entweder als eine
/// lange IMDCT (512) oder als zwei kurze (256) bei einem Einschwingvorgang
/// (blksw).
///
/// Gerechnet wird wie in der Norm: vor und nach einer komplexen IFFT mit
/// N/4 bzw. N/8 Punkten drehen, fenstern, mit der zweiten Haelfte des
/// vorigen Blocks ueberlappen. Die IFFT selbst ist eine gewoehnliche
/// Radix-2-FFT statt der doppelten Summe, die die Norm zur Erklaerung
/// hinschreibt. Reihenfolge und Genauigkeit jeder Rechnung folgen dem
/// C#-Vorgaenger, damit die Ausgabe bitgleich ist.
#[derive(Debug)]
pub(crate) struct Ac3Transform {
    cos1: [f32; QUARTER],
    sin1: [f32; QUARTER],
    cos2: [f32; EIGHTH],
    sin2: [f32; EIGHTH],
    long: Fft,
    short: Fft,
    re: [f32; QUARTER],
    im: [f32; QUARTER],
    re2: [f32; EIGHTH],
    im2: [f32; EIGHTH],
    x: [f32; N],
}

impl Default for Ac3Transform {
    fn default() -> Self {
        Self::new()
    }
}

/// Die Drehfaktoren `-cos` und `-sin` von 2 pi (8k + 1) / `denominator`.
#[allow(clippy::cast_possible_truncation)]
fn rotation<const LEN: usize>(denominator: f64) -> ([f32; LEN], [f32; LEN]) {
    let mut cos = [0.0; LEN];
    let mut sin = [0.0; LEN];
    for (k, (c, s)) in cos.iter_mut().zip(sin.iter_mut()).enumerate() {
        let angle = 2.0 * PI * index_f64(8 * k + 1) / denominator;
        *c = -angle.cos() as f32;
        *s = -angle.sin() as f32;
    }
    (cos, sin)
}

impl Ac3Transform {
    pub(crate) fn new() -> Self {
        let n = index_f64(N);
        let (cos1, sin1) = rotation::<QUARTER>(8.0 * n);
        let (cos2, sin2) = rotation::<EIGHTH>(4.0 * n);
        Self {
            cos1,
            sin1,
            cos2,
            sin2,
            long: Fft::new(QUARTER),
            short: Fft::new(EIGHTH),
            re: [0.0; QUARTER],
            im: [0.0; QUARTER],
            re2: [0.0; EIGHTH],
            im2: [0.0; EIGHTH],
            x: [0.0; N],
        }
    }

    /// Rechnet einen Block um: `coefficients` (256) hinein, 256 Abtastwerte
    /// nach `output`. `delay` (256) haelt die zweite Haelfte fuer den
    /// naechsten Block und gehoert dem Kanal.
    pub(crate) fn inverse(
        &mut self,
        coefficients: &[f32; HALF],
        short_blocks: bool,
        delay: &mut [f32; HALF],
        output: &mut [f32; HALF],
    ) {
        if short_blocks {
            self.short(coefficients);
        } else {
            self.long(coefficients);
        }

        for n in 0..HALF {
            output[n] = 2.0 * (self.x[n] + delay[n]);
            delay[n] = self.x[HALF + n];
        }
    }

    /// Abschnitt 7.9.4.1, Schritte 2 bis 5.
    fn long(&mut self, x: &[f32; HALF]) {
        let (cos, sin) = (&self.cos1, &self.sin1);
        for k in 0..QUARTER {
            let a = x[HALF - (2 * k) - 1];
            let b = x[2 * k];
            self.re[k] = (a * cos[k]) - (b * sin[k]);
            self.im[k] = (b * cos[k]) + (a * sin[k]);
        }

        self.long.inverse(&mut self.re, &mut self.im);
        for n in 0..QUARTER {
            let zr = self.re[n];
            let zi = self.im[n];
            self.re[n] = (zr * cos[n]) - (zi * sin[n]);
            self.im[n] = (zi * cos[n]) + (zr * sin[n]);
        }

        let w = &*WINDOW;
        let (re, im, out) = (&self.re, &self.im, &mut self.x);
        for n in 0..EIGHTH {
            out[2 * n] = -im[EIGHTH + n] * w[2 * n];
            out[(2 * n) + 1] = re[EIGHTH - n - 1] * w[(2 * n) + 1];
            out[QUARTER + (2 * n)] = -re[n] * w[QUARTER + (2 * n)];
            out[QUARTER + (2 * n) + 1] = im[QUARTER - n - 1] * w[QUARTER + (2 * n) + 1];
            out[HALF + (2 * n)] = -re[EIGHTH + n] * w[HALF - (2 * n) - 1];
            out[HALF + (2 * n) + 1] = im[EIGHTH - n - 1] * w[HALF - (2 * n) - 2];
            out[(3 * QUARTER) + (2 * n)] = im[n] * w[QUARTER - (2 * n) - 1];
            out[(3 * QUARTER) + (2 * n) + 1] = -re[QUARTER - n - 1] * w[QUARTER - (2 * n) - 2];
        }
    }

    /// Abschnitt 7.9.4.2: zwei verschraenkte Haelften, je 128 Koeffizienten.
    /// `re`/`im` tragen die erste, `re2`/`im2` die zweite.
    fn short(&mut self, x: &[f32; HALF]) {
        let (cos, sin) = (&self.cos2, &self.sin2);
        for k in 0..EIGHTH {
            // X1[k] = X[2k], X2[k] = X[2k+1]
            let a1 = x[2 * (QUARTER - (2 * k) - 1)];
            let b1 = x[2 * (2 * k)];
            let a2 = x[(2 * (QUARTER - (2 * k) - 1)) + 1];
            let b2 = x[(2 * (2 * k)) + 1];
            self.re[k] = (a1 * cos[k]) - (b1 * sin[k]);
            self.im[k] = (b1 * cos[k]) + (a1 * sin[k]);
            self.re2[k] = (a2 * cos[k]) - (b2 * sin[k]);
            self.im2[k] = (b2 * cos[k]) + (a2 * sin[k]);
        }

        self.short
            .inverse(&mut self.re[..EIGHTH], &mut self.im[..EIGHTH]);
        self.short.inverse(&mut self.re2, &mut self.im2);
        for n in 0..EIGHTH {
            let zr = self.re[n];
            let zi = self.im[n];
            self.re[n] = (zr * cos[n]) - (zi * sin[n]);
            self.im[n] = (zi * cos[n]) + (zr * sin[n]);
            let zr = self.re2[n];
            let zi = self.im2[n];
            self.re2[n] = (zr * cos[n]) - (zi * sin[n]);
            self.im2[n] = (zi * cos[n]) + (zr * sin[n]);
        }

        let w = &*WINDOW;
        let (re, im, re2, im2, out) = (&self.re, &self.im, &self.re2, &self.im2, &mut self.x);
        for n in 0..EIGHTH {
            out[2 * n] = -im[n] * w[2 * n];
            out[(2 * n) + 1] = re[EIGHTH - n - 1] * w[(2 * n) + 1];
            out[QUARTER + (2 * n)] = -re[n] * w[QUARTER + (2 * n)];
            out[QUARTER + (2 * n) + 1] = im[EIGHTH - n - 1] * w[QUARTER + (2 * n) + 1];
            out[HALF + (2 * n)] = -re2[n] * w[HALF - (2 * n) - 1];
            out[HALF + (2 * n) + 1] = im2[EIGHTH - n - 1] * w[HALF - (2 * n) - 2];
            out[(3 * QUARTER) + (2 * n)] = im2[n] * w[QUARTER - (2 * n) - 1];
            out[(3 * QUARTER) + (2 * n) + 1] = -re2[EIGHTH - n - 1] * w[QUARTER - (2 * n) - 2];
        }
    }
}

/// Komplexe IFFT ohne Normierung, z[n] = Summe Z[k] e^(+j 2 pi k n / size),
/// wie in Schritt 3 der Norm.
#[derive(Debug)]
struct Fft {
    size: usize,
    reversed: Vec<usize>,
    cos: Vec<f32>,
    sin: Vec<f32>,
}

impl Fft {
    #[allow(clippy::cast_possible_truncation)]
    fn new(size: usize) -> Self {
        let bits = size.trailing_zeros();
        let reversed = (0..size)
            .map(|i| (0..bits).fold(0, |r, b| r | (((i >> b) & 1) << (bits - 1 - b))))
            .collect();
        let half = size / 2;
        let length = index_f64(size);
        let angle = |i: usize| 2.0 * PI * index_f64(i) / length;
        Self {
            size,
            reversed,
            cos: (0..half).map(|i| angle(i).cos() as f32).collect(),
            sin: (0..half).map(|i| angle(i).sin() as f32).collect(),
        }
    }

    /// `re` und `im` muessen `size` Werte haben.
    fn inverse(&self, re: &mut [f32], im: &mut [f32]) {
        for (i, &j) in self.reversed.iter().enumerate() {
            if j > i {
                re.swap(i, j);
                im.swap(i, j);
            }
        }

        let mut length = 2;
        while length <= self.size {
            let half = length / 2;
            let step = self.size / length;
            for start in (0..self.size).step_by(length) {
                for k in 0..half {
                    let c = self.cos[k * step];
                    let s = self.sin[k * step];
                    let a = start + k;
                    let b = a + half;
                    let tr = (re[b] * c) - (im[b] * s);
                    let ti = (re[b] * s) + (im[b] * c);
                    re[b] = re[a] - tr;
                    im[b] = im[a] - ti;
                    re[a] += tr;
                    im[a] += ti;
                }
            }
            length <<= 1;
        }
    }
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

    /// A/52 Abschnitt 8.2.3: 512 Werte fenstern, dann eine lange
    /// Transformation oder zwei kurze mit alpha -1 und +1, verschraenkt.
    fn forward(input: &[f64], short_blocks: bool) -> [f32; 256] {
        let mut x = [0.0f64; 512];
        for n in 0..512 {
            let w = if n < 256 { WINDOW[n] } else { WINDOW[511 - n] };
            x[n] = input[n] * f64::from(w);
        }

        let mut coefficients = [0.0f32; 256];
        if short_blocks {
            for k in 0..128 {
                coefficients[2 * k] = mdct(&x[..256], k, -1.0) as f32;
                coefficients[2 * k + 1] = mdct(&x[256..], k, 1.0) as f32;
            }
        } else {
            for (k, c) in coefficients.iter_mut().enumerate() {
                *c = mdct(&x, k, 0.0) as f32;
            }
        }
        coefficients
    }

    fn mdct(x: &[f64], k: usize, alpha: f64) -> f64 {
        let n = x.len() as f64;
        let k = k as f64;
        let sum: f64 = x
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let i = i as f64;
                v * (2.0 * PI / (4.0 * n) * (2.0 * i + 1.0) * (2.0 * k + 1.0)
                    + PI / 4.0 * (2.0 * k + 1.0) * (1.0 + alpha))
                    .cos()
            })
            .sum();
        -2.0 / n * sum
    }

    /// Kurze Bloecke (blksw) kommen in den Teststroemen nicht vor; ffmpeg
    /// kodiert sie nie. Darum die Transformation selbst: ein Signal, mit
    /// der Vorwaertstransformation zerlegt, kommt durch die inverse zurueck,
    /// auch ueber einen Wechsel auf kurze Bloecke.
    #[test]
    fn the_transform_restores_the_signal_across_a_block_switch() {
        let mut seed = 2u32;
        let signal: Vec<f64> = (0..256 * 12)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                f64::from(seed >> 8) / f64::from(1u32 << 24) - 0.5
            })
            .collect();
        let mut transform = Ac3Transform::new();
        let mut delay = [0.0f32; 256];
        let mut output = [0.0f32; 256];

        for block in 0..10 {
            let short_blocks = matches!(block, 5 | 6);
            let coefficients = forward(&signal[256 * block..256 * block + 512], short_blocks);
            transform.inverse(&coefficients, short_blocks, &mut delay, &mut output);
            if block == 0 {
                continue; // die erste Haelfte fehlt noch
            }
            for n in 0..256 {
                let expected = signal[256 * block + n];
                assert!(
                    (expected - f64::from(output[n])).abs() < 1e-5,
                    "Block {block}, {n}"
                );
            }
        }
    }
}
