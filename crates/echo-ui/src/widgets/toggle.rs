//! Checkbox, Schalter und Optionsfeld (Fluent `Checkbox`, `Switch`,
//! `Radio`): ein Wert beim Aufrufer, Klick oder Leertaste schaltet um, der
//! Uebergang laeuft weich.

use kurbo::{BezPath, Point, Rect};

use crate::gfx::lerp;
use crate::input::Cursor;
use crate::tokens::{self as tok};
use crate::ui::{Align, Id, Ui};

/// Kantenlaenge des Kaestchens.
const BOX: f64 = 16.0;
/// Haken auf dem 16er-Raster des Kaestchens: Start, Knick, Ende.
const CHECK_POINTS: [(f64, f64); 3] = [(4.0, 8.2), (6.8, 11.0), (12.0, 5.2)];
const CHECK_STROKE: f64 = 1.6;
/// Spur des Schalters und Groesse des Daumens.
const TRACK_W: f64 = 40.0;
const TRACK_H: f64 = 20.0;
const THUMB_R: f64 = 7.0;
/// Ring des Optionsfelds und Punkt darin.
const RADIO_R: f64 = 8.0;
const RADIO_DOT_R: f64 = 4.0;

/// Gemeinsames Verhalten: Treffer ueber Kaestchen und Beschriftung.
struct Toggled {
    id: Id,
    hover: f32,
    focused: bool,
    changed: bool,
}

fn interact(ui: &mut Ui, key: &str, hit: Rect, value: &mut bool, disabled: bool) -> Toggled {
    let id = ui.id(key);
    let over = !disabled && ui.hit(hit);
    let focused = ui.focusable(id, hit, disabled);
    let hover = ui.hover(id, over);
    let changed = !disabled && ((over && ui.input.clicked) || ui.activated(id));
    if changed {
        *value = !*value;
    }
    if over {
        ui.set_cursor(Cursor::Hand);
    }
    Toggled {
        id,
        hover,
        focused,
        changed,
    }
}

/// Ein Kaestchen mit Haken und Beschriftung rechts.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Checkbox<'a> {
    pub label: &'a str,
    pub disabled: bool,
}

impl<'a> Checkbox<'a> {
    #[must_use]
    pub fn new(label: &'a str) -> Self {
        Self {
            label,
            disabled: false,
        }
    }

    /// Zeichnet ab `at` (obere linke Ecke der Zeile, Hoehe 32); liefert true,
    /// wenn sich `checked` geaendert hat.
    pub fn show(&self, ui: &mut Ui, at: Point, checked: &mut bool) -> bool {
        let row_h = tok::CONTROL_MEDIUM;
        let label_w = ui.text_width(self.label, tok::BODY1);
        let hit = Rect::new(at.x, at.y, at.x + BOX + tok::S + label_w, at.y + row_h);
        let st = interact(ui, self.label, hit, checked, self.disabled);
        ui.settle(st.id, "check", *checked);
        let a = ui.transition_part(st.id, "check", *checked, tok::DURATION_FAST);
        let b = Rect::new(
            at.x,
            hit.center().y - BOX / 2.0,
            at.x + BOX,
            hit.center().y + BOX / 2.0,
        );
        let t = ui.theme;
        if a > 0.0 {
            let bg = if self.disabled {
                t.neutral_fg_disabled
            } else {
                t.brand_bg
            };
            ui.fill_alpha(b, bg, tok::R_SMALL, a);
            let mut check = BezPath::new();
            for (i, (x, y)) in CHECK_POINTS.into_iter().enumerate() {
                let p = Point::new(b.x0 + x, b.y0 + y);
                if i == 0 {
                    check.move_to(p);
                } else {
                    check.line_to(p);
                }
            }
            ui.stroke_path(
                &check,
                CHECK_STROKE,
                crate::gfx::fade(t.neutral_fg_on_brand, a),
            );
        }
        if a < 1.0 {
            let border = if self.disabled {
                t.neutral_fg_disabled
            } else {
                lerp(t.stroke_accessible, t.stroke_accessible_hover, st.hover)
            };
            ui.stroke_alpha(b, border, tok::R_SMALL, tok::STROKE_THIN, 1.0 - a);
        }
        let fg = if self.disabled {
            t.neutral_fg_disabled
        } else {
            t.neutral_fg1
        };
        ui.text_in(hit, b.x1 + tok::S, self.label, tok::BODY1, fg, Align::Left);
        if st.focused && ui.focus_visible() {
            ui.focus_ring(b, tok::R_SMALL);
        }
        st.changed
    }
}

/// Ein Schalter (an/aus) mit Beschriftung rechts.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Switch<'a> {
    pub label: &'a str,
    pub disabled: bool,
}

impl<'a> Switch<'a> {
    #[must_use]
    pub fn new(label: &'a str) -> Self {
        Self {
            label,
            disabled: false,
        }
    }

    /// Zeichnet ab `at`; liefert true, wenn sich `on` geaendert hat.
    pub fn show(&self, ui: &mut Ui, at: Point, on: &mut bool) -> bool {
        let row_h = tok::CONTROL_MEDIUM;
        let label_w = ui.text_width(self.label, tok::BODY1);
        let hit = Rect::new(at.x, at.y, at.x + TRACK_W + tok::S + label_w, at.y + row_h);
        let st = interact(ui, self.label, hit, on, self.disabled);
        ui.settle(st.id, "on", *on);
        let a = ui.transition_part(st.id, "on", *on, tok::DURATION_FAST);
        let cy = hit.center().y;
        let track = Rect::new(at.x, cy - TRACK_H / 2.0, at.x + TRACK_W, cy + TRACK_H / 2.0);
        let t = ui.theme;
        let radius = TRACK_H / 2.0;
        if a > 0.0 {
            let c = if self.disabled {
                t.neutral_fg_disabled
            } else {
                lerp(t.brand_bg, t.brand_bg_hover, st.hover)
            };
            ui.fill_alpha(track, c, radius, a);
        }
        let border = if self.disabled {
            t.neutral_fg_disabled
        } else {
            lerp(t.stroke_accessible, t.stroke_accessible_hover, st.hover)
        };
        if a < 1.0 {
            ui.stroke_alpha(track, border, radius, tok::STROKE_THIN, 1.0 - a);
        }
        // Der Daumen faehrt zwischen den Endlagen, statt zu springen.
        let x = track.x0 + radius + (TRACK_W - TRACK_H) * f64::from(a);
        let thumb = lerp(border, t.neutral_fg_on_brand, a);
        ui.circle(Point::new(x, cy), THUMB_R, thumb);
        let fg = if self.disabled {
            t.neutral_fg_disabled
        } else {
            t.neutral_fg1
        };
        ui.text_in(
            hit,
            track.x1 + tok::S,
            self.label,
            tok::BODY1,
            fg,
            Align::Left,
        );
        if st.focused && ui.focus_visible() {
            ui.focus_ring(track, radius);
        }
        st.changed
    }
}

/// Ein Optionsfeld: eins aus einer Gruppe. Gewaehlt bleibt es beim
/// Klick; der Aufrufer setzt die anderen der Gruppe zurueck.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Radio<'a> {
    pub label: &'a str,
    pub disabled: bool,
}

impl<'a> Radio<'a> {
    #[must_use]
    pub fn new(label: &'a str) -> Self {
        Self {
            label,
            disabled: false,
        }
    }

    /// Zeichnet ab `at` (Zeile wie die Checkbox); liefert true, wenn es
    /// eben gewaehlt wurde.
    pub fn show(&self, ui: &mut Ui, at: Point, selected: bool) -> bool {
        let row_h = tok::CONTROL_MEDIUM;
        let label_w = ui.text_width(self.label, tok::BODY1);
        let hit = Rect::new(
            at.x,
            at.y,
            at.x + 2.0 * RADIO_R + tok::S + label_w,
            at.y + row_h,
        );
        let mut value = selected;
        let st = interact(ui, self.label, hit, &mut value, self.disabled);
        let picked = st.changed && !selected;
        let on = selected || picked;
        ui.settle(st.id, "on", on);
        let a = ui.transition_part(st.id, "on", on, tok::DURATION_FAST);
        let t = ui.theme;
        let center = Point::new(at.x + RADIO_R, hit.center().y);
        let ring = if self.disabled {
            t.neutral_fg_disabled
        } else {
            let idle = lerp(t.stroke_accessible, t.stroke_accessible_hover, st.hover);
            lerp(idle, t.brand_bg, a)
        };
        let ring_rect = Rect::new(
            center.x - RADIO_R,
            center.y - RADIO_R,
            center.x + RADIO_R,
            center.y + RADIO_R,
        );
        ui.stroke(ring_rect, ring, RADIO_R, tok::STROKE_THIN);
        if a > 0.0 {
            let dot = if self.disabled {
                t.neutral_fg_disabled
            } else {
                t.brand_bg
            };
            ui.circle(center, RADIO_DOT_R * f64::from(a), dot);
        }
        let fg = if self.disabled {
            t.neutral_fg_disabled
        } else {
            t.neutral_fg1
        };
        ui.text_in(
            hit,
            ring_rect.x1 + tok::S,
            self.label,
            tok::BODY1,
            fg,
            Align::Left,
        );
        if st.focused && ui.focus_visible() {
            ui.focus_ring(ring_rect, RADIO_R);
        }
        picked
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{Key, Mods};
    use crate::ui::tests::frame;

    #[test]
    fn click_on_label_toggles_checkbox() {
        let mut ui = Ui::new();
        let mut checked = false;
        ui.input.move_mouse(Point::new(40.0, 16.0));
        ui.input.press_left();
        ui.input.release_left();
        frame(&mut ui, 0);
        assert!(Checkbox::new("Rauschunterdrückung").show(&mut ui, Point::ZERO, &mut checked));
        assert!(checked);
        let _ = ui.end_frame();
        frame(&mut ui, 16);
        assert!(!Checkbox::new("Rauschunterdrückung").show(&mut ui, Point::ZERO, &mut checked));
        let _ = ui.end_frame();
    }

    #[test]
    fn space_toggles_focused_switch_but_not_disabled() {
        let mut ui = Ui::new();
        let mut on = true;
        frame(&mut ui, 0);
        Switch::new("Dunkel").show(&mut ui, Point::ZERO, &mut on);
        let _ = ui.end_frame();
        ui.input.push_key(Key::Tab, Mods::NONE);
        frame(&mut ui, 16);
        Switch::new("Dunkel").show(&mut ui, Point::ZERO, &mut on);
        let _ = ui.end_frame();
        ui.input.push_key(Key::Space, Mods::NONE);
        frame(&mut ui, 32);
        assert!(Switch::new("Dunkel").show(&mut ui, Point::ZERO, &mut on));
        assert!(!on);
        let off = Switch {
            disabled: true,
            ..Switch::new("Aus")
        };
        let mut v = false;
        assert!(!off.show(&mut ui, Point::new(0.0, 40.0), &mut v));
        let cb = Checkbox {
            disabled: true,
            ..Checkbox::new("Aus")
        };
        let mut v = true;
        assert!(!cb.show(&mut ui, Point::new(0.0, 80.0), &mut v));
        let _ = ui.end_frame();
    }

    #[test]
    fn a_radio_picks_once_and_stays_picked() {
        let mut ui = Ui::new();
        ui.input.move_mouse(Point::new(30.0, 16.0));
        ui.input.press_left();
        ui.input.release_left();
        frame(&mut ui, 0);
        assert!(Radio::new("Push-to-Talk").show(&mut ui, Point::ZERO, false));
        let _ = ui.end_frame();
        ui.input.press_left();
        ui.input.release_left();
        frame(&mut ui, 16);
        assert!(
            !Radio::new("Push-to-Talk").show(&mut ui, Point::ZERO, true),
            "schon gewaehlt"
        );
        let off = Radio {
            disabled: true,
            ..Radio::new("Aus")
        };
        assert!(!off.show(&mut ui, Point::new(0.0, 40.0), false));
        let _ = ui.end_frame();
    }
}
