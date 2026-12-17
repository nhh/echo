//! BGRA vom Bildschirm nach I420 fuer den Encoder und zurueck fuer die
//! Oberflaeche. Farben nach BT.601 im eingeschraenkten Bereich (16..235):
//! so liest jeder H.264-Decoder ein Bild ohne VUI.

/// Ein Bild in BGRA, Zeilen ohne Luecke.
#[derive(Debug, Clone, Copy)]
pub struct Bgra<'a> {
    pub width: u32,
    pub height: u32,
    pub data: &'a [u8],
}

/// Ein Bild in I420: volle Helligkeit, Farbe halb so breit und hoch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct I420 {
    pub width: usize,
    pub height: usize,
    pub y: Vec<u8>,
    pub u: Vec<u8>,
    pub v: Vec<u8>,
}

impl I420 {
    /// Ein schwarzes Bild; gerade Kanten vorausgesetzt.
    #[must_use]
    pub fn black(width: usize, height: usize) -> Self {
        let chroma = (width / 2) * (height / 2);
        Self {
            width,
            height,
            y: vec![LUMA_BLACK; width * height],
            u: vec![CHROMA_ZERO; chroma],
            v: vec![CHROMA_ZERO; chroma],
        }
    }
}

const LUMA_BLACK: u8 = 16;
const CHROMA_ZERO: u8 = 128;
const BYTES_PER_PIXEL: usize = 4;

/// Ein Pixel als (r, g, b).
type Rgb = (u32, u32, u32);

/// Der Mittelwert der Quellpixel, die auf das Zielpixel `(x, y)` fallen.
/// Beim Verkleinern bleibt so Text lesbar, statt dass Zeilen wegfallen.
// r, g, b, n und x, y sind die Namen aus der Farbformel; laenger liest sich schlechter.
#[allow(clippy::many_single_char_names)]
fn sample(src: &Bgra<'_>, scale: (f64, f64), x: usize, y: usize) -> Rgb {
    let width = src.width as usize;
    let span = |at: usize, factor: f64, limit: usize| {
        // Abschneiden ist gewollt: Pixelgrenzen sind ganzzahlig.
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss
        )]
        let from = ((at as f64 * factor) as usize).min(limit - 1);
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss
        )]
        let to = ((((at + 1) as f64) * factor).ceil() as usize).clamp(from + 1, limit);
        from..to
    };
    let (xs, ys) = (
        span(x, scale.0, width),
        span(y, scale.1, src.height as usize),
    );
    let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
    for row in ys {
        let line = &src.data[row * width * BYTES_PER_PIXEL..];
        for col in xs.clone() {
            let p = &line[col * BYTES_PER_PIXEL..col * BYTES_PER_PIXEL + 3];
            b += u32::from(p[0]);
            g += u32::from(p[1]);
            r += u32::from(p[2]);
            n += 1;
        }
    }
    (r / n, g / n, b / n)
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn luma((r, g, b): Rgb) -> u8 {
    (((66 * r + 129 * g + 25 * b + 128) >> 8) + 16) as u8
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::many_single_char_names
)]
fn chroma((r, g, b): Rgb) -> (u8, u8) {
    let (r, g, b) = (r as i32, g as i32, b as i32);
    let u = ((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128;
    let v = ((112 * r - 94 * g - 18 * b + 128) >> 8) + 128;
    (u.clamp(0, 255) as u8, v.clamp(0, 255) as u8)
}

/// Verkleinert `src` auf die Groesse von `out` und wandelt nach I420.
/// `out` wird wiederverwendet, damit je Bild nichts allokiert wird.
pub fn bgra_to_i420(src: &Bgra<'_>, out: &mut I420) {
    if src.width == 0 || src.height == 0 || src.data.len() < (src.width * src.height) as usize * 4 {
        return;
    }
    #[allow(clippy::cast_precision_loss)]
    let scale = (
        f64::from(src.width) / out.width as f64,
        f64::from(src.height) / out.height as f64,
    );
    let half = out.width / 2;
    for cy in 0..out.height / 2 {
        for cx in 0..half {
            let mut sum = (0, 0, 0);
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let (x, y) = (cx * 2 + dx, cy * 2 + dy);
                let rgb = sample(src, scale, x, y);
                out.y[y * out.width + x] = luma(rgb);
                sum = (sum.0 + rgb.0, sum.1 + rgb.1, sum.2 + rgb.2);
            }
            let (u, v) = chroma((sum.0 / 4, sum.1 / 4, sum.2 / 4));
            out.u[cy * half + cx] = u;
            out.v[cy * half + cx] = v;
        }
    }
}

/// Ab dieser Pixelzahl lohnt sich die Aufteilung von `i420_to_bgra` auf
/// mehrere horizontale Streifen.
const PARALLEL_CONVERT_PIXELS: usize = 640 * 360;
const CONVERT_STRIPS: usize = 4;

/// I420 zurueck nach BGRA mit deckendem Alpha, fuer die Oberflaeche.
#[must_use]
pub fn i420_to_bgra(picture: &I420) -> Vec<u8> {
    let (width, height) = (picture.width, picture.height);
    if width == 0 || height == 0 {
        return Vec::new();
    }
    let mut out = vec![0u8; width * height * BYTES_PER_PIXEL];
    if width * height >= PARALLEL_CONVERT_PIXELS {
        let strip_rows = (height.div_ceil(CONVERT_STRIPS) + 1) & !1;
        let row_bytes = width * BYTES_PER_PIXEL;
        std::thread::scope(|scope| {
            let mut y_start = 0;
            for dst_strip in out.chunks_mut(strip_rows * row_bytes) {
                let rows = dst_strip.len() / row_bytes;
                let y_end = (y_start + rows).min(height);
                scope.spawn(move || {
                    i420_rows_to_bgra(picture, y_start..y_end, dst_strip);
                });
                y_start = y_end;
            }
        });
    } else {
        i420_rows_to_bgra(picture, 0..height, &mut out);
    }
    out
}

#[allow(
    clippy::many_single_char_names,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
fn i420_rows_to_bgra(picture: &I420, rows: std::ops::Range<usize>, dst: &mut [u8]) {
    let width = picture.width;
    let half = width.div_ceil(2);
    let row_bytes = width * BYTES_PER_PIXEL;

    for (local_y, y) in rows.enumerate() {
        let y_row = &picture.y[y * width..y * width + width];
        let c_row = (y / 2) * half;
        let u_row = &picture.u[c_row..c_row + half];
        let v_row = &picture.v[c_row..c_row + half];
        let dst_row = &mut dst[local_y * row_bytes..local_y * row_bytes + row_bytes];

        let (dst_pairs, dst_rem) = dst_row.as_chunks_mut::<{ BYTES_PER_PIXEL * 2 }>();
        let (y_pairs, y_rem) = y_row.as_chunks::<2>();
        for (((dst_pair, y_pair), &u), &v) in
            dst_pairs.iter_mut().zip(y_pairs).zip(u_row).zip(v_row)
        {
            let d = i32::from(u) - 128;
            let e = i32::from(v) - 128;
            let b_add = 516 * d + 128;
            let g_add = -100 * d - 208 * e + 128;
            let r_add = 409 * e + 128;

            let c0 = 298 * (i32::from(y_pair[0]) - 16);
            dst_pair[0] = ((c0 + b_add) >> 8).clamp(0, 255) as u8;
            dst_pair[1] = ((c0 + g_add) >> 8).clamp(0, 255) as u8;
            dst_pair[2] = ((c0 + r_add) >> 8).clamp(0, 255) as u8;
            dst_pair[3] = u8::MAX;

            let c1 = 298 * (i32::from(y_pair[1]) - 16);
            dst_pair[4] = ((c1 + b_add) >> 8).clamp(0, 255) as u8;
            dst_pair[5] = ((c1 + g_add) >> 8).clamp(0, 255) as u8;
            dst_pair[6] = ((c1 + r_add) >> 8).clamp(0, 255) as u8;
            dst_pair[7] = u8::MAX;
        }

        if let (Some(&y_last), Some(dst_last)) = (y_rem.first(), dst_rem.get_mut(..BYTES_PER_PIXEL))
        {
            let d = i32::from(u_row[half - 1]) - 128;
            let e = i32::from(v_row[half - 1]) - 128;
            let c = 298 * (i32::from(y_last) - 16);
            dst_last[0] = ((c + 516 * d + 128) >> 8).clamp(0, 255) as u8;
            dst_last[1] = ((c - 100 * d - 208 * e + 128) >> 8).clamp(0, 255) as u8;
            dst_last[2] = ((c + 409 * e + 128) >> 8).clamp(0, 255) as u8;
            dst_last[3] = u8::MAX;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(width: u32, height: u32, bgra: [u8; 4]) -> Vec<u8> {
        bgra.repeat((width * height) as usize)
    }

    fn close(a: u8, b: u8) -> bool {
        a.abs_diff(b) <= 3
    }

    #[test]
    fn colours_survive_the_round_trip() {
        for bgra in [
            [0, 0, 255, 255],
            [0, 255, 0, 255],
            [255, 0, 0, 255],
            [255, 255, 255, 255],
            [0, 0, 0, 255],
            [40, 120, 200, 255],
        ] {
            let data = solid(4, 4, bgra);
            let mut picture = I420::black(4, 4);
            bgra_to_i420(
                &Bgra {
                    width: 4,
                    height: 4,
                    data: &data,
                },
                &mut picture,
            );
            let back = i420_to_bgra(&picture);
            for (a, b) in back[..4].iter().zip(bgra) {
                assert!(close(*a, b), "{bgra:?} -> {:?}", &back[..4]);
            }
        }
    }

    #[test]
    fn shrinking_averages_instead_of_dropping_lines() {
        // Abwechselnd schwarze und weisse Zeilen, halbiert: grau, nicht schwarz.
        let mut data = Vec::new();
        for row in 0..4 {
            let v = if row % 2 == 0 { 0 } else { 255 };
            data.extend(solid(4, 1, [v, v, v, 255]));
        }
        let mut picture = I420::black(2, 2);
        bgra_to_i420(
            &Bgra {
                width: 4,
                height: 4,
                data: &data,
            },
            &mut picture,
        );
        assert!(
            picture.y.iter().all(|&y| (115..=140).contains(&y)),
            "{:?}",
            picture.y
        );
    }

    #[test]
    fn a_short_or_empty_source_leaves_the_picture_alone() {
        let mut picture = I420::black(2, 2);
        bgra_to_i420(
            &Bgra {
                width: 4,
                height: 4,
                data: &[0; 8],
            },
            &mut picture,
        );
        bgra_to_i420(
            &Bgra {
                width: 0,
                height: 4,
                data: &[],
            },
            &mut picture,
        );
        assert_eq!(picture, I420::black(2, 2));
    }
}
