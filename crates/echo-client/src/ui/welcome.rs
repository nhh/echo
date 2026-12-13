//! Der rechte Bereich ohne Verbindung (die Begruessung mit den Favoriten)
//! und mit Verbindung der Kopf des Kanals mit den Leuten darin.

use echo_core::{ServerSnapshot, clients_in, path_to};
use echo_storage::Favorite;
use gpui_kit::assets::IconName;
use gpui_kit::component::avatar::Avatar;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt as _};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, ElementId, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _,
    px,
};

use super::ClientView;

const WELCOME_W: f32 = 520.0;
const CARD_H: f32 = 64.0;
const MAX_CARDS: usize = 5;
const CHANNEL_HEADER_H: f32 = 64.0;
/// So viele Leute stehen als Kreise im Kopf, der Rest als Zahl.
const STACK_MAX: usize = 4;

pub(super) fn render(favorites: &[Favorite], cx: &mut Context<ClientView>) -> impl IntoElement {
    let mut cards = v_flex().gap_2().w_full();
    for f in favorites.iter().take(MAX_CARDS) {
        let target = f.clone();
        cards = cards.child(
            h_flex()
                .id(ElementId::Name(SharedString::from(format!(
                    "fav-{}",
                    f.address
                ))))
                .h(px(CARD_H))
                .px_4()
                .gap_3()
                .rounded_lg()
                .border_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().background)
                .hover(|d| d.bg(cx.theme().secondary))
                .cursor_pointer()
                .on_click(cx.listener(move |v, _, window, cx| {
                    v.client.connect(&target);
                    v.after_change(window, cx);
                }))
                .child(Avatar::new().name(f.name.clone()))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(div().font_semibold().truncate().child(f.name.clone()))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .truncate()
                                .child(format!("{} · {}", f.address, f.nickname)),
                        ),
                )
                .child(
                    Icon::new(IconName::ChevronRight)
                        .small()
                        .text_color(cx.theme().muted_foreground),
                ),
        );
    }
    let intro = if favorites.is_empty() {
        "Verbinde dich mit einem Server, um zu sprechen und zu schreiben."
    } else {
        "Wähle einen Favoriten oder verbinde dich mit einem neuen Server."
    };
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .child(
            v_flex()
                .w_full()
                .max_w(px(WELCOME_W))
                .px_4()
                .gap_4()
                .child(
                    div()
                        .text_2xl()
                        .font_semibold()
                        .child("Willkommen bei echo"),
                )
                .child(div().text_color(cx.theme().muted_foreground).child(intro))
                .child(cards)
                .child(
                    Button::new("connect")
                        .primary()
                        .icon(IconName::Plus)
                        .label("Mit Server verbinden …")
                        .on_click(cx.listener(|v, _, window, cx| v.open_connect(window, cx))),
                ),
        )
}

/// `streams` sind die Knoepfe fuer geteilte Bildschirme im Kanal.
pub(super) fn channel_header(
    snapshot: &ServerSnapshot,
    streams: AnyElement,
    actions: Option<AnyElement>,
    narrow: bool,
    cx: &mut Context<ClientView>,
) -> impl IntoElement {
    let channel = snapshot.own_channel();
    let name = channel.map_or_else(String::new, |c| c.display_name().to_owned());
    let path = channel.map_or_else(String::new, |c| {
        path_to(snapshot, c.id)
            .iter()
            .map(|p| p.display_name().to_owned())
            .collect::<Vec<_>>()
            .join(" › ")
    });
    let members = channel.map_or_else(Vec::new, |c| clients_in(&snapshot.clients, c.id));
    let mut stack = h_flex().gap_1();
    for member in members.iter().take(STACK_MAX) {
        stack = stack.child(Avatar::new().name(member.name.clone()).xsmall());
    }
    if members.len() > STACK_MAX {
        stack = stack.child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(format!("+{}", members.len() - STACK_MAX)),
        );
    }
    h_flex()
        .h(px(CHANNEL_HEADER_H))
        .px(super::app_inset(narrow))
        .gap_3()
        .border_b_1()
        .border_color(cx.theme().border)
        .child(Icon::new(IconName::Hash).text_color(cx.theme().muted_foreground))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(div().font_semibold().truncate().child(name))
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .truncate()
                        .child(path),
                ),
        )
        .child(streams)
        // Schmal verdraengen Aktionen den Stapel, damit der Kanalname lesbar bleibt.
        .when(!(narrow && actions.is_some()), |row| row.child(stack))
        .children(actions)
}
