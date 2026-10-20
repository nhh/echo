//! Senkrechter Teiler zwischen zwei Bereichen (Serverbaum | Chat): ein
//! duenner Strich, der beim Zeigen breiter und blau wird. Ziehen und
//! Pfeiltasten verschieben ihn innerhalb von `min..=max`.

use kurbo::Rect;

use crate::gfx::lerp;
use crate::input::{Cursor, Key};
use crate::tokens::{self as tok};
use crate::ui::Ui;

/// So breit ist die Flaeche, die den Zeiger faengt.
const GRIP: f64 = 8.0;
/// Breite des sichtbaren Strichs beim Zeigen.
const HOT_LINE: f64 = 3.0;
/// Pfeiltasten verschieben um so viel.
const KEY_STEP: f64 = 16.0;

/// Lage des Teilers beim Aufrufer, als x in Fensterkoordinaten.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SplitterState {
    pub pos: f64,
    pub min: f64,
    pub max: f64,
    /// Abstand zwischen Zeiger und Strich beim Fassen.
    grab: f64,
}

impl SplitterState {
    #[must_use]
    pub fn new(pos: f64, min: f64, max: f64) -> Self {
        let mut s = Self {
            pos,
            min,
            max,
            grab: 0.0,
        };
        s.clamp();
        s
    }

    /// Haelt `pos` im Bereich; ist der Bereich leer, gilt `min`.
    pub fn clamp(&mut self) {
        self.pos = self.pos.min(self.max).max(self.min);
    }
}

/// Zeichnet den Teiler bei `st.pos` ueber die Hoehe `top..bottom`;
/// liefert true, wenn er sich bewegt hat.
pub fn splitter(ui: &mut Ui, top: f64, bottom: f64, st: &mut SplitterState, key: &str) -> bool {
    let id = ui.id(key);
    let grip = Rect::new(st.pos - GRIP / 2.0, top, st.pos + GRIP / 2.0, bottom);
    let before = st.pos;
    let focused = ui.focusable(id, grip, false);
    if ui.input.pressed && ui.hit(grip) {
        ui.capture(id);
        st.grab = ui.input.mouse.x - st.pos;
    }
    let dragging = ui.has_capture(id) && ui.input.left_down;
    if dragging {
        st.pos = ui.input.mouse.x - st.grab;
    }
    if focused {
        for k in &ui.input.keys {
            match k.key {
                Key::Left => st.pos -= KEY_STEP,
                Key::Right => st.pos += KEY_STEP,
                _ => {}
            }
        }
    }
    st.clamp();
    let over = ui.hit(grip) || dragging;
    if over {
        ui.set_cursor(Cursor::ResizeHorizontal);
    }
    let h = ui.hover(id, over);
    let t = ui.theme;
    let width = tok::STROKE_THIN + f64::from(h) * (HOT_LINE - tok::STROKE_THIN);
    let col = lerp(t.stroke2, t.brand_stroke1, h);
    ui.fill(
        Rect::new(st.pos - width / 2.0, top, st.pos + width / 2.0, bottom),
        col,
        width / 2.0,
    );
    if focused && ui.focus_visible() {
        ui.focus_ring(grip, tok::R_SMALL);
    }
    (st.pos - before).abs() > f64::EPSILON
}

#[cfg(test)]
mod tests {
    use kurbo::Point;

    use super::*;
    use crate::input::Mods;
    use crate::ui::tests::frame;

    #[test]
    fn new_clamps_into_range() {
        assert!((SplitterState::new(10.0, 200.0, 400.0).pos - 200.0).abs() < 1e-9);
        assert!((SplitterState::new(900.0, 200.0, 400.0).pos - 400.0).abs() < 1e-9);
        assert!(
            (SplitterState::new(10.0, 200.0, 100.0).pos - 200.0).abs() < 1e-9,
            "leerer Bereich"
        );
    }

    #[test]
    fn drag_keeps_the_grab_offset_and_clamps() {
        let mut ui = Ui::new();
        let mut st = SplitterState::new(300.0, 200.0, 500.0);
        ui.input.move_mouse(Point::new(302.0, 100.0));
        ui.input.press_left();
        frame(&mut ui, 0);
        assert!(!splitter(&mut ui, 0.0, 600.0, &mut st, "teiler"));
        assert_eq!(ui.end_frame().cursor, Cursor::ResizeHorizontal);
        ui.input.pressed = false;
        ui.input.move_mouse(Point::new(352.0, 400.0));
        frame(&mut ui, 16);
        assert!(splitter(&mut ui, 0.0, 600.0, &mut st, "teiler"));
        let _ = ui.end_frame();
        assert!((st.pos - 350.0).abs() < 1e-9, "{}", st.pos);
        ui.input.move_mouse(Point::new(790.0, 400.0));
        frame(&mut ui, 32);
        splitter(&mut ui, 0.0, 600.0, &mut st, "teiler");
        let _ = ui.end_frame();
        assert!((st.pos - 500.0).abs() < 1e-9);
        ui.input.release_left();
        ui.input.move_mouse(Point::new(100.0, 400.0));
        frame(&mut ui, 48);
        assert!(!splitter(&mut ui, 0.0, 600.0, &mut st, "teiler"));
        let _ = ui.end_frame();
    }

    #[test]
    fn arrows_move_when_focused() {
        let mut ui = Ui::new();
        let mut st = SplitterState::new(300.0, 200.0, 500.0);
        frame(&mut ui, 0);
        splitter(&mut ui, 0.0, 600.0, &mut st, "teiler");
        let _ = ui.end_frame();
        ui.input.push_key(Key::Tab, Mods::NONE);
        frame(&mut ui, 16);
        splitter(&mut ui, 0.0, 600.0, &mut st, "teiler");
        let _ = ui.end_frame();
        ui.input.push_key(Key::Left, Mods::NONE);
        frame(&mut ui, 32);
        assert!(splitter(&mut ui, 0.0, 600.0, &mut st, "teiler"));
        let _ = ui.end_frame();
        assert!((st.pos - (300.0 - KEY_STEP)).abs() < 1e-9);
    }
}
