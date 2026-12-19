//! Gemeinsames zweispaltiges Bildraster fuer Chat-Galerien, Timeline-Posts
//! und Kommentare: bis zu vier Kacheln, einheitlicher `+N`-Ueberlaufzaehler
//! sowie einheitliche Lade- und Fehlerplatzhalter.

use std::path::PathBuf;
use std::rc::Rc;

use echo_core::ChatImageState;
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, StyledExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, ElementId, InteractiveElement as _, IntoElement, ObjectFit,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, Window, div, img, prelude::FluentBuilder as _, px,
};

/// Hoechstens so viele Kacheln zeigt ein Raster; der Rest steht als `+N` auf
/// der letzten Kachel.
pub(super) const MAX_TILES: usize = 4;
const TILE_GAP: f32 = 4.0;

pub(super) type OpenImageFn = dyn Fn(Vec<PathBuf>, usize, &mut Window, &mut App);

/// Wie viele Kacheln ein Raster zeigt und wie viele weitere Bilder dahinter
/// liegen (einheitlich fuer Chat und Timeline).
#[must_use]
pub(super) fn tile_counts(total: usize) -> (usize, usize) {
    (total.min(MAX_TILES), total.saturating_sub(MAX_TILES))
}

/// Einheitlicher Platzhalter fuer ladende oder fehlgeschlagene Bilder.
pub(super) fn state_icon(loading: bool, cx: &App) -> AnyElement {
    let icon = if loading {
        IconName::LoaderCircle
    } else {
        IconName::ImageOff
    };
    Icon::new(icon)
        .text_color(cx.theme().muted_foreground)
        .into_any_element()
}

/// Zweispaltiges Bildraster aus bis zu vier Kacheln; ein Klick oeffnet die
/// fertigen Bilder ab dieser Stelle im Bildbetrachter.
pub(super) fn render(
    key: &str,
    states: &[ChatImageState],
    tile_h: f32,
    on_open: &Rc<OpenImageFn>,
    cx: &App,
) -> AnyElement {
    let ready: Vec<PathBuf> = states
        .iter()
        .filter_map(|s| match s {
            ChatImageState::Ready(path) => Some(path.clone()),
            _ => None,
        })
        .collect();
    let (shown, more) = tile_counts(states.len());
    let mut grid = v_flex()
        .id(ElementId::Name(SharedString::from(format!("{key}-images"))))
        .w_full()
        .gap(px(TILE_GAP));
    for (row_idx, chunk) in states[..shown].chunks(2).enumerate() {
        let mut row = h_flex().w_full().gap(px(TILE_GAP));
        for (offset, state) in chunk.iter().enumerate() {
            let i = row_idx * 2 + offset;
            let badge = (i + 1 == shown && more > 0).then_some(more);
            row = row.child(tile(key, i, state, &ready, tile_h, badge, on_open, cx));
        }
        if chunk.len() == 1 {
            row = row.child(div().flex_1().min_w_0());
        }
        grid = grid.child(row);
    }
    grid.into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn tile(
    key: &str,
    i: usize,
    state: &ChatImageState,
    ready: &[PathBuf],
    tile_h: f32,
    more: Option<usize>,
    on_open: &Rc<OpenImageFn>,
    cx: &App,
) -> AnyElement {
    let box_ = div()
        .id(ElementId::Name(SharedString::from(format!(
            "{key}-tile-{i}"
        ))))
        .relative()
        .flex_1()
        .min_w_0()
        .h(px(tile_h))
        .rounded_md()
        .border_1()
        .border_color(cx.theme().border)
        .overflow_hidden()
        .bg(cx.theme().muted)
        .flex()
        .items_center()
        .justify_center();
    let box_ = match state {
        ChatImageState::Ready(path) => {
            let at = ready.iter().position(|p| p == path).unwrap_or(0);
            let (all, open) = (ready.to_vec(), Rc::clone(on_open));
            box_.cursor_pointer()
                .on_click(move |_, window, cx| open(all.clone(), at, window, cx))
                .child(
                    img(path.clone())
                        // Mit Id spielt GPUI ein GIF ab, ohne nur das erste Bild.
                        .id(ElementId::Name(SharedString::from(format!(
                            "{key}-img-{i}"
                        ))))
                        .absolute()
                        .inset_0()
                        .size_full()
                        .object_fit(ObjectFit::Cover),
                )
        }
        ChatImageState::Loading => box_.child(state_icon(true, cx)),
        ChatImageState::Failed(_) => box_.child(state_icon(false, cx)),
    };
    box_.when_some(more, |t, extra| {
        t.child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui_kit::black().opacity(0.55))
                .text_color(gpui_kit::white())
                .text_xl()
                .font_semibold()
                .child(format!("+{extra}")),
        )
    })
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_counts_cap_at_four_and_report_hidden_extras() {
        assert_eq!(tile_counts(2), (2, 0));
        assert_eq!(tile_counts(4), (4, 0));
        assert_eq!(tile_counts(5), (4, 1));
        assert_eq!(tile_counts(7), (4, 3));
    }
}
