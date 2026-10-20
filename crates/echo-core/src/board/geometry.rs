//! Wo eine Form liegt, wie dick sie strichelt und ob ein Punkt sie trifft
//! (echo-183). Pfeile, die an einer Form angedockt sind, fragen dafuer die
//! Tafel nach deren Rahmen; `find` ist diese Frage.

use std::ops::{Add, Mul, Sub};

use super::shape::{ArrowEnd, BoardFill, BoardShape, BoardSize, ShapeKind};

/// Ein Punkt oder eine Richtung in Tafelkoordinaten.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

impl Vec2 {
    #[must_use]
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    #[must_use]
    pub fn dot(self, other: Self) -> f32 {
        self.x * other.x + self.y * other.y
    }

    #[must_use]
    pub fn length_squared(self) -> f32 {
        self.dot(self)
    }

    #[must_use]
    pub fn distance(self, other: Self) -> f32 {
        (self - other).length_squared().sqrt()
    }
}

impl Add for Vec2 {
    type Output = Self;
    fn add(self, other: Self) -> Self {
        Self::new(self.x + other.x, self.y + other.y)
    }
}

impl Sub for Vec2 {
    type Output = Self;
    fn sub(self, other: Self) -> Self {
        Self::new(self.x - other.x, self.y - other.y)
    }
}

impl Mul<f32> for Vec2 {
    type Output = Self;
    fn mul(self, factor: f32) -> Self {
        Self::new(self.x * factor, self.y * factor)
    }
}

/// Ein Rechteck in Tafelkoordinaten; der Kern kennt keine Grafik-Crate.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BoardRect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl BoardRect {
    #[must_use]
    pub const fn new(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    /// Das Rechteck zwischen zwei Ecken, egal in welcher Richtung aufgezogen.
    #[must_use]
    pub fn between(a: Vec2, b: Vec2) -> Self {
        Self::new(a.x.min(b.x), a.y.min(b.y), a.x.max(b.x), a.y.max(b.y))
    }

    #[must_use]
    pub fn width(&self) -> f32 {
        self.right - self.left
    }

    #[must_use]
    pub fn height(&self) -> f32 {
        self.bottom - self.top
    }

    #[must_use]
    pub fn center(&self) -> Vec2 {
        Vec2::new(
            f32::midpoint(self.left, self.right),
            f32::midpoint(self.top, self.bottom),
        )
    }

    #[must_use]
    pub fn contains(&self, p: Vec2) -> bool {
        p.x >= self.left && p.x <= self.right && p.y >= self.top && p.y <= self.bottom
    }

    #[must_use]
    pub fn inflate(&self, d: f32) -> Self {
        Self::new(self.left - d, self.top - d, self.right + d, self.bottom + d)
    }

    #[must_use]
    pub fn intersects(&self, o: &Self) -> bool {
        self.left <= o.right && o.left <= self.right && self.top <= o.bottom && o.top <= self.bottom
    }

    #[must_use]
    pub fn union(&self, o: &Self) -> Self {
        Self::new(
            self.left.min(o.left),
            self.top.min(o.top),
            self.right.max(o.right),
            self.bottom.max(o.bottom),
        )
    }
}

/// Der Marker ist so viel breiter als der Stift.
const HIGHLIGHT_FACTOR: f32 = 4.0;

/// Abstand, den ein Pfeil vor der Form haelt, an der er andockt.
const ARROW_GAP: f32 = 6.0;

/// Spiel beim Pruefen, ob ein Schnittpunkt auf dem Rand liegt.
const EDGE_SLACK: f32 = 0.01;

/// Strichstaerken wie tldraw (2 / 3,5 / 5 / 10), der Marker breiter.
#[must_use]
pub fn stroke_width(shape: &BoardShape) -> f32 {
    let width = match shape.size {
        BoardSize::S => 2.0,
        BoardSize::M => 3.5,
        BoardSize::L => 5.0,
        BoardSize::XL => 10.0,
    };
    if shape.kind == ShapeKind::Highlight {
        width * HIGHLIGHT_FACTOR
    } else {
        width
    }
}

/// Der Rahmen einer Form, auch wenn sie gerade rueckwaerts aufgezogen wird.
#[must_use]
pub fn bounds<'a>(shape: &BoardShape, find: &impl Fn(&str) -> Option<&'a BoardShape>) -> BoardRect {
    match shape.kind {
        ShapeKind::Draw | ShapeKind::Highlight => stroke_bounds(shape),
        ShapeKind::Arrow => {
            let (a, b) = arrow_ends(shape, find);
            BoardRect::between(a, b)
        }
        _ => BoardRect::between(
            Vec2::new(shape.x, shape.y),
            Vec2::new(shape.x + shape.w, shape.y + shape.h),
        ),
    }
}

fn stroke_bounds(shape: &BoardShape) -> BoardRect {
    if shape.points.len() < 2 {
        return BoardRect::new(shape.x, shape.y, shape.x, shape.y);
    }
    let mut r = BoardRect::new(f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for pair in shape.points.as_chunks::<2>().0 {
        r.left = r.left.min(pair[0]);
        r.right = r.right.max(pair[0]);
        r.top = r.top.min(pair[1]);
        r.bottom = r.bottom.max(pair[1]);
    }
    BoardRect::new(
        shape.x + r.left,
        shape.y + r.top,
        shape.x + r.right,
        shape.y + r.bottom,
    )
}

/// Die beiden Enden eines Pfeils. Angedockt zeigt ein Ende auf seinen
/// Ankerpunkt, haelt aber vor dem Rand der Form an.
#[must_use]
pub fn arrow_ends<'a>(
    arrow: &BoardShape,
    find: &impl Fn(&str) -> Option<&'a BoardShape>,
) -> (Vec2, Vec2) {
    let fallback = ArrowEnd::free(arrow.x, arrow.y);
    let start = arrow.start.as_ref().unwrap_or(&fallback);
    let end = arrow.end.as_ref().unwrap_or(&fallback);
    let a = anchor(start, find);
    let b = anchor(end, find);
    (clip(start, b, a, find), clip(end, a, b, find))
}

/// Die Form, an der ein Ende haengt; Pfeile an Pfeilen gibt es nicht.
fn target<'a>(
    end: &ArrowEnd,
    find: &impl Fn(&str) -> Option<&'a BoardShape>,
) -> Option<&'a BoardShape> {
    end.bound
        .as_deref()
        .and_then(find)
        .filter(|t| t.kind != ShapeKind::Arrow)
}

fn anchor<'a>(end: &ArrowEnd, find: &impl Fn(&str) -> Option<&'a BoardShape>) -> Vec2 {
    match target(end, find) {
        Some(target) => {
            let r = bounds(target, find);
            Vec2::new(
                r.left + end.anchor_x * r.width(),
                r.top + end.anchor_y * r.height(),
            )
        }
        None => Vec2::new(end.x, end.y),
    }
}

/// Von `from` zum Ankerpunkt `to`: wo die Linie in den Rahmen der Form
/// eintritt, mit etwas Abstand. Frei: der Ankerpunkt selbst.
fn clip<'a>(
    end: &ArrowEnd,
    from: Vec2,
    to: Vec2,
    find: &impl Fn(&str) -> Option<&'a BoardShape>,
) -> Vec2 {
    let Some(target) = target(end, find) else {
        return to;
    };
    let r = bounds(target, find).inflate(ARROW_GAP);
    if !r.contains(to) || r.contains(from) {
        return to;
    }
    // Kleinster Schritt von `from` aus, bei dem die Linie eine Kante erreicht.
    let d = to - from;
    let mut t = 1.0f32;
    for (edge, delta, start) in [
        (r.left, d.x, from.x),
        (r.right, d.x, from.x),
        (r.top, d.y, from.y),
        (r.bottom, d.y, from.y),
    ] {
        if delta.abs() < f32::EPSILON {
            continue;
        }
        let s = (edge - start) / delta;
        if s >= 0.0 && s < t && r.inflate(EDGE_SLACK).contains(from + d * s) {
            t = s;
        }
    }
    from + d * t
}

/// Trifft `p` die Form? `tolerance` in Tafeleinheiten (die Oberflaeche
/// rechnet ein paar Pixel je nach Zoom um). Ungefuellte Formen trifft man
/// nur an ihrem Rand, wie in tldraw.
#[must_use]
pub fn hit<'a>(
    shape: &BoardShape,
    p: Vec2,
    tolerance: f32,
    find: &impl Fn(&str) -> Option<&'a BoardShape>,
) -> bool {
    let half = stroke_width(shape) / 2.0 + tolerance;
    let r = bounds(shape, find);
    if !r.inflate(half).contains(p) {
        return false;
    }
    match shape.kind {
        ShapeKind::Draw | ShapeKind::Highlight => distance_to_polyline(shape, p) <= half,
        ShapeKind::Arrow => {
            let (a, b) = arrow_ends(shape, find);
            distance_to_segment(p, a, b) <= half
        }
        ShapeKind::Text | ShapeKind::Note => true,
        kind => {
            (shape.fill != BoardFill::None && inside(kind, &r, p))
                || distance_to_outline(kind, &r, p) <= half
        }
    }
}

fn inside(kind: ShapeKind, r: &BoardRect, p: Vec2) -> bool {
    match kind {
        ShapeKind::Ellipse => ellipse(r, p) <= 1.0,
        ShapeKind::Diamond => diamond(r, p) <= 1.0,
        _ => r.contains(p),
    }
}

fn distance_to_outline(kind: ShapeKind, r: &BoardRect, p: Vec2) -> f32 {
    match kind {
        // Naeherung: Abweichung vom Einheitskreis, mal dem kleineren Radius.
        ShapeKind::Ellipse => (ellipse(r, p).sqrt() - 1.0).abs() * r.width().min(r.height()) / 2.0,
        ShapeKind::Diamond => {
            let c = r.center();
            polygon_distance(
                p,
                &[
                    Vec2::new(c.x, r.top),
                    Vec2::new(r.right, c.y),
                    Vec2::new(c.x, r.bottom),
                    Vec2::new(r.left, c.y),
                ],
            )
        }
        _ => polygon_distance(
            p,
            &[
                Vec2::new(r.left, r.top),
                Vec2::new(r.right, r.top),
                Vec2::new(r.right, r.bottom),
                Vec2::new(r.left, r.bottom),
            ],
        ),
    }
}

/// Abstand zum naechsten Rand eines geschlossenen Vielecks.
fn polygon_distance(p: Vec2, corners: &[Vec2; 4]) -> f32 {
    (0..corners.len())
        .map(|i| distance_to_segment(p, corners[i], corners[(i + 1) % corners.len()]))
        .fold(f32::MAX, f32::min)
}

/// 1 auf dem Rand der Ellipse, darunter innen.
fn ellipse(r: &BoardRect, p: Vec2) -> f32 {
    let rx = (r.width() / 2.0).max(1.0);
    let ry = (r.height() / 2.0).max(1.0);
    let d = p - r.center();
    d.x * d.x / (rx * rx) + d.y * d.y / (ry * ry)
}

/// 1 auf dem Rand der Raute, darunter innen.
fn diamond(r: &BoardRect, p: Vec2) -> f32 {
    let d = p - r.center();
    d.x.abs() / (r.width() / 2.0).max(1.0) + d.y.abs() / (r.height() / 2.0).max(1.0)
}

fn distance_to_polyline(shape: &BoardShape, p: Vec2) -> f32 {
    let origin = Vec2::new(shape.x, shape.y);
    let corners: Vec<Vec2> = shape
        .points
        .as_chunks::<2>()
        .0
        .iter()
        .map(|[x, y]| origin + Vec2::new(*x, *y))
        .collect();
    if let [only] = corners.as_slice() {
        return p.distance(*only);
    }
    corners
        .windows(2)
        .map(|w| distance_to_segment(p, w[0], w[1]))
        .fold(f32::MAX, f32::min)
}

/// Abstand von `p` zur Strecke von `a` nach `b`.
#[must_use]
pub fn distance_to_segment(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let ab = b - a;
    let len = ab.length_squared();
    if len < f32::EPSILON {
        return p.distance(a);
    }
    let t = ((p - a).dot(ab) / len).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::BoardDocument;

    fn none(_: &str) -> Option<&'static BoardShape> {
        None
    }

    pub(crate) fn rect(id: &str, x: f32, y: f32, w: f32, h: f32) -> BoardShape {
        BoardShape {
            x,
            y,
            w,
            h,
            ..BoardShape::new(id, ShapeKind::Rectangle)
        }
    }

    #[test]
    fn an_empty_rectangle_is_hit_only_at_its_edge_a_filled_one_everywhere() {
        let empty = rect("r", 0.0, 0.0, 100.0, 50.0);
        let filled = BoardShape {
            fill: BoardFill::Solid,
            ..empty.clone()
        };
        assert!(hit(&empty, Vec2::new(0.0, 25.0), 2.0, &none));
        assert!(!hit(&empty, Vec2::new(50.0, 25.0), 2.0, &none));
        assert!(hit(&filled, Vec2::new(50.0, 25.0), 2.0, &none));
        assert!(!hit(&filled, Vec2::new(150.0, 25.0), 2.0, &none));
    }

    #[test]
    fn ellipses_diamonds_text_and_notes_are_hit_where_they_are() {
        let ellipse = BoardShape {
            kind: ShapeKind::Ellipse,
            ..rect("e", 0.0, 0.0, 100.0, 100.0)
        };
        assert!(hit(&ellipse, Vec2::new(50.0, 1.0), 2.0, &none));
        assert!(!hit(&ellipse, Vec2::new(50.0, 50.0), 2.0, &none));
        assert!(!hit(&ellipse, Vec2::new(3.0, 3.0), 2.0, &none));
        let filled = BoardShape {
            fill: BoardFill::Semi,
            ..ellipse
        };
        assert!(hit(&filled, Vec2::new(50.0, 50.0), 2.0, &none));

        let diamond = BoardShape {
            kind: ShapeKind::Diamond,
            ..rect("d", 0.0, 0.0, 100.0, 100.0)
        };
        assert!(hit(&diamond, Vec2::new(25.0, 25.0), 2.0, &none));
        assert!(!hit(&diamond, Vec2::new(5.0, 5.0), 2.0, &none));
        assert!(!hit(&diamond, Vec2::new(50.0, 50.0), 2.0, &none));
        let solid = BoardShape {
            fill: BoardFill::Solid,
            ..diamond
        };
        assert!(hit(&solid, Vec2::new(50.0, 50.0), 2.0, &none));

        let note = BoardShape {
            kind: ShapeKind::Note,
            ..rect("n", 0.0, 0.0, 10.0, 10.0)
        };
        assert!(hit(&note, Vec2::new(5.0, 5.0), 0.0, &none));
    }

    #[test]
    fn a_stroke_is_hit_along_its_line() {
        let stroke = BoardShape {
            x: 10.0,
            y: 10.0,
            points: vec![0.0, 0.0, 100.0, 0.0, 100.0, 100.0],
            ..BoardShape::new("s", ShapeKind::Draw)
        };
        assert!(hit(&stroke, Vec2::new(60.0, 11.0), 2.0, &none));
        assert!(hit(&stroke, Vec2::new(111.0, 60.0), 2.0, &none));
        assert!(!hit(&stroke, Vec2::new(60.0, 60.0), 2.0, &none));
        assert_eq!(
            bounds(&stroke, &none),
            BoardRect::new(10.0, 10.0, 110.0, 110.0)
        );

        let dot = BoardShape {
            points: vec![5.0, 5.0],
            ..BoardShape::new("p", ShapeKind::Highlight)
        };
        assert!(hit(&dot, Vec2::new(8.0, 5.0), 0.0, &none));
        assert!((stroke_width(&dot) - 14.0).abs() < f32::EPSILON);
        let empty = BoardShape::new("leer", ShapeKind::Draw);
        assert_eq!(bounds(&empty, &none), BoardRect::default());
    }

    #[test]
    fn a_bound_arrow_follows_its_shape_and_stops_at_the_edge() {
        let mut doc = BoardDocument::default();
        let boxed = rect("box", 100.0, 0.0, 100.0, 100.0);
        let arrow = BoardShape {
            start: Some(ArrowEnd::free(0.0, 50.0)),
            end: Some(ArrowEnd::bound_to(150.0, 50.0, "box")),
            ..BoardShape::new("pfeil", ShapeKind::Arrow)
        };
        let _ = doc.change(vec![boxed.clone(), arrow], &[]);

        let find = |id: &str| doc.find(id);
        let (_, end) = arrow_ends(doc.find("pfeil").unwrap(), &find);
        assert!((90.0..=99.0).contains(&end.x), "{end:?}");
        assert!((end.y - 50.0).abs() < 0.01);
        assert!(hit(
            doc.find("pfeil").unwrap(),
            Vec2::new(50.0, 50.0),
            1.0,
            &find
        ));

        let _ = doc.change(vec![BoardShape { y: 200.0, ..boxed }], &[]);
        let find = |id: &str| doc.find(id);
        let (_, moved) = arrow_ends(doc.find("pfeil").unwrap(), &find);
        assert!(moved.y > 190.0, "Das Ende wandert mit der Form.");

        let _ = doc.change(vec![], &["box".to_owned()]);
        let find = |id: &str| doc.find(id);
        let (_, loose) = arrow_ends(doc.find("pfeil").unwrap(), &find);
        assert_eq!(loose, Vec2::new(150.0, 50.0));
    }

    #[test]
    fn an_arrow_without_ends_sits_at_its_origin() {
        let arrow = BoardShape {
            x: 3.0,
            y: 4.0,
            ..BoardShape::new("a", ShapeKind::Arrow)
        };
        assert_eq!(bounds(&arrow, &none), BoardRect::new(3.0, 4.0, 3.0, 4.0));
    }

    #[test]
    fn rectangles_measure_and_combine() {
        let a = BoardRect::between(Vec2::new(10.0, 10.0), Vec2::new(0.0, 0.0));
        let b = BoardRect::new(5.0, 5.0, 20.0, 30.0);
        assert!(a.intersects(&b));
        assert!(!a.intersects(&BoardRect::new(11.0, 0.0, 12.0, 1.0)));
        assert_eq!(a.union(&b), BoardRect::new(0.0, 0.0, 20.0, 30.0));
        assert_eq!(b.center(), Vec2::new(12.5, 17.5));
        assert!(
            (distance_to_segment(Vec2::new(3.0, 4.0), Vec2::default(), Vec2::default()) - 5.0)
                .abs()
                < 1e-6
        );
    }
}
