//! Video-Dekodierung (H.264 & H.265, 8- und 10-Bit inkl. HDR10-Tonemapping)
//! und einheitliches Re-Encoding als H.264 ueber `rusty_h264` (Option A).
//!
//! Alle Eingabe-Codecs werden direkt auf I420 in Zielgroesse skaliert,
//! ohne Umweg ueber BGRA. Bei H.264 mit B-Frames ordnet ein kleiner
//! PTS-Puffer die Ausgabebilder in die Anzeigereihenfolge.

use std::collections::VecDeque;

use rusty_h264::Decoder as H264Decoder;
use rusty_h265::{Decoder as H265Decoder, Error as H265Error, Frame as H265Frame, Picture};

use super::nal::{NalConfig, parse_avcc, parse_hvcc, split_nals, write_annex_b};
use super::{CinemaError, ColorTransfer, Rotation, VideoCodec, VideoTrackInfo};
use crate::video::{EncodedPicture, I420, VideoEncoder, VideoQuality, VideoSize};

/// Reorder-Tiefe fuer H.264-B-Frames im Streaming-Betrieb; typische Filme
/// nutzen 2 bis 4 aufeinanderfolgende B-Frames.
const H264_REORDER_DEPTH: usize = 6;

const LUMA_MIN: f32 = 16.0;
const LUMA_SPAN: f32 = 219.0;
const CHROMA_MID: f32 = 128.0;

/// Ein dekodiertes Bild in Anzeigereihenfolge, bereit fuer den Encoder.
#[derive(Debug, Clone)]
pub struct DecodedVideoFrame {
    pub pts_ms: u64,
    pub picture: I420,
}

/// Einheitlicher Datei-Video-Decoder fuer H.264 und H.265.
pub struct CinemaVideoDecoder {
    inner: DecoderKind,
    color: ColorTransfer,
    /// Groesse vor der Drehung.
    target: VideoSize,
    rotation: Rotation,
    hdr_lut: Option<Box<[u8; 1024]>>,
}

enum DecoderKind {
    H264 {
        decoder: Box<H264Decoder>,
        config: NalConfig,
        sent_params: bool,
        scratch: Vec<u8>,
        reorder: Vec<DecodedVideoFrame>,
        ready: VecDeque<DecodedVideoFrame>,
    },
    H265 {
        decoder: Box<H265Decoder>,
        config: NalConfig,
        sent_params: bool,
        ready: VecDeque<DecodedVideoFrame>,
    },
}

impl std::fmt::Debug for CinemaVideoDecoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CinemaVideoDecoder")
            .field("color", &self.color)
            .field("target", &self.target)
            .finish_non_exhaustive()
    }
}

impl CinemaVideoDecoder {
    /// Legt den passenden Decoder fuer die Videospur an; `target` ist die
    /// Zielgroesse fuer den H.264-Encoder (gerade Kanten).
    pub fn new(track: &VideoTrackInfo, target: VideoSize) -> Result<Self, CinemaError> {
        let inner = match track.codec {
            VideoCodec::H264 => {
                let config = if track.extradata.is_empty() {
                    NalConfig {
                        length_size: 4,
                        parameter_sets: Vec::new(),
                    }
                } else {
                    parse_avcc(&track.extradata)?
                };
                DecoderKind::H264 {
                    decoder: Box::new(H264Decoder::new()),
                    config,
                    sent_params: false,
                    scratch: Vec::with_capacity(64 * 1024),
                    reorder: Vec::with_capacity(H264_REORDER_DEPTH + 1),
                    ready: VecDeque::new(),
                }
            }
            VideoCodec::H265 => {
                let config = if track.extradata.is_empty() {
                    NalConfig {
                        length_size: 4,
                        parameter_sets: Vec::new(),
                    }
                } else {
                    parse_hvcc(&track.extradata)?
                };
                DecoderKind::H265 {
                    decoder: Box::new(H265Decoder::new()),
                    config,
                    sent_params: false,
                    ready: VecDeque::new(),
                }
            }
        };
        let hdr_lut = (track.color == ColorTransfer::Hdr10Pq).then(|| Box::new(build_pq_sdr_lut()));
        Ok(Self {
            inner,
            color: track.color,
            target: turned(track.rotation, target),
            rotation: track.rotation,
            hdr_lut,
        })
    }

    /// Aendert die Zielgroesse (z. B. Wechsel 720p <-> 1080p).
    pub fn set_target(&mut self, target: VideoSize) {
        self.target = turned(self.rotation, target);
    }

    /// Verwirft alle gepufferten Referenzbilder (nach Seek).
    pub fn reset(&mut self) {
        match &mut self.inner {
            DecoderKind::H264 {
                decoder,
                sent_params,
                reorder,
                ready,
                ..
            } => {
                **decoder = H264Decoder::new();
                *sent_params = false;
                reorder.clear();
                ready.clear();
            }
            DecoderKind::H265 {
                decoder,
                sent_params,
                ready,
                ..
            } => {
                **decoder = H265Decoder::new();
                *sent_params = false;
                ready.clear();
            }
        }
    }

    /// Schiebt ein Container-Video-Paket mit `pts_ms` in den Decoder.
    pub fn push(&mut self, packet: &[u8], pts_ms: u64, keyframe: bool) -> Result<(), CinemaError> {
        match &mut self.inner {
            DecoderKind::H264 {
                decoder,
                config,
                sent_params,
                scratch,
                reorder,
                ready,
            } => {
                if keyframe && !reorder.is_empty() {
                    drain_sorted(reorder, ready);
                }
                scratch.clear();
                if !*sent_params || keyframe {
                    write_annex_b(config.parameter_sets.iter().map(Vec::as_slice), scratch);
                    *sent_params = true;
                }
                let nals = split_nals(packet, config.length_size);
                write_annex_b(nals, scratch);
                if scratch.is_empty() {
                    return Ok(());
                }
                let decoded = decoder
                    .decode(scratch)
                    .map_err(|e| CinemaError::Codec(format!("H.264: {e}")))?;
                if let Some(frame) = decoded {
                    let mut out =
                        I420::black(self.target.width as usize, self.target.height as usize);
                    scale_i420_u8(
                        (frame.width, frame.height),
                        (&frame.y, &frame.u, &frame.v),
                        &mut out,
                    );
                    reorder.push(DecodedVideoFrame {
                        pts_ms,
                        picture: out,
                    });
                    if reorder.len() > H264_REORDER_DEPTH {
                        pop_earliest(reorder, ready);
                    }
                }
                Ok(())
            }
            DecoderKind::H265 {
                decoder,
                config,
                sent_params,
                ready,
            } => {
                if !*sent_params {
                    for ps in &config.parameter_sets {
                        let _ = decoder.push_nal(ps, None);
                    }
                    *sent_params = true;
                }
                let pts = i64::try_from(pts_ms).unwrap_or(i64::MAX);
                for nal in split_nals(packet, config.length_size) {
                    if let Err(err) = decoder.push_nal(nal, Some(pts))
                        && !matches!(err, H265Error::Again)
                    {
                        return Err(CinemaError::Codec(format!("H.265: {err}")));
                    }
                }
                pull_h265_frames(decoder, self.target, self.hdr_lut.as_deref(), ready);
                Ok(())
            }
        }
    }

    /// Spuelt noch wartende Bilder am Dateiende heraus.
    pub fn flush(&mut self) {
        match &mut self.inner {
            DecoderKind::H264 { reorder, ready, .. } => drain_sorted(reorder, ready),
            DecoderKind::H265 { decoder, ready, .. } => {
                decoder.flush();
                pull_h265_frames(decoder, self.target, self.hdr_lut.as_deref(), ready);
            }
        }
    }

    /// Holt das naechste fertige Bild in Anzeigereihenfolge.
    pub fn next_frame(&mut self) -> Option<DecodedVideoFrame> {
        match &mut self.inner {
            DecoderKind::H264 { ready, .. } | DecoderKind::H265 { ready, .. } => ready.pop_front(),
        }
        .map(|frame| DecodedVideoFrame {
            pts_ms: frame.pts_ms,
            picture: self.rotation.apply(frame.picture),
        })
    }
}

fn turned(rotation: Rotation, size: VideoSize) -> VideoSize {
    let (width, height) = rotation.turned((size.width, size.height));
    VideoSize { width, height }
}

fn pull_h265_frames(
    decoder: &mut H265Decoder,
    target: VideoSize,
    hdr_lut: Option<&[u8; 1024]>,
    ready: &mut VecDeque<DecodedVideoFrame>,
) {
    while let Ok(frame) = decoder.next_frame() {
        ready.push_back(convert_h265_frame(&frame, target, hdr_lut));
    }
}

fn convert_h265_frame(
    frame: &H265Frame,
    target: VideoSize,
    hdr_lut: Option<&[u8; 1024]>,
) -> DecodedVideoFrame {
    let mut out = I420::black(target.width as usize, target.height as usize);
    scale_h265_picture(&frame.picture, hdr_lut, &mut out);
    let pts_ms = frame.pts.and_then(|p| u64::try_from(p).ok()).unwrap_or(0);
    DecodedVideoFrame {
        pts_ms,
        picture: out,
    }
}

fn drain_sorted(reorder: &mut Vec<DecodedVideoFrame>, ready: &mut VecDeque<DecodedVideoFrame>) {
    reorder.sort_by_key(|f| f.pts_ms);
    ready.extend(reorder.drain(..));
}

fn pop_earliest(reorder: &mut Vec<DecodedVideoFrame>, ready: &mut VecDeque<DecodedVideoFrame>) {
    if let Some((idx, _)) = reorder.iter().enumerate().min_by_key(|(_, f)| f.pts_ms) {
        ready.push_back(reorder.remove(idx));
    }
}

/// Kombiniert Datei-Decoder und H.264-Netz-Encoder (Option A).
pub struct CinemaVideoTranscoder {
    source_size: VideoSize,
    fps: u32,
    quality: VideoQuality,
    decoder: CinemaVideoDecoder,
    encoder: VideoEncoder,
}

impl std::fmt::Debug for CinemaVideoTranscoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CinemaVideoTranscoder")
            .field("source_size", &self.source_size)
            .field("fps", &self.fps)
            .field("quality", &self.quality)
            .finish_non_exhaustive()
    }
}

/// Ein fertig transkodiertes Filmbild plus sein I420 fuer die lokale Host-Vorschau.
#[derive(Debug, Clone)]
pub struct TranscodedVideoFrame {
    pub pts_ms: u64,
    pub width: u32,
    pub height: u32,
    pub encoded: EncodedPicture,
    pub preview: I420,
}

impl CinemaVideoTranscoder {
    pub fn new(track: &VideoTrackInfo, quality: VideoQuality) -> Result<Self, CinemaError> {
        let source_size = VideoSize {
            width: track.width.max(2),
            height: track.height.max(2),
        };
        let target = quality.fit(source_size);
        let fps = track.fps.clamp(1, 60);
        let decoder = CinemaVideoDecoder::new(track, target)?;
        let encoder =
            VideoEncoder::new(target, fps).map_err(|e| CinemaError::Codec(e.to_string()))?;
        Ok(Self {
            source_size,
            fps,
            quality,
            decoder,
            encoder,
        })
    }

    #[must_use]
    pub fn output_size(&self) -> VideoSize {
        self.encoder.size()
    }

    /// Wechselt die Ausgabequalitaet (720p / 1080p) zur Laufzeit.
    pub fn set_quality(&mut self, quality: VideoQuality) -> Result<(), CinemaError> {
        if self.quality == quality {
            return Ok(());
        }
        let target = quality.fit(self.source_size);
        self.quality = quality;
        self.decoder.set_target(target);
        self.encoder =
            VideoEncoder::new(target, self.fps).map_err(|e| CinemaError::Codec(e.to_string()))?;
        Ok(())
    }

    pub fn request_keyframe(&mut self) {
        self.encoder.request_keyframe();
    }

    /// Nach einem Sprung: Decoder leeren und sofort neues Keyframe erzwingen.
    pub fn reset(&mut self) {
        self.decoder.reset();
        self.encoder.request_keyframe();
    }

    pub fn push(&mut self, packet: &[u8], pts_ms: u64, keyframe: bool) -> Result<(), CinemaError> {
        self.decoder.push(packet, pts_ms, keyframe)
    }

    pub fn flush(&mut self) {
        self.decoder.flush();
    }

    /// Enkodiert das naechste dekodierte Bild fuer das Netz.
    pub fn next_encoded(&mut self) -> Result<Option<TranscodedVideoFrame>, CinemaError> {
        let Some(frame) = self.decoder.next_frame() else {
            return Ok(None);
        };
        let encoded = self
            .encoder
            .encode(&frame.picture)
            .map_err(|e| CinemaError::Codec(e.to_string()))?;
        let size = self.encoder.size();
        Ok(Some(TranscodedVideoFrame {
            pts_ms: frame.pts_ms,
            width: size.width,
            height: size.height,
            encoded,
            preview: frame.picture,
        }))
    }
}

/// Skaliert 8-Bit-I420 direkt in `out` (schneller 1:1-Kopierpfad bei gleicher Groesse).
pub fn scale_i420_u8(src_size: (usize, usize), src: (&[u8], &[u8], &[u8]), out: &mut I420) {
    let (sw, sh) = src_size;
    if sw == 0 || sh == 0 || out.width == 0 || out.height == 0 {
        return;
    }
    if sw == out.width && sh == out.height {
        let y_len = out.y.len().min(src.0.len());
        let u_len = out.u.len().min(src.1.len());
        let v_len = out.v.len().min(src.2.len());
        out.y[..y_len].copy_from_slice(&src.0[..y_len]);
        out.u[..u_len].copy_from_slice(&src.1[..u_len]);
        out.v[..v_len].copy_from_slice(&src.2[..v_len]);
        return;
    }
    scale_plane_u8(src.0, (sw, sh), &mut out.y, (out.width, out.height));
    let (scw, sch) = (sw.div_ceil(2), sh.div_ceil(2));
    let (dcw, dch) = (out.width / 2, out.height / 2);
    scale_plane_u8(src.1, (scw, sch), &mut out.u, (dcw, dch));
    scale_plane_u8(src.2, (scw, sch), &mut out.v, (dcw, dch));
}

fn scale_plane_u8(src: &[u8], (sw, sh): (usize, usize), dst: &mut [u8], (dw, dh): (usize, usize)) {
    if sw == 0 || sh == 0 || src.len() < sw * sh {
        return;
    }
    // Feste 16.16-Punkt-Skalierung (bilinear) ohne Fliesskomma in der inneren Schleife.
    let step_x = ((sw as u64) << 16) / (dw.max(1) as u64);
    let step_y = ((sh as u64) << 16) / (dh.max(1) as u64);
    let max_x = sw - 1;
    let max_y = sh - 1;

    for dy in 0..dh {
        let fy = dy as u64 * step_y;
        #[allow(clippy::cast_possible_truncation)]
        let sy0 = ((fy >> 16) as usize).min(max_y);
        let sy1 = (sy0 + 1).min(max_y);
        let wy = ((fy & 0xffff) >> 8) as u32;
        let iy = 256 - wy;
        let row0 = &src[sy0 * sw..sy0 * sw + sw];
        let row1 = &src[sy1 * sw..sy1 * sw + sw];
        let dst_row = &mut dst[dy * dw..dy * dw + dw];

        for (dx, pixel) in dst_row.iter_mut().enumerate() {
            let fx = dx as u64 * step_x;
            #[allow(clippy::cast_possible_truncation)]
            let sx0 = ((fx >> 16) as usize).min(max_x);
            let sx1 = (sx0 + 1).min(max_x);
            let wx = ((fx & 0xffff) >> 8) as u32;
            let ix = 256 - wx;

            let top = u32::from(row0[sx0]) * ix + u32::from(row0[sx1]) * wx;
            let bot = u32::from(row1[sx0]) * ix + u32::from(row1[sx1]) * wx;
            #[allow(clippy::cast_possible_truncation)]
            {
                *pixel = ((top * iy + bot * wy + 32_768) >> 16) as u8;
            }
        }
    }
}

/// Prueft, ob ein Container-Videopaket einen echten geschlossenen IDR-Schnitt
/// enthaelt (H.264 NAL 5, H.265 NAL 19/20). Offene H.265-CRA-GOPs (NAL 21)
/// liefern absichtlich `false`, weil nachfolgende RASL-Frames Referenzen aus
/// dem vorherigen GOP brauchen und nicht auf einen frischen Decoder duerfen.
#[must_use]
pub fn is_closed_idr_packet(codec: VideoCodec, length_size: usize, packet: &[u8]) -> bool {
    split_nals(packet, length_size).into_iter().any(|nal| {
        let Some(&first) = nal.first() else {
            return false;
        };
        match codec {
            VideoCodec::H264 => (first & 0x1F) == 5,
            VideoCodec::H265 => matches!((first >> 1) & 0x3F, 19 | 20),
        }
    })
}

/// Ermittelt die NAL-Laengenfeld-Breite (1..=4 Bytes) aus `avcC`/`hvcC`.
#[must_use]
pub fn nal_length_size(track: &VideoTrackInfo) -> usize {
    if track.extradata.is_empty() {
        return 4;
    }
    let parsed = match track.codec {
        VideoCodec::H264 => parse_avcc(&track.extradata),
        VideoCodec::H265 => parse_hvcc(&track.extradata),
    };
    parsed.map_or(4, |cfg| cfg.length_size)
}

/// Ueberfuehrt ein H.265-`Picture` (8- oder 10-Bit, 4:2:0 / 4:2:2 / 4:4:4)
/// samt Zuschnitt und optionalem HDR10-Tonemapping in 8-Bit-I420.
fn scale_h265_picture(pic: &Picture, hdr_lut: Option<&[u8; 1024]>, out: &mut I420) {
    let (cx, cy, cw, ch) = pic.crop;
    if cw == 0 || ch == 0 || out.width == 0 || out.height == 0 {
        return;
    }
    let luma_shift = pic.bit_depth_luma.saturating_sub(8);
    let chroma_shift = pic.bit_depth_chroma.saturating_sub(8);
    let (sub_w, sub_h) = match pic.chroma_format_idc {
        1 => (2, 2),
        2 => (2, 1),
        _ => (1, 1),
    };
    let luma_lut = if pic.bit_depth_luma == 10 {
        hdr_lut
    } else {
        None
    };

    if pic.chroma_format_idc == 0 {
        scale_h265_plane(
            &pic.planes[0],
            (cx, cy, cw, ch),
            luma_shift,
            luma_lut,
            &mut out.y,
            (out.width, out.height),
        );
        out.u.fill(128);
        out.v.fill(128);
        return;
    }

    let chroma_crop = (cx / sub_w, cy / sub_h, cw / sub_w, ch / sub_h);
    let dst_c = (out.width / 2, out.height / 2);
    let (dst_w, dst_h) = (out.width, out.height);

    // Bei grossen Bildern laufen Luma und Chroma parallel auf getrennten Kernen.
    if dst_w >= 640 && dst_h >= 360 {
        let (y_dst, u_dst, v_dst) = (&mut out.y[..], &mut out.u[..], &mut out.v[..]);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                scale_h265_plane(
                    &pic.planes[1],
                    chroma_crop,
                    chroma_shift,
                    None,
                    u_dst,
                    dst_c,
                );
                scale_h265_plane(
                    &pic.planes[2],
                    chroma_crop,
                    chroma_shift,
                    None,
                    v_dst,
                    dst_c,
                );
            });
            scale_h265_plane(
                &pic.planes[0],
                (cx, cy, cw, ch),
                luma_shift,
                luma_lut,
                y_dst,
                (dst_w, dst_h),
            );
        });
    } else {
        scale_h265_plane(
            &pic.planes[0],
            (cx, cy, cw, ch),
            luma_shift,
            luma_lut,
            &mut out.y,
            (dst_w, dst_h),
        );
        scale_h265_plane(
            &pic.planes[1],
            chroma_crop,
            chroma_shift,
            None,
            &mut out.u,
            dst_c,
        );
        scale_h265_plane(
            &pic.planes[2],
            chroma_crop,
            chroma_shift,
            None,
            &mut out.v,
            dst_c,
        );
    }
}

#[allow(clippy::cast_possible_truncation)]
fn scale_h265_plane(
    plane: &rusty_h265::Plane,
    (cx, cy, cw, ch): (usize, usize, usize, usize),
    shift: u8,
    hdr_lut: Option<&[u8; 1024]>,
    dst: &mut [u8],
    (dw, dh): (usize, usize),
) {
    if cw == 0 || ch == 0 || plane.width == 0 || plane.height == 0 {
        return;
    }

    // Schneller 1:1-Pfad ohne Fixkomma-Skalierung (z. B. 1080p -> 1080p).
    if cw == dw && ch == dh && cx + cw <= plane.width && cy + ch <= plane.height {
        for dy in 0..dh {
            let src_row = &plane.data[(cy + dy) * plane.stride + cx..][..dw];
            let dst_row = &mut dst[dy * dw..dy * dw + dw];
            if let Some(lut) = hdr_lut {
                for (d, &s) in dst_row.iter_mut().zip(src_row) {
                    *d = lut[usize::from(s.min(1023))];
                }
            } else if shift == 0 {
                for (d, &s) in dst_row.iter_mut().zip(src_row) {
                    *d = s.min(255) as u8;
                }
            } else {
                for (d, &s) in dst_row.iter_mut().zip(src_row) {
                    *d = (s >> shift).min(255) as u8;
                }
            }
        }
        return;
    }

    let max_x = (cx + cw).min(plane.width).saturating_sub(1);
    let max_y = (cy + ch).min(plane.height).saturating_sub(1);
    let step_x = ((cw as u64) << 16) / (dw.max(1) as u64);
    let step_y = ((ch as u64) << 16) / (dh.max(1) as u64);
    let x_map: Vec<usize> = (0..dw)
        .map(|dx| (cx + ((dx as u64 * step_x) >> 16) as usize).min(max_x))
        .collect();

    for dy in 0..dh {
        let sy = (cy + ((dy as u64 * step_y) >> 16) as usize).min(max_y);
        let row = &plane.data[sy * plane.stride..];
        let dst_row = &mut dst[dy * dw..dy * dw + dw];
        if let Some(lut) = hdr_lut {
            for (pixel, &sx) in dst_row.iter_mut().zip(&x_map) {
                *pixel = lut[usize::from(row[sx].min(1023))];
            }
        } else if shift == 0 {
            for (pixel, &sx) in dst_row.iter_mut().zip(&x_map) {
                *pixel = row[sx].min(255) as u8;
            }
        } else {
            for (pixel, &sx) in dst_row.iter_mut().zip(&x_map) {
                *pixel = (row[sx] >> shift).min(255) as u8;
            }
        }
    }
}

/// Vorberechnete 10-Bit-PQ (SMPTE ST 2084, 1000 nits) -> SDR-Luma-Tabelle
/// (BT.709/BT.601 eingeschraenkter Bereich 16..235) mit sanftem Reinhard-Roll-Off.
#[must_use]
pub fn build_pq_sdr_lut() -> [u8; 1024] {
    // SMPTE ST 2084 Konstanten.
    const M1: f32 = 2610.0 / 16384.0;
    const M2: f32 = (2523.0 / 4096.0) * 128.0;
    const C1: f32 = 3424.0 / 4096.0;
    const C2: f32 = (2413.0 / 4096.0) * 32.0;
    const C3: f32 = (2392.0 / 4096.0) * 32.0;
    // Referenz-Weiss fuer SDR: 203 nits (ITU-R BT.2408).
    const REF_WHITE_SCALE: f32 = 10_000.0 / 203.0;

    let mut lut = [16u8; 1024];
    for (i, slot) in lut.iter_mut().enumerate() {
        #[allow(clippy::cast_precision_loss)]
        let norm = ((i as f32 - 64.0) / 876.0).clamp(0.0, 1.0);
        let p = norm.powf(1.0 / M2);
        let linear = ((p - C1).max(0.0) / (C2 - C3 * p).max(1e-6)).powf(1.0 / M1);
        // Reinhard-Kompression fuer Spitzenlichter ueber SDR-Weiss.
        let scaled = linear * REF_WHITE_SCALE;
        let mapped = scaled / (1.0 + scaled);
        // BT.709 OETF -> 8-Bit Limited Range.
        let sdr = if mapped < 0.018 {
            4.5 * mapped
        } else {
            1.099 * mapped.powf(0.45) - 0.099
        };
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        {
            *slot = (LUMA_MIN + sdr.clamp(0.0, 1.0) * LUMA_SPAN)
                .round()
                .clamp(0.0, 255.0) as u8;
        }
    }
    let _ = CHROMA_MID;
    lut
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::video::{Bgra, bgra_to_i420};

    #[test]
    fn pq_lut_is_monotonic_and_within_limited_range() {
        let lut = build_pq_sdr_lut();
        assert_eq!(lut[0], 16);
        assert_eq!(lut[64], 16);
        assert!(lut[512] > 100 && lut[512] < 235);
        assert!(lut[1023] <= 235);
        for w in lut.windows(2) {
            assert!(w[1] >= w[0]);
        }
    }

    #[test]
    fn scale_i420_u8_handles_identity_and_downscale() {
        let mut src = I420::black(64, 48);
        src.y.fill(180);
        src.u.fill(90);
        src.v.fill(200);

        let mut same = I420::black(64, 48);
        scale_i420_u8((64, 48), (&src.y, &src.u, &src.v), &mut same);
        assert_eq!(same, src);

        let mut half = I420::black(32, 24);
        scale_i420_u8((64, 48), (&src.y, &src.u, &src.v), &mut half);
        assert!(half.y.iter().all(|&p| p == 180));
        assert!(half.u.iter().all(|&p| p == 90));
        assert!(half.v.iter().all(|&p| p == 200));
    }

    #[test]
    fn h264_transcoder_round_trips_encoded_frames() {
        let size = VideoSize {
            width: 64,
            height: 48,
        };
        let mut source_enc = VideoEncoder::new(size, 24).unwrap();
        let mut frame_i420 = I420::black(64, 48);
        let bgra = [40u8, 120, 200, 255].repeat(64 * 48);
        bgra_to_i420(
            &Bgra {
                width: 64,
                height: 48,
                data: &bgra,
            },
            &mut frame_i420,
        );
        let pkt = source_enc.encode(&frame_i420).unwrap();

        let track = VideoTrackInfo {
            track_id: 1,
            codec: VideoCodec::H264,
            width: 64,
            height: 48,
            rotation: Rotation::None,
            fps: 24,
            color: ColorTransfer::Sdr,
            extradata: Vec::new(),
        };
        let mut transcoder = CinemaVideoTranscoder::new(&track, VideoQuality::P720).unwrap();
        transcoder.push(&pkt.data, 0, pkt.keyframe).unwrap();
        transcoder.flush();
        let out = transcoder.next_encoded().unwrap().unwrap();
        assert_eq!((out.width, out.height), (64, 48));
        assert!(out.encoded.keyframe);
    }
}
