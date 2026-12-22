//! Der rechte Bereich ohne Verbindung (die Begruessung mit den Favoriten)
//! und mit Verbindung der Kopf des Kanals mit den Leuten darin.

use echo_core::{ServerSnapshot, clients_in, path_to};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, ElementId, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _,
    px,
};
use rust_i18n::t;

use super::ClientView;
use super::layout;
use super::person_card::person_picture;
use super::server_picture::{self, server_picture};
use super::typography::Typography as _;
use super::user_avatar;
use crate::app_status::VERSION;
use crate::client::Client;
use crate::tree::avatar_key;

const WELCOME_W: f32 = 520.0;
const CARD_H: f32 = 64.0;
const CTA_H: f32 = 40.0;
const MAX_CARDS: usize = 5;
/// So viele Leute stehen als Kreise im Kopf, der Rest als Zahl.
const STACK_MAX: usize = 4;

/// `status` sagt, dass gerade verbunden wird, und ist sonst leer.
pub(super) fn render(
    client: &Client,
    status: String,
    cx: &mut Context<ClientView>,
) -> impl IntoElement {
    let favorites = client.favorites();
    let mut cards = v_flex().gap_2p5().w_full();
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
                .child(server_picture(
                    &f.name,
                    client.last_server_picture(&f.address),
                    server_picture::SIZE,
                ))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(div().strong().truncate().child(f.name.clone()))
                        .child(
                            div()
                                .meta(cx)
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
        t!("welcome.intro_empty")
    } else {
        t!("welcome.intro_favorites")
    };
    div()
        .id("welcome")
        .size_full()
        .overflow_y_scroll()
        .flex()
        .items_center()
        .justify_center()
        .child(
            v_flex()
                .w_full()
                .max_w(px(WELCOME_W))
                .px_4()
                .py_6()
                .gap_4()
                .child(div().headline().child(t!("welcome.title")))
                .child(div().text_color(cx.theme().muted_foreground).child(intro))
                .child(cards)
                .child(
                    Button::new("connect")
                        .primary()
                        .h(px(CTA_H))
                        .icon(IconName::Plus)
                        .label(t!("welcome.connect"))
                        .on_click(cx.listener(|v, _, window, cx| v.open_connect(window, cx))),
                )
                // Ohne Verbindung gibt es keine Command-Bar; Geraete stellt man
                // aber oft schon vor dem ersten Verbinden ein (echo-348).
                .child(
                    Button::new("welcome-settings")
                        .ghost()
                        .icon(IconName::Settings)
                        .label(t!("ui_sidebar.settings"))
                        .on_click(cx.listener(|v, _, window, cx| v.open_settings(window, cx))),
                )
                .child(
                    h_flex()
                        .justify_between()
                        .meta(cx)
                        .child(status)
                        .child(format!("echo {VERSION}")),
                ),
        )
}

/// `streams` sind die Knoepfe fuer geteilte Bildschirme im Kanal.
pub(super) fn channel_header(
    snapshot: &ServerSnapshot,
    streams: Option<AnyElement>,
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
    let show_presence = !(members.is_empty() || narrow && (actions.is_some() || streams.is_some()));
    let has_context = streams.is_some() || show_presence;
    let presence = show_presence.then(|| member_pill(&members, cx));
    layout::header_bar(narrow)
        .px(super::app_inset(narrow))
        .child(Icon::new(IconName::Hash).text_color(cx.theme().muted_foreground))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(div().strong().truncate().child(name))
                .child(div().meta(cx).truncate().child(path)),
        )
        .children(streams)
        .children(presence)
        .when(has_context && actions.is_some(), |row| {
            row.child(layout::header_divider(cx))
        })
        .children(actions)
}

/// Ueberlappende Nutzerkreise und Anzahl als kompakte Pille im Kanalkopf.
fn member_pill(members: &[&echo_core::ClientInfo], cx: &Context<ClientView>) -> AnyElement {
    let mut stack = h_flex().items_center();
    for (i, member) in members.iter().take(STACK_MAX).enumerate() {
        stack = stack.child(
            div()
                .when(i > 0, gpui_kit::Styled::ml_neg_1p5)
                .rounded_full()
                .border_2()
                .border_color(cx.theme().muted)
                .child(person_picture(
                    format_args!("header-{}", member.id),
                    (avatar_key(member), &member.name),
                    user_avatar::XSMALL,
                    cx,
                )),
        );
    }
    h_flex()
        .flex_none()
        .px_2()
        .py_1()
        .gap_1p5()
        .rounded_full()
        .bg(cx.theme().muted)
        .child(stack)
        .child(div().meta(cx).child(members.len().to_string()))
        .into_any_element()
}
