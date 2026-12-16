//! Bildschirm teilen in der Oberflaeche (echo-264): der Knopf in der
//! Seitenleiste mit der Auswahl, Schnellzugriff im Kanalkopf und die eigene
//! Bildschirm-App in der App-Leiste (volle Buehne, Stream-Auswahl oder
//! Leerzustand statt angeklebt ueber dem Chat).

use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, ElementId, IntoElement, ObjectFit, ParentElement as _, RenderImage,
    SharedString, Styled as _, StyledImage as _, Window, div, img, prelude::FluentBuilder as _, px,
};

use rust_i18n::t;

use super::ClientView;
use super::layout;
use super::typography::Typography as _;
use super::user_avatar::{self, user_avatar};
use crate::client::ScreenStream;
use crate::screen::DecodedPicture;

const STAGE_BAR_H: f32 = 44.0;
const LOBBY_MAX_W: f32 = 460.0;
const LOBBY_CARD_H: f32 = 64.0;
const STREAM_DOT: f32 = 7.0;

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

/// Ein Knopf je geteiltem Bildschirm anderer im Kanal (Schnellzugriff im
/// Kanalkopf, solange eine andere App offen ist). Ein Klick wechselt in die
/// Bildschirm-App.
pub(super) fn stream_buttons(
    streams: &[ScreenStream],
    watched: Option<u16>,
    narrow: bool,
    cx: &mut Context<ClientView>,
) -> Option<AnyElement> {
    let remote: Vec<&ScreenStream> = streams.iter().filter(|s| !s.own).collect();
    if remote.is_empty() {
        return None;
    }
    let mut row = h_flex().gap_2();
    for stream in remote {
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
                    v.open_screen(id, window, cx);
                })),
        );
    }
    Some(row.into_any_element())
}

/// Die volle Bildschirm-App: laeuft ein gewaehlter Stream, nimmt die Buehne
/// die ganze Flaeche ein; sonst eine Auswahl der aktiven Streams oder ein
/// ruhiger Leerzustand.
pub(super) fn render(
    streams: &[ScreenStream],
    watched: Option<u16>,
    image: Option<Arc<RenderImage>>,
    narrow: bool,
    cx: &mut Context<ClientView>,
) -> AnyElement {
    let remote: Vec<&ScreenStream> = streams.iter().filter(|s| !s.own).collect();
    if let Some(current) = watched.and_then(|id| remote.iter().copied().find(|s| s.id == id)) {
        return stage(current, &remote, image, narrow, cx);
    }
    if !remote.is_empty() {
        return lobby(&remote, narrow, cx);
    }
    empty(cx)
}

/// Die Buehne ueber den gesamten Inhaltsbereich.
fn stage(
    current: &ScreenStream,
    all: &[&ScreenStream],
    image: Option<Arc<RenderImage>>,
    narrow: bool,
    cx: &mut Context<ClientView>,
) -> AnyElement {
    let inset = super::app_inset(narrow);
    let bar = stage_bar(current, all, narrow, cx);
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
            .note(cx)
            .child(Spinner::new())
            .child(t!("ui_screen.waiting"))
            .into_any_element(),
    };
    v_flex()
        .flex_1()
        .min_h_0()
        .size_full()
        .bg(cx.theme().background)
        .child(bar)
        .child(
            div().flex_1().min_h_0().p(inset).child(
                div()
                    .size_full()
                    .relative()
                    .rounded_lg()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().secondary)
                    .overflow_hidden()
                    .child(picture),
            ),
        )
        .into_any_element()
}

/// Kopfleiste der Buehne: Live-Punkt, Name, optionaler Stream-Wechsler und
/// Knopf zum Beenden.
fn stage_bar(
    current: &ScreenStream,
    all: &[&ScreenStream],
    narrow: bool,
    cx: &mut Context<ClientView>,
) -> AnyElement {
    let mut bar = h_flex()
        .h(px(STAGE_BAR_H))
        .flex_none()
        .px(super::app_inset(narrow))
        .gap_2()
        .border_b_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().background)
        .child(
            div()
                .size(px(STREAM_DOT))
                .flex_none()
                .rounded_full()
                .bg(cx.theme().success),
        )
        .child(
            Icon::new(IconName::Monitor)
                .small()
                .text_color(cx.theme().muted_foreground),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_sm()
                .strong()
                .child(t!("ui_screen.screen_of", owner = current.owner)),
        );
    if all.len() > 1 {
        let mut switcher = h_flex().gap_1();
        for stream in all {
            let id = stream.id;
            let active = id == current.id;
            switcher = switcher.child(
                Button::new(ElementId::Name(SharedString::from(format!(
                    "stage-pick-{id}"
                ))))
                .small()
                .when(active, ButtonVariants::primary)
                .when(!active, ButtonVariants::ghost)
                .label(stream.owner.clone())
                .on_click(cx.listener(move |v, _, window, cx| {
                    v.client.watch_screen(Some(id));
                    v.after_change(window, cx);
                })),
            );
        }
        bar = bar.child(switcher);
    }
    let stop = Button::new("stage-close")
        .outline()
        .small()
        .icon(IconName::X)
        .tooltip(t!("ui_screen.stop_watching"))
        .on_click(cx.listener(|v, _, window, cx| {
            v.client.watch_screen(None);
            v.after_change(window, cx);
        }));
    let stop = if narrow {
        stop
    } else {
        stop.label(t!("ui_screen.stop_watching"))
    };
    bar.child(stop).into_any_element()
}

/// Auswahl aller laufenden Streams im Kanal, wenn noch keiner geschaut wird.
fn lobby(streams: &[&ScreenStream], narrow: bool, cx: &mut Context<ClientView>) -> AnyElement {
    let mut cards = v_flex().gap_2p5().w_full();
    for stream in streams {
        let id = stream.id;
        cards = cards.child(
            h_flex()
                .h(px(LOBBY_CARD_H))
                .px_4()
                .gap_3()
                .rounded_lg()
                .border_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().background)
                .child(user_avatar(&stream.owner, user_avatar::SMALL, cx))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(div().strong().truncate().child(stream.owner.clone()))
                        .child(
                            div()
                                .meta(cx)
                                .truncate()
                                .child(t!("ui_screen.screen_of", owner = stream.owner)),
                        ),
                )
                .child(
                    Button::new(ElementId::Name(SharedString::from(format!(
                        "lobby-watch-{id}"
                    ))))
                    .primary()
                    .icon(IconName::MonitorPlay)
                    .label(t!("ui_screen.watch_action"))
                    .on_click(cx.listener(move |v, _, window, cx| {
                        v.client.watch_screen(Some(id));
                        v.after_change(window, cx);
                    })),
                ),
        );
    }
    div()
        .flex_1()
        .min_h_0()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .px(super::app_inset(narrow))
        .child(
            v_flex()
                .w_full()
                .max_w(px(LOBBY_MAX_W))
                .gap_3()
                .child(div().section(cx).child(t!("ui_screen.lobby_title")))
                .child(cards),
        )
        .into_any_element()
}

/// Ruhiger Leerzustand, solange niemand im Kanal einen Bildschirm teilt.
fn empty(cx: &Context<ClientView>) -> AnyElement {
    v_flex()
        .flex_1()
        .min_h_0()
        .size_full()
        .p_6()
        .gap_1()
        .items_center()
        .justify_center()
        .child(layout::empty_badge(IconName::Monitor, cx))
        .child(div().strong().child(t!("ui_screen.empty_title")))
        .child(
            div()
                .max_w(px(LOBBY_MAX_W))
                .text_center()
                .note(cx)
                .child(t!("ui_screen.empty_hint")),
        )
        .into_any_element()
}
