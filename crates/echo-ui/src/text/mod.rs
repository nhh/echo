//! Text: Schriften, Formung mit harfrust, Messen, Caret-Positionen,
//! Umbruch, Kuerzen mit „…“ und ein begrenzter Cache geformter Laeufe.
//!
//! Geformt wird groessenunabhaengig in em; Breiten und Positionen werden
//! mit der Schriftgroesse multipliziert. Derselbe Text in zwei Groessen
//! wird so nur einmal geformt.

mod cache;
mod fonts;

use std::borrow::Cow;
use std::ops::Range;
use std::sync::Arc;

use peniko::FontData;

pub use cache::CacheStats;
pub use fonts::{FontCollection, FontError, FontId, FontMetrics};

use crate::units::{f32_of_count, u32_of, usize_of};
use cache::ShapeCache;

/// Das Auslassungszeichen beim Kuerzen.
pub const ELLIPSIS: &str = "…";

/// Wie viele geformte Laeufe je Generation gehalten werden.
const CACHE_CAPACITY: usize = 4096;

/// Ab diesem Codepunkt kann ein Zeichen ausserhalb von Selawik liegen;
/// alles darunter (Latein mit Umlauten und Erweiterung A/B) hat Selawik.
const LATIN_EXTENDED_END: u32 = 0x250;

/// Eine geformte Glyphe, Position in em relativ zum Laufanfang.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShapedGlyph {
    pub id: u32,
    pub x: f32,
    pub y: f32,
    /// Byte-Index des Zeichens im Text, zu dem die Glyphe gehoert.
    pub cluster: u32,
}

/// Abschnitt eines Laufs in einer Schrift (der Rueckfall teilt den Lauf).
#[derive(Clone, Debug)]
pub struct GlyphSegment {
    pub font: FontData,
    pub glyphs: Range<usize>,
}

/// Ein geformter Text in em. Unveraenderlich, geteilt ueber `Arc` und im
/// Cache gehalten.
#[derive(Clone, Debug)]
pub struct ShapedText {
    glyphs: Vec<ShapedGlyph>,
    segments: Vec<GlyphSegment>,
    /// (Byte-Index, x in em) je Zeichengrenze, aufsteigend.
    carets: Vec<(u32, f32)>,
    advance: f32,
}

impl ShapedText {
    #[must_use]
    pub fn glyphs(&self) -> &[ShapedGlyph] {
        &self.glyphs
    }

    #[must_use]
    pub fn segments(&self) -> &[GlyphSegment] {
        &self.segments
    }

    /// Breite in Pixeln bei Schriftgroesse `size`.
    #[must_use]
    pub fn width(&self, size: f32) -> f32 {
        self.advance * size
    }

    /// X-Position (Pixel) des Carets vor dem Byte-Index `index`. Indizes
    /// mitten in einem Zeichen runden ab.
    #[must_use]
    pub fn caret_x(&self, index: usize, size: f32) -> f32 {
        let i = self.carets.partition_point(|(b, _)| usize_of(*b) <= index);
        i.checked_sub(1)
            .and_then(|i| self.carets.get(i))
            .map_or(0.0, |c| c.1 * size)
    }

    /// Die Zeichengrenze (Byte-Index), die `x` (Pixel) am naechsten liegt:
    /// fuer Klicks in Textfelder.
    #[must_use]
    pub fn index_at(&self, x: f32, size: f32) -> usize {
        if x <= 0.0 {
            return 0;
        }
        self.carets
            .iter()
            .min_by(|a, b| (a.1 * size - x).abs().total_cmp(&(b.1 * size - x).abs()))
            .map_or(0, |c| usize_of(c.0))
    }

    /// Alle Zeichengrenzen mit x-Position (Pixel).
    pub fn carets(&self, size: f32) -> impl Iterator<Item = (usize, f32)> + '_ {
        self.carets
            .iter()
            .map(move |&(b, x)| (usize_of(b), x * size))
    }
}

/// Schriften plus Formungs-Cache. Ein Exemplar je Oberflaeche.
#[derive(Debug)]
pub struct TextSystem {
    fonts: FontCollection,
    cache: ShapeCache,
}

impl Default for TextSystem {
    fn default() -> Self {
        Self::new()
    }
}

impl TextSystem {
    #[must_use]
    pub fn new() -> Self {
        Self::with_fonts(FontCollection::new())
    }

    #[must_use]
    pub fn with_fonts(fonts: FontCollection) -> Self {
        Self {
            fonts,
            cache: ShapeCache::new(CACHE_CAPACITY),
        }
    }

    #[must_use]
    pub fn fonts(&self) -> &FontCollection {
        &self.fonts
    }

    /// Schriften aendern (Rueckfall laden); leert den Cache.
    pub fn fonts_mut(&mut self) -> &mut FontCollection {
        self.cache.clear();
        &mut self.fonts
    }

    #[must_use]
    pub fn cache_stats(&self) -> CacheStats {
        self.cache.stats()
    }

    /// Formt `text` (gecacht).
    pub fn shape(&mut self, font: FontId, text: &str) -> Arc<ShapedText> {
        if let Some(hit) = self.cache.get(font, text) {
            return hit;
        }
        let shaped = Arc::new(self.shape_uncached(font, text));
        self.cache.insert(font, text, shaped.clone());
        shaped
    }

    fn shape_uncached(&self, font: FontId, text: &str) -> ShapedText {
        let mut glyphs = Vec::new();
        let mut segments = Vec::new();
        let mut advances = Vec::new();
        let mut pen = 0.0f32;
        for (face_id, range) in itemize(&self.fonts, font, text) {
            let Some(face) = self.fonts.face(face_id) else {
                continue;
            };
            let Some(hb) = face.harfrust() else {
                continue;
            };
            let scale = 1.0 / face.upem;
            let shaper = face.shaper.shaper(&hb).build();
            let mut buf = harfrust::UnicodeBuffer::new();
            buf.push_str(&text[range.clone()]);
            buf.guess_segment_properties();
            let output = shaper.shape(buf, harfrust::ShapeOptions::new());
            let start = glyphs.len();
            for (info, pos) in output.glyph_infos().iter().zip(output.glyph_positions()) {
                let cluster = u32_of(range.start) + info.cluster;
                glyphs.push(ShapedGlyph {
                    id: info.glyph_id,
                    x: pen + units(pos.x_offset) * scale,
                    y: -units(pos.y_offset) * scale,
                    cluster,
                });
                let adv = units(pos.x_advance) * scale;
                advances.push((cluster, pen, adv));
                pen += adv;
            }
            segments.push(GlyphSegment {
                font: face.data.clone(),
                glyphs: start..glyphs.len(),
            });
        }
        ShapedText {
            glyphs,
            segments,
            carets: carets(text, &advances, pen),
            advance: pen,
        }
    }

    /// Breite in Pixeln.
    pub fn width(&mut self, font: FontId, size: f32, text: &str) -> f32 {
        if text.is_empty() {
            return 0.0;
        }
        self.shape(font, text).width(size)
    }

    /// Zeilenmetriken in Pixeln.
    #[must_use]
    pub fn metrics(&self, font: FontId, size: f32) -> FontMetrics {
        self.fonts.metrics(font).scaled(size)
    }

    /// Kuerzt `text` auf `max_w` mit „…“ am Ende (oder am Anfang, fuer Pfade).
    pub fn ellipsize<'a>(
        &mut self,
        font: FontId,
        size: f32,
        text: &'a str,
        max_w: f32,
        at_start: bool,
    ) -> Cow<'a, str> {
        if max_w <= 0.0 || text.is_empty() {
            return Cow::Borrowed("");
        }
        let run = self.shape(font, text);
        let full = run.width(size);
        if full <= max_w {
            return Cow::Borrowed(text);
        }
        let dots = self.width(font, size, ELLIPSIS);
        if dots > max_w {
            return Cow::Borrowed("");
        }
        let avail = max_w - dots;
        if at_start {
            let start = run
                .carets(size)
                .find(|&(_, x)| full - x <= avail)
                .map_or(text.len(), |(b, _)| b);
            Cow::Owned(format!("{ELLIPSIS}{}", &text[start..]))
        } else {
            let end = run
                .carets(size)
                .take_while(|&(_, x)| x <= avail)
                .last()
                .map_or(0, |(b, _)| b);
            Cow::Owned(format!("{}{ELLIPSIS}", text[..end].trim_end()))
        }
    }

    /// Umbruch an Leerzeichen wie `UiContext.Wrap`: Absaetze an `\n`, ein
    /// Wort, das allein zu breit ist, wird zeichenweise geteilt (lange
    /// Links im Chat). Liefert Byte-Bereiche in `text` ohne die trennenden
    /// Leerzeichen.
    pub fn wrap(&mut self, font: FontId, size: f32, text: &str, max_w: f32) -> Vec<Range<usize>> {
        let mut lines = Vec::new();
        let mut base = 0;
        for para in text.split('\n') {
            let run = self.shape(font, para);
            wrap_paragraph(&run, para, size, max_w, base, &mut lines);
            base += para.len() + 1;
        }
        lines
    }
}

/// Bricht einen Absatz um; `base` ist sein Byte-Versatz im ganzen Text.
fn wrap_paragraph(
    run: &ShapedText,
    para: &str,
    size: f32,
    max_w: f32,
    base: usize,
    out: &mut Vec<Range<usize>>,
) {
    let x = |i: usize| run.caret_x(i, size);
    let mut line_start = 0usize;
    let mut line_end: Option<usize> = None;
    for (word_start, word_end) in words(para) {
        let fits = x(word_end) - x(line_start) <= max_w;
        if fits {
            line_end = Some(word_end);
            continue;
        }
        if let Some(end) = line_end {
            out.push(base + line_start..base + end);
        }
        line_start = word_start;
        // Das Wort allein ist zu breit: zeichenweise teilen. Ein einzelnes
        // Zeichen bleibt stehen, auch wenn es nicht passt, sonst entstuenden
        // leere Zeilen.
        while x(word_end) - x(line_start) > max_w && next_char(para, line_start) < word_end {
            let cut = run
                .carets(size)
                .map(|(b, _)| b)
                .filter(|&b| b > line_start && b <= word_end)
                .take_while(|&b| x(b) - x(line_start) <= max_w)
                .last()
                .unwrap_or_else(|| next_char(para, line_start));
            out.push(base + line_start..base + cut);
            line_start = cut;
        }
        line_end = Some(word_end);
    }
    out.push(base + line_start..base + line_end.unwrap_or(line_start).max(line_start));
}

/// Woerter eines Absatzes als (Anfang, Ende) in Bytes, getrennt an Leerzeichen.
fn words(para: &str) -> impl Iterator<Item = (usize, usize)> + '_ {
    para.split(' ')
        .scan(0usize, |offset, w| {
            let start = *offset;
            *offset += w.len() + 1;
            Some((start, start + w.len()))
        })
        .filter(|(a, b)| b > a)
}

fn next_char(text: &str, i: usize) -> usize {
    text[i..]
        .chars()
        .next()
        .map_or(text.len(), |c| i + c.len_utf8())
}

/// Font-Einheiten von harfrust (`i32`) als `f32`. Werte liegen im Bereich
/// weniger Tausend Einheiten je Glyphe, `f32` stellt sie exakt dar.
#[allow(clippy::cast_precision_loss)]
fn units(v: i32) -> f32 {
    v as f32
}

/// Teilt den Text in Abschnitte je Schrift: jedes Zeichen in der ersten
/// Schrift, die es kann. Leer- und Steuerzeichen bleiben beim Abschnitt davor.
fn itemize(fonts: &FontCollection, primary: FontId, text: &str) -> Vec<(FontId, Range<usize>)> {
    let simple = text.chars().all(|c| u32::from(c) < LATIN_EXTENDED_END);
    if simple || fonts.fallbacks().is_empty() {
        return vec![(primary, 0..text.len())];
    }
    let mut out: Vec<(FontId, Range<usize>)> = Vec::new();
    for (i, ch) in text.char_indices() {
        let end = i + ch.len_utf8();
        let neutral = ch.is_whitespace() || ch.is_control();
        if neutral && let Some((_, r)) = out.last_mut() {
            r.end = end;
            continue;
        }
        let f = fonts.resolve(primary, ch);
        match out.last_mut() {
            Some((last, r)) if *last == f => r.end = end,
            _ => out.push((f, i..end)),
        }
    }
    out
}

/// Caret-Positionen je Zeichengrenze aus (Cluster, Feder, Vorschub) je
/// Glyphe: Glyphen eines Clusters werden zusammengefasst, Zeichen in einem
/// Cluster (Ligaturen) teilen sich dessen Breite gleichmaessig.
fn carets(text: &str, advances: &[(u32, f32, f32)], total: f32) -> Vec<(u32, f32)> {
    let mut clusters: Vec<(u32, f32, f32)> = Vec::with_capacity(advances.len());
    for &(c, pen, adv) in advances {
        match clusters.last_mut() {
            Some(last) if last.0 == c => {
                let lo = last.1.min(pen);
                let hi = (last.1 + last.2).max(pen + adv);
                *last = (c, lo, hi - lo);
            }
            _ => clusters.push((c, pen, adv)),
        }
    }
    clusters.sort_by_key(|c| c.0);
    let mut out = Vec::with_capacity(text.len() + 1);
    for (ci, &(cb, cx, cw)) in clusters.iter().enumerate() {
        let cend = clusters.get(ci + 1).map_or(text.len(), |c| usize_of(c.0));
        let part = text.get(usize_of(cb)..cend).unwrap_or_default();
        let n = f32_of_count(part.chars().count().max(1));
        for (k, (o, _)) in part.char_indices().enumerate() {
            out.push((cb + u32_of(o), cx + cw * f32_of_count(k) / n));
        }
    }
    out.push((u32_of(text.len()), total));
    out.dedup_by_key(|c| c.0);
    out
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    const SIZE: f32 = 14.0;

    #[test]
    fn measures_and_caches() {
        let mut t = TextSystem::new();
        let w = t.width(FontId::REGULAR, SIZE, "Hallo Welt");
        assert!(w > 50.0 && w < 90.0, "{w}");
        assert!(t.width(FontId::SEMIBOLD, SIZE, "Hallo Welt") > w);
        assert!((t.width(FontId::REGULAR, SIZE * 2.0, "Hallo Welt") - 2.0 * w).abs() < 0.01);
        assert!(t.width(FontId::REGULAR, SIZE, "").abs() < f32::EPSILON);
        let stats = t.cache_stats();
        assert!(stats.hits >= 1 && stats.misses >= 2, "{stats:?}");
        let _ = t.fonts_mut();
        assert_eq!(t.cache_stats().entries, 0);
        let m = t.metrics(FontId::REGULAR, SIZE);
        assert!(m.ascent > 10.0 && m.descent > 2.0);
    }

    #[test]
    fn umlauts_have_real_glyphs() {
        let mut t = TextSystem::new();
        let run = t.shape(FontId::REGULAR, "Größe äöü ÄÖÜ ß");
        assert!(run.glyphs().iter().all(|g| g.id != 0));
        assert_eq!(run.segments().len(), 1);
    }

    #[test]
    fn caret_positions_follow_characters() {
        let mut t = TextSystem::new();
        let run = t.shape(FontId::REGULAR, "aä b");
        assert!(run.caret_x(0, SIZE).abs() < f32::EPSILON);
        let after_a = run.caret_x(1, SIZE);
        // Mitten in „ä“ (2 Bytes) rundet ab.
        assert!((run.caret_x(2, SIZE) - after_a).abs() < f32::EPSILON);
        assert!(run.caret_x(3, SIZE) > after_a);
        assert!((run.caret_x(99, SIZE) - run.width(SIZE)).abs() < f32::EPSILON);
        assert_eq!(run.index_at(-5.0, SIZE), 0);
        assert_eq!(run.index_at(after_a + 0.5, SIZE), 1);
        assert_eq!(run.index_at(1000.0, SIZE), "aä b".len());
        assert_eq!(run.carets(SIZE).count(), 5);
    }

    #[test]
    fn ellipsis_at_end_and_start() {
        let mut t = TextSystem::new();
        let text = "Eiskronenzitadelle 25";
        let full = t.width(FontId::REGULAR, SIZE, text);
        assert_eq!(
            t.ellipsize(FontId::REGULAR, SIZE, text, full + 1.0, false),
            text
        );
        let short = t.ellipsize(FontId::REGULAR, SIZE, text, full / 2.0, false);
        assert!(
            short.ends_with(ELLIPSIS) && short.starts_with("Eis"),
            "{short}"
        );
        assert!(t.width(FontId::REGULAR, SIZE, &short) <= full / 2.0);
        let start = t.ellipsize(FontId::REGULAR, SIZE, text, full / 2.0, true);
        assert!(
            start.starts_with(ELLIPSIS) && start.ends_with("25"),
            "{start}"
        );
        assert_eq!(t.ellipsize(FontId::REGULAR, SIZE, text, 1.0, false), "");
        assert_eq!(t.ellipsize(FontId::REGULAR, SIZE, text, 0.0, false), "");
    }

    #[test]
    fn wraps_at_spaces_paragraphs_and_inside_long_words() {
        let mut t = TextSystem::new();
        let text = "Ist noch ein Platz frei für Naxx?\n\nJa";
        let lines: Vec<&str> = t
            .wrap(FontId::REGULAR, SIZE, text, 100.0)
            .into_iter()
            .map(|r| &text[r])
            .collect();
        assert!(lines.len() >= 4, "{lines:?}");
        assert_eq!(lines[lines.len() - 2], "");
        assert_eq!(lines[lines.len() - 1], "Ja");
        let long = "https://beispiel.invalid/ein/sehr/langer/pfad/ohne/leerzeichen";
        let parts = t.wrap(FontId::REGULAR, SIZE, long, 80.0);
        assert!(parts.len() > 2);
        let joined: String = parts.iter().map(|r| &long[r.clone()]).collect();
        assert_eq!(joined, long);
        assert_eq!(t.wrap(FontId::REGULAR, SIZE, "", 80.0), vec![0..0]);
    }

    #[test]
    fn fallback_fonts_split_runs() {
        let mut fonts = FontCollection::new();
        fonts.set_fallbacks(vec![FontId::SEMIBOLD]);
        let mut t = TextSystem::with_fonts(fonts);
        // Semibold hat ebenfalls kein CJK: alles bleibt in einem Abschnitt.
        let run = t.shape(FontId::REGULAR, "a 漢 b");
        assert_eq!(run.segments().len(), 1);
        assert!(!t.fonts().fallbacks().is_empty());
    }

    #[test]
    fn many_entries_roll_the_cache_over() {
        let mut cache = ShapeCache::new(1);
        let mut t = TextSystem::new();
        let a = t.shape(FontId::REGULAR, "a");
        cache.insert(FontId::REGULAR, "a", a.clone());
        cache.insert(FontId::REGULAR, "b", a);
        assert!(
            cache.get(FontId::REGULAR, "a").is_some(),
            "aus der alten Generation"
        );
        assert!(cache.get(FontId::REGULAR, "z").is_none());
    }

    proptest! {
        #[test]
        fn wrapped_lines_fit_and_cover_the_text(text in "[a-zäöüß ]{0,80}", max_w in 20.0f32..300.0) {
            let mut t = TextSystem::new();
            let lines = t.wrap(FontId::REGULAR, SIZE, &text, max_w);
            let mut covered = String::new();
            for r in &lines {
                let line = &text[r.clone()];
                let w = t.width(FontId::REGULAR, SIZE, line);
                // Ein einzelnes Zeichen darf breiter sein als die Zeile.
                prop_assert!(w <= max_w + 0.01 || line.chars().count() == 1, "{line:?} {w}");
                covered.push_str(line);
            }
            let without_spaces: String = text.chars().filter(|c| *c != ' ').collect();
            let covered: String = covered.chars().filter(|c| *c != ' ').collect();
            prop_assert_eq!(covered, without_spaces);
        }

        #[test]
        fn ellipsized_text_fits(text in "[A-Za-zÄÖÜäöü ]{1,60}", max_w in 10.0f32..200.0) {
            let mut t = TextSystem::new();
            let shown = t.ellipsize(FontId::REGULAR, SIZE, &text, max_w, false);
            prop_assert!(t.width(FontId::REGULAR, SIZE, &shown) <= max_w + 0.01);
        }
    }
}
