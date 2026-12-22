//! Der Serverbaum als Daten (wie `ServerTree.cs` ohne Zeichnen): Kanaele in
//! Serverreihenfolge, verschachtelt, darunter die Leute darin. Die Zeilen
//! entstehen als Liste ([`rows`]), die Ansicht in `ui::tree` zeichnet sie;
//! so lassen sich Aufklappen, Zeichen und Schilder ohne Bild pruefen.

use std::borrow::Cow;
use std::collections::HashSet;

use echo_core::{
    ChannelInfo, ClientInfo, ServerSnapshot, children_of, clients_in, enclosing_deep_channel,
    parent_deep_root, subtree_clients,
};
use echo_protocol::{Role, StreamKind};
use rust_i18n::t;

/// Spacer, deren Text nur aus diesen Zeichen besteht, sind eine Linie.
const SPACER_LINE: [char; 5] = ['-', '_', '.', '=', '*'];

/// Was gewaehlt ist: ein Kanal oder eine Person.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selection {
    Channel(u64),
    Client(u16),
}

/// Was der Baum zwischen zwei Bildern behaelt.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TreeState {
    /// Zugeklappte Kanaele; neue sind offen.
    pub collapsed: HashSet<u64>,
    pub selected: Option<Selection>,
    /// Wohin ein gerade gezogener Kanal fiele: Zielkanal und Zone.
    pub drop: Option<(u64, crate::channels::Zone)>,
    /// Aktive Wurzelperspektive: `0` = ganzer Server, sonst ID des geoeffneten
    /// Deep Channels.
    pub root: u64,
    /// Zuletzt gesehener eigener Kanal, um echte Kanalwechsel von manuellem
    /// Zurueck-Navigieren zu unterscheiden.
    last_own_channel: Option<u64>,
}

impl TreeState {
    pub fn toggle(&mut self, channel: u64) {
        if !self.collapsed.remove(&channel) {
            self.collapsed.insert(channel);
        }
    }

    /// Oeffnet einen Deep Channel als neue Wurzelperspektive.
    pub fn enter_deep(&mut self, channel: u64) {
        self.root = channel;
    }

    /// Geht eine Ebene nach oben (uebergeordneter Deep Channel oder Server-Root).
    /// Der eigene Voice-Kanal bleibt davon unberuehrt.
    pub fn leave_deep(&mut self, snapshot: &ServerSnapshot) {
        self.root = parent_deep_root(snapshot, self.root);
    }

    /// Synchronisiert die Wurzelperspektive mit dem aktuellen Schnappschuss:
    /// bereinigt geloeschte/zurueckgesetzte Deep Channels und folgt echten
    /// Kanalwechseln automatisch in (oder aus) einen Deep Channel.
    pub fn sync(&mut self, snapshot: &ServerSnapshot) {
        if self.root != 0 && !snapshot.channel(self.root).is_some_and(|c| c.is_deep) {
            self.root = parent_deep_root(snapshot, self.root);
        }
        let own = snapshot.own_channel().map(|c| c.id);
        if own != self.last_own_channel {
            self.last_own_channel = own;
            self.root = own
                .and_then(|id| enclosing_deep_channel(snapshot, id))
                .unwrap_or(0);
        }
    }
}

/// Eine Zeile des Baums.
#[derive(Clone, Debug, PartialEq)]
pub enum Row<'a> {
    Channel {
        channel: &'a ChannelInfo,
        depth: usize,
        clients: usize,
        expandable: bool,
        expanded: bool,
    },
    /// Ein Deep Channel von aussen betrachtet: seine Unterkanaele bleiben
    /// verborgen, stattdessen stehen alle Mitglieder des Teilbaums gestapelt
    /// neben dem Namen.
    DeepChannel {
        channel: &'a ChannelInfo,
        depth: usize,
        members: Vec<&'a ClientInfo>,
    },
    Client {
        client: &'a ClientInfo,
        depth: usize,
    },
}

impl Row<'_> {
    #[must_use]
    pub fn selection(&self) -> Selection {
        match self {
            Row::Channel { channel, .. } | Row::DeepChannel { channel, .. } => {
                Selection::Channel(channel.id)
            }
            Row::Client { client, .. } => Selection::Client(client.id),
        }
    }
}

/// Was ein Doppelklick oder Enter auf einer Zeile bewirkt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activation {
    Join(u64),
    /// Mit einer anderen Person privat schreiben.
    OpenChat(u16),
}

/// Was eine Zeile beim Aktivieren tut; Spacer und man selbst nichts.
#[must_use]
pub fn activation(row: &Row<'_>) -> Option<Activation> {
    match row {
        Row::Channel { channel, .. } | Row::DeepChannel { channel, .. } if !channel.is_spacer() => {
            Some(Activation::Join(channel.id))
        }
        Row::Client { client, .. } if !client.is_self => Some(Activation::OpenChat(client.id)),
        _ => None,
    }
}

/// Die sichtbaren Zeilen in Reihenfolge: bei `st.root == 0` ab Serverwurzel,
/// sonst ab dem geoeffneten Deep Channel (zuerst dessen direkte Mitglieder,
/// darunter seine Unterkanaele ab Tiefe 0).
#[must_use]
pub fn rows<'a>(snapshot: &'a ServerSnapshot, st: &TreeState) -> Vec<Row<'a>> {
    let mut out = Vec::new();
    let root = if st.root != 0 && snapshot.channel(st.root).is_some_and(|c| c.is_deep) {
        st.root
    } else {
        0
    };
    if root != 0 {
        out.extend(
            clients_in(&snapshot.clients, root)
                .into_iter()
                .map(|client| Row::Client { client, depth: 0 }),
        );
    }
    walk(snapshot, st, root, 0, &mut out);
    out
}

fn walk<'a>(
    snapshot: &'a ServerSnapshot,
    st: &TreeState,
    parent: u64,
    depth: usize,
    out: &mut Vec<Row<'a>>,
) {
    for channel in children_of(&snapshot.channels, parent) {
        if channel.is_deep {
            out.push(Row::DeepChannel {
                channel,
                depth,
                members: subtree_clients(snapshot, channel.id),
            });
            continue;
        }
        let clients = clients_in(&snapshot.clients, channel.id);
        let has_children = !children_of(&snapshot.channels, channel.id).is_empty();
        let expandable = !clients.is_empty() || has_children;
        let expanded = expandable && !st.collapsed.contains(&channel.id);
        out.push(Row::Channel {
            channel,
            depth,
            clients: clients.len(),
            expandable,
            expanded,
        });
        if !expanded {
            continue;
        }
        out.extend(clients.into_iter().map(|client| Row::Client {
            client,
            depth: depth + 1,
        }));
        walk(snapshot, st, channel.id, depth + 1, out);
    }
}

/// Wohin man jemanden verschieben kann (echo-341): alle Kanaele in
/// Baumreihenfolge mit ihrer Tiefe, ohne Spacer und ohne `current`. In Deep
/// Channels geht es nicht hinab; deren Unterkanaele erreicht man erst drinnen.
#[must_use]
pub fn move_targets(snapshot: &ServerSnapshot, current: u64) -> Vec<(&ChannelInfo, usize)> {
    fn collect<'a>(
        snapshot: &'a ServerSnapshot,
        parent: u64,
        depth: usize,
        current: u64,
        out: &mut Vec<(&'a ChannelInfo, usize)>,
    ) {
        for channel in children_of(&snapshot.channels, parent) {
            if !channel.is_spacer() && channel.id != current {
                out.push((channel, depth));
            }
            if !channel.is_deep {
                collect(snapshot, channel.id, depth + 1, current, out);
            }
        }
    }
    let mut out = Vec::new();
    collect(snapshot, 0, 0, current, &mut out);
    out
}

/// "3/25" mit Grenze, sonst die Zahl, leer ohne Leute.
#[must_use]
pub fn occupancy(channel: &ChannelInfo, clients: usize) -> String {
    if channel.max_clients >= 0 {
        format!("{clients}/{}", channel.max_clients)
    } else if clients > 0 {
        clients.to_string()
    } else {
        String::new()
    }
}

/// Laeuft ein Stream von jemandem in diesem Kanal?
#[must_use]
pub fn streams_in(snapshot: &ServerSnapshot, channel: u64) -> bool {
    snapshot.streams.iter().any(|s| {
        snapshot
            .client(s.owner)
            .is_some_and(|owner| owner.channel == channel)
    })
}

/// Wie ein Spacer aussieht: wie im Originalclient mit Text, ohne Text eine
/// duenne Linie statt einer leeren Zeile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpacerLook {
    Line,
    Centered(String),
    Left(String),
}

#[must_use]
pub fn spacer_look(channel: &ChannelInfo) -> SpacerLook {
    let text = channel.display_name().trim();
    if text.chars().all(|c| SPACER_LINE.contains(&c)) {
        SpacerLook::Line
    } else if channel.is_centered_spacer() {
        SpacerLook::Centered(text.to_owned())
    } else {
        SpacerLook::Left(text.to_owned())
    }
}

/// Woran das Bild einer Person haengt: der Fingerabdruck, sonst der Name.
#[must_use]
pub fn avatar_key(client: &ClientInfo) -> &str {
    if client.fingerprint.is_empty() {
        &client.name
    } else {
        &client.fingerprint
    }
}

/// Ein Zeichen neben dem Namen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Owner,
    Stream(StreamKind),
    /// Im privaten Netz zu erreichen (echo-393).
    Vpn,
    MicMuted,
    SpeakerMuted,
    Away,
}

/// Zeichen neben dem Namen: Krone fuer den Besitzer, laufende Streams,
/// privates Netz,
/// stummes Mikro, stummer Ton, Abwesend.
#[must_use]
pub fn marks(client: &ClientInfo, snapshot: &ServerSnapshot) -> Vec<Mark> {
    let mut marks = Vec::new();
    if client.role == Role::Owner {
        marks.push(Mark::Owner);
    }
    for kind in [StreamKind::Radio, StreamKind::Kino, StreamKind::Screen] {
        if snapshot.stream_of(client.id, kind).is_some() {
            marks.push(Mark::Stream(kind));
        }
    }
    if client.vpn.is_some_and(|vpn| vpn.active) {
        marks.push(Mark::Vpn);
    }
    if client.input_muted {
        marks.push(Mark::MicMuted);
    }
    if client.output_muted {
        marks.push(Mark::SpeakerMuted);
    }
    if client.is_away() {
        marks.push(Mark::Away);
    }
    marks
}

/// Kurze Schilder ganz rechts. Mitglied ist der Normalfall und bekommt
/// keins (echo-5); der Besitzer hat die Krone.
#[must_use]
pub fn pills(client: &ClientInfo) -> Vec<Cow<'static, str>> {
    match client.role {
        Role::Admin => vec![t!("tree.admin")],
        Role::Guest => vec![t!("tree.guest")],
        Role::Member | Role::Owner => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use echo_core::StreamInfo;

    use super::*;
    use crate::demo;

    fn keys(rows: &[Row<'_>]) -> Vec<String> {
        rows.iter()
            .map(|r| match r {
                Row::Channel { channel, depth, .. } => format!("{depth}#{}", channel.id),
                Row::DeepChannel {
                    channel,
                    depth,
                    members,
                } => format!("{depth}D#{}({})", channel.id, members.len()),
                Row::Client { client, depth } => format!("{depth}@{}", client.name),
            })
            .collect()
    }

    #[test]
    fn move_targets_skip_spacers_the_current_channel_and_deep_insides() {
        let mut snap = demo::snapshot();
        for ch in &mut snap.channels {
            if ch.id == 4 {
                ch.is_deep = true;
            }
        }
        let current = snap.own_channel().unwrap().id;
        let ids: Vec<u64> = move_targets(&snap, current)
            .iter()
            .map(|(c, _)| c.id)
            .collect();
        assert!(!ids.contains(&current));
        assert!(
            snap.channels
                .iter()
                .filter(|c| c.is_spacer())
                .all(|c| !ids.contains(&c.id))
        );
        assert!(ids.contains(&4), "der Deep Channel selbst ist ein Ziel");
        let inside_deep: Vec<u64> = children_of(&snap.channels, 4)
            .iter()
            .map(|c| c.id)
            .collect();
        assert!(!inside_deep.is_empty() && inside_deep.iter().all(|id| !ids.contains(id)));
        // Tiefe folgt dem Baum: Kinder stehen eine Ebene tiefer als ihr Elternkanal.
        for (channel, depth) in move_targets(&snap, current) {
            if let Some((_, parent_depth)) = move_targets(&snap, current)
                .into_iter()
                .find(|(c, _)| c.id == channel.parent)
            {
                assert_eq!(depth, parent_depth + 1);
            }
        }
    }

    #[test]
    fn rows_follow_the_server_order_and_collapse() {
        // Kanaele in Serverreihenfolge, Leute nach Rederecht, dann Name.
        let snap = demo::snapshot();
        let mut st = TreeState::default();
        let all = keys(&rows(&snap, &st));
        assert_eq!(
            all[..8],
            [
                "0#1", "0#2", "1@Anduin", "0#3", "0#4", "1#5", "2@Arthas", "2@Jaina"
            ]
        );
        st.toggle(4);
        let folded = keys(&rows(&snap, &st));
        assert!(!folded.iter().any(|k| k == "1#5"), "{folded:?}");
        assert!(folded.contains(&"0#7".to_owned()));
        st.toggle(4);
        assert_eq!(keys(&rows(&snap, &st)), all);
    }

    #[test]
    fn activation_joins_channels_and_opens_chats() {
        let snap = demo::snapshot();
        let all = rows(&snap, &TreeState::default());
        assert_eq!(activation(&all[0]), None, "Spacer betritt man nicht");
        assert_eq!(activation(&all[1]), Some(Activation::Join(2)));
        let me = all
            .iter()
            .find(|r| matches!(r, Row::Client { client, .. } if client.is_self))
            .unwrap();
        assert_eq!(activation(me), None, "mit sich selbst schreibt man nicht");
        assert_eq!(activation(&all[2]), Some(Activation::OpenChat(5)));
        assert_eq!(all[2].selection(), Selection::Client(5));
        assert_eq!(all[1].selection(), Selection::Channel(2));
    }

    #[test]
    fn marks_pills_and_occupancy() {
        crate::locale::german_for_tests();
        let snap = demo::snapshot();
        let thrall = snap.client(1).unwrap();
        assert_eq!(marks(thrall, &snap), [Mark::Owner]);
        let jaina = snap.client(2).unwrap();
        assert_eq!(marks(jaina, &snap), [Mark::Stream(StreamKind::Radio)]);
        let illidan = snap.client(6).unwrap();
        assert_eq!(marks(illidan, &snap), [Mark::Vpn]);
        let uther = snap.client(8).unwrap();
        assert!(marks(uther, &snap).contains(&Mark::Away));
        let mut admin = thrall.clone();
        admin.role = Role::Admin;
        admin.input_muted = true;
        admin.output_muted = true;
        assert_eq!(marks(&admin, &snap), [Mark::MicMuted, Mark::SpeakerMuted]);
        assert_eq!(pills(&admin), ["Admin"]);
        admin.role = Role::Guest;
        assert_eq!(pills(&admin), ["Gast"]);
        let icc = snap.channel(5).unwrap();
        assert_eq!(occupancy(icc, 4), "4/25");
        let hall = snap.channel(2).unwrap();
        assert_eq!(occupancy(hall, 0), "");
        assert_eq!(occupancy(hall, 2), "2");
        assert!(streams_in(&snap, 5));
        let mut quiet = snap.clone();
        quiet.streams = vec![StreamInfo {
            owner: 99,
            ..snap.streams[0].clone()
        }];
        assert!(!streams_in(&quiet, 5));
    }

    #[test]
    fn spacers_are_lines_or_text() {
        let snap = demo::snapshot();
        let mut spacer = snap.channel(1).unwrap().clone();
        spacer.name = "[spacer]---".into();
        assert_eq!(spacer_look(&spacer), SpacerLook::Line);
        spacer.name = "[cspacer]Raids".into();
        assert_eq!(spacer_look(&spacer), SpacerLook::Centered("Raids".into()));
        spacer.name = "[spacer]Raids".into();
        assert_eq!(spacer_look(&spacer), SpacerLook::Left("Raids".into()));
    }

    #[test]
    fn the_avatar_colour_follows_the_fingerprint() {
        let snap = demo::snapshot();
        let mut c = snap.client(1).unwrap().clone();
        assert_eq!(avatar_key(&c), c.fingerprint);
        c.fingerprint.clear();
        assert_eq!(avatar_key(&c), "Thrall");
    }

    #[test]
    fn deep_channels_collapse_outside_and_reroot_inside() {
        let mut snap = demo::snapshot();
        // Raids (4) wird Deep Channel mit 4 Leuten im Unterkanal 5 (ICC) + 1 direkt in 4.
        snap.channels
            .iter_mut()
            .find(|c| c.id == 4)
            .unwrap()
            .is_deep = true;
        // Anduin direkt in den Deep Channel 4 setzen.
        snap.clients.iter_mut().find(|c| c.id == 5).unwrap().channel = 4;
        // Unterkanal 6 (Naxx) wird ein verschachtelter Deep Channel.
        snap.channels
            .iter_mut()
            .find(|c| c.id == 6)
            .unwrap()
            .is_deep = true;

        // Aussenansicht: Raids zeigt 5 Mitglieder gesammelt, Unterkanaele bleiben verborgen.
        let mut st = TreeState::default();
        let outer = keys(&rows(&snap, &st));
        assert!(outer.contains(&"0D#4(5)".to_owned()), "{outer:?}");
        assert!(!outer.iter().any(|k| k.contains("#5")), "{outer:?}");
        assert!(!outer.iter().any(|k| k.contains("#6")), "{outer:?}");

        // sync erkennt, dass Thrall (id=1) in Kanal 5 (unter Deep Channel 4) ist.
        st.sync(&snap);
        assert_eq!(st.root, 4);

        // Innenansicht: direkte Mitglieder (Anduin) auf Tiefe 0, dann ICC (#5) auf Tiefe 0
        // mit seinen Leuten auf Tiefe 1, und Naxx (#6) als verschachtelter Deep Channel.
        let inner = keys(&rows(&snap, &st));
        assert_eq!(
            inner,
            [
                "0@Anduin",
                "0#5",
                "1@Arthas",
                "1@Jaina",
                "1@Sylvanas",
                "1@Thrall",
                "0D#6(0)"
            ]
        );

        // Zurueck-Knopf geht auf Server-Root, ohne dass sync es sofort ueberschreibt.
        st.leave_deep(&snap);
        assert_eq!(st.root, 0);
        st.sync(&snap);
        assert_eq!(st.root, 0);

        // Erneutes Oeffnen per enter_deep und verschachteltes Zurueck.
        st.enter_deep(6);
        assert_eq!(st.root, 6);
        st.leave_deep(&snap);
        assert_eq!(st.root, 4);

        // Verliert Kanal 4 das is_deep-Flag, faellt root automatisch zurueck.
        snap.channels
            .iter_mut()
            .find(|c| c.id == 4)
            .unwrap()
            .is_deep = false;
        st.sync(&snap);
        assert_eq!(st.root, 0);
    }
}
