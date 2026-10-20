//! Rechtecke teilen und stapeln: die wenigen Layout-Bausteine, die
//! Immediate-Mode-Screens brauchen. Reine Funktionen auf `kurbo::Rect`.

use kurbo::{Rect, Size};

/// Schneidet links `w` ab: (abgeschnitten, Rest). Nie breiter als `r`.
#[must_use]
pub fn split_left(r: Rect, w: f64) -> (Rect, Rect) {
    let x = (r.x0 + w.max(0.0)).min(r.x1);
    (
        Rect::new(r.x0, r.y0, x, r.y1),
        Rect::new(x, r.y0, r.x1, r.y1),
    )
}

/// Schneidet rechts `w` ab: (abgeschnitten, Rest).
#[must_use]
pub fn split_right(r: Rect, w: f64) -> (Rect, Rect) {
    let x = (r.x1 - w.max(0.0)).max(r.x0);
    (
        Rect::new(x, r.y0, r.x1, r.y1),
        Rect::new(r.x0, r.y0, x, r.y1),
    )
}

/// Schneidet oben `h` ab: (abgeschnitten, Rest).
#[must_use]
pub fn split_top(r: Rect, h: f64) -> (Rect, Rect) {
    let y = (r.y0 + h.max(0.0)).min(r.y1);
    (
        Rect::new(r.x0, r.y0, r.x1, y),
        Rect::new(r.x0, y, r.x1, r.y1),
    )
}

/// Schneidet unten `h` ab: (abgeschnitten, Rest).
#[must_use]
pub fn split_bottom(r: Rect, h: f64) -> (Rect, Rect) {
    let y = (r.y1 - h.max(0.0)).max(r.y0);
    (
        Rect::new(r.x0, y, r.x1, r.y1),
        Rect::new(r.x0, r.y0, r.x1, y),
    )
}

/// Ein Rechteck der Groesse `size`, mittig in `r`.
#[must_use]
pub fn center(r: Rect, size: Size) -> Rect {
    let c = r.center();
    Rect::from_center_size(c, size)
}

/// Innenabstand auf allen Seiten; zu grosse Abstaende ergeben ein leeres
/// Rechteck in der Mitte statt eines umgedrehten.
#[must_use]
pub fn inset(r: Rect, pad: f64) -> Rect {
    let c = r.center();
    let x0 = (r.x0 + pad).min(c.x);
    let y0 = (r.y0 + pad).min(c.y);
    Rect::new(x0, y0, (r.x1 - pad).max(x0), (r.y1 - pad).max(y0))
}

/// Ein senkrechter Stapel: liefert Zeile um Zeile mit festem Abstand.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Column {
    area: Rect,
    y: f64,
    gap: f64,
}

impl Column {
    #[must_use]
    pub fn new(area: Rect, gap: f64) -> Self {
        Self {
            area,
            y: area.y0,
            gap,
        }
    }

    /// Die naechste Zeile mit Hoehe `h` ueber die ganze Breite.
    pub fn next(&mut self, h: f64) -> Rect {
        let r = Rect::new(self.area.x0, self.y, self.area.x1, self.y + h);
        self.y += h + self.gap;
        r
    }

    /// Wie viel Hoehe schon belegt ist (ohne den letzten Abstand).
    #[must_use]
    pub fn used(&self) -> f64 {
        (self.y - self.area.y0 - self.gap).max(0.0)
    }
}

/// Eine waagrechte Reihe: liefert Feld um Feld mit festem Abstand.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Row {
    area: Rect,
    x: f64,
    gap: f64,
}

impl Row {
    #[must_use]
    pub fn new(area: Rect, gap: f64) -> Self {
        Self {
            area,
            x: area.x0,
            gap,
        }
    }

    /// Das naechste Feld mit Breite `w` ueber die ganze Hoehe.
    pub fn next(&mut self, w: f64) -> Rect {
        let r = Rect::new(self.x, self.area.y0, self.x + w, self.area.y1);
        self.x += w + self.gap;
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const R: Rect = Rect::new(0.0, 0.0, 100.0, 50.0);

    #[test]
    fn splits_never_overflow() {
        let (a, b) = split_left(R, 30.0);
        assert_eq!((a.width(), b.width()), (30.0, 70.0));
        let (a, b) = split_left(R, 300.0);
        assert_eq!((a.width(), b.width()), (100.0, 0.0));
        let (a, b) = split_right(R, 30.0);
        assert_eq!((a.x0, b.x1), (70.0, 70.0));
        let (a, b) = split_top(R, -5.0);
        assert_eq!((a.height(), b.height()), (0.0, 50.0));
        let (a, b) = split_bottom(R, 20.0);
        assert_eq!((a.y0, b.y1), (30.0, 30.0));
    }

    #[test]
    fn center_and_inset() {
        assert_eq!(
            center(R, Size::new(10.0, 10.0)),
            Rect::new(45.0, 20.0, 55.0, 30.0)
        );
        assert_eq!(inset(R, 5.0), Rect::new(5.0, 5.0, 95.0, 45.0));
        let empty = inset(R, 40.0);
        assert!(empty.height().abs() < f64::EPSILON && empty.width() > 0.0);
    }

    #[test]
    fn stacks_rows_and_columns() {
        let mut c = Column::new(R, 4.0);
        assert!((c.used() - 0.0).abs() < 1e-9);
        assert_eq!(c.next(10.0), Rect::new(0.0, 0.0, 100.0, 10.0));
        assert!((c.next(10.0).y0 - 14.0).abs() < 1e-9);
        assert!((c.used() - 24.0).abs() < 1e-9);
        let mut r = Row::new(R, 8.0);
        r.next(20.0);
        assert!((r.next(20.0).x0 - 28.0).abs() < 1e-9);
    }
}
