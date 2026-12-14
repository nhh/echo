//! Der Serverbaum als Daten (wie `ServerTree.cs` ohne Zeichnen): Kanaele in
//! Serverreihenfolge, verschachtelt, darunter die Leute darin. Die Zeilen
//! entstehen als Liste ([`rows`]), die Ansicht in `ui::tree` zeichnet sie;
//! so lassen sich Aufklappen, Zeichen und Schilder ohne Bild pruefen.

use std::borrow::Cow;
use std::collections::HashSet;

use echo_core::{ChannelInfo, ClientInfo, ServerSnapshot, children_of, clients_in};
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
}

impl TreeState {
    pub fn toggle(&mut self, channel: u64) {
        if !self.collapsed.remove(&channel) {
            self.collapsed.insert(channel);
        }
    }
}

/// Eine Zeile des Baums.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Row<'a> {
    Channel {
        channel: &'a ChannelInfo,
        depth: usize,
        clients: usize,
        expandable: bool,
        expanded: bool,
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
            Row::Channel { channel, .. } => Selection::Channel(channel.id),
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
        Row::Channel { channel, .. } if !channel.is_spacer() => Some(Activation::Join(channel.id)),
        Row::Client { client, .. } if !client.is_self => Some(Activation::OpenChat(client.id)),
        _ => None,
    }
}

/// Die sichtbaren Zeilen in Reihenfolge: je Kanal erst seine Leute, dann
/// seine Unterkanaele.
#[must_use]
pub fn rows<'a>(snapshot: &'a ServerSnapshot, st: &TreeState) -> Vec<Row<'a>> {
    let mut out = Vec::new();
    walk(snapshot, st, 0, 0, &mut out);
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

/// Woran die Farbe eines Kreises haengt: der Fingerabdruck, sonst der Name.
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
    MicMuted,
    SpeakerMuted,
    Away,
}

/// Zeichen neben dem Namen: Krone fuer den Besitzer, laufende Streams,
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
                Row::Client { client, depth } => format!("{depth}@{}", client.name),
            })
            .collect()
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
}
