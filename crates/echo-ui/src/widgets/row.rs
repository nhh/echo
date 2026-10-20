//! Die gemeinsame Zeile von Liste und Baum (`Chrome.Row`, Board
//! "Zustaende"): Grund fuer Zeigen, Druecken und Auswahl, Symbol, Text
//! und eine Angabe rechts.

use kurbo::{Point, Rect};

use crate::gfx::{TRANSPARENT, lerp};
use crate::icons::Icon;
use crate::tokens::{self as tok};
use crate::ui::{Align, Ui};

/// Innenabstand links und rechts in der Zeile.
pub(crate) const ROW_PAD_X: f64 = tok::S;

/// Was eine Zeile zeigt und in welchem Zustand sie ist.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RowLook<'a> {
    pub(crate) hover: f32,
    pub(crate) pressed: bool,
    pub(crate) selected: bool,
    pub(crate) icon: Option<Icon>,
    pub(crate) label: &'a str,
    pub(crate) detail: Option<&'a str>,
    /// Einrueckung vor dem Symbol (Baumtiefe, Aufklapper).
    pub(crate) indent: f64,
}

pub(crate) fn draw_row(ui: &mut Ui, r: Rect, look: &RowLook<'_>) {
    let t = ui.theme;
    let bg = if look.pressed {
        t.subtle_pressed
    } else if look.selected {
        t.brand_bg2
    } else {
        lerp(TRANSPARENT, t.subtle_hover, look.hover)
    };
    ui.fill(r, bg, tok::R_MEDIUM);
    let cy = r.center().y;
    let mut x = r.x0 + ROW_PAD_X + look.indent;
    if let Some(icon) = look.icon {
        let col = if look.selected {
            t.brand_fg1
        } else {
            t.neutral_fg2
        };
        ui.icon(
            icon,
            Point::new(x, cy - tok::ICON_MEDIUM / 2.0),
            tok::ICON_MEDIUM,
            col,
        );
        x += tok::ICON_MEDIUM + tok::S;
    }
    let detail_w = look
        .detail
        .map_or(0.0, |d| ui.text_width(d, tok::CAPTION1) + tok::M);
    let style = if look.selected {
        tok::BODY1_STRONG
    } else {
        tok::BODY1
    };
    let room = r.x1 - ROW_PAD_X - detail_w - x;
    let label = ui.ellipsize(look.label, style, room).into_owned();
    ui.text_in(r, x, &label, style, t.neutral_fg1, Align::Left);
    if let Some(d) = look.detail {
        ui.text_in(
            r,
            r.x1 - ROW_PAD_X,
            d,
            tok::CAPTION1,
            t.neutral_fg3,
            Align::Right,
        );
    }
}
