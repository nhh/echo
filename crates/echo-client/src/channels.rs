//! Was mit einem Kanal geht, ohne Fenster gerechnet (echo-275): welche
//! Eintraege das Menue anbietet, wohin ein gezogener Kanal faellt und wohin
//! "Nach oben"/"Nach unten" ihn stellen. Der Server prueft dieselben Regeln
//! (`Rights`) noch einmal; hier geht es nur darum, nichts anzubieten, was er
//! ohnehin ablehnt.

use echo_core::{ChannelInfo, ServerSnapshot, children_of};
use echo_protocol::Rights;

/// Wie tief die Elternkette hoechstens verfolgt wird; schuetzt vor Kreisen.
const MAX_DEPTH: usize = 64;

/// Anteil der Zeilenhoehe oben und unten, der "davor"/"dahinter" heisst;
/// die Mitte legt den Kanal hinein.
const EDGE_SHARE: f32 = 0.25;

/// Was der eigene Nutzer an einem Kanal darf.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(clippy::struct_excessive_bools)] // Vier unabhaengige Rechte, kein Zustand.
pub struct ChannelRights {
    /// Name, Thema, Passwort, Plaetze, Sprechberechtigung, Platz im Baum.
    pub edit: bool,
    pub delete: bool,
    /// Einen temporaeren Unterkanal anlegen.
    pub create: bool,
    /// Einen dauerhaften Unterkanal anlegen.
    pub create_permanent: bool,
}

#[must_use]
pub fn rights(snapshot: &ServerSnapshot, channel: &ChannelInfo) -> ChannelRights {
    let Some(role) = snapshot.own_role else {
        return ChannelRights::default();
    };
    let own_temporary = !channel.permanent
        && channel.created_by != 0
        && channel.created_by == snapshot.own_client_id;
    ChannelRights {
        edit: Rights::may_edit_channel(role, own_temporary),
        delete: !channel.is_default && Rights::may_delete_channel(role, own_temporary),
        create: Rights::may_create_channel(role, false),
        create_permanent: channel.permanent && Rights::may_create_channel(role, true),
    }
}

/// Auf der obersten Ebene anlegen (0 ist immer dauerhaft).
#[must_use]
pub fn top_level_rights(snapshot: &ServerSnapshot) -> ChannelRights {
    let Some(role) = snapshot.own_role else {
        return ChannelRights::default();
    };
    ChannelRights {
        create: Rights::may_create_channel(role, false),
        create_permanent: Rights::may_create_channel(role, true),
        ..ChannelRights::default()
    }
}

/// Wohin auf einer Zeile losgelassen wird.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zone {
    Before,
    Into,
    After,
}

/// `y` ist die Hoehe des Zeigers in der Zeile, `height` ihre Hoehe.
#[must_use]
pub fn zone(y: f32, height: f32) -> Zone {
    if y < height * EDGE_SHARE {
        Zone::Before
    } else if y > height * (1.0 - EDGE_SHARE) {
        Zone::After
    } else {
        Zone::Into
    }
}

/// Elternkanal und Vorgaenger fuer `MoveChannel`, wenn `dragged` an `zone`
/// von `target` fallen soll; `None`, wenn das nichts aendert oder nicht
/// geht (in sich selbst, auf sich selbst).
#[must_use]
pub fn placement(
    snapshot: &ServerSnapshot,
    dragged: u64,
    target: u64,
    zone: Zone,
) -> Option<(u64, u64)> {
    let moving = snapshot.channel(dragged)?;
    let target = snapshot.channel(target)?;
    if is_within(snapshot, target.id, dragged) {
        return None;
    }
    let siblings = |parent: u64| -> Vec<u64> {
        children_of(&snapshot.channels, parent)
            .into_iter()
            .map(|c| c.id)
            .filter(|id| *id != dragged)
            .collect()
    };
    let place = match zone {
        Zone::Into => (target.id, siblings(target.id).last().copied().unwrap_or(0)),
        Zone::After => (target.parent, target.id),
        Zone::Before => {
            let row = siblings(target.parent);
            let at = row.iter().position(|id| *id == target.id)?;
            (target.parent, if at == 0 { 0 } else { row[at - 1] })
        }
    };
    (place != (moving.parent, moving.order)).then_some(place)
}

/// "Nach oben" (`up`) oder "Nach unten" unter denselben Geschwistern.
#[must_use]
pub fn step(snapshot: &ServerSnapshot, channel: u64, up: bool) -> Option<(u64, u64)> {
    let moving = snapshot.channel(channel)?;
    let row: Vec<u64> = children_of(&snapshot.channels, moving.parent)
        .into_iter()
        .map(|c| c.id)
        .collect();
    let at = row.iter().position(|id| *id == channel)?;
    let after = if up {
        match at {
            0 => return None,
            1 => 0,
            _ => row[at - 2],
        }
    } else {
        *row.get(at + 1)?
    };
    Some((moving.parent, after))
}

/// Ob `id` unter `ancestor` liegt oder er selbst ist.
#[must_use]
pub fn is_within(snapshot: &ServerSnapshot, id: u64, ancestor: u64) -> bool {
    let mut at = id;
    for _ in 0..MAX_DEPTH {
        if at == ancestor {
            return true;
        }
        match snapshot.channel(at) {
            Some(c) if c.parent != 0 => at = c.parent,
            _ => return false,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use echo_protocol::Role;

    use super::*;

    fn channel(id: u64, parent: u64, order: u64) -> ChannelInfo {
        ChannelInfo {
            id,
            parent,
            order,
            name: format!("K{id}"),
            topic: None,
            has_password: false,
            is_default: id == 1,
            max_clients: -1,
            needed_talk_power: 0,
            permanent: true,
            created_by: 0,
        }
    }

    /// 1, 2 (mit 4, 5), 3
    fn snapshot(role: Option<Role>) -> ServerSnapshot {
        ServerSnapshot {
            channels: vec![
                channel(1, 0, 0),
                channel(2, 0, 1),
                channel(3, 0, 2),
                channel(4, 2, 0),
                channel(5, 2, 4),
            ],
            own_role: role,
            own_client_id: 9,
            ..ServerSnapshot::default()
        }
    }

    #[test]
    fn members_create_temporary_channels_admins_everything() {
        let s = snapshot(Some(Role::Member));
        let lobby = s.channel(1).unwrap();
        let member = rights(&s, lobby);
        assert!(member.create && !member.create_permanent && !member.edit && !member.delete);

        let mut own = channel(6, 0, 3);
        own.permanent = false;
        own.created_by = 9;
        let mine = rights(&s, &own);
        assert!(mine.edit && mine.delete && !mine.create_permanent);

        let s = snapshot(Some(Role::Admin));
        let admin = rights(&s, s.channel(2).unwrap());
        assert!(admin.edit && admin.delete && admin.create_permanent);
        assert!(
            !rights(&s, s.channel(1).unwrap()).delete,
            "Standardkanal bleibt"
        );
        assert!(top_level_rights(&s).create_permanent);

        let guest = snapshot(Some(Role::Guest));
        assert!(!rights(&guest, guest.channel(2).unwrap()).create);
        let offline = snapshot(None);
        assert_eq!(top_level_rights(&offline), ChannelRights::default());
    }

    #[test]
    fn the_row_splits_into_before_into_after() {
        assert_eq!(zone(2.0, 28.0), Zone::Before);
        assert_eq!(zone(14.0, 28.0), Zone::Into);
        assert_eq!(zone(26.0, 28.0), Zone::After);
    }

    #[test]
    fn dropping_places_before_into_and_after() {
        let s = snapshot(Some(Role::Admin));
        assert_eq!(placement(&s, 3, 1, Zone::Before), Some((0, 0)));
        assert_eq!(placement(&s, 3, 1, Zone::After), Some((0, 1)));
        assert_eq!(placement(&s, 3, 2, Zone::Into), Some((2, 5)));
        assert_eq!(placement(&s, 5, 4, Zone::Before), Some((2, 0)));
        assert_eq!(placement(&s, 3, 2, Zone::After), None, "steht schon da");
        assert_eq!(placement(&s, 2, 4, Zone::Into), None, "in sich selbst");
        assert_eq!(placement(&s, 2, 2, Zone::Into), None);
        assert_eq!(placement(&s, 2, 99, Zone::Into), None);
    }

    #[test]
    fn steps_up_and_down_between_siblings() {
        let s = snapshot(Some(Role::Admin));
        assert_eq!(step(&s, 1, true), None);
        assert_eq!(step(&s, 2, true), Some((0, 0)));
        assert_eq!(step(&s, 3, true), Some((0, 1)));
        assert_eq!(step(&s, 1, false), Some((0, 2)));
        assert_eq!(step(&s, 3, false), None);
        assert_eq!(step(&s, 4, false), Some((2, 5)));
        assert!(is_within(&s, 5, 2) && !is_within(&s, 2, 5));
    }
}
