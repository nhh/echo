//! Kleine Kennzeichen aus `Chrome.cs`: Zaehler auf Markenblau, der gruene
//! "laeuft"-Punkt, Avatare mit Sprechring und Kacheln fuer Server. Welche
//! Farbe und welches Kuerzel eine Person bekommt, entscheidet der Aufrufer
//! (`echo-core`); hier wird nur gezeichnet.

use kurbo::{Point, Rect};

use crate::gfx::{Color, fade};
use crate::tokens::{self as tok};
use crate::ui::{Align, Ui};

const BADGE_HEIGHT: f64 = 18.0;
const BADGE_PAD_X: f64 = 5.0;
/// Ab hier steht "99+" statt der Zahl.
const BADGE_MAX: u32 = 99;
/// Durchmesser des "laeuft"-Punkts.
pub const LIVE_DOT: f64 = 8.0;
/// Abstand zwischen Kreis und Sprechring und die Staerke des Rings.
const RING_GAP: f64 = 2.0;
const RING_WIDTH: f64 = 2.0;
/// Ab dieser Kantenlaenge bekommt eine Kachel die groessere Schrift.
const TILE_LARGE: f64 = 40.0;

fn badge_text(count: u32) -> String {
    if count > BADGE_MAX {
        format!("{BADGE_MAX}+")
    } else {
        count.to_string()
    }
}

/// Breite eines Zaehlers, damit Nachbarn Platz lassen.
pub fn badge_width(ui: &mut Ui, count: u32) -> f64 {
    let w = ui.text_width(&badge_text(count), tok::CAPTION2_STRONG);
    (w + 2.0 * BADGE_PAD_X).max(BADGE_HEIGHT)
}

/// Eine Zahl auf Markenblau (ungelesen, wartend) ab `x`, mittig auf `cy`;
/// liefert die Breite.
pub fn badge(ui: &mut Ui, x: f64, cy: f64, count: u32) -> f64 {
    let text = badge_text(count);
    let w = badge_width(ui, count);
    let r = Rect::new(x, cy - BADGE_HEIGHT / 2.0, x + w, cy + BADGE_HEIGHT / 2.0);
    let t = ui.theme;
    ui.fill(r, t.brand_bg, BADGE_HEIGHT / 2.0);
    ui.text_in(
        r,
        r.center().x,
        &text,
        tok::CAPTION2_STRONG,
        t.neutral_fg_on_brand,
        Align::Center,
    );
    w
}

/// Der gruene Punkt fuer "laeuft gerade" (Radio, Kino, Bildschirm).
pub fn live_dot(ui: &mut Ui, x: f64, cy: f64) {
    let c = ui.theme.success;
    ui.circle(Point::new(x + LIVE_DOT / 2.0, cy), LIVE_DOT / 2.0, c);
}

/// Ein Avatar: Kreis mit Initiale, `talking` 0..=1 blendet den gruenen
/// Sprechring ein.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Avatar<'a> {
    pub initial: &'a str,
    pub color: Color,
    pub talking: f32,
    pub opacity: f32,
}

impl<'a> Avatar<'a> {
    #[must_use]
    pub fn new(initial: &'a str, color: Color) -> Self {
        Self {
            initial,
            color,
            talking: 0.0,
            opacity: 1.0,
        }
    }

    pub fn show(&self, ui: &mut Ui, center: Point, radius: f64) {
        if self.talking > 0.0 {
            let ring = fade(ui.theme.success, self.talking);
            ui.circle_stroke(
                center,
                radius + RING_GAP + RING_WIDTH / 2.0,
                ring,
                RING_WIDTH,
            );
        }
        ui.circle(center, radius, fade(self.color, self.opacity));
        let style = if radius * 2.0 >= TILE_LARGE {
            tok::SUBTITLE2
        } else {
            tok::CAPTION1_STRONG
        };
        let r = Rect::from_center_size(center, (radius * 2.0, radius * 2.0));
        let fg = fade(Color::WHITE, self.opacity);
        ui.text_in(r, center.x, self.initial, style, fg, Align::Center);
    }
}

/// Ein abgerundetes Quadrat mit Kuerzel: Server und Favoriten.
pub fn tile(ui: &mut Ui, r: Rect, label: &str, color: Color) {
    ui.fill(r, color, tok::R_LARGE);
    let style = if r.height() >= TILE_LARGE {
        tok::BODY1_STRONG
    } else {
        tok::CAPTION1_STRONG
    };
    ui.text_in(r, r.center().x, label, style, Color::WHITE, Align::Center);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::tests::frame;

    #[test]
    fn badges_cap_at_99_and_keep_a_minimum_width() {
        let mut ui = Ui::new();
        assert_eq!(badge_text(7), "7");
        assert_eq!(badge_text(100), "99+");
        assert!((badge_width(&mut ui, 1) - BADGE_HEIGHT).abs() < f64::EPSILON);
        assert!(badge_width(&mut ui, 1000) > BADGE_HEIGHT);
        frame(&mut ui, 0);
        let w = badge(&mut ui, 0.0, 10.0, 3);
        assert!((w - BADGE_HEIGHT).abs() < f64::EPSILON);
        live_dot(&mut ui, 30.0, 10.0);
        Avatar {
            talking: 0.5,
            ..Avatar::new("J", tok::AVATAR_COLORS[0])
        }
        .show(&mut ui, Point::new(50.0, 50.0), 12.0);
        Avatar::new("AV", tok::AVATAR_COLORS[1]).show(&mut ui, Point::new(90.0, 50.0), 24.0);
        tile(
            &mut ui,
            Rect::new(0.0, 80.0, 40.0, 120.0),
            "AV",
            tok::AVATAR_COLORS[2],
        );
        tile(
            &mut ui,
            Rect::new(0.0, 80.0, 24.0, 104.0),
            "A",
            tok::AVATAR_COLORS[3],
        );
        assert!(!ui.draw.is_empty());
        let _ = ui.end_frame();
    }
}
