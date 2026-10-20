//! Tooltips: [`tip`] merkt einen vor, wenn der Zeiger lange genug ueber
//! dem Anker ruht; [`draw`] zeichnet ihn am Ende des Frames ueber allem.

use std::time::Duration;

use kurbo::Rect;

use crate::tokens::{self as tok};
use crate::ui::{Align, PendingTip, Ui};

/// So lange ruht der Zeiger, bevor ein Tooltip kommt (Fluent: 500 ms).
pub const TIP_DELAY: Duration = Duration::from_millis(500);
const PAD_X: f64 = 8.0;
const HEIGHT: f64 = 24.0;
const MAX_WIDTH: f64 = 400.0;

/// Merkt einen Tooltip fuer `anchor` vor.
pub fn tip(ui: &mut Ui, anchor: Rect, key: &str, text: &str) {
    let over = ui.hit(anchor) && !ui.input.left_down;
    let id = Ui::hash(ui.id(key), "tip");
    // Der Uebergang dient als Uhr: erst bei 1 ist die Wartezeit um.
    if ui.transition(id, over, TIP_DELAY) >= 1.0 && over {
        ui.tip = Some(PendingTip {
            anchor,
            text: text.to_owned(),
        });
    }
}

/// Wo der Tooltip steht: mittig unter dem Anker, sonst darueber, immer im Fenster.
#[must_use]
pub fn place(anchor: Rect, width: f64, window: Rect) -> Rect {
    let left =
        (anchor.center().x - width / 2.0).clamp(tok::S, (window.x1 - tok::S - width).max(tok::S));
    let below = anchor.y1 + tok::XS;
    let top = if below + HEIGHT > window.y1 {
        anchor.y0 - tok::XS - HEIGHT
    } else {
        below
    };
    Rect::new(left, top, left + width, top + HEIGHT)
}

/// Zeichnet den vorgemerkten Tooltip (Fluent: Bg1, Schatten, Caption1).
pub fn draw(ui: &mut Ui) {
    let Some(t) = ui.tip.take() else { return };
    let text = ui.ellipsize(&t.text, tok::CAPTION1, MAX_WIDTH).into_owned();
    let w = ui.text_width(&text, tok::CAPTION1) + 2.0 * PAD_X;
    let r = place(t.anchor, w, ui.bounds());
    ui.panel(r, tok::R_MEDIUM, 1.0);
    let fg = ui.theme.neutral_fg1;
    ui.text_in(r, r.center().x, &text, tok::CAPTION1, fg, Align::Center);
}

#[cfg(test)]
mod tests {
    use kurbo::Point;

    use super::*;
    use crate::ui::tests::frame;

    #[test]
    fn appears_after_the_delay_and_stays_in_the_window() {
        let mut ui = Ui::new();
        let anchor = Rect::new(10.0, 10.0, 40.0, 40.0);
        ui.input.move_mouse(Point::new(20.0, 20.0));
        frame(&mut ui, 0);
        tip(&mut ui, anchor, "mic", "Mikrofon stumm");
        assert!(ui.tip.is_none());
        let _ = ui.end_frame();
        frame(&mut ui, 300);
        tip(&mut ui, anchor, "mic", "Mikrofon stumm");
        assert!(ui.tip.is_none());
        let _ = ui.end_frame();
        frame(&mut ui, 600);
        tip(&mut ui, anchor, "mic", "Mikrofon stumm");
        assert!(ui.tip.is_some());
        draw(&mut ui);
        assert!(ui.tip.is_none());
        draw(&mut ui);
        let _ = ui.end_frame();

        let window = Rect::new(0.0, 0.0, 200.0, 100.0);
        let low = place(Rect::new(190.0, 90.0, 200.0, 100.0), 80.0, window);
        assert!(low.x1 <= window.x1 - tok::S + 1e-9 && low.y1 <= 90.0);
        let high = place(Rect::new(0.0, 0.0, 10.0, 10.0), 80.0, window);
        assert!((high.x0 - tok::S).abs() < 1e-9 && high.y0 > 10.0);
    }
}
