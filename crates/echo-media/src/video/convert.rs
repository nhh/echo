//! BGRA vom Bildschirm nach I420 fuer den Encoder und zurueck fuer die
//! Oberflaeche. Farben nach BT.601 im eingeschraenkten Bereich (16..235):
//! so liest jeder H.264-Decoder ein Bild ohne VUI.

use std::sync::OnceLock;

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

/// Berechnet je Zielkoordinate einmalig den ganzzahligen Quellbereich `[from, to)`,
/// ueber den beim Verkleinern gemittelt wird. So bleibt Text lesbar, ohne pro
/// Pixel Fliesskomma-Arithmetik auszufuehren.
fn build_spans(src_len: usize, dst_len: usize) -> Vec<(usize, usize)> {
    #[allow(clippy::cast_precision_loss)]
    let factor = src_len as f64 / dst_len as f64;
    (0..dst_len)
        .map(|at| {
            // Abschneiden ist gewollt: Pixelgrenzen sind ganzzahlig.
            #[allow(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                clippy::cast_precision_loss
            )]
            let from = ((at as f64 * factor) as usize).min(src_len - 1);
            #[allow(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                clippy::cast_precision_loss
            )]
            let to = ((((at + 1) as f64) * factor).ceil() as usize).clamp(from + 1, src_len);
            (from, to)
        })
        .collect()
}

/// Der Mittelwert der Quellpixel im vorberechneten Bereich `(xs, ys)`.
// r, g, b, n sind die Namen aus der Farbformel; laenger liest sich schlechter.
#[allow(clippy::many_single_char_names)]
#[inline]
fn sample_box(
    data: &[u8],
    src_stride: usize,
    (x0, x1): (usize, usize),
    (y0, y1): (usize, usize),
) -> Rgb {
    let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
    for row in y0..y1 {
        let line = &data[row * src_stride..];
        for col in x0..x1 {
            let off = col * BYTES_PER_PIXEL;
            b += u32::from(line[off]);
            g += u32::from(line[off + 1]);
            r += u32::from(line[off + 2]);
            n += 1;
        }
    }
    (r / n, g / n, b / n)
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
#[inline]
fn luma((r, g, b): Rgb) -> u8 {
    (((66 * r + 129 * g + 25 * b + 128) >> 8) + 16) as u8
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::many_single_char_names
)]
#[inline]
fn chroma((r, g, b): Rgb) -> (u8, u8) {
    let (r, g, b) = (r as i32, g as i32, b as i32);
    let u = ((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128;
    let v = ((112 * r - 94 * g - 18 * b + 128) >> 8) + 128;
    (u.clamp(0, 255) as u8, v.clamp(0, 255) as u8)
}

/// Persistenter Streifen-Pool fuer parallele Farbwandlung: vermeidet bei
/// 60 fps hunderte `CreateThread`-Aufrufe pro Sekunde.
fn convert_pool() -> Option<&'static rayon::ThreadPool> {
    static POOL: OnceLock<Option<rayon::ThreadPool>> = OnceLock::new();
    POOL.get_or_init(|| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(CONVERT_STRIPS)
            .thread_name(|idx| format!("echo-video-conv-{idx}"))
            .build()
            .ok()
    })
    .as_ref()
}

/// 1:1-Fastpath ohne Skalierung fuer einen Streifen von Chroma-Zeilen.
fn bgra_to_i420_exact_strip(
    src_data: &[u8],
    width: usize,
    cy_start: usize,
    y_dst: &mut [u8],
    u_dst: &mut [u8],
    v_dst: &mut [u8],
) {
    let half = width / 2;
    let src_stride = width * BYTES_PER_PIXEL;
    let chroma_rows = u_dst.len() / half;
    for local_cy in 0..chroma_rows {
        let sy0 = (cy_start + local_cy) * 2;
        let src_row0 = &src_data[sy0 * src_stride..sy0 * src_stride + src_stride];
        let src_row1 = &src_data[(sy0 + 1) * src_stride..(sy0 + 1) * src_stride + src_stride];
        let (y_row0, y_row1) =
            y_dst[local_cy * 2 * width..(local_cy * 2 + 2) * width].split_at_mut(width);
        let u_row = &mut u_dst[local_cy * half..local_cy * half + half];
        let v_row = &mut v_dst[local_cy * half..local_cy * half + half];

        let (src0_pairs, _) = src_row0.as_chunks::<{ BYTES_PER_PIXEL * 2 }>();
        let (src1_pairs, _) = src_row1.as_chunks::<{ BYTES_PER_PIXEL * 2 }>();
        let (y0_pairs, _) = y_row0.as_chunks_mut::<2>();
        let (y1_pairs, _) = y_row1.as_chunks_mut::<2>();

        for (((((s0, s1), y0), y1), u_out), v_out) in src0_pairs
            .iter()
            .zip(src1_pairs)
            .zip(y0_pairs)
            .zip(y1_pairs)
            .zip(u_row)
            .zip(v_row)
        {
            let p00 = (u32::from(s0[2]), u32::from(s0[1]), u32::from(s0[0]));
            let p10 = (u32::from(s0[6]), u32::from(s0[5]), u32::from(s0[4]));
            let p01 = (u32::from(s1[2]), u32::from(s1[1]), u32::from(s1[0]));
            let p11 = (u32::from(s1[6]), u32::from(s1[5]), u32::from(s1[4]));

            y0[0] = luma(p00);
            y0[1] = luma(p10);
            y1[0] = luma(p01);
            y1[1] = luma(p11);

            let avg = (
                (p00.0 + p10.0 + p01.0 + p11.0) >> 2,
                (p00.1 + p10.1 + p01.1 + p11.1) >> 2,
                (p00.2 + p10.2 + p01.2 + p11.2) >> 2,
            );
            let (u, v) = chroma(avg);
            *u_out = u;
            *v_out = v;
        }
    }
}

/// Vorberechneter Skalierungsplan fuer alle parallelen Streifen eines Bilds.
struct ScalePlan<'a> {
    data: &'a [u8],
    stride: usize,
    x_spans: &'a [(usize, usize)],
    y_spans: &'a [(usize, usize)],
    width: usize,
}

/// Disjunkter Zielstreifen innerhalb eines `I420`-Bilds.
struct I420Strip<'a> {
    y: &'a mut [u8],
    u: &'a mut [u8],
    v: &'a mut [u8],
}

/// Box-Filter-Verkleinerung + I420-Wandlung fuer einen Streifen von Chroma-Zeilen.
fn bgra_to_i420_scaled_strip(plan: &ScalePlan<'_>, cy_start: usize, dst: &mut I420Strip<'_>) {
    let width = plan.width;
    let half = width / 2;
    let chroma_rows = dst.u.len() / half;
    for local_cy in 0..chroma_rows {
        let dy0 = (cy_start + local_cy) * 2;
        let ys0 = plan.y_spans[dy0];
        let ys1 = plan.y_spans[dy0 + 1];
        let y0_off = local_cy * 2 * width;
        let y1_off = (local_cy * 2 + 1) * width;
        let c_off = local_cy * half;

        for cx in 0..half {
            let x0 = cx * 2;
            let xs0 = plan.x_spans[x0];
            let xs1 = plan.x_spans[x0 + 1];
            let p00 = sample_box(plan.data, plan.stride, xs0, ys0);
            let p10 = sample_box(plan.data, plan.stride, xs1, ys0);
            let p01 = sample_box(plan.data, plan.stride, xs0, ys1);
            let p11 = sample_box(plan.data, plan.stride, xs1, ys1);

            dst.y[y0_off + x0] = luma(p00);
            dst.y[y0_off + x0 + 1] = luma(p10);
            dst.y[y1_off + x0] = luma(p01);
            dst.y[y1_off + x0 + 1] = luma(p11);

            let avg = (
                (p00.0 + p10.0 + p01.0 + p11.0) >> 2,
                (p00.1 + p10.1 + p01.1 + p11.1) >> 2,
                (p00.2 + p10.2 + p01.2 + p11.2) >> 2,
            );
            let (u, v) = chroma(avg);
            dst.u[c_off + cx] = u;
            dst.v[c_off + cx] = v;
        }
    }
}

/// Verkleinert `src` auf die Groesse von `out` und wandelt nach I420.
/// `out` wird wiederverwendet, damit je Bild nichts allokiert wird.
/// Bei gleicher Quell- und Zielgroesse laeuft ein direkter 1:1-Pfad; ab
/// `PARALLEL_CONVERT_PIXELS` teilen sich mehrere Streifen die Arbeit.
pub fn bgra_to_i420(src: &Bgra<'_>, out: &mut I420) {
    if src.width == 0
        || src.height == 0
        || out.width == 0
        || out.height == 0
        || src.data.len() < (src.width * src.height) as usize * BYTES_PER_PIXEL
    {
        return;
    }
    let (width, height) = (out.width, out.height);
    let half = width / 2;
    let chroma_rows = height / 2;
    let exact = src.width as usize == width && src.height as usize == height;
    let parallel = width * height >= PARALLEL_CONVERT_PIXELS && chroma_rows >= CONVERT_STRIPS;

    if exact {
        if parallel && let Some(pool) = convert_pool() {
            let strip_cy = chroma_rows.div_ceil(CONVERT_STRIPS);
            pool.scope(|scope| {
                let mut cy_start = 0;
                for ((y_s, u_s), v_s) in out
                    .y
                    .chunks_mut(strip_cy * 2 * width)
                    .zip(out.u.chunks_mut(strip_cy * half))
                    .zip(out.v.chunks_mut(strip_cy * half))
                {
                    let rows = u_s.len() / half;
                    let start = cy_start;
                    scope.spawn(move |_| {
                        bgra_to_i420_exact_strip(src.data, width, start, y_s, u_s, v_s);
                    });
                    cy_start += rows;
                }
            });
        } else {
            bgra_to_i420_exact_strip(src.data, width, 0, &mut out.y, &mut out.u, &mut out.v);
        }
        return;
    }

    let x_spans = build_spans(src.width as usize, width);
    let y_spans = build_spans(src.height as usize, height);
    let plan = ScalePlan {
        data: src.data,
        stride: src.width as usize * BYTES_PER_PIXEL,
        x_spans: &x_spans,
        y_spans: &y_spans,
        width,
    };
    if parallel && let Some(pool) = convert_pool() {
        let strip_cy = chroma_rows.div_ceil(CONVERT_STRIPS);
        let plan_ref = &plan;
        pool.scope(|scope| {
            let mut cy_start = 0;
            for ((y_s, u_s), v_s) in out
                .y
                .chunks_mut(strip_cy * 2 * width)
                .zip(out.u.chunks_mut(strip_cy * half))
                .zip(out.v.chunks_mut(strip_cy * half))
            {
                let rows = u_s.len() / half;
                let start = cy_start;
                scope.spawn(move |_| {
                    bgra_to_i420_scaled_strip(
                        plan_ref,
                        start,
                        &mut I420Strip {
                            y: y_s,
                            u: u_s,
                            v: v_s,
                        },
                    );
                });
                cy_start += rows;
            }
        });
    } else {
        bgra_to_i420_scaled_strip(
            &plan,
            0,
            &mut I420Strip {
                y: &mut out.y,
                u: &mut out.u,
                v: &mut out.v,
            },
        );
    }
}

/// Ab dieser Pixelzahl lohnt sich die Aufteilung von `i420_to_bgra` auf
/// mehrere horizontale Streifen.
const PARALLEL_CONVERT_PIXELS: usize = 640 * 360;
const CONVERT_STRIPS: usize = 4;

/// Geliehene I420-Ebenen fuer Wandlung ohne Umzug der Vektoren.
#[derive(Clone, Copy)]
struct I420Planes<'a> {
    width: usize,
    y: &'a [u8],
    u: &'a [u8],
    v: &'a [u8],
}

/// I420 zurueck nach BGRA mit deckendem Alpha, fuer die Oberflaeche.
#[must_use]
pub fn i420_to_bgra(picture: &I420) -> Vec<u8> {
    let mut out = Vec::new();
    i420_to_bgra_into(picture, &mut out);
    out
}

/// I420 nach BGRA in einen wiederverwendbaren Puffer `out`.
pub fn i420_to_bgra_into(picture: &I420, out: &mut Vec<u8>) {
    i420_planes_to_bgra_into(
        picture.width,
        picture.height,
        &picture.y,
        &picture.u,
        &picture.v,
        out,
    );
}

/// Wie [`i420_to_bgra_into`], aber direkt ueber geliehene Ebenen, damit der
/// H.264-Decoder sein `YuvFrame` anschliessend recyceln kann.
pub(crate) fn i420_planes_to_bgra_into(
    width: usize,
    height: usize,
    y: &[u8],
    u: &[u8],
    v: &[u8],
    out: &mut Vec<u8>,
) {
    if width == 0 || height == 0 {
        out.clear();
        return;
    }
    let needed = width * height * BYTES_PER_PIXEL;
    out.resize(needed, 0);
    let planes = I420Planes { width, y, u, v };
    if width * height >= PARALLEL_CONVERT_PIXELS
        && let Some(pool) = convert_pool()
    {
        let strip_rows = (height.div_ceil(CONVERT_STRIPS) + 1) & !1;
        let row_bytes = width * BYTES_PER_PIXEL;
        pool.scope(|scope| {
            let mut y_start = 0;
            for dst_strip in out.chunks_mut(strip_rows * row_bytes) {
                let rows = dst_strip.len() / row_bytes;
                let y_end = (y_start + rows).min(height);
                scope.spawn(move |_| {
                    i420_rows_to_bgra(planes, y_start..y_end, dst_strip);
                });
                y_start = y_end;
            }
        });
    } else {
        i420_rows_to_bgra(planes, 0..height, out);
    }
}

#[allow(
    clippy::many_single_char_names,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
fn i420_rows_to_bgra(picture: I420Planes<'_>, rows: std::ops::Range<usize>, dst: &mut [u8]) {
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

/// Packt ein `I420`-Bild kopierarm in das semi-planare `NV12`-Layout fuer
/// Hardware-Encoder (`Y` gefolgt von verschraenktem `UV`) und verwendet die
/// Kapazitaet von `out` wieder.
pub fn i420_to_nv12_into(src: &I420, out: &mut Vec<u8>) {
    let y_len = src.width * src.height;
    let uv_pairs = (src.width / 2) * (src.height / 2);
    let total = y_len + uv_pairs * 2;
    out.resize(total, 0);
    if y_len == 0 || src.y.len() < y_len || src.u.len() < uv_pairs || src.v.len() < uv_pairs {
        return;
    }
    let (y_dst, uv_dst) = out.split_at_mut(y_len);
    y_dst.copy_from_slice(&src.y[..y_len]);
    for ((&u, &v), pair) in src.u[..uv_pairs]
        .iter()
        .zip(&src.v[..uv_pairs])
        .zip(uv_dst.as_chunks_mut::<2>().0)
    {
        *pair = [u, v];
    }
}

/// Geliehene NV12-Ebenen fuer Wandlung ohne Umzug.
#[derive(Clone, Copy)]
struct Nv12Planes<'a> {
    width: usize,
    y: &'a [u8],
    uv: &'a [u8],
}

/// Wandelt ein semi-planares `NV12`-Bild (`Y` gefolgt von verschraenktem `UV`,
/// Ausgabe von Hardware-Decodern) nach BT.601 direkt in den wiederverwendbaren
/// BGRA-Puffer `out`.
pub fn nv12_to_bgra_into(width: usize, height: usize, nv12: &[u8], out: &mut Vec<u8>) {
    let y_len = width * height;
    let uv_row_bytes = width.div_ceil(2) * 2;
    let uv_len = height.div_ceil(2) * uv_row_bytes;
    if width == 0 || height == 0 || nv12.len() < y_len + uv_len {
        out.clear();
        return;
    }
    let needed = width * height * BYTES_PER_PIXEL;
    out.resize(needed, 0);
    let (y, uv) = nv12.split_at(y_len);
    let planes = Nv12Planes {
        width,
        y,
        uv: &uv[..uv_len],
    };
    if width * height >= PARALLEL_CONVERT_PIXELS
        && let Some(pool) = convert_pool()
    {
        let strip_rows = (height.div_ceil(CONVERT_STRIPS) + 1) & !1;
        let row_bytes = width * BYTES_PER_PIXEL;
        pool.scope(|scope| {
            let mut y_start = 0;
            for dst_strip in out.chunks_mut(strip_rows * row_bytes) {
                let rows = dst_strip.len() / row_bytes;
                let y_end = (y_start + rows).min(height);
                scope.spawn(move |_| {
                    nv12_rows_to_bgra(planes, y_start..y_end, dst_strip);
                });
                y_start = y_end;
            }
        });
    } else {
        nv12_rows_to_bgra(planes, 0..height, out);
    }
}

#[allow(
    clippy::many_single_char_names,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
fn nv12_rows_to_bgra(picture: Nv12Planes<'_>, rows: std::ops::Range<usize>, dst: &mut [u8]) {
    let width = picture.width;
    let uv_row_bytes = width.div_ceil(2) * 2;
    let row_bytes = width * BYTES_PER_PIXEL;

    for (local_y, y) in rows.enumerate() {
        let y_row = &picture.y[y * width..y * width + width];
        let c_off = (y / 2) * uv_row_bytes;
        let uv_row = &picture.uv[c_off..c_off + uv_row_bytes];
        let dst_row = &mut dst[local_y * row_bytes..local_y * row_bytes + row_bytes];

        let (dst_pairs, dst_rem) = dst_row.as_chunks_mut::<{ BYTES_PER_PIXEL * 2 }>();
        let (y_pairs, y_rem) = y_row.as_chunks::<2>();
        let (uv_pairs, _) = uv_row.as_chunks::<2>();
        for ((dst_pair, y_pair), &[u, v]) in dst_pairs.iter_mut().zip(y_pairs).zip(uv_pairs) {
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
            let u = uv_row[uv_row_bytes - 2];
            let v = uv_row[uv_row_bytes - 1];
            let d = i32::from(u) - 128;
            let e = i32::from(v) - 128;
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

    #[test]
    fn parallel_exact_and_scaled_bgra_to_i420_round_trip() {
        let color = [40, 120, 200, 255];
        let exact_src = solid(640, 360, color);
        let mut exact_out = I420::black(640, 360);
        bgra_to_i420(
            &Bgra {
                width: 640,
                height: 360,
                data: &exact_src,
            },
            &mut exact_out,
        );
        let back = i420_to_bgra(&exact_out);
        for pixel in back.as_chunks::<4>().0.iter().step_by(997) {
            for (a, b) in pixel.iter().zip(color) {
                assert!(close(*a, b), "exact {color:?} -> {pixel:?}");
            }
        }

        let big_src = solid(1280, 720, color);
        let mut scaled_out = I420::black(640, 360);
        bgra_to_i420(
            &Bgra {
                width: 1280,
                height: 720,
                data: &big_src,
            },
            &mut scaled_out,
        );
        assert_eq!(scaled_out, exact_out);
    }

    #[test]
    fn i420_to_bgra_into_reuses_buffer_capacity() {
        let color = [40, 120, 200, 255];
        let src = solid(640, 360, color);
        let mut yuv = I420::black(640, 360);
        bgra_to_i420(
            &Bgra {
                width: 640,
                height: 360,
                data: &src,
            },
            &mut yuv,
        );
        let mut out = Vec::new();
        i420_to_bgra_into(&yuv, &mut out);
        let ptr = out.as_ptr();
        let cap = out.capacity();
        i420_to_bgra_into(&yuv, &mut out);
        assert_eq!(out.as_ptr(), ptr);
        assert_eq!(out.capacity(), cap);
        assert_eq!(out.len(), 640 * 360 * 4);
    }

    #[test]
    fn i420_to_nv12_into_interleaves_chroma_and_reuses_buffer() {
        let yuv = I420 {
            width: 4,
            height: 2,
            y: vec![10, 20, 30, 40, 50, 60, 70, 80],
            u: vec![100, 102],
            v: vec![200, 202],
        };
        let mut nv12 = Vec::new();
        i420_to_nv12_into(&yuv, &mut nv12);
        assert_eq!(nv12, [10, 20, 30, 40, 50, 60, 70, 80, 100, 200, 102, 202]);
        let ptr = nv12.as_ptr();
        let cap = nv12.capacity();
        i420_to_nv12_into(&yuv, &mut nv12);
        assert_eq!(nv12.as_ptr(), ptr);
        assert_eq!(nv12.capacity(), cap);
    }

    #[test]
    fn nv12_to_bgra_into_matches_i420_for_small_and_parallel_sizes() {
        for (w, h) in [(4u32, 4u32), (640, 360)] {
            let color = [40, 120, 200, 255];
            let src = solid(w, h, color);
            let mut yuv = I420::black(w as usize, h as usize);
            bgra_to_i420(
                &Bgra {
                    width: w,
                    height: h,
                    data: &src,
                },
                &mut yuv,
            );
            let expected = i420_to_bgra(&yuv);
            let mut nv12 = Vec::new();
            i420_to_nv12_into(&yuv, &mut nv12);
            let mut actual = Vec::new();
            nv12_to_bgra_into(w as usize, h as usize, &nv12, &mut actual);
            assert_eq!(actual, expected);
            let ptr = actual.as_ptr();
            nv12_to_bgra_into(w as usize, h as usize, &nv12, &mut actual);
            assert_eq!(actual.as_ptr(), ptr);
        }
        let mut short = vec![1, 2, 3];
        nv12_to_bgra_into(4, 4, &[0; 4], &mut short);
        assert!(short.is_empty());
    }
}
