//! Der Serverbaum als Liste: Kanaele mit Pfeil und Belegung, Leute mit
//! Kreis, Sprechring, Zeichen und Schildern. Ein Klick waehlt, ein
//! Doppelklick betritt den Kanal oder oeffnet das private Gespraech.

use std::borrow::Cow;

use echo_core::{
    ChannelInfo, ClientInfo, ServerSnapshot, deep_breadcrumb, parent_deep_root, subtree_has_streams,
};
use echo_protocol::StreamKind;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    AnyElement, AppContext as _, ClickEvent, Context, Div, DragMoveEvent, ElementId, Entity, Hsla,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Render, SharedString,
    Stateful, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};

use rust_i18n::t;

use super::files::DraggedFiles;
use super::layout;
use super::person_card::person_picture;
use super::typography::Typography as _;
use super::user_avatar;
use super::{ClientView, channel_dialog, person_menu};
use crate::channels::{ChannelRights, Zone, rights, zone};
use crate::people::{PersonRights, person_rights};
use crate::tree::{
    Activation, Mark, Row, Selection, SpacerLook, activation, avatar_key, marks, occupancy, pills,
    rows, spacer_look, streams_in,
};

const ROW_H: f32 = 30.0;
const INDENT: f32 = 16.0;
const RING: f32 = 2.0;
/// Hoechstens so viele Avatare stehen gestapelt neben einem Deep Channel;
/// der Rest erscheint dahinter als `+N`.
const DEEP_AVATAR_MAX: usize = 5;
/// Abwesende treten zurueck, bleiben aber erkennbar.
const AWAY_OPACITY: f32 = 0.5;
/// Leichte Hervorhebung der Personen im eigenen Kanal.
const OWN_CHANNEL_OPACITY: f32 = 0.3;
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
            .child(t!("ui_tree.no_server"))
            .into_any_element();
    }
    view.tree.sync(snapshot);
    let all = rows(snapshot, &view.tree);
    let own = snapshot.own_channel().map(|c| c.id);
    let mut list = v_flex()
        .id("tree")
        .size_full()
        .px_2()
        .py_2()
        .gap_0p5()
        // Losgelassen neben einem Kanal: kein Ziel mehr anzeigen.
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|v, _, _, cx| {
                if v.tree.drop.take().is_some() {
                    cx.notify();
                }
            }),
        );
    let dragging = cx.has_active_drag();
    for row in &all {
        list = list.child(render_row(view, row, snapshot, own, dragging, cx));
    }
    let body = list.overflow_y_scrollbar();
    let Some(root_channel) = (view.tree.root != 0)
        .then(|| snapshot.channel(view.tree.root))
        .flatten()
        .filter(|c| c.is_deep)
    else {
        return body.into_any_element();
    };
    v_flex()
        .size_full()
        .child(deep_root_header(root_channel, snapshot, cx))
        .child(div().flex_1().min_h_0().child(body))
        .into_any_element()
}

fn render_row(
    view: &ClientView,
    row: &Row<'_>,
    snapshot: &ServerSnapshot,
    own: Option<u64>,
    dragging: bool,
    cx: &mut Context<ClientView>,
) -> AnyElement {
    let selected = view.tree.selected == Some(row.selection());
    let in_own = matches!(row, Row::Client { client, .. } if own == Some(client.channel));
    let is_deep = matches!(row, Row::DeepChannel { .. });
    let element = match row {
        Row::Channel {
            channel,
            depth,
            clients,
            expandable,
            expanded,
        } => channel_row(
            channel,
            *depth,
            *clients,
            *expandable,
            *expanded,
            streams_in(snapshot, channel.id),
            cx,
        ),
        Row::DeepChannel {
            channel,
            depth,
            members,
        } => deep_channel_row(
            channel,
            *depth,
            members,
            subtree_has_streams(snapshot, channel.id),
            cx,
        ),
        Row::Client { client, depth } => {
            let talking = view.client.talking(client.id, snapshot);
            let locally_muted = view.client.is_client_muted_locally(client);
            client_row(client, snapshot, *depth, talking, locally_muted, cx)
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
        .when(in_own && !selected, |d| {
            d.bg(cx.theme().accent.opacity(OWN_CHANNEL_OPACITY))
        })
        .when(selected, |d| d.bg(cx.theme().list_active))
        .hover(|d| d.bg(cx.theme().list_hover))
        .on_click(cx.listener(move |v, ev: &ClickEvent, window, cx| {
            v.tree.selected = Some(selection);
            if ev.click_count() >= DOUBLE_CLICK {
                match action {
                    Some(Activation::Join(channel)) => {
                        v.client.join(channel);
                        // Wer schon im Deep Channel sitzt und ueber "Zurueck"
                        // herausgesehen hat, oeffnet die Perspektive sofort wieder.
                        if is_deep
                            && v.client
                                .snapshot()
                                .own_channel()
                                .is_some_and(|c| c.id == channel)
                        {
                            v.tree.enter_deep(channel);
                        }
                    }
                    Some(Activation::OpenChat(client)) => v.client.open_private(client),
                    None => {}
                }
                v.after_change(window, cx);
            }
            cx.notify();
        }))
        .child(element);
    let line = match (dragging, view.tree.drop) {
        (true, Some((target, zone))) if row.selection() == Selection::Channel(target) => {
            drop_hint(line, zone, cx)
        }
        _ => line,
    };
    with_menu(line, row, snapshot, cx)
}

/// Das Menue eines Kanals wie im C#-Client, nur mit dem, was der eigene
/// Nutzer darf (`channels::rights`); der Server prueft es noch einmal.
fn channel_menu(
    menu: PopupMenu,
    channel: &ChannelInfo,
    rights: ChannelRights,
    owner: &Entity<ClientView>,
) -> PopupMenu {
    let id = channel.id;
    let act = |label: Cow<'static, str>, icon: IconName, run: fn(&mut ClientView, u64)| {
        let owner = owner.clone();
        PopupMenuItem::new(label)
            .icon(icon)
            .on_click(move |_, window, cx| {
                owner.update(cx, |v, cx| {
                    run(v, id);
                    v.after_change(window, cx);
                });
            })
    };
    let mut menu = menu.item(act(t!("ui_tree.join"), IconName::LogIn, |v, id| {
        v.client.join(id);
    }));
    if rights.edit || rights.create {
        menu = menu.separator();
    }
    if rights.edit {
        let (edit, info, may_deep) = (owner.clone(), channel.clone(), rights.set_deep);
        menu = menu.item(
            PopupMenuItem::new(t!("ui_tree.edit"))
                .icon(IconName::Pencil)
                .on_click(move |_, window, cx| {
                    channel_dialog::open_edit(edit.clone(), &info, may_deep, window, cx);
                }),
        );
    }
    if rights.create {
        let create = owner.clone();
        menu = menu.item(
            PopupMenuItem::new(t!("ui_tree.create_sub"))
                .icon(IconName::Plus)
                .on_click(move |_, window, cx| {
                    channel_dialog::open_create(create.clone(), id, rights, window, cx);
                }),
        );
    }
    if rights.delete {
        let (delete, name) = (owner.clone(), channel.display_name().to_owned());
        menu = menu.separator().item(
            PopupMenuItem::new(t!("ui_tree.delete"))
                .icon(IconName::Trash)
                .danger()
                .on_click(move |_, window, cx| {
                    channel_dialog::open_delete(delete.clone(), id, name.clone(), window, cx);
                }),
        );
    }
    menu
}

/// Haengt das passende Kontextmenue an eine Zeile: Kanaele lassen sich
/// ausserdem ziehen, Personen nur, wenn man mit ihnen etwas darf.
fn with_menu(
    line: Stateful<Div>,
    row: &Row<'_>,
    snapshot: &ServerSnapshot,
    cx: &mut Context<ClientView>,
) -> AnyElement {
    let owner = cx.entity();
    match row {
        Row::Channel { channel, .. } | Row::DeepChannel { channel, .. } if !channel.is_spacer() => {
            let (info, rights) = ((*channel).clone(), rights(snapshot, channel));
            draggable(line, channel, rights, cx)
                .context_menu(move |menu, _, _| channel_menu(menu, &info, rights, &owner))
                .into_any_element()
        }
        Row::Client { client, .. } => {
            let rights = person_rights(snapshot, client);
            // Sich selbst zieht jeder (= Kanal betreten), andere nur mit Recht.
            let line = if client.is_self || rights.move_to {
                line.on_drag(DraggedPerson::of(client), |d, _, _, cx| {
                    cx.new(|_| d.clone())
                })
            } else {
                line
            };
            if rights == PersonRights::default() {
                return line.into_any_element();
            }
            let info = (*client).clone();
            line.context_menu(move |menu, window, cx| {
                person_menu::build(menu, &info, &rights, &owner, window, cx)
            })
            .into_any_element()
        }
        Row::Channel { .. } | Row::DeepChannel { .. } => line.into_any_element(),
    }
}

/// Was beim Ziehen am Zeiger haengt.
#[derive(Debug, Clone)]
struct DraggedChannel {
    id: u64,
    name: SharedString,
}

impl Render for DraggedChannel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        super::drag::drag_chip(IconName::Hash, self.name.clone(), cx)
    }
}

/// Eine gezogene Person (echo-341); faellt sie auf eine Kanalzeile, wird sie
/// dorthin verschoben.
#[derive(Debug, Clone)]
struct DraggedPerson {
    id: u16,
    name: SharedString,
}

impl DraggedPerson {
    fn of(client: &ClientInfo) -> Self {
        Self {
            id: client.id,
            name: SharedString::from(client.name.clone()),
        }
    }
}

impl Render for DraggedPerson {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        super::drag::drag_chip(IconName::User, self.name.clone(), cx)
    }
}

/// Jede Kanalzeile nimmt gezogene Kanaele und Personen an; ziehen laesst sich nur, was
/// der Nutzer aendern darf.
fn draggable(
    line: Stateful<Div>,
    channel: &ChannelInfo,
    rights: ChannelRights,
    cx: &mut Context<ClientView>,
) -> Stateful<Div> {
    let id = channel.id;
    let line = line
        .on_drag_move::<DraggedChannel>(cx.listener(
            move |v, ev: &DragMoveEvent<DraggedChannel>, _, cx| {
                if !ev.bounds.contains(&ev.event.position) {
                    return;
                }
                let y = f32::from(ev.event.position.y - ev.bounds.top());
                let hint = Some((id, zone(y, f32::from(ev.bounds.size.height))));
                if v.tree.drop != hint {
                    v.tree.drop = hint;
                    cx.notify();
                }
            },
        ))
        .on_drop(cx.listener(move |v, dragged: &DraggedChannel, window, cx| {
            let zone = match v.tree.drop.take() {
                Some((target, zone)) if target == id => zone,
                _ => Zone::Into,
            };
            v.client.drop_channel(dragged.id, id, zone);
            v.after_change(window, cx);
            cx.notify();
        }))
        .drag_over::<DraggedPerson>(|s, _, _, cx| {
            s.bg(cx.theme().primary.opacity(layout::DROP_TARGET_TINT))
        })
        .on_drop(cx.listener(move |v, dragged: &DraggedPerson, window, cx| {
            v.client.move_to(dragged.id, id);
            v.after_change(window, cx);
        }))
        // Eintraege des Dateibereichs ziehen in die Wurzel dieses Kanals.
        .drag_over::<DraggedFiles>(|s, _, _, cx| {
            s.bg(cx.theme().primary.opacity(layout::DROP_TARGET_TINT))
        })
        .on_drop(cx.listener(move |v, dragged: &DraggedFiles, window, cx| {
            v.client.move_files_to_channel(&dragged.ids, id);
            v.after_change(window, cx);
        }));
    if !rights.edit {
        return line;
    }
    let dragged = DraggedChannel {
        id,
        name: SharedString::from(channel.display_name().to_owned()),
    };
    line.on_drag(dragged, |d, _, _, cx| cx.new(|_| d.clone()))
}

/// Zeigt, wohin der gezogene Kanal fiele: Linie davor oder dahinter,
/// hinein als Rahmen.
fn drop_hint(line: Stateful<Div>, zone: Zone, cx: &Context<ClientView>) -> Stateful<Div> {
    let color = cx.theme().primary;
    match zone {
        Zone::Before => line.border_t_2().border_color(color),
        Zone::After => line.border_b_2().border_color(color),
        Zone::Into => line.border_1().border_color(color),
    }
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
            .text_xs()
            .text_color(muted)
            .map(|row| match look {
                SpacerLook::Line => row
                    .px_2()
                    .child(div().flex_1().h(px(1.)).bg(cx.theme().border)),
                SpacerLook::Centered(text) => row.px_2().justify_center().child(text),
                SpacerLook::Left(text) => row
                    .pl(px(indent(depth) + INDENT))
                    .pr_2()
                    .child(div().truncate().child(text)),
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
        .child(div().meta(cx).child(occupancy(channel, clients)))
        .into_any_element()
}

/// Kopfleiste ueber dem Baum, solange ein Deep Channel als Wurzel aktiv ist:
/// Zurueck-Knopf (wechselt nur die Perspektive), Name inkl. Breadcrumb bei
/// Verschachtelung, und `+` fuer neue Unterkanaele.
fn deep_root_header(
    root: &ChannelInfo,
    snapshot: &ServerSnapshot,
    cx: &mut Context<ClientView>,
) -> AnyElement {
    let parent_id = parent_deep_root(snapshot, root.id);
    let parent_name = if parent_id == 0 {
        snapshot.server_name.clone()
    } else {
        snapshot.channel_name(parent_id)
    };
    let crumbs = deep_breadcrumb(snapshot, root.id);
    let trail = (crumbs.len() > 1).then(|| {
        let mut names = vec![snapshot.server_name.clone()];
        names.extend(
            crumbs[..crumbs.len() - 1]
                .iter()
                .map(|c| c.display_name().to_owned()),
        );
        names.join(" › ")
    });
    let root_id = root.id;
    let info = root.clone();
    let root_rights = rights(snapshot, root);
    let owner = cx.entity();
    let menu_owner = owner.clone();
    h_flex()
        .id("deep-root-header")
        .flex_none()
        .px_2()
        .py_1p5()
        .gap_1p5()
        .items_center()
        .border_b_1()
        .border_color(cx.theme().sidebar_border)
        .bg(cx.theme().sidebar)
        .child(
            Button::new("deep-back")
                .ghost()
                .xsmall()
                .icon(IconName::ChevronLeft)
                .tooltip(t!("ui_tree.back_to", name = parent_name))
                .on_click(cx.listener(|v, _, _, cx| {
                    let snap = v.client.snapshot();
                    v.tree.leave_deep(&snap);
                    cx.notify();
                })),
        )
        .child(
            v_flex()
                .id("deep-root-title")
                .flex_1()
                .min_w_0()
                .on_click(cx.listener(move |v, ev: &ClickEvent, window, cx| {
                    if ev.click_count() >= DOUBLE_CLICK {
                        v.client.join(root_id);
                        v.after_change(window, cx);
                        cx.notify();
                    }
                }))
                .children(trail.map(|text| div().meta(cx).truncate().child(text)))
                .child(
                    h_flex()
                        .gap_1p5()
                        .items_center()
                        .child(
                            Icon::new(IconName::LayoutGrid)
                                .xsmall()
                                .text_color(cx.theme().primary),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_sm()
                                .font_semibold()
                                .truncate()
                                .child(root.display_name().to_owned()),
                        ),
                ),
        )
        .when(root_rights.create, |row| {
            row.child(
                Button::new("deep-create-sub")
                    .ghost()
                    .xsmall()
                    .icon(IconName::Plus)
                    .tooltip(t!("ui_tree.create_sub"))
                    .on_click(move |_, window, cx| {
                        channel_dialog::open_create(
                            owner.clone(),
                            root_id,
                            root_rights,
                            window,
                            cx,
                        );
                    }),
            )
        })
        .context_menu(move |menu, _, _| channel_menu(menu, &info, root_rights, &menu_owner))
        .into_any_element()
}

/// Ein Deep Channel in der uebergeordneten Ansicht: statt Unterkanaelen stehen
/// alle Mitglieder seines Teilbaums horizontal gestapelt neben dem Namen.
fn deep_channel_row(
    channel: &ChannelInfo,
    depth: usize,
    members: &[&ClientInfo],
    streaming: bool,
    cx: &Context<ClientView>,
) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    h_flex()
        .h_full()
        .pl(px(indent(depth)))
        .pr_2()
        .gap_1()
        .items_center()
        .child(div().w(px(INDENT)))
        .child(
            Icon::new(IconName::LayoutGrid)
                .xsmall()
                .text_color(cx.theme().primary),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_sm()
                .font_medium()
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
        .when(!members.is_empty(), |row| {
            row.child(deep_avatar_stack(members, cx))
        })
        .child(Icon::new(IconName::ChevronRight).xsmall().text_color(muted))
        .into_any_element()
}

/// Bis zu `DEEP_AVATAR_MAX` (5) horizontal gestapelte Mitglieder-Avatare und
/// ein Restzaehler (`+N`), wenn mehr Leute im Deep Channel sind.
fn deep_avatar_stack(members: &[&ClientInfo], cx: &Context<ClientView>) -> AnyElement {
    let mut stack = h_flex().flex_none().items_center();
    for (i, member) in members.iter().take(DEEP_AVATAR_MAX).enumerate() {
        stack = stack.child(
            div()
                .when(i > 0, gpui_kit::Styled::ml_neg_1p5)
                .rounded_full()
                .border_2()
                .border_color(cx.theme().sidebar)
                .child(person_picture(
                    format_args!("deep-{}", member.id),
                    (avatar_key(member), &member.name),
                    user_avatar::XSMALL,
                    cx,
                )),
        );
    }
    let extra = members.len().saturating_sub(DEEP_AVATAR_MAX);
    h_flex()
        .flex_none()
        .items_center()
        .gap_1()
        .child(stack)
        .when(extra > 0, |row| {
            row.child(div().meta(cx).child(format!("+{extra}")))
        })
        .into_any_element()
}

fn client_row(
    client: &ClientInfo,
    snapshot: &ServerSnapshot,
    depth: usize,
    talking: bool,
    locally_muted: bool,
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
        .when(client.is_away(), |d| d.opacity(AWAY_OPACITY))
        .child(
            div()
                .rounded_full()
                .border(px(RING))
                .border_color(ring)
                .child(person_picture(
                    format_args!("tree-{}", client.id),
                    (avatar_key(client), &client.name),
                    user_avatar::XSMALL,
                    cx,
                )),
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
    if locally_muted {
        row = row.child(
            Icon::new(IconName::VolumeX)
                .xsmall()
                .text_color(cx.theme().danger),
        );
    }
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
