//! Einzeiliges Eingabefeld in Fluent-Optik (Fluent `Input`): Rahmen mit
//! dunklerer Unterkante, Akzentstrich im Fokus, Platzhalter, Caret,
//! Auswahl per Maus und Tastatur. Als Passwortfeld zeigt es nur Punkte
//! (`PasswordBox` im C#-Client, echo-100).

use std::borrow::Cow;

use kurbo::{Point, Rect};

use super::text_edit::{EditRules, TextState};
use crate::gfx::lerp;
use crate::icons::Icon;
use crate::input::Cursor;
use crate::tokens::{self as tok};
use crate::ui::{Align, Ui};
use crate::units::f32_of;

/// Das Zeichen, das im Passwortfeld fuer jedes Zeichen steht.
pub const MASK: char = '•';
/// Periode des Caret-Blinkens in Sekunden (halb an, halb aus).
const BLINK: f64 = 1.06;
/// Breite des Carets.
const CARET_W: f64 = 1.0;
/// Abstand des Carets zur Ober- und Unterkante der Zeile.
const CARET_INSET: f64 = 6.0;
/// Hoehe des Akzentstrichs unten im Fokus.
const ACCENT_H: f64 = 2.0;
/// So weit darf ein Klick neben dem Text liegen und trifft trotzdem.
const HIT_SLOP: f64 = 8.0;

/// Was das Feld in diesem Frame erlebt hat.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextResponse {
    pub changed: bool,
    /// Enter (Absenden).
    pub submitted: bool,
    pub focused: bool,
}

/// Das Eingabefeld; den Text haelt der Aufrufer in einem [`TextState`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TextField<'a> {
    pub placeholder: &'a str,
    pub password: bool,
    pub disabled: bool,
    pub read_only: bool,
    pub max_chars: usize,
    /// Symbol vor dem Text (Suche).
    pub icon: Option<Icon>,
    /// Stabiler Schluessel, sonst der Platzhalter.
    pub key: Option<&'a str>,
}

impl<'a> TextField<'a> {
    #[must_use]
    pub fn new(placeholder: &'a str) -> Self {
        Self {
            placeholder,
            ..Self::default()
        }
    }

    /// Ein Passwortfeld (Punkte statt Zeichen, kein Kopieren).
    #[must_use]
    pub fn password(placeholder: &'a str) -> Self {
        Self {
            password: true,
            ..Self::new(placeholder)
        }
    }

    /// Die ID, unter der das Feld Fokus bekommt (fuer `ui.set_focus`).
    #[must_use]
    pub fn id(&self, ui: &Ui) -> crate::ui::Id {
        ui.id(self.key.unwrap_or(self.placeholder))
    }

    fn rules(&self) -> EditRules {
        EditRules {
            read_only: self.read_only,
            password: self.password,
            max_chars: self.max_chars,
        }
    }

    pub fn show(&self, ui: &mut Ui, r: Rect, st: &mut TextState) -> TextResponse {
        let id = self.id(ui);
        let over = !self.disabled && ui.hit(r);
        let focused = ui.focusable(id, r, self.disabled);
        let h = ui.hover(id, over);
        self.draw_frame(ui, r, h);

        let mut left = r.x0 + tok::S;
        if let Some(icon) = self.icon {
            let col = ui.theme.neutral_fg3;
            ui.icon(
                icon,
                Point::new(left, r.center().y - tok::ICON_MEDIUM / 2.0),
                tok::ICON_MEDIUM,
                col,
            );
            left += tok::ICON_MEDIUM + tok::S;
        }
        let inner = Rect::new(left, r.y0, r.x1 - tok::S, r.y1);
        let mut res = TextResponse {
            focused,
            ..TextResponse::default()
        };
        if focused && !self.disabled {
            self.handle_mouse(ui, id, st, inner);
            self.handle_keys(ui, st, &mut res);
            self.keep_caret_visible(ui, st, inner);
        }
        if over {
            ui.set_cursor(Cursor::IBeam);
        }
        self.draw_content(ui, st, inner, focused);
        self.draw_focus(ui, id, r, focused);
        res
    }

    fn draw_frame(&self, ui: &mut Ui, r: Rect, h: f32) {
        let t = ui.theme;
        if self.disabled {
            ui.fill(r, t.neutral_bg_disabled, tok::R_MEDIUM);
            ui.stroke(r, t.stroke2, tok::R_MEDIUM, tok::STROKE_THIN);
            return;
        }
        ui.fill(r, t.neutral_bg1, tok::R_MEDIUM);
        ui.stroke(
            r,
            lerp(t.stroke1, t.stroke1_hover, h),
            tok::R_MEDIUM,
            tok::STROKE_THIN,
        );
        // Fluent: die Unterkante ist dunkler (stroke_accessible).
        let bottom = Rect::new(
            r.x0 + tok::R_MEDIUM,
            r.y1 - tok::STROKE_THIN,
            r.x1 - tok::R_MEDIUM,
            r.y1,
        );
        ui.fill(
            bottom,
            lerp(t.stroke_accessible, t.stroke_accessible_hover, h),
            0.0,
        );
    }

    fn draw_focus(&self, ui: &mut Ui, id: crate::ui::Id, r: Rect, focused: bool) {
        let active = focused && !self.disabled;
        // Der Akzent waechst aus der Mitte heraus.
        let a = f64::from(ui.transition_part(id, "focus", active, tok::DURATION_FAST));
        if a > 0.0 {
            let half = (r.width() / 2.0 - tok::R_MEDIUM) * a;
            let c = ui.theme.brand_stroke1;
            let cx = r.center().x;
            ui.fill(
                Rect::new(cx - half, r.y1 - ACCENT_H, cx + half, r.y1),
                c,
                ACCENT_H / 2.0,
            );
        }
        if active && ui.focus_visible() {
            ui.focus_ring(r, tok::R_MEDIUM);
        }
    }

    /// Text, wie er zu sehen ist (Passwort: Punkte).
    fn display<'t>(&self, text: &'t str) -> Cow<'t, str> {
        if self.password {
            Cow::Owned(std::iter::repeat_n(MASK, text.chars().count()).collect())
        } else {
            Cow::Borrowed(text)
        }
    }

    /// Byte-Index im echten Text nach Byte-Index im angezeigten.
    fn shown_index(&self, text: &str, index: usize) -> usize {
        if self.password {
            text[..index].chars().count() * MASK.len_utf8()
        } else {
            index
        }
    }

    /// Byte-Index im angezeigten Text nach Byte-Index im echten.
    fn real_index(&self, text: &str, index: usize) -> usize {
        if self.password {
            let n = index / MASK.len_utf8();
            text.char_indices().nth(n).map_or(text.len(), |(i, _)| i)
        } else {
            index
        }
    }

    /// x-Position (ohne Scroll) des Carets vor Byte `index`.
    fn x_of(&self, ui: &mut Ui, text: &str, index: usize) -> f64 {
        let shown = self.display(text);
        let run = ui.text.shape(tok::BODY1.font, &shown);
        f64::from(run.caret_x(self.shown_index(text, index), tok::BODY1.size))
    }

    fn index_at(&self, ui: &mut Ui, st: &TextState, inner: Rect, mouse: Point) -> usize {
        let x = mouse.x - inner.x0 + st.scroll_x;
        let shown = self.display(st.text());
        let run = ui.text.shape(tok::BODY1.font, &shown);
        self.real_index(st.text(), run.index_at(f32_of(x), tok::BODY1.size))
    }

    fn handle_mouse(&self, ui: &mut Ui, id: crate::ui::Id, st: &mut TextState, inner: Rect) {
        let area = inner.inflate(HIT_SLOP, 0.0);
        let mouse = ui.input.mouse;
        if ui.input.double_clicked && ui.hit(area) {
            let i = self.index_at(ui, st, inner, mouse);
            if self.password {
                st.select_all();
            } else {
                st.select_word(i);
            }
            st.dragging = false;
            restart_blink(ui, st);
        } else if ui.input.pressed && ui.hit(area) {
            let i = self.index_at(ui, st, inner, mouse);
            st.set_caret(i, ui.input.mods.shift());
            ui.capture(id);
            st.dragging = true;
            restart_blink(ui, st);
        }
        if st.dragging && ui.input.left_down && ui.has_capture(id) {
            let i = self.index_at(ui, st, inner, mouse);
            st.set_caret(i, true);
            ui.request_frame();
        }
        if !ui.input.left_down {
            st.dragging = false;
        }
    }

    fn handle_keys(&self, ui: &mut Ui, st: &mut TextState, res: &mut TextResponse) {
        let rules = self.rules();
        let keys = std::mem::take(&mut ui.input.keys);
        for k in &keys {
            let fx = st.apply_key(*k, rules);
            res.changed |= fx.changed;
            res.submitted |= fx.submitted;
            if let Some(text) = fx.copied {
                ui.copy(text);
            }
            if fx.moved {
                restart_blink(ui, st);
            }
        }
        ui.input.keys = keys;
        let typed = std::mem::take(&mut ui.input.text);
        for chunk in &typed {
            res.changed |= st.insert(chunk, rules);
        }
        ui.input.text = typed;
        if let Some(clip) = ui.input.paste.clone() {
            res.changed |= st.paste(&clip, rules);
        }
        if res.changed {
            restart_blink(ui, st);
        }
    }

    /// Haelt den Caret im sichtbaren Bereich (scrollt waagrecht).
    fn keep_caret_visible(&self, ui: &mut Ui, st: &mut TextState, inner: Rect) {
        let text = st.text().to_owned();
        let cx = self.x_of(ui, &text, st.caret());
        let full = self.x_of(ui, &text, text.len());
        let w = inner.width() - CARET_W;
        if cx - st.scroll_x > w {
            st.scroll_x = cx - w;
        }
        if cx - st.scroll_x < 0.0 {
            st.scroll_x = cx;
        }
        // Nicht weiter scrollen, als Text da ist.
        st.scroll_x = st.scroll_x.clamp(0.0, (full - w).max(0.0));
    }

    fn draw_content(&self, ui: &mut Ui, st: &TextState, inner: Rect, focused: bool) {
        let t = ui.theme;
        let style = tok::BODY1;
        ui.push_clip(inner.inflate(CARET_W, 0.0));
        if st.text().is_empty() {
            let col = if self.disabled {
                t.neutral_fg_disabled
            } else {
                t.neutral_fg4
            };
            ui.text_in(inner, inner.x0, self.placeholder, style, col, Align::Left);
        }
        let x0 = inner.x0 - st.scroll_x;
        let text = st.text().to_owned();
        if focused && st.has_selection() {
            let sel = st.selection();
            let a = self.x_of(ui, &text, sel.start);
            let b = self.x_of(ui, &text, sel.end);
            let line = Rect::new(
                x0 + a,
                inner.center().y - style.line_height / 2.0,
                x0 + b,
                inner.center().y + style.line_height / 2.0,
            );
            ui.fill(line, t.brand_bg2_hover, tok::R_SMALL);
        }
        let fg = if self.disabled {
            t.neutral_fg_disabled
        } else {
            t.neutral_fg1
        };
        let shown = self.display(&text).into_owned();
        ui.text_in(inner, x0, &shown, style, fg, Align::Left);
        if focused && !self.disabled && caret_on(ui, st) {
            let cx = x0 + self.x_of(ui, &text, st.caret());
            ui.fill(
                Rect::new(
                    cx,
                    inner.y0 + CARET_INSET,
                    cx + CARET_W,
                    inner.y1 - CARET_INSET,
                ),
                t.neutral_fg1,
                0.0,
            );
        }
        ui.pop_clip();
    }
}

/// Startet das Blinken neu: nach jeder Eingabe ist der Caret sofort da.
fn restart_blink(ui: &mut Ui, st: &mut TextState) {
    st.blink_start = ui.now();
    ui.request_frame();
}

/// Ist der Caret gerade sichtbar? Meldet zugleich den naechsten Umschlag
/// als Weckzeit, statt jeden Frame zu zeichnen.
fn caret_on(ui: &mut Ui, st: &TextState) -> bool {
    let phase = (ui.now() - st.blink_start).rem_euclid(BLINK);
    let half = BLINK / 2.0;
    let next = if phase < half {
        half - phase
    } else {
        BLINK - phase
    };
    ui.wake_at(ui.now() + next);
    phase < half
}

#[cfg(test)]
mod tests {
    use kurbo::Size;
    use std::time::Duration;

    use super::*;
    use crate::input::{Key, Mods};
    use crate::ui::tests::frame;

    const R: Rect = Rect::new(10.0, 10.0, 210.0, 42.0);

    fn click(ui: &mut Ui, x: f64) {
        ui.input.move_mouse(Point::new(x, 26.0));
        ui.input.press_left();
    }

    #[test]
    fn click_focuses_and_typing_edits() {
        let mut ui = Ui::new();
        let mut st = TextState::default();
        let field = TextField::new("Nachricht an den Server …");
        click(&mut ui, 50.0);
        frame(&mut ui, 0);
        let res = field.show(&mut ui, R, &mut st);
        assert!(res.focused && !res.changed);
        let out = ui.end_frame();
        assert_eq!(out.cursor, Cursor::IBeam);
        assert!(out.wake_in.is_some(), "Caret blinkt");
        ui.input.release_left();
        ui.input.push_text("Grüß dich");
        frame(&mut ui, 16);
        assert!(field.show(&mut ui, R, &mut st).changed);
        let _ = ui.end_frame();
        ui.input.push_key(Key::Enter, Mods::NONE);
        frame(&mut ui, 32);
        assert!(field.show(&mut ui, R, &mut st).submitted);
        let _ = ui.end_frame();
        assert_eq!(st.text(), "Grüß dich");
    }

    #[test]
    fn click_places_caret_and_drag_selects() {
        let mut ui = Ui::new();
        let mut st = TextState::new("Hallo Welt");
        let field = TextField::new("x");
        click(&mut ui, 11.0);
        frame(&mut ui, 0);
        field.show(&mut ui, R, &mut st);
        let _ = ui.end_frame();
        assert_eq!(st.caret(), 0);
        ui.input.move_mouse(Point::new(205.0, 26.0));
        frame(&mut ui, 16);
        field.show(&mut ui, R, &mut st);
        let _ = ui.end_frame();
        assert_eq!(st.selected(), "Hallo Welt");
        ui.input.release_left();
        ui.input.double_clicked = true;
        ui.input.move_mouse(Point::new(20.0, 26.0));
        frame(&mut ui, 32);
        field.show(&mut ui, R, &mut st);
        let _ = ui.end_frame();
        assert_eq!(st.selected(), "Hallo ");
    }

    #[test]
    fn copy_goes_out_and_paste_comes_in() {
        let mut ui = Ui::new();
        let mut st = TextState::new("abc");
        let field = TextField::new("x");
        click(&mut ui, 50.0);
        frame(&mut ui, 0);
        field.show(&mut ui, R, &mut st);
        let _ = ui.end_frame();
        ui.input.release_left();
        ui.input.push_key(Key::A, Mods::CTRL);
        ui.input.push_key(Key::C, Mods::CTRL);
        frame(&mut ui, 16);
        field.show(&mut ui, R, &mut st);
        assert_eq!(ui.end_frame().copied.as_deref(), Some("abc"));
        ui.input.paste = Some("neu".into());
        frame(&mut ui, 32);
        assert!(field.show(&mut ui, R, &mut st).changed);
        let _ = ui.end_frame();
        assert_eq!(st.text(), "neu");
    }

    #[test]
    fn password_shows_dots_and_hides_the_text() {
        let mut ui = Ui::new();
        let mut st = TextState::new("geheim");
        let field = TextField::password("Passwort");
        assert_eq!(field.display("äb"), "••");
        assert_eq!(field.shown_index("äb", 2), MASK.len_utf8());
        assert_eq!(field.real_index("äb", MASK.len_utf8()), 2);
        assert_eq!(field.real_index("äb", 99), 3);
        click(&mut ui, 50.0);
        frame(&mut ui, 0);
        field.show(&mut ui, R, &mut st);
        let _ = ui.end_frame();
        ui.input.release_left();
        ui.input.double_clicked = true;
        ui.input.push_key(Key::C, Mods::CTRL);
        frame(&mut ui, 16);
        field.show(&mut ui, R, &mut st);
        assert_eq!(ui.end_frame().copied, None);
        assert_eq!(st.selected(), "geheim");
    }

    #[test]
    fn long_text_scrolls_to_keep_the_caret_visible() {
        let mut ui = Ui::new();
        let mut st = TextState::new(&"Eiskronenzitadelle ".repeat(5));
        let field = TextField::new("x");
        click(&mut ui, 50.0);
        frame(&mut ui, 0);
        field.show(&mut ui, R, &mut st);
        let _ = ui.end_frame();
        ui.input.release_left();
        ui.input.push_key(Key::End, Mods::NONE);
        frame(&mut ui, 16);
        field.show(&mut ui, R, &mut st);
        let _ = ui.end_frame();
        assert!(st.scroll_x > 100.0, "{}", st.scroll_x);
        ui.input.push_key(Key::Home, Mods::NONE);
        frame(&mut ui, 32);
        field.show(&mut ui, R, &mut st);
        let _ = ui.end_frame();
        assert!(st.scroll_x.abs() < f64::EPSILON);
    }

    #[test]
    fn disabled_field_ignores_input_and_caret_blinks_off() {
        let mut ui = Ui::new();
        let mut st = TextState::default();
        let field = TextField {
            disabled: true,
            icon: Some(Icon::Search),
            ..TextField::new("Suchen")
        };
        click(&mut ui, 50.0);
        ui.input.push_text("x");
        frame(&mut ui, 0);
        assert!(!field.show(&mut ui, R, &mut st).focused);
        let _ = ui.end_frame();
        assert_eq!(st.text(), "");
        // Blinkphase: nach einer halben Periode ist der Caret aus.
        let mut ui = Ui::new();
        ui.begin_frame(Size::new(100.0, 100.0), Duration::from_millis(600));
        assert!(!caret_on(&mut ui, &TextState::default()));
        let _ = ui.end_frame();
    }
}
