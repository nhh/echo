//! Liste mit Auswahl (Favoriten, Dateien, Freigaben): Zeilen mit Symbol,
//! Text und Angabe rechts, in einem Scrollbereich. Auf/Ab, Pos1/Ende
//! waehlen, Enter und Doppelklick aktivieren, Rechtsklick fragt nach dem
//! Kontextmenue.

use kurbo::{Point, Rect};

use super::row::{RowLook, draw_row};
use super::scroll::{ScrollArea, ScrollState, visible};
use crate::icons::Icon;
use crate::input::Key;
use crate::tokens::{self as tok};
use crate::ui::Ui;
use crate::units::{f64_of, index_of, u32_of};

/// Eine Zeile der Liste.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ListItem {
    pub label: String,
    pub detail: Option<String>,
    pub icon: Option<Icon>,
}

impl ListItem {
    #[must_use]
    pub fn new(label: &str) -> Self {
        Self {
            label: label.to_owned(),
            ..Self::default()
        }
    }
}

/// Zustand einer Liste beim Aufrufer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ListState {
    pub scroll: ScrollState,
    pub selected: Option<usize>,
}

/// Was in der Liste passiert ist.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ListResult {
    pub selection_changed: bool,
    /// Enter oder Doppelklick.
    pub activated: Option<usize>,
    /// Rechtsklick: Zeile und Stelle fuer das Kontextmenue.
    pub context: Option<(usize, Point)>,
}

/// Die Liste.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ListView<'a> {
    pub key: &'a str,
    pub row_height: f64,
}

impl<'a> ListView<'a> {
    #[must_use]
    pub fn new(key: &'a str) -> Self {
        Self {
            key,
            row_height: tok::CONTROL_MEDIUM,
        }
    }

    /// Welche Zeile liegt unter `y` (Fensterkoordinate), bei Inhaltsanfang `top`?
    #[must_use]
    pub fn row_at(&self, top: f64, y: f64, rows: usize) -> Option<usize> {
        if y < top || self.row_height <= 0.0 {
            return None;
        }
        let i = index_of((y - top) / self.row_height);
        (i < rows).then_some(i)
    }

    pub fn show(&self, ui: &mut Ui, r: Rect, st: &mut ListState, items: &[ListItem]) -> ListResult {
        let mut res = ListResult::default();
        let id = ui.id(self.key);
        let focused = ui.focusable(id, r, false);
        if st.selected.is_some_and(|s| s >= items.len()) {
            st.selected = None;
            res.selection_changed = true;
        }
        if focused && !items.is_empty() {
            self.keyboard(ui, r, st, items.len(), &mut res);
        }
        let area = ScrollArea::begin(ui, r, &mut st.scroll, self.key);
        let content = area.content();
        for (i, item) in items.iter().enumerate() {
            let y = content.y0 + f64_of(i) * self.row_height;
            let row = Rect::new(
                content.x0 + tok::XS,
                y,
                content.x1 - tok::XS,
                y + self.row_height,
            );
            if !visible(ui, row.y0, row.y1) {
                continue;
            }
            Self::row(ui, id, i, row, item, st, &mut res);
        }
        area.end(ui, &mut st.scroll, f64_of(items.len()) * self.row_height);
        if focused && ui.focus_visible() {
            ui.focus_ring(r, tok::R_MEDIUM);
        }
        res
    }

    fn keyboard(&self, ui: &mut Ui, r: Rect, st: &mut ListState, n: usize, res: &mut ListResult) {
        let before = st.selected;
        let input = &ui.input;
        let last = n - 1;
        if input.pressed_key(Key::Down) {
            st.selected = Some(st.selected.map_or(0, |i| (i + 1).min(last)));
        } else if input.pressed_key(Key::Up) {
            st.selected = Some(st.selected.map_or(0, |i| i.saturating_sub(1)));
        } else if input.pressed_key(Key::Home) {
            st.selected = Some(0);
        } else if input.pressed_key(Key::End) {
            st.selected = Some(last);
        } else if ui.enter_pressed() {
            res.activated = st.selected;
        }
        if st.selected != before {
            res.selection_changed = true;
            if let Some(i) = st.selected {
                let top = f64_of(i) * self.row_height;
                st.scroll
                    .scroll_into_view(top, top + self.row_height, r.height());
            }
            ui.request_frame();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn row(
        ui: &mut Ui,
        list: crate::ui::Id,
        i: usize,
        row: Rect,
        item: &ListItem,
        st: &mut ListState,
        res: &mut ListResult,
    ) {
        let rid = Ui::hash_int(list, u64::from(u32_of(i)));
        let over = ui.hit(row);
        let selected = st.selected == Some(i);
        let h = ui.hover(rid, over && !selected);
        draw_row(
            ui,
            row,
            &RowLook {
                hover: h,
                pressed: over && ui.input.left_down,
                selected,
                icon: item.icon,
                label: &item.label,
                detail: item.detail.as_deref(),
                indent: 0.0,
            },
        );
        if !over {
            return;
        }
        if ui.input.pressed && !selected {
            st.selected = Some(i);
            res.selection_changed = true;
        }
        if ui.input.double_clicked {
            res.activated = Some(i);
        }
        if ui.input.right_clicked {
            st.selected = Some(i);
            res.context = Some((i, ui.input.mouse));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::Mods;
    use crate::ui::tests::frame;

    const R: Rect = Rect::new(0.0, 0.0, 300.0, 100.0);

    fn items(n: usize) -> Vec<ListItem> {
        (0..n)
            .map(|i| ListItem {
                detail: Some(format!("{i} KB")),
                icon: Some(Icon::Folder),
                ..ListItem::new(&format!("Datei {i}"))
            })
            .collect()
    }

    #[test]
    fn row_hit_testing() {
        let l = ListView::new("l");
        assert_eq!(l.row_at(10.0, 5.0, 3), None);
        assert_eq!(l.row_at(10.0, 10.0, 3), Some(0));
        assert_eq!(l.row_at(10.0, 10.0 + 2.5 * l.row_height, 3), Some(2));
        assert_eq!(l.row_at(10.0, 10.0 + 3.0 * l.row_height, 3), None);
    }

    #[test]
    fn press_selects_double_click_activates_right_click_asks_for_menu() {
        let mut ui = Ui::new();
        let mut st = ListState::default();
        let all = items(10);
        let l = ListView::new("dateien");
        ui.input.move_mouse(Point::new(50.0, l.row_height * 1.5));
        ui.input.press_left();
        frame(&mut ui, 0);
        let res = l.show(&mut ui, R, &mut st, &all);
        assert!(res.selection_changed);
        assert_eq!(st.selected, Some(1));
        let _ = ui.end_frame();
        ui.input.release_left();
        ui.input.double_clicked = true;
        frame(&mut ui, 16);
        assert_eq!(l.show(&mut ui, R, &mut st, &all).activated, Some(1));
        let _ = ui.end_frame();
        ui.input.move_mouse(Point::new(50.0, l.row_height * 0.5));
        ui.input.right_clicked = true;
        frame(&mut ui, 32);
        let res = l.show(&mut ui, R, &mut st, &all);
        assert_eq!(res.context.map(|c| c.0), Some(0));
        assert_eq!(st.selected, Some(0));
        let _ = ui.end_frame();
    }

    #[test]
    fn keyboard_moves_selection_and_scrolls_it_into_view() {
        let mut ui = Ui::new();
        let mut st = ListState::default();
        let all = items(20);
        let l = ListView::new("dateien");
        ui.input.move_mouse(Point::new(50.0, 10.0));
        ui.input.press_left();
        frame(&mut ui, 0);
        l.show(&mut ui, R, &mut st, &all);
        let _ = ui.end_frame();
        ui.input.release_left();
        ui.input.push_key(Key::End, Mods::NONE);
        frame(&mut ui, 16);
        assert!(l.show(&mut ui, R, &mut st, &all).selection_changed);
        let _ = ui.end_frame();
        assert_eq!(st.selected, Some(19));
        assert!((st.scroll.offset - (20.0 * l.row_height - 100.0)).abs() < 1e-9);
        for (key, want) in [(Key::Up, 18), (Key::Home, 0), (Key::Down, 1)] {
            ui.input.push_key(key, Mods::NONE);
            frame(&mut ui, 32);
            l.show(&mut ui, R, &mut st, &all);
            let _ = ui.end_frame();
            assert_eq!(st.selected, Some(want));
        }
        ui.input.push_key(Key::Enter, Mods::NONE);
        frame(&mut ui, 48);
        assert_eq!(l.show(&mut ui, R, &mut st, &all).activated, Some(1));
        let _ = ui.end_frame();
        // Liste schrumpft: die Auswahl faellt weg.
        st.selected = Some(30);
        frame(&mut ui, 64);
        assert!(l.show(&mut ui, R, &mut st, &all).selection_changed);
        let _ = ui.end_frame();
        assert_eq!(st.selected, None);
    }
}
