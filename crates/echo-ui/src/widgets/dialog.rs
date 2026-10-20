//! Modaler Dialog (Fluent `Dialog`): Abdunklung, Panel mit Schatten,
//! Titel, Schliessen-Kreuz, Fusszeile fuer Knoepfe. Alles davor Gezeichnete
//! bekommt ab dem naechsten Frame keine Eingabe. Body und Fusszeile
//! zeichnet der Aufrufer.
//!
//! ```ignore
//! let d = Dialog::new("Kanal löschen?", 420.0, 80.0).open(ui);
//! // Text in d.body …
//! let hit = button_row(ui, d.footer, true, &[Button::new("Abbrechen"), Button::primary("Löschen")]);
//! d.close(ui);
//! ```

use kurbo::Rect;

use super::button::IconButton;
use crate::icons::Icon;
use crate::input::Key;
use crate::tokens::{self as tok};
use crate::ui::{Align, Ui};

const TITLE_H: f64 = 56.0;
const FOOTER_H: f64 = 64.0;
const PAD_X: f64 = tok::XXL;
/// Kantenlaenge des Schliessen-Knopfs und sein Platz in der Titelzeile.
const CLOSE_SIZE: f64 = 32.0;
/// So weit gleitet das Panel beim Erscheinen hoch.
const SLIDE: f64 = 12.0;

/// Beschreibung eines Dialogs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dialog<'a> {
    pub title: &'a str,
    pub width: f64,
    pub body_height: f64,
    /// Esc, Kreuz und Klick daneben schliessen (sonst nur die Knoepfe).
    pub closable: bool,
    pub key: Option<&'a str>,
}

/// Ein offener Dialog: seine Flaechen und was der Nutzer getan hat.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[must_use = "close() schliesst die ID-Klammer"]
pub struct DialogFrame {
    pub panel: Rect,
    pub body: Rect,
    pub footer: Rect,
    /// Esc, Kreuz oder Klick auf den Hintergrund.
    pub closed: bool,
    /// Enter fuer den Standardknopf, sofern nicht beansprucht.
    pub confirmed: bool,
}

impl DialogFrame {
    /// Schliesst die ID-Klammer von [`Dialog::open`].
    pub fn close(self, ui: &mut Ui) {
        ui.pop_id();
    }
}

impl<'a> Dialog<'a> {
    #[must_use]
    pub fn new(title: &'a str, width: f64, body_height: f64) -> Self {
        Self {
            title,
            width,
            body_height,
            closable: true,
            key: None,
        }
    }

    /// Wo das Panel steht, mittig im Fenster, nie groesser als das Fenster.
    #[must_use]
    pub fn panel_rect(&self, window: Rect) -> Rect {
        let w = self.width.min(window.width() - 2.0 * tok::L).max(0.0);
        let h = (TITLE_H + self.body_height + FOOTER_H)
            .min(window.height() - 2.0 * tok::L)
            .max(0.0);
        Rect::from_center_size(window.center(), (w, h))
    }

    pub fn open(&self, ui: &mut Ui) -> DialogFrame {
        let id = ui.id(self.key.unwrap_or(self.title));
        ui.begin_overlay();
        ui.push_id_int(id);
        // Im Frame des Erscheinens zaehlt keine Eingabe: der oeffnende Klick.
        let seen = ui.seen(id, "open");
        let a = ui.transition_part(id, "open", true, tok::DURATION_NORMAL);
        let bounds = ui.bounds();
        let backdrop = ui.theme.backdrop;
        ui.fill_alpha(bounds, backdrop, 0.0, a);
        let panel = self.panel_rect(bounds) + kurbo::Vec2::new(0.0, SLIDE * (1.0 - f64::from(a)));
        ui.panel(panel, tok::R_XLARGE, 1.0);

        let title_row = Rect::new(
            panel.x0 + PAD_X,
            panel.y0,
            panel.x1 - PAD_X,
            panel.y0 + TITLE_H,
        );
        let room = title_row.width()
            - if self.closable {
                CLOSE_SIZE + tok::S
            } else {
                0.0
            };
        let fg = ui.theme.neutral_fg1;
        let shown = ui.ellipsize(self.title, tok::SUBTITLE1, room).into_owned();
        ui.text_in(
            title_row,
            title_row.x0,
            &shown,
            tok::SUBTITLE1,
            fg,
            Align::Left,
        );

        let mut f = DialogFrame {
            panel,
            body: Rect::new(
                panel.x0 + PAD_X,
                panel.y0 + TITLE_H,
                panel.x1 - PAD_X,
                panel.y1 - FOOTER_H,
            ),
            footer: Rect::new(
                panel.x0 + PAD_X,
                panel.y1 - FOOTER_H,
                panel.x1 - PAD_X,
                panel.y1 - tok::L,
            ),
            ..DialogFrame::default()
        };
        if self.closable {
            let cy = title_row.center().y;
            let close = Rect::new(
                panel.x1 - tok::M - CLOSE_SIZE,
                cy - CLOSE_SIZE / 2.0,
                panel.x1 - tok::M,
                cy + CLOSE_SIZE / 2.0,
            );
            let clicked_x = IconButton {
                icon_size: tok::ICON_LARGE,
                ..IconButton::new(Icon::Close, "close")
            }
            .show(ui, close);
            let outside = ui.input.clicked && ui.hit(bounds) && !ui.hit(panel);
            let escape = ui.input.pressed_key(Key::Escape);
            f.closed = seen && (clicked_x || outside || escape);
        }
        f.confirmed = seen && ui.enter_pressed();
        f
    }
}

#[cfg(test)]
mod tests {
    use kurbo::Point;

    use super::*;
    use crate::input::Mods;
    use crate::ui::tests::frame;

    #[test]
    fn panel_is_centered_and_fits_the_window() {
        let d = Dialog::new("Verbinden", 420.0, 100.0);
        let p = d.panel_rect(Rect::new(0.0, 0.0, 800.0, 600.0));
        assert!((p.center().x - 400.0).abs() < 1e-9 && (p.width() - 420.0).abs() < 1e-9);
        let small = d.panel_rect(Rect::new(0.0, 0.0, 300.0, 100.0));
        assert!((small.width() - 268.0).abs() < 1e-9 && (small.height() - 68.0).abs() < 1e-9);
    }

    #[test]
    fn opening_click_does_not_close_but_outside_click_and_escape_do() {
        let mut ui = Ui::new();
        let d = Dialog::new("Einstellungen", 420.0, 100.0);
        ui.input.move_mouse(Point::new(5.0, 5.0));
        ui.input.press_left();
        ui.input.release_left();
        frame(&mut ui, 0);
        let f = d.open(&mut ui);
        assert!(!f.closed, "der oeffnende Klick");
        f.close(&mut ui);
        let _ = ui.end_frame();
        ui.input.press_left();
        ui.input.release_left();
        frame(&mut ui, 16);
        let f = d.open(&mut ui);
        assert!(f.closed, "Klick daneben");
        f.close(&mut ui);
        let _ = ui.end_frame();
        ui.input.push_key(Key::Escape, Mods::NONE);
        frame(&mut ui, 32);
        let f = d.open(&mut ui);
        assert!(f.closed);
        f.close(&mut ui);
        let _ = ui.end_frame();
        ui.input.push_key(Key::Enter, Mods::NONE);
        frame(&mut ui, 48);
        let f = d.open(&mut ui);
        assert!(f.confirmed && !f.closed);
        f.close(&mut ui);
        let _ = ui.end_frame();
    }

    #[test]
    fn content_behind_is_blocked_and_unclosable_ignores_escape() {
        let mut ui = Ui::new();
        let d = Dialog {
            closable: false,
            ..Dialog::new("Bitte warten", 300.0, 40.0)
        };
        ui.input.move_mouse(Point::new(5.0, 5.0));
        frame(&mut ui, 0);
        d.open(&mut ui).close(&mut ui);
        let _ = ui.end_frame();
        ui.input.push_key(Key::Escape, Mods::NONE);
        frame(&mut ui, 16);
        assert!(!ui.hit(Rect::new(0.0, 0.0, 10.0, 10.0)), "gesperrt");
        let f = d.open(&mut ui);
        assert!(!f.closed);
        f.close(&mut ui);
        let _ = ui.end_frame();
    }
}
