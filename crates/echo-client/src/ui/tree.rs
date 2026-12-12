//! Der Serverbaum als Liste: Kanaele mit Pfeil und Belegung, Leute mit
//! Kreis, Sprechring, Zeichen und Schildern. Ein Klick waehlt, ein
//! Doppelklick betritt den Kanal oder oeffnet das private Gespraech.

use echo_core::{ChannelInfo, ClientInfo, ServerSnapshot};
use echo_protocol::StreamKind;
use gpui_kit::assets::IconName;
use gpui_kit::component::avatar::Avatar;
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    AnyElement, ClickEvent, Context, ElementId, Entity, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};

use super::{ClientView, channel_dialog};
use crate::tree::{
    Activation, Mark, Row, Selection, SpacerLook, activation, marks, occupancy, pills, rows,
    spacer_look, streams_in,
};

const ROW_H: f32 = 28.0;
const INDENT: f32 = 16.0;
const RING: f32 = 2.0;
/// Abwesende treten zurueck, bleiben aber erkennbar.
const AWAY_OPACITY: f32 = 0.5;
const DOUBLE_CLICK: usize = 2;

pub(super) fn render(
    view: &mut ClientView,
    snapshot: &ServerSnapshot,
    _window: &mut Window,
    cx: &mut Context<ClientView>,
) -> AnyElement {
    if snapshot.channels.is_empty() {
        return div()
            .p_4()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child("Wähle rechts einen Server, um seine Kanäle zu sehen.")
            .into_any_element();
    }
    let all = rows(snapshot, &view.tree);
    let own = snapshot.own_channel().map(|c| c.id);
    let mut list = v_flex().id("tree").size_full().p_1();
    for row in &all {
        let selected = view.tree.selected == Some(row.selection());
        let element = match *row {
            Row::Channel {
                channel,
                depth,
                clients,
                expandable,
                expanded,
            } => channel_row(
                channel,
                depth,
                clients,
                expandable,
                expanded,
                streams_in(snapshot, channel.id),
                cx,
            ),
            Row::Client { client, depth } => {
                let talking = view.client.talking(client.id, snapshot);
                client_row(
                    client,
                    snapshot,
                    depth,
                    talking,
                    own == Some(client.channel),
                    cx,
                )
            }
        };
        let id = match row.selection() {
            Selection::Channel(c) => ElementId::Name(SharedString::from(format!("ch-{c}"))),
            Selection::Client(c) => ElementId::Name(SharedString::from(format!("cl-{c}"))),
        };
        let action = activation(row);
        let selection = row.selection();
        let line = div()
            .id(id)
            .h(px(ROW_H))
            .rounded_md()
            .when(selected, |d| d.bg(cx.theme().list_active))
            .hover(|d| d.bg(cx.theme().list_hover))
            .on_click(cx.listener(move |v, ev: &ClickEvent, window, cx| {
                v.tree.selected = Some(selection);
                if ev.click_count() >= DOUBLE_CLICK {
                    match action {
                        Some(Activation::Join(channel)) => v.client.join(channel),
                        Some(Activation::OpenChat(client)) => v.client.open_private(client),
                        None => {}
                    }
                    v.after_change(window, cx);
                }
                cx.notify();
            }))
            .child(element);
        let line = match *row {
            Row::Channel { channel, .. } if !channel.is_spacer() => {
                let (info, owner) = (channel.clone(), cx.entity());
                line.context_menu(move |menu, _, _| channel_menu(menu, &info, &owner))
                    .into_any_element()
            }
            _ => line.into_any_element(),
        };
        list = list.child(line);
    }
    list.overflow_y_scrollbar().into_any_element()
}

/// Das Menue eines Kanals wie im C#-Client; was der Nutzer nicht darf,
/// lehnt der Server mit Grund ab.
fn channel_menu(menu: PopupMenu, channel: &ChannelInfo, owner: &Entity<ClientView>) -> PopupMenu {
    let (join, edit, create, delete) = (owner.clone(), owner.clone(), owner.clone(), owner.clone());
    let (id, info, name) = (
        channel.id,
        channel.clone(),
        channel.display_name().to_owned(),
    );
    menu.item(
        PopupMenuItem::new("Kanal beitreten")
            .icon(IconName::LogIn)
            .on_click(move |_, window, cx| {
                join.update(cx, |v, cx| {
                    v.client.join(id);
                    v.after_change(window, cx);
                });
            }),
    )
    .separator()
    .item(
        PopupMenuItem::new("Kanal bearbeiten …")
            .icon(IconName::Pencil)
            .on_click(move |_, window, cx| {
                channel_dialog::open_edit(edit.clone(), &info, window, cx);
            }),
    )
    .item(
        PopupMenuItem::new("Unterkanal anlegen …")
            .icon(IconName::Plus)
            .on_click(move |_, window, cx| {
                let may = create.read(cx).client.may_create_permanent();
                channel_dialog::open_create(create.clone(), id, may, window, cx);
            }),
    )
    .item(
        PopupMenuItem::new("Kanal löschen")
            .icon(IconName::Trash)
            .danger()
            .disabled(channel.is_default)
            .on_click(move |_, window, cx| {
                channel_dialog::open_delete(delete.clone(), id, name.clone(), window, cx);
            }),
    )
}

fn indent(depth: usize) -> f32 {
    #[allow(clippy::cast_precision_loss)] // Tiefe bleibt einstellig.
    let depth = depth as f32;
    depth * INDENT
}

fn channel_row(
    channel: &ChannelInfo,
    depth: usize,
    clients: usize,
    expandable: bool,
    expanded: bool,
    streaming: bool,
    cx: &mut Context<ClientView>,
) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    if channel.is_spacer() {
        let look = spacer_look(channel);
        return h_flex()
            .h_full()
            .pl(px(indent(depth) + INDENT))
            .pr_2()
            .text_xs()
            .text_color(muted)
            .map(|row| match look {
                SpacerLook::Line => row.child(div().flex_1().h(px(1.)).bg(cx.theme().border)),
                SpacerLook::Centered(text) => row.justify_center().child(text),
                SpacerLook::Left(text) => row.child(div().truncate().child(text)),
            })
            .into_any_element();
    }
    let id = channel.id;
    let chevron = if expanded {
        IconName::ChevronDown
    } else {
        IconName::ChevronRight
    };
    h_flex()
        .h_full()
        .pl(px(indent(depth)))
        .pr_2()
        .gap_1()
        .child(
            div()
                .id(ElementId::Name(SharedString::from(format!("fold-{id}"))))
                .w(px(INDENT))
                .when(expandable, |d| {
                    d.child(Icon::new(chevron).xsmall().text_color(muted))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.tree.toggle(id);
                            cx.stop_propagation();
                            cx.notify();
                        }))
                }),
        )
        .child(Icon::new(IconName::Hash).xsmall().text_color(muted))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_sm()
                .child(channel.display_name().to_owned()),
        )
        .when(streaming, |row| {
            row.child(
                Icon::new(IconName::Music)
                    .xsmall()
                    .text_color(cx.theme().success),
            )
        })
        .when(channel.has_password, |row| {
            row.child(Icon::new(IconName::Lock).xsmall().text_color(muted))
        })
        .child(
            div()
                .text_xs()
                .text_color(muted)
                .child(occupancy(channel, clients)),
        )
        .into_any_element()
}

fn client_row(
    client: &ClientInfo,
    snapshot: &ServerSnapshot,
    depth: usize,
    talking: bool,
    in_own_channel: bool,
    cx: &mut Context<ClientView>,
) -> AnyElement {
    let ring = if talking {
        cx.theme().success
    } else {
        gpui_kit::transparent_black()
    };
    let mut row = h_flex()
        .h_full()
        .pl(px(indent(depth) + INDENT))
        .pr_2()
        .gap_2()
        .when(in_own_channel, |d| d.bg(cx.theme().accent.opacity(0.3)))
        .when(client.is_away(), |d| d.opacity(AWAY_OPACITY))
        .child(
            div()
                .rounded_full()
                .border(px(RING))
                .border_color(ring)
                .child(Avatar::new().name(client.name.clone()).xsmall()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_sm()
                .when(client.is_self, StyledExt::font_semibold)
                .child(client.name.clone()),
        );
    for mark in marks(client, snapshot) {
        let (icon, color) = mark_look(mark, cx);
        row = row.child(Icon::new(icon).xsmall().text_color(color));
    }
    for pill in pills(client) {
        row = row.child(Tag::secondary().xsmall().child(pill));
    }
    row.into_any_element()
}

/// Rot ist nur das stumme Mikro: es ist das Einzige, was man im Gespraech
/// sofort wissen muss.
fn mark_look(mark: Mark, cx: &Context<ClientView>) -> (IconName, Hsla) {
    let t = cx.theme();
    match mark {
        Mark::Owner => (IconName::Crown, t.warning),
        Mark::Stream(StreamKind::Radio) => (IconName::Music, t.success),
        Mark::Stream(StreamKind::Kino) => (IconName::Film, t.success),
        Mark::Stream(StreamKind::Screen) => (IconName::Monitor, t.success),
        Mark::MicMuted => (IconName::MicOff, t.danger),
        Mark::SpeakerMuted => (IconName::HeadphoneOff, t.muted_foreground),
        Mark::Away => (IconName::Moon, t.muted_foreground),
    }
}
