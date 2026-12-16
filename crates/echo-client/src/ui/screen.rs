//! Bildschirm teilen in der Oberflaeche (echo-264): der Knopf in der
//! Seitenleiste, die Auswahl der Quellen und das Bild eines Streams, wie
//! GPUI es zeichnet. Angesehen wird im Kino-Tab (echo-172).

use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::{Disableable as _, Selectable as _};
use gpui_kit::{AnyElement, App, Context, Entity, IntoElement, RenderImage, Window};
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

/// Der Knopf in der Seitenleiste: teilen mit Auswahl, oder beenden.
pub(super) fn share_button(
    sharing: bool,
    connected: bool,
    cx: &mut Context<ClientView>,
) -> AnyElement {
    if sharing {
        return Button::new("screen-stop")
            .ghost()
            .icon(IconName::MonitorStop)
            .selected(true)
            .tooltip(t!("ui_screen.stop"))
            .on_click(cx.listener(|v, _, window, cx| {
                v.client.stop_sharing();
                v.after_change(window, cx);
            }))
            .into_any_element();
    }
    let view = cx.entity();
    Button::new("screen-share")
        .ghost()
        .icon(IconName::MonitorUp)
        .tooltip(t!("ui_screen.share"))
        .disabled(!connected)
        .dropdown_menu(move |menu, _, cx| source_items(menu, &view, cx))
        .into_any_element()
}

/// Bildschirme und Fenster zum Teilen als Menuepunkte.
pub(super) fn source_items(
    mut menu: PopupMenu,
    view: &Entity<ClientView>,
    cx: &mut App,
) -> PopupMenu {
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
                    v.after_change(window, cx);
                });
            },
        ));
    }
    menu
}
