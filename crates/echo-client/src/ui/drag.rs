//! Das Kaertchen, das beim Ziehen am Zeiger haengt, fuer alle Drag-Quellen
//! gleich (Kanaele, Dateien).

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, ThemeStyled as _, h_flex};
use gpui_kit::{App, IntoElement, ParentElement as _, SharedString, Styled as _, div, px};

/// Damit ein langer Name im schmalen Fenster (400 px) nicht vom Rand
/// abgeschnitten wird, sondern mit Auslassung endet.
const DRAG_CHIP_MAX_W: f32 = 240.0;

/// Baut die Vorschau einer gezogenen Sache: Symbol und Beschriftung.
///
/// GPUI zeichnet den aktiven Drag als eigene Wurzel neben dem Fenster-Root
/// von gpui-kit; er erbt daher weder Schrift noch Textfarbe und muss beides
/// selbst setzen, sonst steht schwarzer Text in Standardschrift auf dem
/// Popover (echo-297). Jede Drag-Quelle rendert deshalb ueber diese Funktion.
pub(super) fn drag_chip(icon: IconName, label: SharedString, cx: &App) -> impl IntoElement {
    h_flex()
        .max_w(px(DRAG_CHIP_MAX_W))
        .px_2()
        .py_1()
        .gap_1()
        .popover_style(cx)
        .font_family(cx.theme().font_family.clone())
        .text_sm()
        .child(Icon::new(icon).xsmall())
        .child(div().min_w_0().truncate().child(label))
}
