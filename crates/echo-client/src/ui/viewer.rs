//! Bilder gross im echo-Fenster: das Bild in der Mitte, dahinter das
//! weichgezeichnete Bild selbst, abgedunkelt (GPUI hat keinen Filter fuer
//! das, was hinter einem Element liegt). Pfeile und Pfeiltasten blaettern,
//! Escape oder ein Klick daneben schliesst.

use std::collections::HashMap;
use std::path::PathBuf;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, h_flex};
use gpui_kit::{
    Context, EventEmitter, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    KeyDownEvent, ObjectFit, ParentElement as _, Render, StatefulInteractiveElement as _,
    Styled as _, StyledImage as _, Window, black, div, img, prelude::FluentBuilder as _, px, white,
};

use super::chat::open_picture;
use crate::chat_images::backdrop;

/// So viel des Fensters darf das Bild einnehmen.
const IMAGE_SHARE: f32 = 0.88;
const BAR_H: f32 = 56.0;
const DIM: f32 = 0.55;

/// Die Ansicht ist zu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Closed;

pub(crate) struct ImageViewer {
    images: Vec<PathBuf>,
    index: usize,
    /// Fertige unscharfe Hintergruende je Bild.
    backdrops: HashMap<PathBuf, PathBuf>,
    focus: FocusHandle,
}

impl EventEmitter<Closed> for ImageViewer {}

impl Focusable for ImageViewer {
    fn focus_handle(&self, _: &gpui_kit::App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Die Stelle nach einem Schritt; am Ende geht es von vorn los.
#[must_use]
pub(crate) fn step(index: usize, len: usize, forward: bool) -> usize {
    if len == 0 {
        return 0;
    }
    if forward {
        (index + 1) % len
    } else {
        (index + len - 1) % len
    }
}

impl ImageViewer {
    pub(crate) fn new(
        images: Vec<PathBuf>,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let mut viewer = Self {
            index: index.min(images.len().saturating_sub(1)),
            images,
            backdrops: HashMap::new(),
            focus,
        };
        viewer.prepare_backdrop(cx);
        viewer
    }

    fn current(&self) -> Option<&PathBuf> {
        self.images.get(self.index)
    }

    /// Zeichnet den Hintergrund des aktuellen Bildes weich, abseits der UI.
    fn prepare_backdrop(&mut self, cx: &mut Context<Self>) {
        let Some(image) = self.current().cloned() else {
            return;
        };
        if self.backdrops.contains_key(&image) {
            return;
        }
        let dir = std::env::temp_dir().join("echo-bilder");
        let source = image.clone();
        let task = cx
            .background_executor()
            .spawn(async move { backdrop(&source, &dir) });
        cx.spawn(async move |this, cx| {
            if let Ok(blurred) = task.await {
                let _ = this.update(cx, |this, cx| {
                    this.backdrops.insert(image, blurred);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn go(&mut self, forward: bool, cx: &mut Context<Self>) {
        self.index = step(self.index, self.images.len(), forward);
        self.prepare_backdrop(cx);
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => cx.emit(Closed),
            "left" => self.go(false, cx),
            "right" => self.go(true, cx),
            _ => return,
        }
        cx.stop_propagation();
    }
}

fn round_button(id: &'static str, icon: IconName, tip: &'static str) -> Button {
    Button::new(id)
        .ghost()
        .icon(icon)
        .tooltip(tip)
        .text_color(white())
}

impl Render for ImageViewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let size = window.viewport_size();
        let many = self.images.len() > 1;
        let backdrop = self.current().and_then(|i| self.backdrops.get(i)).cloned();
        let shown = self.current().cloned();
        let counter = format!("{} / {}", self.index + 1, self.images.len());
        div()
            .id("viewer")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| this.key(event, cx)))
            .absolute()
            .inset_0()
            .occlude()
            .bg(black())
            .when_some(backdrop, |v, b| {
                v.child(
                    img(b)
                        .absolute()
                        .inset_0()
                        .size_full()
                        .object_fit(ObjectFit::Cover),
                )
            })
            // Ein Klick neben das Bild schliesst.
            .child(
                div()
                    .id("viewer-dim")
                    .absolute()
                    .inset_0()
                    .bg(black().opacity(DIM))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Closed))),
            )
            .when_some(shown.clone(), |v, path| {
                v.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .id("viewer-image")
                                .w(size.width * IMAGE_SHARE)
                                .h(size.height * IMAGE_SHARE - px(BAR_H))
                                // Klicks aufs Bild schliessen nicht.
                                .on_click(|_, _, cx| cx.stop_propagation())
                                .child(img(path).size_full().object_fit(ObjectFit::Contain)),
                        ),
                )
            })
            .child(
                h_flex()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(BAR_H))
                    .px_4()
                    .gap_2()
                    .text_color(white())
                    .child(div().flex_1().when(many, |d| d.child(counter)))
                    .when_some(shown, |bar, path| {
                        bar.child(
                            round_button(
                                "viewer-open",
                                IconName::ExternalLink,
                                "Im Bildbetrachter öffnen",
                            )
                            .on_click(move |_, _, cx| open_picture(path.clone(), cx)),
                        )
                    })
                    .child(
                        round_button("viewer-close", IconName::X, "Schließen (Esc)")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(Closed))),
                    ),
            )
            .when(many, |v| {
                v.child(
                    div().absolute().left_4().top_1_2().child(
                        round_button("viewer-back", IconName::ChevronLeft, "Vorheriges (←)")
                            .large()
                            .on_click(cx.listener(|this, _, _, cx| this.go(false, cx))),
                    ),
                )
                .child(
                    div().absolute().right_4().top_1_2().child(
                        round_button("viewer-next", IconName::ChevronRight, "Nächstes (→)")
                            .large()
                            .on_click(cx.listener(|this, _, _, cx| this.go(true, cx))),
                    ),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stepping_wraps_around() {
        assert_eq!(step(0, 3, true), 1);
        assert_eq!(step(2, 3, true), 0);
        assert_eq!(step(0, 3, false), 2);
        assert_eq!(step(0, 0, true), 0);
    }
}
