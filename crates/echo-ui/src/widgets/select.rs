//! Auswahl aus festen Optionen: das Auswahlfeld (Fluent `Dropdown`) und
//! die Segmentsteuerung (Fluent `ToggleButton`-Gruppe, wenige Optionen
//! nebeneinander, genau eine aktiv).
//!
//! Das Menue des Dropdowns ist ein Overlay und liegt nur ueber dem, was
//! vor ihm gezeichnet wurde. Darum zeichnet der Aufrufer Knopf und Menue
//! getrennt: erst alle Knoepfe, ganz am Ende das offene Menue.

use kurbo::{Point, Rect, Size};

use crate::gfx::lerp;
use crate::icons::Icon;
use crate::input::{Cursor, Key};
use crate::tokens::{self as tok};
use crate::ui::{Align, Ui};
use crate::units::u32_of;
use crate::widgets::menu::{self, MenuItem, MenuResult, MenuState};

/// Hoehe von Dropdown und Segmentsteuerung.
pub const SELECT_H: f64 = tok::CONTROL_MEDIUM;
const CHEVRON: f64 = 16.0;
/// Innenabstand der Segmente zum Rahmen.
const SEGMENT_INSET: f64 = 2.0;

/// Ein Knopf mit der gewaehlten Option und Chevron; ein Klick oeffnet die
/// Optionen als Menue.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dropdown<'a> {
    pub options: &'a [&'a str],
    pub selected: usize,
    pub disabled: bool,
    pub key: &'a str,
}

impl<'a> Dropdown<'a> {
    #[must_use]
    pub fn new(key: &'a str, options: &'a [&'a str], selected: usize) -> Self {
        Self {
            options,
            selected,
            disabled: false,
            key,
        }
    }

    /// Zeichnet den Knopf in `r`; true, wenn er das Menue oeffnen will
    /// (Klick, Enter, Leertaste). `open` hebt ihn hervor.
    pub fn button(&self, ui: &mut Ui, r: Rect, open: bool) -> bool {
        let id = ui.id(self.key);
        let over = !self.disabled && ui.hit(r);
        let focused = ui.focusable(id, r, self.disabled);
        let h = ui.hover(id, over || open);
        let t = ui.theme;
        let (bg, border, fg) = if self.disabled {
            (
                t.neutral_bg_disabled,
                t.neutral_fg_disabled,
                t.neutral_fg_disabled,
            )
        } else {
            (
                lerp(t.neutral_bg1, t.neutral_bg1_hover, h),
                lerp(t.stroke1, t.stroke1_hover, h),
                t.neutral_fg1,
            )
        };
        ui.fill(r, bg, tok::R_MEDIUM);
        ui.stroke(r, border, tok::R_MEDIUM, tok::STROKE_THIN);
        // Fluent: unten eine kraeftigere Linie, offen in Markenfarbe.
        if !self.disabled {
            let accent = if open {
                t.brand_stroke1
            } else {
                t.stroke_accessible
            };
            let line = Rect::new(
                r.x0 + tok::R_MEDIUM,
                r.y1 - tok::STROKE_THIN,
                r.x1 - tok::R_MEDIUM,
                r.y1,
            );
            ui.fill(line, accent, 0.0);
        }
        let chevron_x = r.x1 - tok::M - CHEVRON;
        let chevron_fg = if self.disabled { fg } else { t.neutral_fg2 };
        ui.icon(
            Icon::ChevronDown,
            Point::new(chevron_x, r.center().y - CHEVRON / 2.0),
            CHEVRON,
            chevron_fg,
        );
        let text_w = chevron_x - tok::S - (r.x0 + tok::M);
        let current = self.options.get(self.selected).copied().unwrap_or("");
        let shown = ui.ellipsize(current, tok::BODY1, text_w).into_owned();
        ui.text_in(r, r.x0 + tok::M, &shown, tok::BODY1, fg, Align::Left);
        if focused && ui.focus_visible() {
            ui.focus_ring(r, tok::R_MEDIUM);
        }
        if over {
            ui.set_cursor(Cursor::Hand);
        }
        !open && !self.disabled && ((over && ui.input.clicked) || ui.activated(id))
    }

    /// Das Menue unter dem Knopf `r`, so breit wie er, die Auswahl unter
    /// dem Cursor.
    #[must_use]
    pub fn menu_state(&self, r: Rect) -> MenuState {
        let mut st = MenuState::open_at(Point::new(r.x0, r.y1 + tok::XXS));
        st.min_width = r.width();
        st.cursor = Some(self.selected);
        st
    }

    /// Zeichnet das offene Menue mit Haken an der Auswahl; `chosen` ist der
    /// Index der Option. Zuletzt im Frame rufen, damit es ueber allem liegt.
    pub fn menu(&self, ui: &mut Ui, st: &mut MenuState) -> MenuResult {
        let items: Vec<MenuItem<'_>> = self
            .options
            .iter()
            .enumerate()
            .map(|(i, label)| {
                if i == self.selected {
                    MenuItem::icon(label, Icon::Checkmark)
                } else {
                    MenuItem::new(label)
                }
            })
            .collect();
        let key = format!("{}/menu", self.key);
        menu::show(ui, st, &items, &key)
    }
}

/// Wenige Optionen nebeneinander, genau eine aktiv (Darstellung,
/// Ansicht). Pfeiltasten wechseln bei Fokus.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Segmented<'a> {
    pub items: &'a [&'a str],
    pub disabled: bool,
    pub key: &'a str,
}

impl<'a> Segmented<'a> {
    #[must_use]
    pub fn new(key: &'a str, items: &'a [&'a str]) -> Self {
        Self {
            items,
            disabled: false,
            key,
        }
    }

    /// Breit genug fuer jede Beschriftung fett, damit die Auswahl nicht
    /// springt.
    fn item_width(ui: &mut Ui, label: &str) -> f64 {
        2.0 * tok::M + ui.text_width(label, tok::BODY1_STRONG)
    }

    #[must_use]
    pub fn measure(&self, ui: &mut Ui) -> Size {
        let w: f64 = self.items.iter().map(|l| Self::item_width(ui, l)).sum();
        Size::new(w + 2.0 * SEGMENT_INSET, SELECT_H)
    }

    /// Zeichnet ab `at`; true, wenn sich `selected` geaendert hat.
    pub fn show(&self, ui: &mut Ui, at: Point, selected: &mut usize) -> bool {
        let id = ui.id(self.key);
        let frame = Rect::from_origin_size(at, self.measure(ui));
        let focused = ui.focusable(id, frame, self.disabled);
        let mut picked = if focused {
            arrow_step(ui, self.items.len(), *selected)
        } else {
            None
        };
        let theme = ui.theme;
        ui.fill(frame, theme.neutral_bg3, tok::R_MEDIUM);
        ui.stroke(frame, theme.stroke2, tok::R_MEDIUM, tok::STROKE_THIN);
        let mut left = frame.x0 + SEGMENT_INSET;
        for (i, label) in self.items.iter().enumerate() {
            let width = Self::item_width(ui, label);
            let seg = Rect::new(
                left,
                frame.y0 + SEGMENT_INSET,
                left + width,
                frame.y1 - SEGMENT_INSET,
            );
            left += width;
            if self.segment(
                ui,
                seg,
                Ui::hash_int(id, u64::from(u32_of(i))),
                label,
                i == *selected,
            ) {
                picked = Some(i);
            }
        }
        if focused && ui.focus_visible() {
            ui.focus_ring(frame, tok::R_MEDIUM);
        }
        match picked {
            Some(i) if i != *selected => {
                *selected = i;
                true
            }
            _ => false,
        }
    }

    /// Ein Segment; true bei Klick auf ein nicht gewaehltes.
    fn segment(&self, ui: &mut Ui, seg: Rect, id: crate::ui::Id, label: &str, on: bool) -> bool {
        let theme = ui.theme;
        let over = !self.disabled && ui.hit(seg);
        let hover = ui.hover(id, over && !on);
        if on {
            ui.fill(seg, theme.neutral_bg1, tok::R_SMALL);
            ui.stroke(seg, theme.stroke1, tok::R_SMALL, tok::STROKE_THIN);
        } else if hover > 0.0 {
            ui.fill_alpha(seg, theme.subtle_hover, tok::R_SMALL, hover);
        }
        let fg = if self.disabled {
            theme.neutral_fg_disabled
        } else if on {
            theme.neutral_fg1
        } else {
            theme.neutral_fg2
        };
        let style = if on { tok::BODY1_STRONG } else { tok::BODY1 };
        ui.text_in(seg, seg.center().x, label, style, fg, Align::Center);
        if over {
            ui.set_cursor(Cursor::Hand);
        }
        over && ui.input.clicked && !on
    }
}

/// Links und rechts wechseln reihum.
fn arrow_step(ui: &Ui, count: usize, selected: usize) -> Option<usize> {
    if count == 0 {
        None
    } else if ui.input.pressed_key(Key::Right) {
        Some((selected + 1) % count)
    } else if ui.input.pressed_key(Key::Left) {
        Some((selected + count - 1) % count)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::Mods;
    use crate::ui::tests::frame;

    const OPTIONS: [&str; 3] = ["Standard", "Headset", "Lautsprecher"];
    const BUTTON: Rect = Rect::new(10.0, 10.0, 250.0, 42.0);

    fn click(ui: &mut Ui) {
        ui.input.press_left();
        ui.input.release_left();
    }

    #[test]
    fn a_click_opens_and_a_choice_comes_back() {
        let dd = Dropdown::new("geraet", &OPTIONS, 0);
        let mut ui = Ui::new();
        ui.input.move_mouse(Point::new(100.0, 20.0));
        click(&mut ui);
        frame(&mut ui, 0);
        assert!(dd.button(&mut ui, BUTTON, false));
        let mut st = dd.menu_state(BUTTON);
        assert!((st.min_width - BUTTON.width()).abs() < 1e-9);
        assert_eq!(st.cursor, Some(0));
        let _ = dd.menu(&mut ui, &mut st);
        let _ = ui.end_frame();

        // Die zweite Option anfahren und anklicken.
        let rows = [MenuItem::new(""); 3];
        let y = st.at.y + menu::offset_of(&rows, 1) + SELECT_H / 2.0;
        ui.input.move_mouse(Point::new(100.0, y));
        frame(&mut ui, 16);
        assert!(!dd.button(&mut ui, BUTTON, true), "offen oeffnet nicht neu");
        let _ = dd.menu(&mut ui, &mut st);
        let _ = ui.end_frame();
        click(&mut ui);
        frame(&mut ui, 32);
        let _ = dd.button(&mut ui, BUTTON, true);
        let res = dd.menu(&mut ui, &mut st);
        assert_eq!(res.chosen, Some(1));
        assert!(res.closed);
        let _ = ui.end_frame();
    }

    #[test]
    fn a_disabled_dropdown_stays_shut() {
        let dd = Dropdown {
            disabled: true,
            ..Dropdown::new("aus", &OPTIONS, 2)
        };
        let mut ui = Ui::new();
        ui.input.move_mouse(Point::new(100.0, 20.0));
        click(&mut ui);
        frame(&mut ui, 0);
        assert!(!dd.button(&mut ui, BUTTON, false));
        let _ = ui.end_frame();
    }

    #[test]
    fn segments_pick_by_click_and_arrow() {
        let items = ["Wie Windows", "Hell", "Dunkel"];
        let seg = Segmented::new("look", &items);
        let mut ui = Ui::new();
        frame(&mut ui, 0);
        let size = seg.measure(&mut ui);
        assert!((size.height - SELECT_H).abs() < 1e-9);
        let _ = ui.end_frame();

        let mut selected = 0;
        ui.input.move_mouse(Point::new(size.width - 10.0, 16.0));
        click(&mut ui);
        frame(&mut ui, 16);
        assert!(seg.show(&mut ui, Point::ZERO, &mut selected));
        assert_eq!(selected, 2);
        let _ = ui.end_frame();

        // Der Klick hat fokussiert; die Pfeile wechseln reihum.
        ui.input.move_mouse(Point::new(-50.0, -50.0));
        ui.input.push_key(Key::Right, Mods::NONE);
        frame(&mut ui, 32);
        assert!(seg.show(&mut ui, Point::ZERO, &mut selected));
        assert_eq!(selected, 0);
        let _ = ui.end_frame();
        ui.input.push_key(Key::Left, Mods::NONE);
        frame(&mut ui, 48);
        assert!(seg.show(&mut ui, Point::ZERO, &mut selected));
        assert_eq!(selected, 2);
        let _ = ui.end_frame();
    }
}
