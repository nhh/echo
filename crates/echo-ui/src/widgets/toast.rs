//! Meldungen unten rechts (Fluent `Toast`): erscheinen mit Uebergang,
//! verschwinden nach Ablauf oder per Kreuz. Netzwerk- und Audiofehler
//! landen hier (CLAUDE.md 3). Den Stapel haelt der Aufrufer.

use std::time::Duration;

use kurbo::{Point, Rect, Vec2};

use super::button::IconButton;
use crate::gfx::Color;
use crate::icons::Icon;
use crate::tokens::{self as tok};
use crate::ui::{Align, Ui};

const TOAST_W: f64 = 360.0;
const TOAST_H: f64 = 64.0;
const ACCENT_W: f64 = 3.0;
/// Hoehe der Titelzeile und der Textzeile darunter.
const TITLE_LINE: f64 = 20.0;
const BODY_LINE: f64 = 16.0;
const CLOSE_SIZE: f64 = 24.0;
/// So weit gleitet eine Meldung beim Erscheinen herein.
const SLIDE: f64 = 16.0;
/// Standard-Anzeigedauer.
pub const TOAST_DURATION: Duration = Duration::from_secs(5);

/// Absicht einer Meldung.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Intent {
    #[default]
    Info,
    Success,
    Warning,
    Error,
}

/// Eine Meldung.
#[derive(Clone, Debug, PartialEq)]
pub struct Toast {
    pub title: String,
    pub body: String,
    pub intent: Intent,
    /// `None` bleibt, bis man es schliesst (Fehler, die man lesen muss).
    pub duration: Option<Duration>,
    id: u32,
    /// Erscheinen (Skala von `Ui::now`); gesetzt beim ersten Zeichnen.
    shown_at: Option<f64>,
}

impl Toast {
    #[must_use]
    pub fn new(intent: Intent, title: &str, body: &str) -> Self {
        Self {
            title: title.to_owned(),
            body: body.to_owned(),
            intent,
            duration: Some(TOAST_DURATION),
            id: 0,
            shown_at: None,
        }
    }

    /// Bleibt, bis man sie schliesst (Fehler, die man lesen muss).
    #[must_use]
    pub fn sticky(mut self) -> Self {
        self.duration = None;
        self
    }

    #[must_use]
    pub fn id(&self) -> u32 {
        self.id
    }

    fn expired(&self, now: f64) -> bool {
        match (self.duration, self.shown_at) {
            (Some(d), Some(at)) => now - at > d.as_secs_f64(),
            _ => false,
        }
    }
}

/// Der Stapel der Meldungen, neueste unten.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ToastStack {
    items: Vec<Toast>,
    next: u32,
}

impl ToastStack {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Legt eine Meldung an und liefert ihre Kennung.
    pub fn push(&mut self, mut toast: Toast) -> u32 {
        self.next += 1;
        toast.id = self.next;
        self.items.push(toast);
        self.next
    }

    pub fn remove(&mut self, id: u32) {
        self.items.retain(|t| t.id != id);
    }

    #[must_use]
    pub fn items(&self) -> &[Toast] {
        &self.items
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Zeichnet den Stapel; abgelaufene Meldungen blenden aus und gehen.
    pub fn show(&mut self, ui: &mut Ui) {
        if self.items.is_empty() {
            return;
        }
        ui.push_id("toasts");
        let now = ui.now();
        let bounds = ui.bounds();
        let mut bottom = bounds.y1 - tok::L;
        let mut closed = Vec::new();
        for toast in self.items.iter_mut().rev() {
            let at = *toast.shown_at.get_or_insert(now);
            if let Some(d) = toast.duration {
                ui.wake_at(at + d.as_secs_f64());
            }
            let id = Ui::hash_int(ui.current_id(), u64::from(toast.id));
            ui.settle(id, "in", false);
            let expired = toast.expired(now);
            let a = ui.transition_part(id, "in", !expired, tok::DURATION_NORMAL);
            if expired && a <= 0.0 {
                closed.push(toast.id);
                continue;
            }
            let r = Rect::new(
                bounds.x1 - tok::L - TOAST_W,
                bottom - TOAST_H,
                bounds.x1 - tok::L,
                bottom,
            ) + Vec2::new(SLIDE * (1.0 - f64::from(a)), 0.0);
            if draw_one(ui, toast, r, a) {
                closed.push(toast.id);
            }
            bottom -= TOAST_H + tok::S;
        }
        ui.pop_id();
        self.items.retain(|t| !closed.contains(&t.id));
    }
}

fn accent(ui: &Ui, intent: Intent) -> (Color, Icon) {
    let t = ui.theme;
    match intent {
        Intent::Info => (t.brand_fg1, Icon::Info),
        Intent::Success => (t.success_fg1, Icon::CheckmarkCircle),
        Intent::Warning => (t.warning_fg1, Icon::Warning),
        Intent::Error => (t.danger_fg1, Icon::DismissCircle),
    }
}

/// Zeichnet eine Meldung; true, wenn ihr Kreuz geklickt wurde.
fn draw_one(ui: &mut Ui, toast: &Toast, r: Rect, a: f32) -> bool {
    ui.panel(r, tok::R_MEDIUM, a);
    let (col, icon) = accent(ui, toast.intent);
    let bar = Rect::new(
        r.x0,
        r.y0 + tok::STROKE_THIN,
        r.x0 + ACCENT_W,
        r.y1 - tok::STROKE_THIN,
    );
    ui.fill_alpha(bar, col, ACCENT_W / 2.0, a);
    let ix = r.x0 + tok::M;
    let top = r.y0 + tok::M;
    ui.icon(
        icon,
        Point::new(ix, top + (TITLE_LINE - tok::ICON_LARGE) / 2.0),
        tok::ICON_LARGE,
        crate::gfx::fade(col, a),
    );
    let tx = ix + tok::ICON_LARGE + tok::S;
    let room = r.x1 - tok::M - CLOSE_SIZE - tok::S - tx;
    let t = ui.theme;
    let title = ui
        .ellipsize(&toast.title, tok::BODY1_STRONG, room)
        .into_owned();
    let title_row = Rect::new(tx, top, r.x1, top + TITLE_LINE);
    ui.text_in(
        title_row,
        tx,
        &title,
        tok::BODY1_STRONG,
        crate::gfx::fade(t.neutral_fg1, a),
        Align::Left,
    );
    if !toast.body.is_empty() {
        let body = ui.ellipsize(&toast.body, tok::CAPTION1, room).into_owned();
        let body_row = Rect::new(tx, top + TITLE_LINE, r.x1, top + TITLE_LINE + BODY_LINE);
        ui.text_in(
            body_row,
            tx,
            &body,
            tok::CAPTION1,
            crate::gfx::fade(t.neutral_fg3, a),
            Align::Left,
        );
    }
    ui.push_id_int(u64::from(toast.id));
    let close = Rect::new(
        r.x1 - tok::S - CLOSE_SIZE,
        r.y0 + tok::S,
        r.x1 - tok::S,
        r.y0 + tok::S + CLOSE_SIZE,
    );
    let clicked = IconButton {
        icon_size: tok::ICON_MEDIUM,
        ..IconButton::new(Icon::Close, "close")
    }
    .show(ui, close);
    ui.pop_id();
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::tests::frame;

    #[test]
    fn toasts_expire_fade_out_and_leave() {
        let mut ui = Ui::new();
        let mut stack = ToastStack::new();
        let id = stack.push(Toast::new(
            Intent::Error,
            "Verbindung verloren",
            "Neuer Versuch in 5 s",
        ));
        assert_eq!(stack.items()[0].id(), id);
        frame(&mut ui, 0);
        stack.show(&mut ui);
        let out = ui.end_frame();
        assert_eq!(out.wake_in, Some(TOAST_DURATION), "Ablauf als Weckzeit");
        for t in [300, 5000, 5100] {
            frame(&mut ui, t);
            stack.show(&mut ui);
            let _ = ui.end_frame();
        }
        assert_eq!(stack.items().len(), 1, "blendet noch aus");
        frame(&mut ui, 5300);
        stack.show(&mut ui);
        let _ = ui.end_frame();
        assert!(stack.is_empty());
        stack.show(&mut ui);
    }

    #[test]
    fn sticky_toasts_stay_until_closed() {
        let mut ui = Ui::new();
        let mut stack = ToastStack::new();
        let a = stack.push(Toast::new(Intent::Warning, "Mikrofon fehlt", "").sticky());
        stack.push(Toast::new(Intent::Success, "Gespeichert", ""));
        stack.push(Toast::new(Intent::Info, "Hinweis", "Text"));
        frame(&mut ui, 0);
        stack.show(&mut ui);
        let _ = ui.end_frame();
        frame(&mut ui, 60_000);
        stack.show(&mut ui);
        let _ = ui.end_frame();
        frame(&mut ui, 61_000);
        stack.show(&mut ui);
        let _ = ui.end_frame();
        assert_eq!(stack.items().len(), 1);
        stack.remove(a);
        assert!(stack.is_empty());
    }

    #[test]
    fn close_button_removes_the_toast() {
        let mut ui = Ui::new();
        let mut stack = ToastStack::new();
        stack.push(Toast::new(Intent::Info, "Hallo", ""));
        // Kreuz der untersten Meldung bei 800x600.
        let x = 800.0 - tok::L - tok::S - CLOSE_SIZE / 2.0;
        let y = 600.0 - tok::L - TOAST_H + tok::S + CLOSE_SIZE / 2.0;
        frame(&mut ui, 0);
        stack.show(&mut ui);
        let _ = ui.end_frame();
        ui.input.move_mouse(Point::new(x, y));
        ui.input.press_left();
        ui.input.release_left();
        frame(&mut ui, 500);
        stack.show(&mut ui);
        let _ = ui.end_frame();
        assert!(stack.is_empty());
    }
}
