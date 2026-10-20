//! Baum mit Aufklapper (gedrehter Pfeil, animiert) und Einrueckung, fuer
//! den Serverbaum und Ordner. Die Knoten liefert der Aufrufer je Frame
//! als flache Liste in Anzeigereihenfolge mit Tiefe; was aufgeklappt ist,
//! haelt [`TreeState`]. Pfeiltasten: Auf/Ab, Rechts oeffnet oder steigt
//! ab, Links schliesst oder steigt auf.

use std::collections::HashSet;

use kurbo::{Affine, Point, Rect};

use super::row::{ROW_PAD_X, RowLook, draw_row};
use super::scroll::{ScrollArea, ScrollState, visible};
use crate::icons::Icon;
use crate::input::Key;
use crate::tokens::{self as tok};
use crate::ui::Ui;
use crate::units::f64_of;

/// Einrueckung je Ebene.
const INDENT: f64 = 18.0;
/// Breite des Aufklappers samt Abstand.
const CHEVRON: f64 = 16.0;

/// Ein Knoten. `key` ist stabil (etwa die Kanal-ID).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TreeNode {
    pub key: String,
    pub label: String,
    pub depth: usize,
    pub has_children: bool,
    pub icon: Option<Icon>,
    /// Rechts in Caption (Anzahl, "4/25").
    pub detail: Option<String>,
}

impl TreeNode {
    #[must_use]
    pub fn new(key: &str, label: &str, depth: usize, has_children: bool) -> Self {
        Self {
            key: key.to_owned(),
            label: label.to_owned(),
            depth,
            has_children,
            ..Self::default()
        }
    }
}

/// Zustand eines Baums beim Aufrufer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TreeState {
    pub scroll: ScrollState,
    pub expanded: HashSet<String>,
    pub selected: Option<String>,
}

impl TreeState {
    pub fn toggle(&mut self, key: &str) {
        if !self.expanded.remove(key) {
            self.expanded.insert(key.to_owned());
        }
    }

    #[must_use]
    pub fn is_expanded(&self, key: &str) -> bool {
        self.expanded.contains(key)
    }

    /// Nur die Knoten, deren Vorfahren alle aufgeklappt sind.
    #[must_use]
    pub fn visible<'n>(&self, nodes: &'n [TreeNode]) -> Vec<&'n TreeNode> {
        let mut out = Vec::new();
        // Tiefe, ab der Knoten verborgen sind (unter einem zugeklappten).
        let mut hidden_below: Option<usize> = None;
        for n in nodes {
            if let Some(d) = hidden_below {
                if n.depth > d {
                    continue;
                }
                hidden_below = None;
            }
            out.push(n);
            if n.has_children && !self.is_expanded(&n.key) {
                hidden_below = Some(n.depth);
            }
        }
        out
    }
}

/// Was im Baum passiert ist.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TreeResult {
    pub selection_changed: bool,
    pub toggled: Option<String>,
    /// Enter oder Doppelklick (Kanal betreten).
    pub activated: Option<String>,
    pub context: Option<(String, Point)>,
}

/// Der Baum.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tree<'a> {
    pub key: &'a str,
    pub row_height: f64,
}

impl<'a> Tree<'a> {
    #[must_use]
    pub fn new(key: &'a str) -> Self {
        Self {
            key,
            row_height: tok::XXL,
        }
    }

    pub fn show(&self, ui: &mut Ui, r: Rect, st: &mut TreeState, nodes: &[TreeNode]) -> TreeResult {
        let mut res = TreeResult::default();
        let id = ui.id(self.key);
        let focused = ui.focusable(id, r, false);
        let rows: Vec<TreeNode> = st.visible(nodes).into_iter().cloned().collect();
        if focused && !rows.is_empty() {
            self.keyboard(ui, r, st, &rows, &mut res);
        }
        let rows: Vec<TreeNode> = st.visible(nodes).into_iter().cloned().collect();
        let area = ScrollArea::begin(ui, r, &mut st.scroll, self.key);
        let content = area.content();
        for (i, n) in rows.iter().enumerate() {
            let y = content.y0 + f64_of(i) * self.row_height;
            let row = Rect::new(
                content.x0 + tok::XS,
                y,
                content.x1 - tok::XS,
                y + self.row_height,
            );
            if visible(ui, row.y0, row.y1) {
                Self::row(ui, id, row, n, st, &mut res);
            }
        }
        area.end(ui, &mut st.scroll, f64_of(rows.len()) * self.row_height);
        if focused && ui.focus_visible() {
            ui.focus_ring(r, tok::R_MEDIUM);
        }
        res
    }

    fn keyboard(
        &self,
        ui: &mut Ui,
        r: Rect,
        st: &mut TreeState,
        rows: &[TreeNode],
        res: &mut TreeResult,
    ) {
        let n = rows.len();
        let mut idx = st
            .selected
            .as_ref()
            .and_then(|s| rows.iter().position(|row| &row.key == s));
        let before = idx;
        let input = &ui.input;
        if input.pressed_key(Key::Down) {
            idx = Some(idx.map_or(0, |i| (i + 1).min(n - 1)));
        } else if input.pressed_key(Key::Up) {
            idx = Some(idx.map_or(0, |i| i.saturating_sub(1)));
        } else if input.pressed_key(Key::Home) {
            idx = Some(0);
        } else if input.pressed_key(Key::End) {
            idx = Some(n - 1);
        } else if let Some(i) = idx {
            let node = &rows[i];
            let open = st.is_expanded(&node.key);
            if input.pressed_key(Key::Right) && node.has_children {
                if open {
                    idx = Some((i + 1).min(n - 1));
                } else {
                    st.toggle(&node.key);
                    res.toggled = Some(node.key.clone());
                }
            } else if input.pressed_key(Key::Left) {
                if node.has_children && open {
                    st.toggle(&node.key);
                    res.toggled = Some(node.key.clone());
                } else if let Some(p) = (0..i).rev().find(|j| rows[*j].depth < node.depth) {
                    idx = Some(p);
                }
            } else if ui.enter_pressed() {
                res.activated = Some(node.key.clone());
            }
        }
        if idx != before
            && let Some(i) = idx
        {
            st.selected = Some(rows[i].key.clone());
            res.selection_changed = true;
            let top = f64_of(i) * self.row_height;
            st.scroll
                .scroll_into_view(top, top + self.row_height, r.height());
            ui.request_frame();
        }
    }

    fn row(
        ui: &mut Ui,
        tree: crate::ui::Id,
        row: Rect,
        n: &TreeNode,
        st: &mut TreeState,
        res: &mut TreeResult,
    ) {
        let nid = Ui::hash(tree, &n.key);
        let mut over = ui.hit(row);
        let selected = st.selected.as_deref() == Some(n.key.as_str());
        let h = ui.hover(nid, over && !selected);
        let depth_x = f64_of(n.depth) * INDENT;
        draw_row(
            ui,
            row,
            &RowLook {
                hover: h,
                pressed: over && ui.input.left_down,
                selected,
                icon: n.icon,
                label: &n.label,
                detail: n.detail.as_deref(),
                indent: depth_x + CHEVRON + tok::XS,
            },
        );
        if n.has_children {
            let open = st.is_expanded(&n.key);
            let x = row.x0 + ROW_PAD_X + depth_x;
            let chev = Rect::new(
                x,
                row.center().y - CHEVRON / 2.0,
                x + CHEVRON,
                row.center().y + CHEVRON / 2.0,
            );
            ui.settle(nid, "open", open);
            let a = ui.transition_part(nid, "open", open, tok::DURATION_FAST);
            let rot =
                Affine::rotate_about(f64::from(a) * std::f64::consts::FRAC_PI_2, chev.center());
            let col = ui.theme.neutral_fg3;
            ui.draw.push_transform(rot);
            ui.icon(Icon::ChevronRight, chev.origin(), CHEVRON, col);
            ui.draw.pop_transform();
            let hit = Rect::new(chev.x0 - tok::XS, row.y0, chev.x1 + tok::XS, row.y1);
            if ui.input.clicked && ui.hit(hit) {
                st.toggle(&n.key);
                res.toggled = Some(n.key.clone());
                // Ein Klick auf den Aufklapper ist keine Auswahl.
                over = false;
            }
        }
        if !over {
            return;
        }
        if ui.input.pressed && !selected {
            st.selected = Some(n.key.clone());
            res.selection_changed = true;
        }
        if ui.input.double_clicked {
            res.activated = Some(n.key.clone());
        }
        if ui.input.right_clicked {
            st.selected = Some(n.key.clone());
            res.context = Some((n.key.clone(), ui.input.mouse));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::Mods;
    use crate::ui::tests::frame;

    const R: Rect = Rect::new(0.0, 0.0, 300.0, 400.0);

    fn nodes() -> Vec<TreeNode> {
        vec![
            TreeNode::new("halle", "Eingangshalle", 0, true),
            TreeNode::new("anduin", "Anduin", 1, false),
            TreeNode::new("raids", "Raids", 0, true),
            TreeNode::new("icc", "Eiskronenzitadelle 25", 1, true),
            TreeNode::new("jaina", "Jaina", 2, false),
            TreeNode::new("afk", "AFK", 0, false),
        ]
    }

    fn keys(st: &TreeState, all: &[TreeNode]) -> Vec<String> {
        st.visible(all).iter().map(|n| n.key.clone()).collect()
    }

    #[test]
    fn collapsed_parents_hide_their_subtree() {
        let all = nodes();
        let mut st = TreeState::default();
        assert_eq!(keys(&st, &all), ["halle", "raids", "afk"]);
        st.toggle("raids");
        assert_eq!(keys(&st, &all), ["halle", "raids", "icc", "afk"]);
        st.toggle("icc");
        assert_eq!(keys(&st, &all), ["halle", "raids", "icc", "jaina", "afk"]);
        st.toggle("raids");
        assert_eq!(
            keys(&st, &all),
            ["halle", "raids", "afk"],
            "Enkel bleiben verborgen"
        );
    }

    #[test]
    fn chevron_click_toggles_without_selecting() {
        let mut ui = Ui::new();
        let all = nodes();
        let mut st = TreeState::default();
        let t = Tree::new("server");
        let y = t.row_height * 1.5;
        ui.input
            .move_mouse(Point::new(tok::XS + ROW_PAD_X + CHEVRON / 2.0, y));
        ui.input.press_left();
        ui.input.release_left();
        frame(&mut ui, 0);
        let res = t.show(&mut ui, R, &mut st, &all);
        assert_eq!(res.toggled.as_deref(), Some("raids"));
        assert!(st.selected.is_none());
        let _ = ui.end_frame();
        // Klick auf den Text waehlt, Doppelklick aktiviert.
        ui.input.move_mouse(Point::new(150.0, y));
        ui.input.press_left();
        ui.input.release_left();
        ui.input.double_clicked = true;
        frame(&mut ui, 16);
        let res = t.show(&mut ui, R, &mut st, &all);
        assert!(res.selection_changed);
        assert_eq!(res.activated.as_deref(), Some("raids"));
        let _ = ui.end_frame();
        ui.input.right_clicked = true;
        frame(&mut ui, 32);
        let res = t.show(&mut ui, R, &mut st, &all);
        assert_eq!(res.context.map(|c| c.0).as_deref(), Some("raids"));
        let _ = ui.end_frame();
    }

    #[test]
    fn arrows_walk_open_and_close() {
        let mut ui = Ui::new();
        let all = nodes();
        let mut st = TreeState::default();
        let t = Tree::new("server");
        ui.input.move_mouse(Point::new(150.0, 5.0));
        ui.input.press_left();
        frame(&mut ui, 0);
        t.show(&mut ui, R, &mut st, &all);
        let _ = ui.end_frame();
        ui.input.release_left();
        assert_eq!(st.selected.as_deref(), Some("halle"));
        let steps = [
            (Key::Down, "raids"),
            (Key::Right, "raids"),
            (Key::Right, "icc"),
            (Key::Right, "icc"),
            (Key::Right, "jaina"),
            (Key::Left, "icc"),
            (Key::Left, "icc"),
            (Key::End, "afk"),
            (Key::Home, "halle"),
            (Key::Up, "halle"),
        ];
        for (i, (key, want)) in steps.into_iter().enumerate() {
            ui.input.push_key(key, Mods::NONE);
            frame(&mut ui, 16 * (i as u64 + 1));
            t.show(&mut ui, R, &mut st, &all);
            let _ = ui.end_frame();
            assert_eq!(st.selected.as_deref(), Some(want), "Schritt {i}");
        }
        assert!(st.is_expanded("raids") && !st.is_expanded("icc"));
        ui.input.push_key(Key::Enter, Mods::NONE);
        frame(&mut ui, 999);
        assert_eq!(
            t.show(&mut ui, R, &mut st, &all).activated.as_deref(),
            Some("halle")
        );
        let _ = ui.end_frame();
    }
}
