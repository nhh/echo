//! Die Seitenleiste: der Kanalbaum und unten, immer sichtbar, die
//! Command-Bar mit dem eigenen Namen und den Knoepfen fuer Mikrofon, Ton,
//! Abwesend und Einstellungen (echo-348). Oben steht der Server-Block; breit
//! bildet er mit dem Kanalkopf rechts daneben die Top-Navigation und teilt
//! sich die Kante des Splitters mit dem Baum.

use std::path::PathBuf;

use echo_core::{ConnectionState, ServerSnapshot};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _, StyledExt as _,
};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _,
};

use rust_i18n::t;

use super::ClientView;
use super::layout;
use super::person_card::{self, person_picture};
use super::profile_dialog;
use super::server_picture::{self, server_picture};
use super::user_avatar;
use crate::channels::{ChannelRights, top_level_rights};
use crate::client::{Me, Presence, ServerInfo};
use crate::dock::Edge;
use crate::people::{
    may_change_server_picture, may_edit_profile, may_manage_approvals, may_manage_emojis,
};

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
    let server = div()
        .when(!is_narrow, |d| {
            d.border_b_1().border_color(cx.theme().sidebar_border)
        })
        .child(server_block(view, snapshot, is_narrow, cx));
    v_flex()
        .size_full()
        .bg(cx.theme().sidebar)
        .text_color(cx.theme().sidebar_foreground)
        .when(!is_narrow, |col| {
            col.border_r_1().border_color(cx.theme().sidebar_border)
        })
        .child(server)
        .children(narrow_tabs)
        .child(div().flex_1().min_h_0().child(middle))
        .child(command_bar(&me, may_edit_profile(snapshot), cx))
        .into_any_element()
}

/// Server mit Avatar, Name, Status und Menue, oben in der Seitenleiste.
fn server_block(
    view: &ClientView,
    snapshot: &ServerSnapshot,
    narrow: bool,
    cx: &mut Context<ClientView>,
) -> AnyElement {
    header(
        &view.client.server_info(snapshot),
        panel_state(view),
        top_level_rights(snapshot),
        admin_items(view, snapshot),
        view.client.server_picture(),
        narrow,
        cx,
    )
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

/// Was das Servermenue nur verbunden und mit dem Recht dazu zeigt.
#[derive(Debug, Clone, Copy)]
struct AdminItems {
    picture: bool,
    emojis: bool,
    /// Wie viele auf eine Freigabe warten.
    approvals: Option<u32>,
}

fn admin_items(view: &ClientView, snapshot: &ServerSnapshot) -> AdminItems {
    let connected = view.client.connected();
    AdminItems {
        picture: connected && may_change_server_picture(snapshot),
        emojis: connected && may_manage_emojis(snapshot),
        approvals: (connected && may_manage_approvals(snapshot))
            .then(|| view.client.pending_approvals()),
    }
}

/// Das Bild des Servers; Admins aendern es mit einem Klick (echo-379).
fn picture_button(
    name: &str,
    path: Option<PathBuf>,
    may_change: bool,
    cx: &mut Context<ClientView>,
) -> impl IntoElement {
    let owner = cx.entity();
    div()
        .id("server-picture")
        .flex_none()
        .child(server_picture(name, path, server_picture::SIZE))
        .when(may_change, |d| {
            d.cursor_pointer().on_click(move |_, window, cx| {
                server_picture::open(&owner, window, cx);
            })
        })
}

/// Das Menue des Servers; was nur Admins duerfen, steht in `admin`.
fn server_menu(
    connected: bool,
    panel: PanelState,
    rights: ChannelRights,
    admin: AdminItems,
    cx: &mut Context<ClientView>,
) -> impl IntoElement + use<> {
    let view = cx.entity();
    Button::new("server-menu")
        .ghost()
        .icon(IconName::Ellipsis)
        .tooltip(t!("ui_sidebar.menu"))
        .dropdown_menu(move |menu, _, _| {
            let (connect, settings, disconnect) = (view.clone(), view.clone(), view.clone());
            let (dock, channel) = (view.clone(), view.clone());
            let (emojis, approvals) = (view.clone(), view.clone());
            let picture = view.clone();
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
            .when(admin.picture, |menu| {
                menu.item(
                    PopupMenuItem::new(t!("ui_sidebar.server_picture")).on_click(
                        move |_, window, cx| {
                            server_picture::open(&picture, window, cx);
                        },
                    ),
                )
            })
            .when(admin.emojis, |menu| {
                menu.item(PopupMenuItem::new(t!("ui_sidebar.emojis")).on_click(
                    move |_, window, cx| {
                        super::emoji_dialog::open(&emojis, window, cx);
                    },
                ))
            })
            .when_some(admin.approvals, |menu, pending| {
                let label = if pending > 0 {
                    t!("ui_sidebar.approvals_pending", count = pending)
                } else {
                    t!("ui_sidebar.approvals")
                };
                menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                    super::approvals_dialog::open(&approvals, window, cx);
                }))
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
        })
}

fn header(
    info: &ServerInfo,
    panel: PanelState,
    rights: ChannelRights,
    admin: AdminItems,
    picture: Option<PathBuf>,
    narrow: bool,
    cx: &mut Context<ClientView>,
) -> impl IntoElement {
    let connected = info.state != ConnectionState::Disconnected;
    let name = if info.name.is_empty() {
        "echo".to_owned()
    } else {
        info.name.clone()
    };
    let menu = server_menu(connected, panel, rights, admin, cx);
    h_flex()
        .h(layout::bar_header_h(narrow))
        .flex_none()
        .py_1p5()
        .gap_3()
        .items_center()
        .px_3()
        .child(picture_button(&name, picture, admin.picture, cx))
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
        Presence::Offline | Presence::Online => None,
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

/// Mikrofon, Ton, Abwesend und Einstellungen (echo-321), rechts in der
/// Command-Bar.
fn voice_buttons(me: &Me, cx: &mut Context<ClientView>) -> impl IntoElement {
    h_flex()
        .flex_none()
        .gap_0p5()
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
        )
}

/// Das eigene Bild; ein Klick oeffnet das Profil (echo-375).
fn own_picture(me: &Me, may_edit: bool, cx: &mut Context<ClientView>) -> impl IntoElement {
    let picture = person_picture("own", (&me.key, &me.name), user_avatar::SMALL, cx);
    let owner = cx.entity();
    div()
        .id("own-picture")
        .flex_none()
        .child(picture)
        .when(may_edit, |d| {
            d.cursor_pointer().on_click(move |_, window, cx| {
                person_card::close_hover_card(cx);
                profile_dialog::open(&owner, window, cx);
            })
        })
}

/// Unten unter dem Baum und immer sichtbar (echo-348): wer man ist und die
/// Knoepfe, die man im Spiel braucht. Als leicht erhabene Karte ueber den
/// Kanaelen, damit sie vom Baum abgesetzt ist, ohne eine Linie zu ziehen.
fn command_bar(me: &Me, may_edit: bool, cx: &mut Context<ClientView>) -> impl IntoElement {
    layout::floating_bar_slot().child(
        layout::floating_bar(cx.theme().background, cx)
            .items_center()
            .child(own_picture(me, may_edit, cx))
            .child(identity(me, cx))
            .child(voice_buttons(me, cx)),
    )
}
