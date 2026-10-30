//! Kontextmenue (Fluent `Menu`): schwebende Flaeche mit Eintraegen,
//! Trennlinien, Symbolen und Kuerzeln. Liegt als Overlay ueber allem und
//! schliesst bei Auswahl, Esc oder Klick daneben. Pfeiltasten bewegen den
//! Cursor, Enter waehlt.

use kurbo::{Point, Rect};

use crate::icons::Icon;
use crate::input::{Cursor, Key};
use crate::tokens::{self as tok};
use crate::ui::{Align, Ui};
use crate::units::u32_of;

const ITEM_H: f64 = 32.0;
const PAD_Y: f64 = tok::XS;
const PAD_X: f64 = tok::M;
const MIN_W: f64 = 160.0;
const SEPARATOR_H: f64 = tok::S + tok::STROKE_THIN;
/// Abstand zwischen Text und Kuerzel.
const SHORTCUT_GAP: f64 = tok::XXL;

/// Ein Eintrag oder eine Trennlinie.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MenuItem<'a> {
    Action {
        label: &'a str,
        icon: Option<Icon>,
        shortcut: Option<&'a str>,
        disabled: bool,
        /// Gefaehrlich (Kicken, Bannen): rot.
        danger: bool,
    },
    Separator,
}

impl<'a> MenuItem<'a> {
    #[must_use]
    pub fn new(label: &'a str) -> Self {
        MenuItem::Action {
            label,
            icon: None,
            shortcut: None,
            disabled: false,
            danger: false,
        }
    }

    #[must_use]
    pub fn icon(label: &'a str, icon: Icon) -> Self {
        MenuItem::Action {
            label,
            icon: Some(icon),
            shortcut: None,
            disabled: false,
            danger: false,
        }
    }

    fn enabled(&self) -> bool {
        matches!(
            self,
            MenuItem::Action {
                disabled: false,
                ..
            }
        )
    }

    fn height(&self) -> f64 {
        match self {
            MenuItem::Action { .. } => ITEM_H,
            MenuItem::Separator => SEPARATOR_H,
        }
    }
}

/// Offenes Menue beim Aufrufer; `None` heisst zu.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MenuState {
    pub at: Point,
    /// Eintrag unter Tastatur oder Zeiger.
    pub cursor: Option<usize>,
    /// So breit mindestens (ein Dropdown: wie sein Knopf).
    pub min_width: f64,
    last_mouse: Point,
}

impl MenuState {
    /// Kontextmenue an der Stelle eines Rechtsklicks.
    #[must_use]
    pub fn open_at(at: Point) -> Self {
        Self {
            at,
            cursor: None,
            min_width: 0.0,
            last_mouse: at,
        }
    }

    /// Naechster waehlbarer Eintrag in Richtung `down`, reihum.
    fn step(&mut self, items: &[MenuItem<'_>], down: bool) {
        let enabled: Vec<usize> = (0..items.len()).filter(|i| items[*i].enabled()).collect();
        let n = enabled.len();
        if n == 0 {
            return;
        }
        let pos = self
            .cursor
            .and_then(|c| enabled.iter().position(|e| *e == c));
        let next = match (pos, down) {
            (None, true) => 0,
            (None, false) => n - 1,
            (Some(p), true) => (p + 1) % n,
            (Some(p), false) => (p + n - 1) % n,
        };
        self.cursor = Some(enabled[next]);
    }
}

/// Was im Menue passiert ist.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MenuResult {
    pub chosen: Option<usize>,
    /// Der Aufrufer wirft den Zustand weg (Auswahl, Esc, Klick daneben).
    pub closed: bool,
}

/// Breite und Hoehe des Panels fuer diese Eintraege.
pub fn measure(ui: &mut Ui, items: &[MenuItem<'_>]) -> kurbo::Size {
    let mut w = MIN_W;
    let icons = has_icon_column(items);
    for item in items {
        if let MenuItem::Action {
            label, shortcut, ..
        } = item
        {
            let mut iw = 2.0 * PAD_X + ui.text_width(label, tok::BODY1);
            if icons {
                iw += tok::ICON_MEDIUM + tok::S;
            }
            if let Some(sc) = shortcut {
                iw += SHORTCUT_GAP + ui.text_width(sc, tok::CAPTION1);
            }
            w = w.max(iw);
        }
    }
    let h = 2.0 * PAD_Y + items.iter().map(MenuItem::height).sum::<f64>();
    kurbo::Size::new(w, h)
}

/// Hat ein Eintrag ein Symbol, bekommen alle die Spalte dafuer, damit die
/// Texte buendig stehen.
fn has_icon_column(items: &[MenuItem<'_>]) -> bool {
    items
        .iter()
        .any(|i| matches!(i, MenuItem::Action { icon: Some(_), .. }))
}

/// Was fuer alle Zeilen eines Frames gleich ist.
#[derive(Clone, Copy)]
struct RowCtx {
    /// Der Zeiger hat sich seit dem Vorframe bewegt.
    moved: bool,
    opacity: f32,
    icon_column: bool,
}

/// Wo das Panel steht: an `at`, ins Fenster zurueckgeklappt.
#[must_use]
pub fn place(at: Point, size: kurbo::Size, window: Rect) -> Rect {
    let mut x = at.x;
    let mut y = at.y;
    if x + size.width > window.x1 - tok::S {
        x = (window.x1 - tok::S - size.width).max(tok::S);
    }
    if y + size.height > window.y1 - tok::S {
        y = (at.y - size.height).max(tok::S);
    }
    Rect::from_origin_size((x, y), size)
}

/// Zeichnet das Menue als Overlay.
pub fn show(ui: &mut Ui, st: &mut MenuState, items: &[MenuItem<'_>], key: &str) -> MenuResult {
    let mut res = MenuResult::default();
    let id = ui.id(key);
    ui.begin_overlay();
    ui.push_id_int(id);
    let mut size = measure(ui, items);
    size.width = size.width.max(st.min_width);
    let panel = place(st.at, size, ui.bounds());
    let seen = ui.seen(id, "open");
    let a = ui.transition_part(id, "open", true, tok::DURATION_FASTER);
    ui.panel(panel, tok::R_MEDIUM, a);

    if ui.input.pressed_key(Key::Down) {
        st.step(items, true);
    }
    if ui.input.pressed_key(Key::Up) {
        st.step(items, false);
    }
    if let Some(c) = st.cursor
        && ui.input.pressed_key(Key::Enter)
        && items.get(c).is_some_and(MenuItem::enabled)
    {
        res.chosen = Some(c);
    }
    let ctx = RowCtx {
        moved: ui.input.mouse != st.last_mouse,
        opacity: a,
        icon_column: has_icon_column(items),
    };
    st.last_mouse = ui.input.mouse;
    let mut y = panel.y0 + PAD_Y;
    for (i, item) in items.iter().enumerate() {
        let row = Rect::new(panel.x0 + tok::XS, y, panel.x1 - tok::XS, y + item.height());
        y += item.height();
        if let MenuItem::Action { .. } = item {
            if row_clicked(ui, st, i, item, row, ctx) {
                res.chosen = Some(i);
            }
        } else {
            let c = ui.theme.stroke2;
            let line_y = row.center().y;
            ui.fill(
                Rect::new(panel.x0, line_y, panel.x1, line_y + tok::STROKE_THIN),
                c,
                0.0,
            );
        }
    }
    let outside = (ui.input.clicked || ui.input.right_clicked) && !ui.hit(panel);
    res.closed = res.chosen.is_some() || ui.input.pressed_key(Key::Escape) || (seen && outside);
    ui.pop_id();
    res
}

fn row_clicked(
    ui: &mut Ui,
    st: &mut MenuState,
    index: usize,
    item: &MenuItem<'_>,
    row: Rect,
    ctx: RowCtx,
) -> bool {
    let opacity = ctx.opacity;
    let MenuItem::Action {
        label,
        icon,
        shortcut,
        disabled,
        danger,
    } = *item
    else {
        return false;
    };
    let over = !disabled && ui.hit(row);
    if over && ctx.moved {
        st.cursor = Some(index);
    }
    let lit = st.cursor == Some(index) && !disabled;
    let hover = ui.hover(Ui::hash_int(ui.current_id(), u64::from(u32_of(index))), lit);
    let t = ui.theme;
    if hover > 0.0 {
        ui.fill_alpha(row, t.subtle_hover, tok::R_MEDIUM, hover * opacity);
    }
    let fg = if disabled {
        t.neutral_fg_disabled
    } else if danger {
        t.danger_fg1
    } else {
        t.neutral_fg1
    };
    let mut text_x = row.x0 + PAD_X - tok::XS;
    if let Some(icon) = icon {
        let ic = if disabled || danger {
            fg
        } else {
            t.neutral_fg2
        };
        let at = Point::new(text_x, row.center().y - tok::ICON_MEDIUM / 2.0);
        ui.icon(icon, at, tok::ICON_MEDIUM, crate::gfx::fade(ic, opacity));
    }
    if ctx.icon_column {
        text_x += tok::ICON_MEDIUM + tok::S;
    }
    ui.text_in(
        row,
        text_x,
        label,
        tok::BODY1,
        crate::gfx::fade(fg, opacity),
        Align::Left,
    );
    if let Some(sc) = shortcut {
        let shortcut_fg = crate::gfx::fade(t.neutral_fg3, opacity);
        ui.text_in(
            row,
            row.x1 - PAD_X + tok::XS,
            sc,
            tok::CAPTION1,
            shortcut_fg,
            Align::Right,
        );
    }
    if over {
        ui.set_cursor(Cursor::Hand);
    }
    over && ui.input.clicked
}

/// Wie hoch die ersten `n` Eintraege sind (fuer Tests und Ausrichtung).
#[must_use]
pub fn offset_of(items: &[MenuItem<'_>], n: usize) -> f64 {
    PAD_Y + items.iter().take(n).map(MenuItem::height).sum::<f64>()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::Mods;
    use crate::ui::tests::frame;

    fn items() -> [MenuItem<'static>; 5] {
        [
            MenuItem::icon("Anstupsen", Icon::Bell),
            MenuItem::Action {
                label: "Privat schreiben",
                icon: Some(Icon::Message),
                shortcut: Some("Strg+P"),
                disabled: false,
                danger: false,
            },
            MenuItem::Separator,
            MenuItem::Action {
                label: "Lautstärke",
                icon: None,
                shortcut: None,
                disabled: true,
                danger: false,
            },
            MenuItem::Action {
                label: "Vom Server werfen",
                icon: None,
                shortcut: None,
                disabled: false,
                danger: true,
            },
        ]
    }

    #[test]
    fn placement_folds_back_into_the_window() {
        let w = Rect::new(0.0, 0.0, 400.0, 300.0);
        let s = kurbo::Size::new(200.0, 100.0);
        assert_eq!(
            place(Point::new(10.0, 10.0), s, w).origin(),
            Point::new(10.0, 10.0)
        );
        let r = place(Point::new(390.0, 290.0), s, w);
        assert!(r.x1 <= 392.0 + 1e-9 && r.y1 <= 290.0 + 1e-9, "{r:?}");
        let mut ui = Ui::new();
        let m = measure(&mut ui, &items());
        assert!(m.width >= MIN_W);
        assert!((m.height - (2.0 * PAD_Y + 4.0 * ITEM_H + SEPARATOR_H)).abs() < 1e-9);
    }

    #[test]
    fn keyboard_skips_separators_and_disabled_items() {
        let all = items();
        let mut st = MenuState::open_at(Point::ZERO);
        st.step(&all, true);
        assert_eq!(st.cursor, Some(0));
        st.step(&all, true);
        st.step(&all, true);
        assert_eq!(st.cursor, Some(4), "Trenner und gesperrt uebersprungen");
        st.step(&all, true);
        assert_eq!(st.cursor, Some(0), "reihum");
        st.step(&all, false);
        assert_eq!(st.cursor, Some(4));
        let mut none = MenuState::open_at(Point::ZERO);
        none.step(&[MenuItem::Separator], true);
        assert_eq!(none.cursor, None);
        none.step(&all, false);
        assert_eq!(none.cursor, Some(4));
    }

    #[test]
    fn click_chooses_and_outside_closes() {
        let all = items();
        let mut ui = Ui::new();
        let at = Point::new(100.0, 100.0);
        let mut st = MenuState::open_at(at);
        // Der oeffnende Rechtsklick schliesst nicht.
        ui.input.move_mouse(at);
        ui.input.right_clicked = true;
        frame(&mut ui, 0);
        assert!(!show(&mut ui, &mut st, &all, "ctx").closed);
        let _ = ui.end_frame();
        // Klick auf den zweiten Eintrag.
        let y = at.y + offset_of(&all, 1) + ITEM_H / 2.0;
        ui.input.move_mouse(Point::new(at.x + 20.0, y));
        ui.input.press_left();
        ui.input.release_left();
        frame(&mut ui, 16);
        let res = show(&mut ui, &mut st, &all, "ctx");
        assert_eq!(res.chosen, Some(1));
        assert!(res.closed);
        let _ = ui.end_frame();
        // Klick daneben.
        ui.input.move_mouse(Point::new(5.0, 5.0));
        ui.input.press_left();
        ui.input.release_left();
        frame(&mut ui, 32);
        let res = show(&mut ui, &mut st, &all, "ctx");
        assert!(res.closed && res.chosen.is_none());
        let _ = ui.end_frame();
    }

    #[test]
    fn enter_chooses_the_cursor_and_escape_closes() {
        let all = items();
        let mut ui = Ui::new();
        let mut st = MenuState::open_at(Point::new(10.0, 10.0));
        ui.input.push_key(Key::Down, Mods::NONE);
        frame(&mut ui, 0);
        show(&mut ui, &mut st, &all, "ctx");
        let _ = ui.end_frame();
        ui.input.push_key(Key::Up, Mods::NONE);
        ui.input.push_key(Key::Enter, Mods::NONE);
        frame(&mut ui, 16);
        assert_eq!(show(&mut ui, &mut st, &all, "ctx").chosen, Some(4));
        let _ = ui.end_frame();
        ui.input.push_key(Key::Escape, Mods::NONE);
        frame(&mut ui, 32);
        assert!(show(&mut ui, &mut st, &all, "ctx").closed);
        let _ = ui.end_frame();
    }
}
