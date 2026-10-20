//! Schieberegler wie `Slider.cs` im C#-Client (Board "Dialog-
//! Einstellungen"): schmale Spur, blau gefuellt bis zum Wert, weisser
//! Knauf mit blauem Kern, der Wert rechts. Auf dunklem Grund (Leiste ueber
//! einem Bild) ist alles weiss.

use kurbo::{Point, Rect};

use crate::gfx::{Color, lerp, with_alpha};
use crate::input::{Cursor, Key};
use crate::tokens::{self as tok};
use crate::ui::{Align, Ui};

const KNOB_RADIUS: f64 = 8.0;
const CORE_RADIUS: f64 = 4.0;
const TRACK_HEIGHT: f64 = 4.0;
/// Platz fuer den Wert rechts der Spur.
const VALUE_WIDTH: f64 = 52.0;
/// Pfeiltasten bewegen um diesen Bruchteil des Bereichs.
const KEY_STEPS: f64 = 20.0;
/// Kleinste Aenderung, die als Aenderung zaehlt.
const EPSILON: f64 = 1e-4;
/// Deckkraft der Spur auf dunklem Grund.
const ON_DARK_TRACK: u8 = 0x4D;

/// Ein Regler fuer `value` in `min..=max`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slider<'a> {
    pub min: f64,
    pub max: f64,
    pub key: &'a str,
    /// Text rechts (etwa "80 %"); `None` laesst den Platz der Spur.
    pub value_text: Option<&'a str>,
    pub on_dark: bool,
}

impl<'a> Slider<'a> {
    #[must_use]
    pub fn new(key: &'a str, min: f64, max: f64) -> Self {
        Self {
            min,
            max,
            key,
            value_text: None,
            on_dark: false,
        }
    }

    /// Die Spur in `r` (ohne Wertfeld).
    #[must_use]
    pub fn track(&self, r: Rect) -> Rect {
        let value = if self.value_text.is_some() {
            VALUE_WIDTH
        } else {
            0.0
        };
        let cy = r.center().y;
        Rect::new(
            r.x0 + KNOB_RADIUS,
            cy - TRACK_HEIGHT / 2.0,
            (r.x1 - KNOB_RADIUS - value).max(r.x0 + KNOB_RADIUS),
            cy + TRACK_HEIGHT / 2.0,
        )
    }

    /// Der Wert unter `x` auf der Spur, auf den Bereich begrenzt.
    #[must_use]
    pub fn value_at(&self, track: Rect, x: f64) -> f64 {
        if track.width() <= 0.0 {
            return self.min;
        }
        let t = ((x - track.x0) / track.width()).clamp(0.0, 1.0);
        self.min + t * (self.max - self.min)
    }

    /// Liefert true, wenn sich `value` in diesem Frame geaendert hat.
    pub fn show(&self, ui: &mut Ui, r: Rect, value: &mut f64) -> bool {
        let id = ui.id(self.key);
        let track = self.track(r);
        let hit = Rect::new(track.x0 - KNOB_RADIUS, r.y0, track.x1 + KNOB_RADIUS, r.y1);
        let over = ui.hit(hit) || ui.has_capture(id);
        let focused = ui.focusable(id, hit, false);
        let h = ui.hover(id, over);
        let before = *value;
        if ui.input.pressed && ui.hit(hit) {
            ui.capture(id);
        }
        if ui.has_capture(id) && ui.input.left_down {
            *value = self.value_at(track, ui.input.mouse.x);
            ui.request_frame();
        }
        if focused {
            let step = (self.max - self.min) / KEY_STEPS;
            for k in &ui.input.keys {
                match k.key {
                    Key::Left => *value = (*value - step).max(self.min),
                    Key::Right => *value = (*value + step).min(self.max),
                    _ => {}
                }
            }
        }
        if over {
            ui.set_cursor(Cursor::Hand);
        }
        self.draw(ui, r, track, *value, h);
        if focused && ui.focus_visible() {
            ui.focus_ring(hit, tok::R_MEDIUM);
        }
        (*value - before).abs() > EPSILON
    }

    fn draw(&self, ui: &mut Ui, r: Rect, track: Rect, value: f64, h: f32) {
        let t = ui.theme;
        let span = self.max - self.min;
        let frac = if span > 0.0 {
            ((value - self.min) / span).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let knob_x = track.x0 + frac * track.width();
        let white = Color::WHITE;
        let rest = if self.on_dark {
            with_alpha(white, ON_DARK_TRACK)
        } else {
            t.stroke1
        };
        let fill = if self.on_dark {
            white
        } else {
            lerp(t.brand_bg, t.brand_bg_hover, h)
        };
        let radius = TRACK_HEIGHT / 2.0;
        ui.fill(track, rest, radius);
        ui.fill(
            Rect::new(track.x0, track.y0, knob_x, track.y1),
            fill,
            radius,
        );
        let knob = Point::new(knob_x, r.center().y);
        ui.circle(
            knob,
            KNOB_RADIUS,
            if self.on_dark { white } else { t.neutral_bg1 },
        );
        if !self.on_dark {
            ui.circle_stroke(
                knob,
                KNOB_RADIUS - tok::STROKE_THIN / 2.0,
                t.stroke1,
                tok::STROKE_THIN,
            );
            ui.circle(knob, CORE_RADIUS + f64::from(h), fill);
        }
        if let Some(text) = self.value_text {
            let fg = if self.on_dark { white } else { t.neutral_fg2 };
            ui.text_in(r, r.x1, text, tok::CAPTION1, fg, Align::Right);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::Mods;
    use crate::ui::tests::frame;

    const R: Rect = Rect::new(0.0, 0.0, 216.0, 32.0);

    #[test]
    fn value_maps_from_the_track() {
        let s = Slider::new("v", 0.0, 100.0);
        let track = s.track(R);
        assert!((track.width() - 200.0).abs() < 1e-9);
        assert!((s.value_at(track, track.x0) - 0.0).abs() < 1e-9);
        assert!((s.value_at(track, track.center().x) - 50.0).abs() < 1e-9);
        assert!((s.value_at(track, 9999.0) - 100.0).abs() < 1e-9);
        let with_text = Slider {
            value_text: Some("80 %"),
            ..s
        };
        assert!(with_text.track(R).width() < track.width());
        let tiny = s.track(Rect::new(0.0, 0.0, 4.0, 10.0));
        assert!((s.value_at(tiny, 3.0) - 0.0).abs() < 1e-9);
    }

    #[test]
    fn dragging_follows_the_pointer_even_outside() {
        let mut ui = Ui::new();
        let s = Slider::new("lautstaerke", 0.0, 1.0);
        let mut v = 0.5;
        ui.input.move_mouse(Point::new(58.0, 16.0));
        ui.input.press_left();
        frame(&mut ui, 0);
        assert!(s.show(&mut ui, R, &mut v));
        assert!((v - 0.25).abs() < 1e-9, "{v}");
        let _ = ui.end_frame();
        ui.input.pressed = false;
        // Weit ausserhalb, auch senkrecht: der Fang haelt.
        ui.input.move_mouse(Point::new(500.0, 300.0));
        frame(&mut ui, 16);
        assert!(s.show(&mut ui, R, &mut v));
        assert!((v - 1.0).abs() < 1e-9);
        let _ = ui.end_frame();
        ui.input.release_left();
        ui.input.move_mouse(Point::new(20.0, 16.0));
        frame(&mut ui, 32);
        assert!(!s.show(&mut ui, R, &mut v), "losgelassen");
        let _ = ui.end_frame();
    }

    #[test]
    fn arrows_step_when_focused() {
        let mut ui = Ui::new();
        let s = Slider {
            on_dark: true,
            value_text: Some("50 %"),
            ..Slider::new("v", 0.0, 100.0)
        };
        let mut v = 50.0;
        frame(&mut ui, 0);
        s.show(&mut ui, R, &mut v);
        let _ = ui.end_frame();
        ui.input.push_key(Key::Tab, Mods::NONE);
        frame(&mut ui, 16);
        s.show(&mut ui, R, &mut v);
        let _ = ui.end_frame();
        ui.input.push_key(Key::Right, Mods::NONE);
        frame(&mut ui, 32);
        assert!(s.show(&mut ui, R, &mut v));
        assert!((v - 55.0).abs() < 1e-9);
        let _ = ui.end_frame();
        ui.input.push_key(Key::Left, Mods::NONE);
        ui.input.push_key(Key::Left, Mods::NONE);
        frame(&mut ui, 48);
        s.show(&mut ui, R, &mut v);
        let _ = ui.end_frame();
        assert!(
            (v - 45.0).abs() < 1e-9,
            "zwei Ereignisse, zwei Schritte: {v}"
        );
    }
}
