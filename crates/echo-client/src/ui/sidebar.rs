//! Die Seitenleiste: oben der Server mit Status und Menue, direkt darunter
//! die Knoepfe fuer Mikrofon, Ton, Abwesend und Einstellungen samt
//! Sprachaktivierungspegel (echo-321), dann der Baum und ganz unten, wer man
//! ist.

use echo_core::{ConnectionState, ServerSnapshot};
use gpui_kit::assets::IconName;
use gpui_kit::component::avatar::Avatar;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _, StyledExt as _,
};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, IntoElement, ParentElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};

use rust_i18n::t;

use super::ClientView;
use super::layout;
use super::user_avatar::{self, user_avatar};
use crate::channels::{ChannelRights, top_level_rights};
use crate::client::{Me, Presence, ServerInfo};
use crate::dock::Edge;
use crate::people::may_manage_emojis;

const METER_H: f32 = 4.0;
const PERCENT: f32 = 100.0;

/// Was im schmalen Fenster unter den Aktionsknoepfen steckt: die gemeinsame
/// Icon-Tableiste (Kanaele + Apps) und der Inhalt der gewaehlten App.
pub(super) struct NarrowMain {
    pub(super) tabs: AnyElement,
    pub(super) content: AnyElement,
}

/// Die Seitenleiste. Mit `narrow` (das schmale Fenster, echo-269) steht unter
/// den Aktionsknoepfen eine einzige Icon-Leiste fuer Kanaele und alle Apps.
pub(super) fn render(
    view: &mut ClientView,
    snapshot: &ServerSnapshot,
    narrow: Option<NarrowMain>,
    window: &mut Window,
    cx: &mut Context<ClientView>,
) -> AnyElement {
    let info = view.client.server_info(snapshot);
    let me = view.client.me(snapshot);
    // Ohne Verbindung gibt es keinen Baum; dann gleich die Favoriten.
    let connected = view.client.connected();
    let is_narrow = narrow.is_some();
    let (narrow_tabs, middle) = match narrow {
        Some(narrow) => {
            let tabs = connected.then_some(narrow.tabs);
            let middle = if view.narrow_tab == NarrowTab::App || !connected {
                narrow.content
            } else {
                super::tree::render(view, snapshot, window, cx)
            };
            (tabs, middle)
        }
        None => (None, super::tree::render(view, snapshot, window, cx)),
    };
    v_flex()
        .size_full()
        .bg(cx.theme().sidebar)
        .text_color(cx.theme().sidebar_foreground)
        .when(!is_narrow, |col| {
            col.border_r_1().border_color(cx.theme().sidebar_border)
        })
        .child(header(
            &info,
            panel_state(view),
            top_level_rights(snapshot),
            manages_emojis(view, snapshot),
            is_narrow,
            cx,
        ))
        .child(action_bar(&me, cx))
        .children(narrow_tabs)
        .child(div().flex_1().min_h_0().child(middle))
        .child(self_bar(&me, cx))
        .into_any_element()
}

/// Ob im schmalen Fenster der Kanalbaum oder die aktive App zu sehen ist.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum NarrowTab {
    #[default]
    Channels,
    App,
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
        .gap_1()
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
                    t!("ui_sidebar.unpin")
                } else {
                    t!("ui_sidebar.pin")
                })
                .on_click(cx.listener(|this, _, _, cx| this.toggle_pin(cx))),
        )
        .child(
            Button::new("panel-fold")
                .ghost()
                .small()
                .icon(fold)
                .tooltip(t!("ui_sidebar.fold"))
                .on_click(cx.listener(|this, _, _, cx| this.toggle_panel(cx))),
        )
        .child(
            Button::new("panel-undock")
                .ghost()
                .small()
                .icon(IconName::Unplug)
                .tooltip(t!("ui_sidebar.undock"))
                .on_click(cx.listener(|this, _, _, cx| this.undock(cx))),
        )
}

/// Ob das Menue "Eigene Emojis …" zeigt: nur verbunden und mit dem Recht dazu.
fn manages_emojis(view: &ClientView, snapshot: &ServerSnapshot) -> bool {
    view.client.connected() && may_manage_emojis(snapshot)
}

fn header(
    info: &ServerInfo,
    panel: PanelState,
    rights: ChannelRights,
    emoji_admin: bool,
    narrow: bool,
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
        .icon(IconName::Ellipsis)
        .tooltip(t!("ui_sidebar.menu"))
        .dropdown_menu(move |menu, _, _| {
            let (connect, settings, disconnect) = (view.clone(), view.clone(), view.clone());
            let (dock, channel) = (view.clone(), view.clone());
            let emojis = view.clone();
            menu.item(PopupMenuItem::new(t!("ui_sidebar.connect")).on_click(
                move |_, window, cx| {
                    connect.update(cx, |v, cx| v.open_connect(window, cx));
                },
            ))
            .item(PopupMenuItem::new(t!("ui_sidebar.settings_dots")).on_click(
                move |_, window, cx| {
                    settings.update(cx, |v, cx| v.open_settings(window, cx));
                },
            ))
            .item(
                PopupMenuItem::new(t!("ui_sidebar.dock"))
                    .disabled(!panel.available)
                    .on_click(move |_, window, cx| {
                        dock.update(cx, |v, cx| v.open_dock(window, cx));
                    }),
            )
            .item(
                PopupMenuItem::new(t!("ui_sidebar.create_channel"))
                    .disabled(!connected || !rights.create)
                    .on_click(move |_, window, cx| {
                        super::channel_dialog::open_create(channel.clone(), 0, rights, window, cx);
                    }),
            )
            .when(emoji_admin, |menu| {
                menu.item(PopupMenuItem::new(t!("ui_sidebar.emojis")).on_click(
                    move |_, window, cx| {
                        super::emoji_dialog::open(&emojis, window, cx);
                    },
                ))
            })
            .separator()
            .item(
                PopupMenuItem::new(t!("ui_sidebar.disconnect"))
                    .disabled(!connected)
                    .on_click(move |_, window, cx| {
                        disconnect.update(cx, |v, cx| {
                            v.client.disconnect();
                            v.after_change(window, cx);
                        });
                    }),
            )
        });
    h_flex()
        .h(layout::bar_header_h(narrow))
        .flex_none()
        .px_3()
        .py_1p5()
        .gap_3()
        .items_center()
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

/// Name und Zustand in der Eigenleiste unter dem Kanalbaum.
fn identity(me: &Me, cx: &mut Context<ClientView>) -> impl IntoElement {
    let presence = match me.presence {
        Presence::Offline => Some(t!("ui_sidebar.offline")),
        Presence::Online => None,
        Presence::Away => Some(t!("ui_sidebar.away")),
    };
    v_flex()
        .flex_1()
        .min_w_0()
        .gap_0p5()
        .child(div().font_semibold().truncate().child(me.name.clone()))
        .when_some(presence, |col, text| {
            col.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .truncate()
                    .child(text),
            )
        })
}

/// Die Knoepfe direkt unter dem Server-Kopf (echo-321), linksbuendig ohne
/// Luecken, mit dem Sprachaktivierungspegel ohne Beschriftung direkt darunter.
fn action_bar(me: &Me, cx: &mut Context<ClientView>) -> impl IntoElement {
    let meter_color = if me.transmitting {
        cx.theme().success
    } else {
        cx.theme().muted_foreground
    };
    v_flex()
        .px_3()
        .py_1p5()
        .gap_1p5()
        .border_b_1()
        .border_color(cx.theme().sidebar_border)
        .child(
            h_flex()
                .gap_1()
                .child(
                    Button::new("mic")
                        .ghost()
                        .icon(if me.mic_muted {
                            IconName::MicOff
                        } else {
                            IconName::Mic
                        })
                        .selected(me.mic_muted)
                        .tooltip(if me.mic_muted {
                            t!("ui_sidebar.mic_on")
                        } else {
                            t!("ui_sidebar.mic_off")
                        })
                        .on_click(cx.listener(|v, _, window, cx| {
                            v.client.toggle_mic();
                            v.after_change(window, cx);
                        })),
                )
                .child(
                    Button::new("speaker")
                        .ghost()
                        .icon(if me.speaker_muted {
                            IconName::HeadphoneOff
                        } else {
                            IconName::Headphones
                        })
                        .selected(me.speaker_muted)
                        .tooltip(if me.speaker_muted {
                            t!("ui_sidebar.sound_on")
                        } else {
                            t!("ui_sidebar.sound_off")
                        })
                        .on_click(cx.listener(|v, _, window, cx| {
                            v.client.toggle_speaker();
                            v.after_change(window, cx);
                        })),
                )
                .child(
                    Button::new("away")
                        .ghost()
                        .icon(IconName::Moon)
                        .selected(me.presence == Presence::Away)
                        .disabled(me.presence == Presence::Offline)
                        .tooltip(t!("ui_sidebar.away"))
                        .on_click(cx.listener(|v, _, window, cx| {
                            v.client.toggle_away();
                            v.after_change(window, cx);
                        })),
                )
                .child(
                    Button::new("settings")
                        .ghost()
                        .icon(IconName::Settings)
                        .tooltip(t!("ui_sidebar.settings"))
                        .on_click(cx.listener(|v, _, window, cx| v.open_settings(window, cx))),
                ),
        )
        .when(me.presence != Presence::Offline, |col| {
            col.child(
                div().w_full().py_0p5().child(
                    Progress::new("level")
                        .with_size(px(METER_H))
                        .value(me.level * PERCENT)
                        .color(meter_color),
                ),
            )
        })
}

/// Unten unter dem Baum, wie man es aus Sprachchats kennt: wer man ist.
/// Gleiche Hoehe wie Chat-Eingabe und Dateifuss.
fn self_bar(me: &Me, cx: &mut Context<ClientView>) -> impl IntoElement {
    h_flex()
        .h(px(layout::BAR_FOOTER_H))
        .flex_none()
        .px_3()
        .gap_2p5()
        .items_center()
        .border_t_1()
        .border_color(cx.theme().sidebar_border)
        .child(user_avatar(&me.name, user_avatar::SMALL, cx))
        .child(identity(me, cx))
}
