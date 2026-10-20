//! Die Reiter ueber dem rechten Bereich (`TabStrip.cs`, echo-97): Text,
//! aktiver Reiter halbfett mit blauem Strich, dazu ein Zaehler (ungelesen)
//! oder ein gruener Punkt (laeuft gerade). Zeigen zeigt einen grauen
//! Strich, Druecken einen dunkleren.

use kurbo::Rect;

use super::badge::{LIVE_DOT, badge, badge_width, live_dot};
use crate::gfx::fade;
use crate::input::Cursor;
use crate::tokens::{self as tok, Style};
use crate::ui::{Align, Ui};
use crate::units::{f64_of, u32_of};

/// Hoehe der Leiste.
pub const TAB_HEIGHT: f64 = 44.0;
const PAD_X: f64 = 12.0;
const GAP: f64 = 4.0;
const UNDERLINE: f64 = 3.0;

/// Ein Reiter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tab<'a> {
    pub label: &'a str,
    /// Ungelesene; 0 zeigt nichts.
    pub badge: u32,
    /// Laeuft gerade (Radio, Kino): gruener Punkt.
    pub live: bool,
}

impl<'a> Tab<'a> {
    #[must_use]
    pub fn new(label: &'a str) -> Self {
        Self {
            label,
            badge: 0,
            live: false,
        }
    }
}

fn style(selected: bool) -> Style {
    if selected {
        tok::BODY1_STRONG
    } else {
        tok::BODY1
    }
}

fn tab_width(ui: &mut Ui, tab: &Tab<'_>, selected: bool) -> f64 {
    let mut w = 2.0 * PAD_X + ui.text_width(tab.label, style(selected));
    if tab.badge > 0 {
        w += tok::S_NUDGE + badge_width(ui, tab.badge);
    } else if tab.live {
        w += tok::S_NUDGE + LIVE_DOT;
    }
    w
}

/// Breite aller Reiter, damit Nachbarn Platz finden.
pub fn strip_width(ui: &mut Ui, tabs: &[Tab<'_>], active: usize) -> f64 {
    let sum: f64 = tabs
        .iter()
        .enumerate()
        .map(|(i, t)| tab_width(ui, t, i == active))
        .sum();
    sum + GAP * f64_of(tabs.len().saturating_sub(1))
}

/// Zeichnet die Leiste in `r`; liefert den angeklickten Reiter.
pub fn tab_strip(ui: &mut Ui, r: Rect, tabs: &[Tab<'_>], active: usize) -> Option<usize> {
    ui.push_id("tabstrip");
    let line = ui.theme.stroke2;
    ui.fill(
        Rect::new(r.x0, r.y1 - tok::STROKE_THIN, r.x1, r.y1),
        line,
        0.0,
    );
    let mut picked = None;
    let mut x = r.x0;
    for (i, tab) in tabs.iter().enumerate() {
        let selected = i == active;
        let w = tab_width(ui, tab, selected);
        if one(ui, Rect::new(x, r.y0, x + w, r.y1), tab, selected, i) {
            picked = Some(i);
        }
        x += w + GAP;
    }
    ui.pop_id();
    picked
}

fn one(ui: &mut Ui, r: Rect, tab: &Tab<'_>, selected: bool, index: usize) -> bool {
    let id = Ui::hash_int(ui.current_id(), u64::from(u32_of(index)));
    let over = ui.hit(r);
    let down = over && ui.input.left_down;
    let focused = ui.focusable(id, r, false);
    let h = ui.hover(id, over && !selected);
    let t = ui.theme;
    let line = Rect::new(r.x0, r.y1 - UNDERLINE, r.x1, r.y1);
    let radius = UNDERLINE / 2.0;
    if selected {
        ui.fill(line, t.brand_bg, radius);
    } else if down {
        ui.fill(line, t.neutral_fg3, radius);
    } else if h > 0.0 {
        ui.fill(line, fade(t.stroke1, h), radius);
    }
    let st = style(selected);
    let fg = if selected || h > 0.5 {
        t.neutral_fg1
    } else {
        t.neutral_fg2
    };
    let mut x = r.x0 + PAD_X;
    ui.text_in(r, x, tab.label, st, fg, Align::Left);
    x += ui.text_width(tab.label, st) + tok::S_NUDGE;
    let cy = r.center().y;
    if tab.badge > 0 {
        badge(ui, x, cy, tab.badge);
    } else if tab.live {
        live_dot(ui, x, cy);
    }
    if focused && ui.focus_visible() {
        ui.focus_ring(
            Rect::new(
                r.x0 + tok::XXS,
                r.y0 + tok::S,
                r.x1 - tok::XXS,
                r.y1 - tok::S,
            ),
            tok::R_MEDIUM,
        );
    }
    if over {
        ui.set_cursor(Cursor::Hand);
    }
    (over && ui.input.clicked) || ui.activated(id)
}

#[cfg(test)]
mod tests {
    use kurbo::Point;

    use super::*;
    use crate::input::{Key, Mods};
    use crate::ui::tests::frame;

    fn tabs() -> [Tab<'static>; 3] {
        [
            Tab::new("Chat"),
            Tab {
                badge: 3,
                ..Tab::new("Dateien")
            },
            Tab {
                live: true,
                ..Tab::new("Kino")
            },
        ]
    }

    #[test]
    fn widths_add_up_with_badges_and_dots() {
        let mut ui = Ui::new();
        let all = tabs();
        let plain = tab_width(&mut ui, &Tab::new("Dateien"), false);
        assert!(tab_width(&mut ui, &all[1], false) > plain);
        assert!(
            tab_width(&mut ui, &Tab::new("Chat"), true)
                > tab_width(&mut ui, &Tab::new("Chat"), false)
        );
        let total = strip_width(&mut ui, &all, 0);
        let parts: f64 = (0..3).map(|i| tab_width(&mut ui, &all[i], i == 0)).sum();
        assert!((total - parts - 2.0 * GAP).abs() < 1e-9);
    }

    #[test]
    fn click_picks_and_keyboard_activates() {
        let mut ui = Ui::new();
        let all = tabs();
        let r = Rect::new(0.0, 0.0, 600.0, TAB_HEIGHT);
        let first = tab_width(&mut ui, &all[0], true);
        ui.input.move_mouse(Point::new(first + GAP + 10.0, 20.0));
        ui.input.press_left();
        ui.input.release_left();
        frame(&mut ui, 0);
        assert_eq!(tab_strip(&mut ui, r, &all, 0), Some(1));
        let _ = ui.end_frame();
        ui.input.push_key(Key::Tab, Mods::NONE);
        frame(&mut ui, 16);
        assert_eq!(tab_strip(&mut ui, r, &all, 1), None);
        let _ = ui.end_frame();
        ui.input.push_key(Key::Enter, Mods::NONE);
        frame(&mut ui, 48);
        assert_eq!(tab_strip(&mut ui, r, &all, 1), Some(2));
        let _ = ui.end_frame();
    }
}
