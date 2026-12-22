//! Was der eigene Nutzer mit einer anderen Person tun darf (echo-277), ohne
//! Fenster gerechnet: Nachricht, Anstupsen, Holen, Verschieben, Rollen,
//! Werfen, Bannen.
//! Dieselben Regeln (`Rights`) erzwingt der Server; das Menue bietet nur an,
//! was er nicht ablehnen wuerde.

use std::borrow::Cow;

use echo_core::{ClientInfo, ServerSnapshot};
use echo_protocol::{Rights, Role};
use rust_i18n::t;

/// Die Bannzeiten zur Auswahl; 0 Sekunden heisst fuer immer.
#[must_use]
pub fn ban_durations() -> [(Cow<'static, str>, u32); 4] {
    [
        (t!("people.ban_hour"), 60 * 60),
        (t!("people.ban_day"), 24 * 60 * 60),
        (t!("people.ban_week"), 7 * 24 * 60 * 60),
        (t!("people.ban_forever"), 0),
    ]
}

/// Alle Rollen, von unten nach oben.
const ROLES: [Role; 4] = [Role::Guest, Role::Member, Role::Admin, Role::Owner];

#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[allow(clippy::struct_excessive_bools)] // Unabhaengige Rechte, kein Zustand.
pub struct PersonRights {
    /// Private Nachricht und Anstupsen: jeder ausser man selbst.
    pub contact: bool,
    /// In den eigenen Kanal holen.
    pub fetch: bool,
    /// In einen beliebigen Kanal verschieben (echo-341).
    pub move_to: bool,
    /// Aus dem Kanal werfen, vom Server werfen, bannen.
    pub moderate: bool,
    /// Die Rollen, die man ihr geben darf.
    pub roles: Vec<Role>,
}

#[must_use]
pub fn person_rights(snapshot: &ServerSnapshot, target: &ClientInfo) -> PersonRights {
    let Some(own) = snapshot.own_role else {
        return PersonRights::default();
    };
    if target.id == snapshot.own_client_id {
        return PersonRights::default();
    }
    let above = Rights::outranks(own, target.role);
    let own_channel = snapshot.own_channel().map(|c| c.id);
    let roles = if above && !target.fingerprint.is_empty() {
        ROLES
            .into_iter()
            .filter(|role| *role != target.role && Rights::may_assign_role(own, *role))
            .collect()
    } else {
        Vec::new()
    };
    PersonRights {
        contact: true,
        fetch: Rights::may_move_others(own) && own_channel.is_some_and(|c| c != target.channel),
        move_to: Rights::may_move_others(own),
        moderate: above && Rights::may_moderate(own),
        roles,
    }
}

/// Der Menueeintrag, der jemandem `role` gibt.
#[must_use]
pub fn role_action(role: Role) -> Cow<'static, str> {
    match role {
        Role::Owner => t!("people.make_owner"),
        Role::Admin => t!("people.make_admin"),
        Role::Member => t!("people.make_member"),
        Role::Guest => t!("people.make_guest"),
    }
}

/// Ob der eigene Nutzer Fremdes loeschen darf (Posts, Kommentare).
#[must_use]
pub fn may_moderate(snapshot: &ServerSnapshot) -> bool {
    snapshot.own_role.is_some_and(Rights::may_moderate)
}

/// Ob der eigene Nutzer sein Profil auf diesem Server aendern darf.
#[must_use]
pub fn may_edit_profile(snapshot: &ServerSnapshot) -> bool {
    snapshot.own_role.is_some_and(Rights::may_edit_profile)
}

/// Ob der eigene Nutzer eigene Emojis verwalten darf; dieselbe Grenze wie
/// die Pruefung des Servers.
#[must_use]
pub fn may_manage_emojis(snapshot: &ServerSnapshot) -> bool {
    snapshot.own_role.is_some_and(Rights::may_manage_emojis)
}

/// Ob der eigene Nutzer das Bild des Servers aendern darf (echo-379).
#[must_use]
pub fn may_change_server_picture(snapshot: &ServerSnapshot) -> bool {
    snapshot
        .own_role
        .is_some_and(Rights::may_change_server_picture)
}

/// Ob der eigene Nutzer anklopfende Schluessel freigeben darf (echo-39).
#[must_use]
pub fn may_manage_approvals(snapshot: &ServerSnapshot) -> bool {
    snapshot.own_role.is_some_and(Rights::may_manage_approvals)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo;

    fn person(snapshot: &ServerSnapshot, name: &str) -> ClientInfo {
        snapshot
            .clients
            .iter()
            .find(|c| c.name == name)
            .cloned()
            .unwrap()
    }

    #[test]
    fn the_owner_may_do_everything_to_others_but_nothing_to_himself() {
        let s = demo::snapshot();
        let me = person(&s, "Thrall");
        assert_eq!(person_rights(&s, &me), PersonRights::default());

        let other = s
            .clients
            .iter()
            .find(|c| c.id != s.own_client_id && c.channel != me.channel)
            .unwrap();
        let rights = person_rights(&s, other);
        assert!(rights.contact && rights.fetch && rights.move_to && rights.moderate);
        assert!(rights.roles.contains(&Role::Admin));
        assert!(!rights.roles.contains(&other.role));
        assert!(may_manage_emojis(&s) && may_change_server_picture(&s));
    }

    #[test]
    fn members_only_talk_and_admins_stop_at_admins() {
        let mut s = demo::snapshot();
        s.own_role = Some(Role::Member);
        let other = s
            .clients
            .iter()
            .find(|c| c.id != s.own_client_id)
            .cloned()
            .unwrap();
        let member = person_rights(&s, &other);
        assert!(member.contact && !member.fetch && !member.move_to && !member.moderate);
        assert!(member.roles.is_empty());
        assert!(!may_manage_emojis(&s) && !may_change_server_picture(&s));

        s.own_role = Some(Role::Admin);
        let mut peer = other.clone();
        peer.role = Role::Admin;
        let admin = person_rights(&s, &peer);
        assert!(!admin.moderate && admin.roles.is_empty(), "gleichrangig");
        peer.role = Role::Guest;
        assert_eq!(person_rights(&s, &peer).roles, [Role::Member]);

        s.own_role = None;
        assert_eq!(person_rights(&s, &other), PersonRights::default());
    }

    #[test]
    fn every_role_has_an_action() {
        crate::locale::german_for_tests();
        assert_eq!(role_action(Role::Owner), "Zum Besitzer machen");
        assert_eq!(role_action(Role::Admin), "Zum Admin machen");
        assert_eq!(role_action(Role::Member), "Zum Mitglied machen");
        assert_eq!(role_action(Role::Guest), "Zum Gast machen");
        assert_eq!(ban_durations()[3].1, 0);
    }
}
