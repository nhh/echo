//! Die aufgezeichnete Zeichenliste, unabhaengig vom Backend.

use std::ops::Range;

use kurbo::{Affine, BezPath, Circle, Line, PathEl, Point, Rect, RoundedRect, Stroke};
use peniko::{Fill, FontData, Gradient};

use super::{Color, Image};
use crate::text::ShapedText;
use crate::units::{u32_of, usize_of};

/// Bildpinsel: ein [`Image`] mit Abtastparametern.
pub type ImageBrush = peniko::ImageBrush<Image>;

/// Womit eine Flaeche gefuellt wird: Farbe, Verlauf oder Bild.
pub type Brush = peniko::Brush<ImageBrush, Gradient>;

/// Eine aufgezeichnete Form. Pfade liegen in der Pfad-Arena der Liste,
/// damit ein Befehl klein und `Copy` bleibt.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    Rect(Rect),
    RoundedRect(RoundedRect),
    Circle(Circle),
    Line(Line),
    /// Bereich in [`DrawList::path_elements`].
    Path(u32, u32),
}

/// Alles, was als Form aufgezeichnet werden kann.
pub trait RecordShape {
    /// Legt die Form ab (Pfade in die Arena) und liefert die Referenz.
    fn record(&self, arena: &mut Vec<PathEl>) -> Shape;
}

impl RecordShape for Rect {
    fn record(&self, _: &mut Vec<PathEl>) -> Shape {
        Shape::Rect(*self)
    }
}

impl RecordShape for RoundedRect {
    fn record(&self, _: &mut Vec<PathEl>) -> Shape {
        Shape::RoundedRect(*self)
    }
}

impl RecordShape for Circle {
    fn record(&self, _: &mut Vec<PathEl>) -> Shape {
        Shape::Circle(*self)
    }
}

impl RecordShape for Line {
    fn record(&self, _: &mut Vec<PathEl>) -> Shape {
        Shape::Line(*self)
    }
}

impl RecordShape for BezPath {
    fn record(&self, arena: &mut Vec<PathEl>) -> Shape {
        let start = u32_of(arena.len());
        arena.extend_from_slice(self.elements());
        Shape::Path(start, u32_of(arena.len()))
    }
}

/// Ein Zeichenbefehl. Jeder traegt die volle Transformation, die beim
/// Aufzeichnen galt; die Backends muessen so keinen Stapel nachfuehren.
#[derive(Clone, Debug)]
pub enum Cmd {
    Fill {
        shape: Shape,
        brush: Brush,
        rule: Fill,
        transform: Affine,
    },
    Stroke {
        shape: Shape,
        /// Index in [`DrawList::stroke_style`].
        stroke: u32,
        brush: Brush,
        transform: Affine,
    },
    /// Bild in Pixelgroesse am Ursprung, durch `transform` platziert.
    Image {
        brush: ImageBrush,
        transform: Affine,
    },
    /// Weiches, abgerundetes Rechteck (Schatten): Gauss mit `std_dev`.
    BlurredRect {
        rect: Rect,
        radius: f64,
        std_dev: f64,
        color: Color,
        transform: Affine,
    },
    /// Glyphen in [`DrawList::glyphs`], Positionen in Pixeln relativ zu `transform`.
    Glyphs {
        font: FontData,
        size: f32,
        brush: Brush,
        glyphs: Range<u32>,
        transform: Affine,
    },
    /// Ebene mit Clip und Deckkraft; bis zum passenden `PopLayer`.
    PushLayer {
        clip: Shape,
        alpha: f32,
        transform: Affine,
    },
    PopLayer,
}

/// Eine Glyphe mit Position (Pixel, relativ zum Ursprung des Laufs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacedGlyph {
    pub id: u32,
    pub x: f32,
    pub y: f32,
}

/// Die Zeichenliste eines Frames. Die Widgets zeichnen hinein, danach
/// spielt ein Backend sie ab ([`crate::gfx::cpu`] oder `gpu`). Sie kennt
/// weder GPU noch Fenster; `clear()` behaelt alle Puffer fuer den
/// naechsten Frame.
///
/// Transformationen werden wie bei einer Leinwand gestapelt und mit
/// jedem Befehl gespeichert.
#[derive(Clone, Debug, Default)]
pub struct DrawList {
    cmds: Vec<Cmd>,
    paths: Vec<PathEl>,
    glyphs: Vec<PlacedGlyph>,
    strokes: Vec<Stroke>,
    transforms: Vec<Affine>,
    transform: Affine,
    layers: u32,
}

impl DrawList {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Leert die Liste fuer den naechsten Frame; Kapazitaeten bleiben.
    pub fn clear(&mut self) {
        self.cmds.clear();
        self.paths.clear();
        self.glyphs.clear();
        self.strokes.clear();
        self.transforms.clear();
        self.transform = Affine::IDENTITY;
        self.layers = 0;
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.cmds.is_empty()
    }

    #[must_use]
    pub fn commands(&self) -> &[Cmd] {
        &self.cmds
    }

    /// Die Elemente eines aufgezeichneten Pfades; ein fremder Bereich
    /// liefert einen leeren Pfad statt eines Panics.
    #[must_use]
    pub fn path_elements(&self, start: u32, end: u32) -> &[PathEl] {
        self.paths
            .get(usize_of(start)..usize_of(end))
            .unwrap_or_default()
    }

    /// Der Strichstil eines `Stroke`-Befehls; ein fremder Index liefert
    /// einen Haarstrich.
    #[must_use]
    pub fn stroke_style(&self, index: u32) -> Stroke {
        self.strokes
            .get(usize_of(index))
            .cloned()
            .unwrap_or_default()
    }

    #[must_use]
    pub fn glyphs(&self, range: Range<u32>) -> &[PlacedGlyph] {
        self.glyphs
            .get(usize_of(range.start)..usize_of(range.end))
            .unwrap_or_default()
    }

    /// Offene Ebenen; am Ende eines Frames muss es 0 sein.
    #[must_use]
    pub fn open_layers(&self) -> u32 {
        self.layers
    }

    /// Die gerade geltende Transformation.
    #[must_use]
    pub fn transform(&self) -> Affine {
        self.transform
    }

    /// Multipliziert `t` an die aktuelle Transformation (wie `canvas.concat`).
    pub fn push_transform(&mut self, t: Affine) {
        self.transforms.push(self.transform);
        self.transform *= t;
    }

    /// Ein ueberzaehliges `pop_transform` wird ignoriert: kein Panic im Frame.
    pub fn pop_transform(&mut self) {
        if let Some(t) = self.transforms.pop() {
            self.transform = t;
        }
    }

    pub fn fill(&mut self, shape: &impl RecordShape, brush: impl Into<Brush>) {
        self.fill_with_rule(shape, brush, Fill::NonZero);
    }

    pub fn fill_with_rule(
        &mut self,
        shape: &impl RecordShape,
        brush: impl Into<Brush>,
        rule: Fill,
    ) {
        let shape = shape.record(&mut self.paths);
        self.cmds.push(Cmd::Fill {
            shape,
            brush: brush.into(),
            rule,
            transform: self.transform,
        });
    }

    pub fn stroke(&mut self, shape: &impl RecordShape, stroke: &Stroke, brush: impl Into<Brush>) {
        let shape = shape.record(&mut self.paths);
        self.strokes.push(stroke.clone());
        self.cmds.push(Cmd::Stroke {
            shape,
            stroke: u32_of(self.strokes.len() - 1),
            brush: brush.into(),
            transform: self.transform,
        });
    }

    /// Bild in ein Zielrechteck gestreckt.
    pub fn draw_image(&mut self, image: &Image, dst: Rect, alpha: f32) {
        let sx = dst.width() / f64::from(image.width());
        let sy = dst.height() / f64::from(image.height());
        self.cmds.push(Cmd::Image {
            brush: image.brush().with_alpha(alpha),
            transform: self.transform
                * Affine::translate(dst.origin().to_vec2())
                * Affine::scale_non_uniform(sx, sy),
        });
    }

    /// Weiches, abgerundetes Rechteck (Schatten wie CSS `box-shadow`).
    pub fn blurred_rect(&mut self, rect: Rect, radius: f64, std_dev: f64, color: Color) {
        self.cmds.push(Cmd::BlurredRect {
            rect,
            radius,
            std_dev,
            color,
            transform: self.transform,
        });
    }

    /// Zeichnet einen geformten Lauf; `origin` ist der Anfang der Grundlinie.
    pub fn draw_text(
        &mut self,
        text: &ShapedText,
        origin: Point,
        size: f32,
        brush: impl Into<Brush>,
    ) {
        let brush = brush.into();
        let transform = self.transform * Affine::translate(origin.to_vec2());
        for seg in text.segments() {
            let start = u32_of(self.glyphs.len());
            let placed = text
                .glyphs()
                .get(seg.glyphs.clone())
                .unwrap_or_default()
                .iter()
                .map(|g| PlacedGlyph {
                    id: g.id,
                    x: g.x * size,
                    y: g.y * size,
                });
            self.glyphs.extend(placed);
            let end = u32_of(self.glyphs.len());
            if start == end {
                continue;
            }
            self.cmds.push(Cmd::Glyphs {
                font: seg.font.clone(),
                size,
                brush: brush.clone(),
                glyphs: start..end,
                transform,
            });
        }
    }

    /// Ebene mit Clip auf `shape` und Deckkraft `alpha` fuer alles bis
    /// zum naechsten [`Self::pop_layer`].
    pub fn push_layer(&mut self, shape: &impl RecordShape, alpha: f32) {
        let clip = shape.record(&mut self.paths);
        self.layers += 1;
        self.cmds.push(Cmd::PushLayer {
            clip,
            alpha,
            transform: self.transform,
        });
    }

    /// Clip-Ebene ohne Deckkraft.
    pub fn push_clip(&mut self, shape: &impl RecordShape) {
        self.push_layer(shape, 1.0);
    }

    /// Ein ueberzaehliges `pop_layer` wird ignoriert.
    pub fn pop_layer(&mut self) {
        if self.layers > 0 {
            self.layers -= 1;
            self.cmds.push(Cmd::PopLayer);
        }
    }
}

/// Wie fein Kreise und abgerundete Ecken in Pfade aufgeloest werden (Pixel).
const FLATTEN_TOLERANCE: f64 = 0.1;

/// Loest eine Form in einen Pfad auf (fuer Backends ohne eigene Primitive).
pub(crate) fn shape_path(list: &DrawList, shape: &Shape, out: &mut BezPath) {
    use kurbo::Shape as _;
    out.truncate(0);
    match shape {
        Shape::Rect(r) => out.extend(r.path_elements(FLATTEN_TOLERANCE)),
        Shape::RoundedRect(r) => out.extend(r.path_elements(FLATTEN_TOLERANCE)),
        Shape::Circle(c) => out.extend(c.path_elements(FLATTEN_TOLERANCE)),
        Shape::Line(l) => out.extend(l.path_elements(FLATTEN_TOLERANCE)),
        Shape::Path(a, b) => out.extend(list.path_elements(*a, *b).iter().copied()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clear_keeps_capacity_and_resets_state() {
        let mut s = DrawList::new();
        s.push_transform(Affine::translate((5.0, 0.0)));
        let mut p = BezPath::new();
        p.move_to((0.0, 0.0));
        p.line_to((1.0, 1.0));
        s.fill(&p, Color::BLACK);
        s.push_clip(&Rect::new(0.0, 0.0, 1.0, 1.0));
        assert_eq!(s.open_layers(), 1);
        let cap = s.cmds.capacity();
        s.clear();
        assert!(s.is_empty());
        assert_eq!(s.cmds.capacity(), cap);
        assert_eq!(s.transform(), Affine::IDENTITY);
        s.pop_layer();
        s.pop_transform();
        assert!(s.is_empty());
    }

    #[test]
    fn transforms_stack_like_a_canvas() {
        let mut s = DrawList::new();
        s.push_transform(Affine::translate((10.0, 0.0)));
        s.push_transform(Affine::scale(2.0));
        s.fill(&Rect::new(0.0, 0.0, 1.0, 1.0), Color::WHITE);
        s.pop_transform();
        s.pop_transform();
        let Cmd::Fill { transform, .. } = &s.commands()[0] else {
            panic!("erwartet Fill")
        };
        assert_eq!(*transform * Point::new(1.0, 1.0), Point::new(12.0, 2.0));
    }

    #[test]
    fn paths_land_in_the_arena_and_bad_indices_are_empty() {
        let mut s = DrawList::new();
        let mut p = BezPath::new();
        p.move_to((0.0, 0.0));
        p.line_to((4.0, 0.0));
        s.stroke(&p, &Stroke::new(1.0), Color::BLACK);
        let Cmd::Stroke {
            shape: Shape::Path(a, b),
            stroke,
            ..
        } = s.commands()[0]
        else {
            panic!("erwartet Pfad")
        };
        assert_eq!(s.path_elements(a, b), p.elements());
        assert!((s.stroke_style(stroke).width - 1.0).abs() < f64::EPSILON);
        assert!(s.path_elements(5, 99).is_empty());
        assert!(s.glyphs(3..9).is_empty());
        let mut out = BezPath::new();
        for shape in [
            Shape::Rect(Rect::new(0.0, 0.0, 1.0, 1.0)),
            Shape::RoundedRect(RoundedRect::new(0.0, 0.0, 4.0, 4.0, 1.0)),
            Shape::Circle(Circle::new((0.0, 0.0), 1.0)),
            Shape::Line(Line::new((0.0, 0.0), (1.0, 1.0))),
            Shape::Path(a, b),
        ] {
            shape_path(&s, &shape, &mut out);
            assert!(!out.elements().is_empty());
        }
    }

    #[test]
    fn text_becomes_glyph_commands() {
        let mut text = crate::text::TextSystem::new();
        let run = text.shape(crate::text::FontId::REGULAR, "Grüße");
        let mut s = DrawList::new();
        s.draw_text(&run, Point::new(3.0, 10.0), 14.0, Color::BLACK);
        assert_eq!(s.glyphs.len(), run.glyphs().len());
        assert!(matches!(s.commands()[0], Cmd::Glyphs { .. }));
    }
}
