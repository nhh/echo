//! Uebersicht aller Streams im Kanal (echo-172): Filme und geteilte
//! Bildschirme als Karten nebeneinander; ein Klick bringt den Stream auf die
//! Buehne. Zeichnet nur; was laeuft, sagt der Client.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, Div, ElementId, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div,
    prelude::FluentBuilder as _, px, rgb,
};
use rust_i18n::t;

use super::ClientView;
use super::cinema::{self, THEATER_BG, format_clock};
use super::person_card::person_picture;
use super::typography::Typography as _;
use super::user_avatar;
use super::{layout, radio_dialog, screen};
use crate::client::{StreamSource, VideoStream};

/// Karten im Seitenverhaeltnis 16:9; im schmalen Fenster ueber die volle
/// Breite, darum ist dort nur die Hoehe fest.
const CARD_W: f32 = 288.0;
const THUMB_H: f32 = 162.0;
const THUMB_NARROW_H: f32 = 196.0;
const THUMB_ICON: f32 = 44.0;
const THUMB_ICON_OPACITY: f32 = 0.35;
const PLAY_BADGE: f32 = 52.0;
const BADGE_BG: u32 = 0x0000_00cc;
const ON_VIDEO: u32 = 0x00ff_ffff;
const CARD_GROUP: &str = "stream-card";

pub(super) fn source_icon(source: StreamSource) -> IconName {
    match source {
        StreamSource::Movie => IconName::Clapperboard,
        StreamSource::Screen => IconName::Monitor,
        StreamSource::Radio => IconName::Music,
    }
}

/// So heisst der Stream auf Karten und in der Buehne.
pub(super) fn stream_title(stream: &VideoStream) -> String {
    match stream.source {
        StreamSource::Movie | StreamSource::Radio if !stream.title.is_empty() => {
            stream.title.clone()
        }
        StreamSource::Movie => t!("ui_cinema.kind_movie").into_owned(),
        StreamSource::Screen => t!("ui_screen.screen_of", owner = stream.owner).into_owned(),
        StreamSource::Radio => t!("ui_radio.kind").into_owned(),
    }
}

pub(super) fn render(
    view: &ClientView,
    streams: &[VideoStream],
    narrow: bool,
    cx: &mut Context<ClientView>,
) -> AnyElement {
    if streams.is_empty() {
        return empty(cx);
    }
    let mut cards = h_flex().w_full().flex_wrap().items_start().gap_4();
    for stream in streams {
        cards = cards.child(card(view, stream, narrow, cx));
    }
    v_flex()
        .id("stream-gallery")
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scroll()
        .p(super::app_inset(narrow))
        .gap_4()
        .child(
            h_flex()
                .w_full()
                .gap_3()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(div().strong().child(t!("ui_cinema.lobby_heading")))
                        .child(div().meta(cx).child(t!("ui_cinema.lobby_hint"))),
                )
                .child(start_button(cx)),
        )
        .child(cards)
        .into_any_element()
}

fn card(
    view: &ClientView,
    stream: &VideoStream,
    narrow: bool,
    cx: &mut Context<ClientView>,
) -> AnyElement {
    let id = stream.id;
    let owner = if stream.own {
        t!("ui_cinema.own_stream").into_owned()
    } else {
        stream.owner.clone()
    };
    v_flex()
        .id(ElementId::NamedInteger("stream-card".into(), u64::from(id)))
        .group(CARD_GROUP)
        .when(narrow, gpui_kit::Styled::w_full)
        .when(!narrow, |d| d.w(px(CARD_W)))
        .gap_2p5()
        .child(thumbnail(view, stream, narrow, cx))
        .child(
            h_flex()
                .w_full()
                .items_center()
                .gap_2p5()
                .child(person_picture(
                    format_args!("stream-{id}"),
                    (&stream.owner_key, &stream.owner),
                    user_avatar::SMALL,
                    cx,
                ))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .text_sm()
                                .strong()
                                .truncate()
                                .child(stream_title(stream)),
                        )
                        .child(div().meta(cx).truncate().child(owner)),
                )
                .when(stream.own, |row| {
                    let source = stream.source;
                    row.child(
                        Button::new(ElementId::NamedInteger("stream-stop".into(), u64::from(id)))
                            .ghost()
                            .small()
                            .icon(IconName::Square)
                            .tooltip(t!("ui_cinema.stop"))
                            .on_click(cx.listener(move |v, _, window, cx| {
                                cx.stop_propagation();
                                v.cinema_ui.set_fullscreen(false, window, cx);
                                v.close_popout(cx);
                                match source {
                                    StreamSource::Movie => v.client.stop_cinema(),
                                    StreamSource::Screen => v.client.stop_sharing(),
                                    StreamSource::Radio => v.client.stop_radio(),
                                }
                                v.after_change(window, cx);
                            })),
                    )
                })
                .when(!stream.own && stream.source == StreamSource::Radio, |row| {
                    let listening = view.client.is_listening_radio(id);
                    row.child(
                        Button::new(ElementId::NamedInteger(
                            "radio-listen".into(),
                            u64::from(id),
                        ))
                        .ghost()
                        .small()
                        .icon(if listening {
                            IconName::HeadphoneOff
                        } else {
                            IconName::Headphones
                        })
                        .tooltip(if listening {
                            t!("ui_radio.stop_listening")
                        } else {
                            t!("ui_radio.listen")
                        })
                        .on_click(cx.listener(move |v, _, window, cx| {
                            cx.stop_propagation();
                            v.client.toggle_radio_listen(id);
                            v.after_change(window, cx);
                        })),
                    )
                }),
        )
        .cursor_pointer()
        .on_click(cx.listener(move |v, _, window, cx| {
            v.open_stream(id, window, cx);
        }))
        .into_any_element()
}

fn thumbnail(
    view: &ClientView,
    stream: &VideoStream,
    narrow: bool,
    cx: &Context<ClientView>,
) -> AnyElement {
    let state = view.client.cinema_state_of(stream.id);
    let paused = state.as_ref().is_some_and(|s| s.paused);
    let listening_radio = stream.source == StreamSource::Radio
        && !stream.own
        && view.client.is_listening_radio(stream.id);
    let (status, status_color): (_, Hsla) = if paused {
        (t!("ui_cinema.paused_badge"), cx.theme().warning)
    } else if listening_radio {
        (t!("ui_radio.listening_badge"), cx.theme().success)
    } else {
        (t!("ui_cinema.live"), cx.theme().success)
    };
    let corner = state.map_or_else(
        || match stream.source {
            StreamSource::Movie => t!("ui_cinema.kind_movie").into_owned(),
            StreamSource::Screen => t!("ui_cinema.kind_screen").into_owned(),
            StreamSource::Radio => t!("ui_radio.kind").into_owned(),
        },
        |s| {
            format!(
                "{} / {}",
                format_clock(s.position_ms),
                format_clock(s.duration_ms)
            )
        },
    );
    let accent = cx.theme().primary;
    div()
        .relative()
        .w_full()
        .h(px(if narrow { THUMB_NARROW_H } else { THUMB_H }))
        .rounded_lg()
        .overflow_hidden()
        .border_1()
        .border_color(gpui_kit::transparent_black())
        .bg(rgb(THEATER_BG))
        .group_hover(CARD_GROUP, move |s| s.border_color(accent))
        .child(
            centered().opacity(THUMB_ICON_OPACITY).child(
                Icon::new(source_icon(stream.source))
                    .size(px(THUMB_ICON))
                    .text_color(rgb(ON_VIDEO)),
            ),
        )
        .child(play_overlay(cx))
        .child(
            badge().left_2().child(
                h_flex()
                    .gap_1p5()
                    .child(
                        div()
                            .size(px(layout::LIVE_DOT))
                            .rounded_full()
                            .bg(status_color),
                    )
                    .child(status),
            ),
        )
        .child(badge().right_2().child(corner))
        .into_any_element()
}

/// Der Abspielknopf, der erst unter dem Zeiger erscheint.
fn play_overlay(cx: &Context<ClientView>) -> Div {
    centered()
        .invisible()
        .group_hover(CARD_GROUP, gpui_kit::Styled::visible)
        .child(
            div()
                .size(px(PLAY_BADGE))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(cx.theme().primary)
                .text_color(cx.theme().primary_foreground)
                .child(Icon::new(IconName::Play).size(px(layout::APP_ICON))),
        )
}

fn centered() -> Div {
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
}

/// Schild unten auf der Vorschau.
fn badge() -> Div {
    div()
        .absolute()
        .bottom_2()
        .px_1p5()
        .py_0p5()
        .rounded_md()
        .bg(gpui_kit::rgba(BADGE_BG))
        .text_color(rgb(ON_VIDEO))
        .text_xs()
}

/// "Stream starten" mit allen Quellen: Filmdatei, Systemton/Radio, Bildschirme und Fenster.
fn start_button(cx: &mut Context<ClientView>) -> AnyElement {
    let view = cx.entity();
    Button::new("stream-start")
        .primary()
        .icon(IconName::Plus)
        .label(t!("ui_cinema.start_stream"))
        .dropdown_menu(move |menu, _, cx| {
            let film = view.clone();
            let radio_pick = view.clone();
            let sharing_radio = view.read(cx).client.sharing_radio();
            let mut menu = menu.item(
                PopupMenuItem::new(t!("ui_cinema.open_file"))
                    .icon(IconName::Clapperboard)
                    .on_click(move |_, _, cx| film.update(cx, cinema::pick_movie_file)),
            );
            if sharing_radio {
                let radio_stop = view.clone();
                menu = menu.item(
                    PopupMenuItem::new(t!("ui_radio.stop_sharing"))
                        .icon(IconName::Square)
                        .on_click(move |_, window, cx| {
                            radio_stop.update(cx, |v, cx| {
                                v.client.stop_radio();
                                v.after_change(window, cx);
                            });
                        }),
                );
            }
            let menu = menu
                .item(
                    PopupMenuItem::new(t!("ui_radio.share_audio"))
                        .icon(IconName::Music)
                        .on_click(move |_, window, cx| {
                            radio_dialog::open(&radio_pick, window, cx);
                        }),
                )
                .separator();
            screen::source_items(menu, &view, cx)
        })
        .into_any_element()
}

/// Noch streamt niemand im Kanal.
fn empty(cx: &mut Context<ClientView>) -> AnyElement {
    layout::empty_state(
        IconName::Clapperboard,
        t!("ui_cinema.empty_heading"),
        t!("ui_cinema.empty_hint"),
        cx,
    )
    .child(div().mt_1().child(start_button(cx)))
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream(source: StreamSource, title: &str) -> VideoStream {
        VideoStream {
            id: 1,
            owner: "Jaina".into(),
            owner_key: "jaina".into(),
            title: title.into(),
            source,
            own: false,
        }
    }

    #[test]
    fn films_carry_their_title_and_screens_their_owner() {
        assert_eq!(
            stream_title(&stream(StreamSource::Movie, "Interstellar")),
            "Interstellar"
        );
        assert!(!stream_title(&stream(StreamSource::Movie, "")).is_empty());
        assert!(stream_title(&stream(StreamSource::Screen, "Bildschirm")).contains("Jaina"));
    }
}
