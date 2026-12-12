//! Die Seitenleiste: oben der Server mit Status und Menue, in der Mitte der
//! Baum, unten die Eigenleiste mit Pegel und den Knoepfen fuer Mikrofon,
//! Ton, Abwesend und Einstellungen.

use echo_core::{ConnectionState, ServerSnapshot};
use gpui_kit::assets::IconName;
use gpui_kit::component::avatar::Avatar;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _, StyledExt as _,
};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, IntoElement, ParentElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};

use super::ClientView;
use crate::channels::{ChannelRights, top_level_rights};
use crate::client::{Me, Presence, ServerInfo};
use crate::dock::Edge;
use crate::people::may_approve;

const HEADER_H: f32 = 64.0;
const METER_H: f32 = 4.0;
const PERCENT: f32 = 100.0;

/// Die Seitenleiste. Mit `narrow` (das schmale Fenster, echo-269) steht
/// zwischen Kopf und Eigenleiste statt des Baums ein Reiter "Kanäle" oder
/// "Chat" mit `narrow` als Inhalt des zweiten.
pub(super) fn render(
    view: &mut ClientView,
    snapshot: &ServerSnapshot,
    narrow: Option<AnyElement>,
    window: &mut Window,
    cx: &mut Context<ClientView>,
) -> AnyElement {
    let info = view.client.server_info(snapshot);
    let me = view.client.me(snapshot);
    // Ohne Verbindung gibt es keinen Baum; dann gleich die Favoriten.
    let connected = view.client.connected();
    let narrow_tabs =
        (narrow.is_some() && connected).then(|| tabs(view.narrow_tab, cx).into_any_element());
    let middle = match narrow {
        Some(main) if view.narrow_tab == NarrowTab::Chat || !connected => main,
        _ => super::tree::render(view, snapshot, window, cx).into_any_element(),
    };
    v_flex()
        .size_full()
        .bg(cx.theme().sidebar)
        .text_color(cx.theme().sidebar_foreground)
        .when(narrow_tabs.is_none(), |col| {
            col.border_r_1().border_color(cx.theme().sidebar_border)
        })
        .child(header(
            &info,
            panel_state(view),
            top_level_rights(snapshot),
            approvals_entry(view, snapshot),
            cx,
        ))
        .children(narrow_tabs)
        .child(div().flex_1().min_h_0().child(middle))
        .child(self_bar(&me, view.client.sharing(), cx))
        .into_any_element()
}

/// Was im schmalen Fenster zwischen Kopf und Eigenleiste steht.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum NarrowTab {
    #[default]
    Channels,
    Chat,
}

fn tabs(active: NarrowTab, cx: &mut Context<ClientView>) -> impl IntoElement {
    TabBar::new("narrow")
        .underline()
        .px_3()
        .selected_index(usize::from(active == NarrowTab::Chat))
        .on_click(cx.listener(|this, index: &usize, _, cx| {
            this.narrow_tab = if *index == 0 {
                NarrowTab::Channels
            } else {
                NarrowTab::Chat
            };
            cx.notify();
        }))
        .child(Tab::new().label("Kanäle"))
        .child(Tab::new().label("Chat"))
}

/// Was der Kopf vom Andocken wissen muss.
#[derive(Debug, Clone, Copy)]
struct PanelState {
    /// Andocken geht auf diesem System.
    available: bool,
    /// Das Panel ist aufgeklappt; dann stehen Anheften, Einklappen und
    /// Loesen im Kopf.
    open: bool,
    pinned: bool,
    edge: Edge,
}

fn panel_state(view: &ClientView) -> PanelState {
    PanelState {
        available: view.docking.available(),
        open: view.docking.state.open(),
        pinned: view.docking.state.pinned(),
        edge: view.client.settings().dock_edge,
    }
}

/// Anheften, Einklappen und Loesen, solange das Panel offen ist.
fn panel_buttons(panel: PanelState, cx: &mut Context<ClientView>) -> impl IntoElement {
    let fold = match panel.edge {
        Edge::Right => IconName::PanelRightClose,
        Edge::Left => IconName::PanelLeftClose,
    };
    h_flex()
        .child(
            Button::new("panel-pin")
                .ghost()
                .small()
                .icon(if panel.pinned {
                    IconName::PinOff
                } else {
                    IconName::Pin
                })
                .selected(panel.pinned)
                .tooltip(if panel.pinned {
                    "Nicht mehr anheften"
                } else {
                    "Anheften: bleibt offen"
                })
                .on_click(cx.listener(|this, _, _, cx| this.toggle_pin(cx))),
        )
        .child(
            Button::new("panel-fold")
                .ghost()
                .small()
                .icon(fold)
                .tooltip("Einklappen")
                .on_click(cx.listener(|this, _, _, cx| this.toggle_panel(cx))),
        )
        .child(
            Button::new("panel-undock")
                .ghost()
                .small()
                .icon(IconName::Unplug)
                .tooltip("Leiste lösen")
                .on_click(cx.listener(|this, _, _, cx| this.undock(cx))),
        )
}

/// "Freigaben …" mit der Zahl der Wartenden, nur fuer wer zulassen darf.
fn approvals_entry(view: &ClientView, snapshot: &ServerSnapshot) -> Option<u32> {
    (view.client.connected() && may_approve(snapshot)).then(|| view.client.pending_approvals())
}

fn header(
    info: &ServerInfo,
    panel: PanelState,
    rights: ChannelRights,
    approvals: Option<u32>,
    cx: &mut Context<ClientView>,
) -> impl IntoElement {
    let connected = info.state != ConnectionState::Disconnected;
    let name = if info.name.is_empty() {
        "echo".to_owned()
    } else {
        info.name.clone()
    };
    let view = cx.entity();
    let menu = Button::new("server-menu")
        .ghost()
        .small()
        .icon(IconName::Ellipsis)
        .tooltip("Menü")
        .dropdown_menu(move |menu, _, _| {
            let (connect, settings, disconnect) = (view.clone(), view.clone(), view.clone());
            let (dock, channel, approve) = (view.clone(), view.clone(), view.clone());
            let emojis = view.clone();
            menu.item(
                PopupMenuItem::new("Verbinden …").on_click(move |_, window, cx| {
                    connect.update(cx, |v, cx| v.open_connect(window, cx));
                }),
            )
            .item(
                PopupMenuItem::new("Einstellungen …").on_click(move |_, window, cx| {
                    settings.update(cx, |v, cx| v.open_settings(window, cx));
                }),
            )
            .item(
                PopupMenuItem::new("Leiste am Bildschirmrand …")
                    .disabled(!panel.available)
                    .on_click(move |_, window, cx| {
                        dock.update(cx, |v, cx| v.open_dock(window, cx));
                    }),
            )
            .item(
                PopupMenuItem::new("Kanal anlegen …")
                    .disabled(!connected || !rights.create)
                    .on_click(move |_, window, cx| {
                        super::channel_dialog::open_create(channel.clone(), 0, rights, window, cx);
                    }),
            )
            .when_some(approvals, |menu, pending| {
                let label = if pending == 0 {
                    "Freigaben …".to_owned()
                } else {
                    format!("Freigaben ({pending}) …")
                };
                menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                    approve.update(cx, |v, _| v.client.open_approvals());
                    super::people_dialog::open_approvals(approve.clone(), window, cx);
                }))
                // Wer zulassen darf, ist Admin und pflegt auch die Emojis.
                .item(
                    PopupMenuItem::new("Eigene Emojis …").on_click(move |_, window, cx| {
                        super::emoji_dialog::open(&emojis, window, cx);
                    }),
                )
            })
            .separator()
            .item(PopupMenuItem::new("Trennen").disabled(!connected).on_click(
                move |_, window, cx| {
                    disconnect.update(cx, |v, cx| {
                        v.client.disconnect();
                        v.after_change(window, cx);
                    });
                },
            ))
        });
    h_flex()
        .h(px(HEADER_H))
        .px_3()
        .gap_3()
        .border_b_1()
        .border_color(cx.theme().sidebar_border)
        .child(Avatar::new().name(name.clone()))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(div().font_semibold().truncate().child(name))
                .child(
                    h_flex()
                        .gap_1()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .when(info.state == ConnectionState::Connecting, |row| {
                            row.child(Spinner::new().xsmall())
                        })
                        .child(info.status()),
                ),
        )
        .when(panel.open, |row| row.child(panel_buttons(panel, cx)))
        .child(menu)
}

/// Name, Zustand und Pegel in der Eigenleiste.
fn identity(me: &Me, cx: &mut Context<ClientView>) -> impl IntoElement {
    let presence = match me.presence {
        Presence::Offline => "Nicht verbunden",
        Presence::Online => me.mode,
        Presence::Away => "Abwesend",
    };
    let meter_color = if me.transmitting {
        cx.theme().success
    } else {
        cx.theme().muted_foreground
    };
    v_flex()
        .flex_1()
        .min_w_0()
        .gap_1()
        .child(div().font_semibold().truncate().child(me.name.clone()))
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .truncate()
                .child(presence),
        )
        .when(me.presence != Presence::Offline, |col| {
            col.child(
                div().w_full().h(px(METER_H)).child(
                    Progress::new("level")
                        .value(me.level * PERCENT)
                        .color(meter_color),
                ),
            )
        })
}

fn self_bar(me: &Me, sharing: bool, cx: &mut Context<ClientView>) -> impl IntoElement {
    // Zwei Zeilen: wer man ist, darunter die Knoepfe mit Luft. In einer
    // Zeile wurden Name und Sendemodus bei schmaler Seitenleiste abgeschnitten.
    let tools = h_flex()
        .justify_between()
        .child(
            Button::new("mic")
                .ghost()
                .small()
                .icon(if me.mic_muted {
                    IconName::MicOff
                } else {
                    IconName::Mic
                })
                .selected(me.mic_muted)
                .tooltip(if me.mic_muted {
                    "Mikrofon an"
                } else {
                    "Mikrofon aus"
                })
                .on_click(cx.listener(|v, _, window, cx| {
                    v.client.toggle_mic();
                    v.after_change(window, cx);
                })),
        )
        .child(
            Button::new("speaker")
                .ghost()
                .small()
                .icon(if me.speaker_muted {
                    IconName::HeadphoneOff
                } else {
                    IconName::Headphones
                })
                .selected(me.speaker_muted)
                .tooltip(if me.speaker_muted {
                    "Ton an"
                } else {
                    "Ton aus"
                })
                .on_click(cx.listener(|v, _, window, cx| {
                    v.client.toggle_speaker();
                    v.after_change(window, cx);
                })),
        )
        .child(super::screen::share_button(
            sharing,
            me.presence != Presence::Offline,
            cx,
        ))
        .child(
            Button::new("away")
                .ghost()
                .small()
                .icon(IconName::Moon)
                .selected(me.presence == Presence::Away)
                .disabled(me.presence == Presence::Offline)
                .tooltip("Abwesend")
                .on_click(cx.listener(|v, _, window, cx| {
                    v.client.toggle_away();
                    v.after_change(window, cx);
                })),
        )
        .child(
            Button::new("settings")
                .ghost()
                .small()
                .icon(IconName::Settings)
                .tooltip("Einstellungen")
                .on_click(cx.listener(|v, _, window, cx| v.open_settings(window, cx))),
        );
    v_flex()
        .px_3()
        .pt_3()
        .pb_2()
        .gap_3()
        .border_t_1()
        .border_color(cx.theme().sidebar_border)
        .child(
            h_flex()
                .gap_2()
                .child(Avatar::new().name(me.name.clone()).small())
                .child(identity(me, cx)),
        )
        .child(tools)
}
