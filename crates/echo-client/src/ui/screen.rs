//! Bildschirm teilen in der Oberflaeche (echo-264): die Auswahl der Quellen
//! im Stream-Menue und das Bild eines Streams, wie GPUI es zeichnet.
//! Angesehen wird im Kino-Tab (echo-172).

use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::{App, Entity, RenderImage, Window};
use rust_i18n::t;

use super::ClientView;
use crate::screen::DecodedPicture;

/// Ein Bild, wie GPUI es zeichnet, zu dem Bild des Decoders. Das alte
/// wird aus dem Atlas genommen, sonst waechst er je Bild.
#[derive(Default)]
pub(super) struct StageImage {
    current: Option<(Arc<DecodedPicture>, Arc<RenderImage>)>,
}

impl StageImage {
    pub(super) fn update(
        &mut self,
        picture: Option<Arc<DecodedPicture>>,
        window: &mut Window,
    ) -> Option<Arc<RenderImage>> {
        let same = match (&self.current, &picture) {
            (Some((shown, _)), Some(next)) => Arc::ptr_eq(shown, next),
            (None, None) => true,
            _ => false,
        };
        if !same {
            if let Some((_, old)) = self.current.take() {
                // Ein Bild, das nie gezeichnet wurde, steht nicht im Atlas.
                let _ = window.drop_image(old);
            }
            self.current = picture.and_then(|p| render_image(&p).map(|image| (p, image)));
        }
        self.current.as_ref().map(|(_, image)| Arc::clone(image))
    }
}

/// GPUI erwartet BGRA, so wie der Decoder es liefert.
fn render_image(picture: &DecodedPicture) -> Option<Arc<RenderImage>> {
    let buffer = image::RgbaImage::from_raw(picture.width, picture.height, picture.bgra.clone())?;
    Some(Arc::new(RenderImage::new([image::Frame::new(buffer)])))
}

/// Bildschirme und Fenster zum Teilen als Menuepunkte.
pub(super) fn source_items(
    mut menu: PopupMenu,
    view: &Entity<ClientView>,
    cx: &mut App,
) -> PopupMenu {
    let sharing = view.read(cx).client.sharing();
    if sharing {
        let stop = view.clone();
        menu = menu
            .item(
                PopupMenuItem::new(t!("ui_cinema.stop"))
                    .icon(IconName::Square)
                    .on_click(move |_, window, cx| {
                        stop.update(cx, |v, cx| {
                            v.cinema_ui.set_fullscreen(false, window, cx);
                            v.close_popout(cx);
                            v.client.stop_sharing();
                            v.after_change(window, cx);
                        });
                    }),
            )
            .separator();
    }
    let choices = view.read(cx).client.screen_sources();
    if choices.is_empty() {
        return menu.item(PopupMenuItem::new(t!("ui_screen.unavailable")).disabled(true));
    }
    for choice in choices {
        let view = view.clone();
        let label = choice.label.clone();
        menu = menu.item(PopupMenuItem::new(label).icon(IconName::Monitor).on_click(
            move |_, window, cx| {
                view.update(cx, |v, cx| {
                    v.client.share_screen(&choice);
                    v.cinema_ui.show_overview(false, window, cx);
                    v.notify_popout(cx);
                    v.after_change(window, cx);
                });
            },
        ));
    }
    menu
}
