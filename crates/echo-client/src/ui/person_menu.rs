//! Das Kontextmenue einer Person im Baum (echo-277), wie im C#-Client:
//! Kontakt, Holen, Verschieben, Rollen, Moderation. Es zeigt nur, was
//! `people::person_rights` erlaubt; die Dialoge liegen in `people_dialog`.

use echo_core::ClientInfo;
use echo_protocol::{ProfilePart, Role};
use gpui_kit::assets::IconName;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::{App, Context, Entity, SharedString, Window};
use rust_i18n::t;

use super::ClientView;
use super::people_dialog::{self, Ask};
use crate::client::Client;
use crate::people::{PersonRights, role_action};
use crate::tree::move_targets;

/// Einrueckung je Ebene im Untermenue "Verschieben nach", damit die
/// Kanalstruktur ohne Baum lesbar bleibt.
const MOVE_INDENT: &str = "\u{2003}";

pub(super) fn build(
    menu: PopupMenu,
    client: &ClientInfo,
    rights: &PersonRights,
    owner: &Entity<ClientView>,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let mut menu = menu;
    if rights.contact {
        menu = contact(menu, client, owner, cx);
    }
    if rights.fetch {
        menu = menu.item(act(
            t!("ui_person_menu.fetch"),
            IconName::ArrowDownToLine,
            client.id,
            owner,
            Client::fetch,
        ));
    }
    if rights.move_to {
        menu = move_submenu(menu, client, owner, window, cx);
    }
    if !rights.roles.is_empty() {
        menu = menu.separator();
        for role in &rights.roles {
            menu = menu.item(role_item(*role, client.id, owner));
        }
    }
    if rights.moderate {
        menu = profile_items(menu.separator(), client, owner, cx);
        menu = moderation(menu, client, owner);
    }
    menu
}

/// "Verschieben nach" mit allen Kanaelen ausser dem aktuellen (echo-341);
/// fuer Touch und schmale Fenster, wo Ziehen im Baum muehsam ist.
fn move_submenu(
    menu: PopupMenu,
    client: &ClientInfo,
    owner: &Entity<ClientView>,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let targets: Vec<(u64, String)> =
        move_targets(&owner.read(cx).client().snapshot(), client.channel)
            .into_iter()
            .map(|(channel, depth)| {
                (
                    channel.id,
                    MOVE_INDENT.repeat(depth) + channel.display_name(),
                )
            })
            .collect();
    if targets.is_empty() {
        return menu;
    }
    let (owner, id) = (owner.clone(), client.id);
    menu.submenu_with_icon(
        Some(IconName::ArrowRightLeft.into()),
        t!("ui_person_menu.move_to"),
        window,
        cx,
        move |mut sub, _, _| {
            for (channel, label) in &targets {
                let (owner, channel) = (owner.clone(), *channel);
                sub = sub.item(
                    PopupMenuItem::new(label.clone()).on_click(move |_, window, cx| {
                        owner.update(cx, |v, cx| {
                            v.client_mut().move_to(id, channel);
                            v.after_change(window, cx);
                        });
                    }),
                );
            }
            sub
        },
    )
}

/// Ein Eintrag, der sofort etwas am Client tut.
fn act(
    label: impl Into<SharedString>,
    icon: IconName,
    id: u16,
    owner: &Entity<ClientView>,
    run: fn(&mut Client, u16),
) -> PopupMenuItem {
    let owner = owner.clone();
    PopupMenuItem::new(label)
        .icon(icon)
        .on_click(move |_, window, cx| {
            owner.update(cx, |v, cx| {
                run(v.client_mut(), id);
                v.after_change(window, cx);
            });
        })
}

/// Ein Eintrag, der erst nach einem Text fragt.
fn ask(
    label: impl Into<SharedString>,
    icon: IconName,
    id: u16,
    owner: &Entity<ClientView>,
    ask: Ask,
) -> PopupMenuItem {
    let owner = owner.clone();
    PopupMenuItem::new(label)
        .icon(icon)
        .on_click(move |_, window: &mut Window, cx: &mut App| {
            people_dialog::open_text(owner.clone(), id, ask.clone(), window, cx);
        })
}

/// Die Frage nach dem Text beim Anstupsen; auch fuer die Profilkarte.
pub(super) fn poke_ask(name: &str) -> Ask {
    Ask {
        title: t!("ui_person_menu.poke_title", name = name).into_owned(),
        label: t!("ui_person_menu.poke_label").into(),
        confirm: t!("ui_person_menu.poke").into(),
        danger: false,
        run: Client::poke,
    }
}

fn contact(
    menu: PopupMenu,
    client: &ClientInfo,
    owner: &Entity<ClientView>,
    cx: &App,
) -> PopupMenu {
    let view = owner.read(cx);
    let muted = view.client().is_client_muted_locally(client);
    let volume = view.client().person_volume(client);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let pct = (volume * 100.0).round().clamp(0.0, 200.0) as u32;
    let mute_label = if muted {
        t!("ui_person_menu.unmute_local")
    } else {
        t!("ui_person_menu.mute_local")
    };
    let mute_icon = if muted {
        IconName::Volume2
    } else {
        IconName::VolumeX
    };
    let vol_owner = owner.clone();
    let vol_id = client.id;
    let vol_name = client.name.clone();
    menu.item(act(
        t!("ui_person_menu.message"),
        IconName::MessageSquare,
        client.id,
        owner,
        Client::open_private,
    ))
    .item(ask(
        t!("ui_person_menu.poke_menu"),
        IconName::Bell,
        client.id,
        owner,
        poke_ask(&client.name),
    ))
    .separator()
    .item(act(
        mute_label,
        mute_icon,
        client.id,
        owner,
        Client::toggle_person_mute,
    ))
    .item(
        PopupMenuItem::new(t!("ui_person_menu.volume_menu", pct = pct))
            .icon(IconName::SlidersHorizontal)
            .on_click(move |_, window, cx| {
                people_dialog::open_volume(
                    vol_owner.clone(),
                    vol_id,
                    vol_name.clone(),
                    volume,
                    window,
                    cx,
                );
            }),
    )
}

fn role_item(role: Role, id: u16, owner: &Entity<ClientView>) -> PopupMenuItem {
    let owner = owner.clone();
    PopupMenuItem::new(role_action(role))
        .icon(IconName::UserCog)
        .on_click(move |_, window, cx| {
            owner.update(cx, |v, cx| {
                v.client_mut().set_role(id, role);
                v.after_change(window, cx);
            });
        })
}

/// Bild und Text entfernen (echo-375), soweit bekannt ist, dass es sie gibt.
fn profile_items(
    menu: PopupMenu,
    client: &ClientInfo,
    owner: &Entity<ClientView>,
    cx: &App,
) -> PopupMenu {
    let profiles = owner.read(cx).client().profiles();
    let has_picture = profiles.avatar(&client.fingerprint).is_some();
    // Ohne geladenes Profil weiss es nur der Server; entfernen schadet nicht.
    let may_have_text = profiles
        .profile(&client.fingerprint)
        .is_none_or(|p| !p.bio.is_empty());
    let item = |label: SharedString, icon, part| {
        let (owner, who) = (owner.clone(), client.fingerprint.clone());
        PopupMenuItem::new(label)
            .icon(icon)
            .danger()
            .on_click(move |_, window, cx| {
                owner.update(cx, |v, cx| {
                    v.client_mut().clear_profile(who.clone(), part);
                    v.after_change(window, cx);
                });
            })
    };
    let mut menu = menu;
    if has_picture {
        let label = t!("ui_person_menu.remove_picture").into();
        menu = menu.item(item(label, IconName::ImageOff, ProfilePart::Avatar));
    }
    if may_have_text {
        let label = t!("ui_person_menu.remove_bio").into();
        menu = menu.item(item(label, IconName::Eraser, ProfilePart::Bio));
    }
    menu
}

fn moderation(menu: PopupMenu, client: &ClientInfo, owner: &Entity<ClientView>) -> PopupMenu {
    let (id, name) = (client.id, client.name.clone());
    let kick = |from_server: bool| Ask {
        title: if from_server {
            t!("ui_person_menu.kick_server_title", name = name).into_owned()
        } else {
            t!("ui_person_menu.kick_channel_title", name = name).into_owned()
        },
        label: t!("ui_person_menu.reason").into(),
        confirm: t!("ui_person_menu.kick").into(),
        danger: true,
        run: if from_server {
            |c, id, reason| c.kick(id, true, reason)
        } else {
            |c, id, reason| c.kick(id, false, reason)
        },
    };
    let ban = owner.clone();
    menu.item(
        ask(
            t!("ui_person_menu.kick_channel_menu"),
            IconName::LogOut,
            id,
            owner,
            kick(false),
        )
        .danger(),
    )
    .item(
        ask(
            t!("ui_person_menu.kick_server_menu"),
            IconName::UserX,
            id,
            owner,
            kick(true),
        )
        .danger(),
    )
    .item(
        PopupMenuItem::new(t!("ui_person_menu.ban_menu"))
            .icon(IconName::Ban)
            .danger()
            .on_click(move |_, window, cx| {
                people_dialog::open_ban(ban.clone(), id, name.clone(), window, cx);
            }),
    )
}
