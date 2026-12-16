//! Bildschirm teilen in der Oberflaeche (echo-264): der Knopf in der
//! Eigenleiste mit der Auswahl, die Hinweise auf geteilte Bildschirme im
//! Kanalkopf und die Buehne mit dem Bild.

use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Selectable as _, Sizable};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, ElementId, IntoElement, ObjectFit, ParentElement as _, RenderImage,
    SharedString, Styled as _, StyledImage as _, Window, div, img, prelude::FluentBuilder as _, px,
};

use rust_i18n::t;

use super::ClientView;
use crate::client::ScreenStream;
use crate::screen::DecodedPicture;

const STAGE_BAR_H: f32 = 40.0;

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

/// Der Knopf in der Eigenleiste: teilen mit Auswahl, oder beenden.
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
        .dropdown_menu(move |mut menu, _, cx| {
            let choices = view.read(cx).client.screen_sources();
            if choices.is_empty() {
                return menu.item(PopupMenuItem::new(t!("ui_screen.unavailable")).disabled(true));
            }
            for choice in choices {
                let view = view.clone();
                let label = choice.label.clone();
                menu = menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                    view.update(cx, |v, cx| {
                        v.client.share_screen(&choice);
                        v.after_change(window, cx);
                    });
                }));
            }
            menu
        })
        .into_any_element()
}

/// Ein Knopf je geteiltem Bildschirm anderer im Kanal.
pub(super) fn stream_buttons(
    streams: &[ScreenStream],
    watched: Option<u16>,
    narrow: bool,
    cx: &mut Context<ClientView>,
) -> AnyElement {
    let mut row = h_flex().gap_2();
    for stream in streams.iter().filter(|s| !s.own) {
        let id = stream.id;
        let watching = watched == Some(id);
        row = row.child(
            Button::new(ElementId::Name(SharedString::from(format!("watch-{id}"))))
                .when(narrow, Sizable::small)
                .icon(IconName::MonitorPlay)
                .label(stream.owner.clone())
                .tooltip(t!("ui_screen.watch", owner = stream.owner))
                .selected(watching)
                .on_click(cx.listener(move |v, _, window, cx| {
                    v.client.watch_screen((!watching).then_some(id));
                    v.after_change(window, cx);
                })),
        );
    }
    row.into_any_element()
}

/// Die Buehne mit dem Bild dessen, dem man zuschaut.
pub(super) fn stage(
    owner: &str,
    image: Option<Arc<RenderImage>>,
    narrow: bool,
    cx: &mut Context<ClientView>,
) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    let inset = super::app_inset(narrow);
    let bar = h_flex()
        .h(px(STAGE_BAR_H))
        .px(inset)
        .gap_2()
        .text_sm()
        .text_color(muted)
        .child(IconName::Monitor)
        .child(
            div()
                .flex_1()
                .child(t!("ui_screen.screen_of", owner = owner)),
        )
        .child(
            Button::new("stage-close")
                .ghost()
                .small()
                .icon(IconName::X)
                .tooltip(t!("ui_screen.stop_watching"))
                .on_click(cx.listener(|v, _, window, cx| {
                    v.client.watch_screen(None);
                    v.after_change(window, cx);
                })),
        );
    let picture = match image {
        // Absolut im Rahmen: so bestimmt der Rahmen die Groesse, nicht das
        // Bild, und es wird eingepasst statt uebergelaufen.
        Some(image) => img(image)
            .absolute()
            .inset_0()
            .size_full()
            .object_fit(ObjectFit::Contain)
            .into_any_element(),
        None => v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_2()
            .text_sm()
            .text_color(muted)
            .child(Spinner::new())
            .child(t!("ui_screen.waiting"))
            .into_any_element(),
    };
    v_flex()
        .size_full()
        .bg(cx.theme().secondary)
        .border_b_1()
        .border_color(cx.theme().border)
        .child(bar)
        .child(
            div()
                .flex_1()
                .min_h_0()
                .mx(inset)
                .mb_3()
                .relative()
                .rounded_md()
                .overflow_hidden()
                .child(picture),
        )
        .into_any_element()
}
