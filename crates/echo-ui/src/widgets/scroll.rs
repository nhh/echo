//! Senkrechter Scrollbereich mit Clip, Rad und Fluent-Balken (schmal in
//! Ruhe, breiter beim Zeigen). Der Inhalt wird in Fensterkoordinaten
//! gezeichnet, um den Versatz verschoben; Treffer brauchen so keine
//! Transformation. Zeilen ausserhalb des Clips ueberspringt der Aufrufer
//! mit [`visible`].
//!
//! ```ignore
//! let area = ScrollArea::begin(ui, view, &mut st, "chat");
//! // ... zeichnen ab area.content().y0 ...
//! area.end(ui, &mut st, inhaltshoehe);
//! ```

use kurbo::Rect;

use crate::gfx::lerp;
use crate::tokens::{self as tok};
use crate::ui::{Id, Ui};

/// Breite des Balkens beim Zeigen und in Ruhe.
pub const BAR_WIDTH: f64 = 8.0;
const BAR_REST: f64 = 2.0;
/// Pixel je Radzeile.
pub const WHEEL_STEP: f64 = 48.0;
/// Mindesthoehe des Daumens.
const MIN_THUMB: f64 = 24.0;
/// Deckkraft des Balkens in Ruhe und beim Zeigen.
const REST_OPACITY: f32 = 0.5;

/// Scroll-Zustand eines Bereichs, beim Aufrufer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScrollState {
    /// Versatz von oben in Pixeln.
    pub offset: f64,
    /// Inhaltshoehe des letzten Frames (fuer Begrenzung und Balken).
    pub content_height: f64,
    /// Haftet unten (Chat): waechst der Inhalt, bleibt das Ende sichtbar.
    pub stick_to_bottom: bool,
    drag: Option<f64>,
}

impl ScrollState {
    /// Der groesste erlaubte Versatz bei Sichthoehe `view_h`.
    #[must_use]
    pub fn max_offset(&self, view_h: f64) -> f64 {
        (self.content_height - view_h).max(0.0)
    }

    /// Begrenzt den Versatz auf 0..=max.
    pub fn clamp(&mut self, view_h: f64) {
        self.offset = self.offset.clamp(0.0, self.max_offset(view_h));
    }

    /// Steht der Bereich am Ende (mit halbem Pixel Spiel)?
    #[must_use]
    pub fn at_bottom(&self, view_h: f64) -> bool {
        self.offset >= self.max_offset(view_h) - 0.5
    }

    /// Holt [top, bottom) in den Sichtbereich (Tastaturnavigation).
    pub fn scroll_into_view(&mut self, top: f64, bottom: f64, view_h: f64) {
        if bottom - self.offset > view_h {
            self.offset = bottom - view_h;
        }
        if top < self.offset {
            self.offset = top;
        }
    }

    /// Daumen in der Spur fuer Sichthoehe `view_h`; `None` ohne Ueberlauf.
    #[must_use]
    pub fn thumb(&self, track: Rect, view_h: f64) -> Option<Rect> {
        if self.content_height <= view_h || self.content_height <= 0.0 {
            return None;
        }
        let h = (track.height() * view_h / self.content_height).max(MIN_THUMB);
        let range = track.height() - h;
        let span = self.max_offset(view_h);
        let pos = if span <= 0.0 { 0.0 } else { self.offset / span };
        let y = track.y0 + range * pos;
        Some(Rect::new(track.x0, y, track.x1, y + h))
    }
}

/// Spur des Balkens am rechten Rand der Sichtflaeche.
#[must_use]
pub fn track(view: Rect) -> Rect {
    Rect::new(
        view.x1 - BAR_WIDTH - tok::XXS,
        view.y0 + tok::XXS,
        view.x1 - tok::XXS,
        view.y1 - tok::XXS,
    )
}

/// Ist die Zeile [top, bottom) im aktuellen Clip? Fuer lange Listen.
#[must_use]
pub fn visible(ui: &Ui, top: f64, bottom: f64) -> bool {
    let c = ui.clip_rect();
    bottom >= c.y0 && top <= c.y1
}

/// Ein offener Scrollbereich zwischen `begin` und `end`.
#[derive(Clone, Copy, Debug, PartialEq)]
#[must_use = "end() schliesst Clip und ID-Klammer"]
pub struct ScrollArea {
    id: Id,
    view: Rect,
    content: Rect,
}

impl ScrollArea {
    /// Beginnt den Bereich: Rad, Begrenzung, Clip.
    pub fn begin(ui: &mut Ui, view: Rect, st: &mut ScrollState, key: &str) -> Self {
        let id = ui.id(key);
        if ui.input.wheel_y != 0.0 && ui.hit(view) {
            st.offset += ui.input.wheel_y * WHEEL_STEP;
            st.stick_to_bottom = false;
            ui.request_frame();
        }
        st.clamp(view.height());
        ui.push_id_int(id);
        ui.push_clip(view);
        let bar = if st.content_height > view.height() {
            BAR_WIDTH + tok::XXS
        } else {
            0.0
        };
        let content = Rect::new(
            view.x0,
            view.y0 - st.offset,
            view.x1 - bar,
            view.y0 - st.offset + st.content_height.max(view.height()),
        );
        Self { id, view, content }
    }

    /// Wo der Inhalt liegt: Oberkante um den Versatz verschoben, rechts
    /// Platz fuer den Balken.
    #[must_use]
    pub fn content(&self) -> Rect {
        self.content
    }

    /// Schliesst den Bereich mit der tatsaechlichen Inhaltshoehe und
    /// zeichnet den Balken.
    pub fn end(self, ui: &mut Ui, st: &mut ScrollState, content_height: f64) {
        ui.pop_clip();
        ui.pop_id();
        let view_h = self.view.height();
        let was_bottom = st.at_bottom(view_h);
        if (st.content_height - content_height).abs() > f64::EPSILON {
            // Der Platz fuer den Balken stammt aus dem Vorframe.
            ui.request_frame();
        }
        st.content_height = content_height;
        if st.stick_to_bottom && was_bottom {
            st.offset = st.max_offset(view_h);
        }
        st.clamp(view_h);
        if st.at_bottom(view_h) {
            st.stick_to_bottom = true;
        }
        let tr = track(self.view);
        let Some(thumb) = st.thumb(tr, view_h) else {
            let _ = ui.transition_part(self.id, "bar", false, tok::DURATION_NORMAL);
            return;
        };
        self.drag(ui, st, tr, thumb);
        let over_view = ui.hit(self.view) || st.drag.is_some();
        let over_thumb = ui.hit(thumb.inflate(tok::XS, 0.0)) || st.drag.is_some();
        let vis = ui.transition_part(self.id, "bar", over_view, tok::DURATION_NORMAL);
        let hov = ui.transition_part(self.id, "thumb", over_thumb, tok::DURATION_FAST);
        draw_bar(ui, st.thumb(tr, view_h).unwrap_or(thumb), hov, vis);
    }

    fn drag(&self, ui: &mut Ui, st: &mut ScrollState, tr: Rect, thumb: Rect) {
        let view_h = self.view.height();
        let mouse = ui.input.mouse;
        if ui.input.pressed && ui.hit(thumb) {
            st.drag = Some(mouse.y - thumb.y0);
            ui.capture(self.id);
        } else if ui.input.pressed && ui.hit(tr) {
            // Klick in die Spur blaettert eine Seite in die Richtung.
            st.offset += if mouse.y < thumb.y0 { -view_h } else { view_h };
            st.stick_to_bottom = false;
            st.clamp(view_h);
            ui.request_frame();
        }
        if let Some(grab) = st.drag {
            if ui.input.left_down && ui.has_capture(self.id) {
                let range = tr.height() - thumb.height();
                let t = if range <= 0.0 {
                    0.0
                } else {
                    (mouse.y - grab - tr.y0) / range
                };
                st.offset = t.clamp(0.0, 1.0) * st.max_offset(view_h);
                st.stick_to_bottom = st.at_bottom(view_h);
                ui.request_frame();
            } else {
                st.drag = None;
            }
        }
    }
}

/// Schmal in Ruhe, breiter beim Zeigen (Fluent-Scrollbar).
fn draw_bar(ui: &mut Ui, thumb: Rect, hov: f32, vis: f32) {
    if vis <= 0.0 {
        return;
    }
    let t = ui.theme;
    let w = BAR_REST + (BAR_WIDTH - BAR_REST) * f64::from(hov);
    let r = Rect::new(thumb.x1 - w, thumb.y0, thumb.x1, thumb.y1);
    let col = lerp(t.neutral_fg4, t.neutral_fg3, hov);
    ui.fill_alpha(
        r,
        col,
        w / 2.0,
        vis * (REST_OPACITY + (1.0 - REST_OPACITY) * hov),
    );
}

#[cfg(test)]
mod tests {
    use kurbo::Point;

    use super::*;
    use crate::ui::tests::frame;

    const VIEW: Rect = Rect::new(0.0, 0.0, 200.0, 100.0);

    fn run(ui: &mut Ui, st: &mut ScrollState, t: u64, content_h: f64) -> Rect {
        frame(ui, t);
        let area = ScrollArea::begin(ui, VIEW, st, "s");
        let c = area.content();
        area.end(ui, st, content_h);
        let _ = ui.end_frame();
        c
    }

    #[test]
    fn offset_is_clamped_to_the_content() {
        let mut st = ScrollState {
            content_height: 300.0,
            offset: 999.0,
            ..ScrollState::default()
        };
        st.clamp(100.0);
        assert!((st.offset - 200.0).abs() < f64::EPSILON);
        st.offset = -5.0;
        st.clamp(100.0);
        assert!(st.offset.abs() < f64::EPSILON);
        st.content_height = 50.0;
        assert!(st.max_offset(100.0).abs() < f64::EPSILON);
        assert!(st.thumb(track(VIEW), 100.0).is_none());
        st.scroll_into_view(40.0, 60.0, 100.0);
        assert!(st.offset.abs() < f64::EPSILON);
        st.content_height = 1000.0;
        st.scroll_into_view(400.0, 420.0, 100.0);
        assert!((st.offset - 320.0).abs() < f64::EPSILON);
        st.scroll_into_view(10.0, 30.0, 100.0);
        assert!((st.offset - 10.0).abs() < f64::EPSILON);
    }

    #[test]
    fn wheel_scrolls_and_content_moves_up() {
        let mut ui = Ui::new();
        let mut st = ScrollState::default();
        run(&mut ui, &mut st, 0, 500.0);
        ui.input.move_mouse(Point::new(50.0, 50.0));
        ui.input.wheel_y = 2.0;
        let c = run(&mut ui, &mut st, 16, 500.0);
        assert!((st.offset - 2.0 * WHEEL_STEP).abs() < f64::EPSILON);
        assert!((c.y0 + 2.0 * WHEEL_STEP).abs() < f64::EPSILON);
        assert!(c.x1 < VIEW.x1, "Platz fuer den Balken");
        ui.input.wheel_y = 100.0;
        run(&mut ui, &mut st, 32, 500.0);
        assert!((st.offset - 400.0).abs() < f64::EPSILON, "unten begrenzt");
        assert!(st.at_bottom(100.0));
    }

    #[test]
    fn sticks_to_the_bottom_when_content_grows() {
        let mut ui = Ui::new();
        let mut st = ScrollState {
            stick_to_bottom: true,
            ..ScrollState::default()
        };
        run(&mut ui, &mut st, 0, 300.0);
        assert!((st.offset - 200.0).abs() < f64::EPSILON);
        run(&mut ui, &mut st, 16, 400.0);
        assert!((st.offset - 300.0).abs() < f64::EPSILON);
        ui.input.move_mouse(Point::new(50.0, 50.0));
        ui.input.wheel_y = -1.0;
        run(&mut ui, &mut st, 32, 400.0);
        assert!(!st.stick_to_bottom);
        run(&mut ui, &mut st, 48, 500.0);
        assert!(
            (st.offset - (300.0 - WHEEL_STEP)).abs() < f64::EPSILON,
            "bleibt stehen"
        );
    }

    #[test]
    fn thumb_drag_and_track_click() {
        let mut ui = Ui::new();
        let mut st = ScrollState::default();
        run(&mut ui, &mut st, 0, 1000.0);
        let tr = track(VIEW);
        let thumb = st.thumb(tr, 100.0).unwrap();
        assert!((thumb.height() - MIN_THUMB).abs() < f64::EPSILON);
        // Daumen greifen und nach unten ziehen.
        ui.input
            .move_mouse(Point::new(thumb.center().x, thumb.y0 + 2.0));
        ui.input.press_left();
        run(&mut ui, &mut st, 16, 1000.0);
        ui.input.pressed = false;
        ui.input.move_mouse(Point::new(thumb.center().x, 500.0));
        run(&mut ui, &mut st, 32, 1000.0);
        assert!((st.offset - 900.0).abs() < f64::EPSILON, "{}", st.offset);
        ui.input.release_left();
        run(&mut ui, &mut st, 48, 1000.0);
        // Klick oben in die Spur: eine Seite hoch.
        ui.input.move_mouse(Point::new(thumb.center().x, 5.0));
        ui.input.press_left();
        run(&mut ui, &mut st, 64, 1000.0);
        assert!((st.offset - 800.0).abs() < f64::EPSILON, "{}", st.offset);
        assert!(visible(&ui, 0.0, 10.0));
    }
}
