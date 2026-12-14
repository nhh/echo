//! Was der Chat weiss, ohne zu zeichnen (wie die Felder von `ChatPane.cs`):
//! die Zeilen aller Gespraeche in ihrer Reihenfolge, die Gespraeche selbst
//! (Kanal, je Gegenueber ein privates) mit ungelesenen
//! Nachrichten, welches offen ist und wo die Linie "Neu" steht. Die
//! Zeichnung liest das in [`super::chat_view`].

use rust_i18n::t;
use std::collections::{HashMap, HashSet};

use echo_core::{ChatArchive, ChatLine, ChatScope, Reaction, SystemKind};

/// So viele Zeilen behaelt der Chat; aeltere fallen vorne heraus.
pub const MAX_LINES: usize = 2000;

/// Ein Gespraech in der Leiste ueber dem Verlauf.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conversation {
    pub kind: ConversationKind,
    pub name: String,
    pub unread: u32,
    /// Die erste Nachricht, die ungelesen ankam; beim Oeffnen steht davor
    /// die Linie "Neu" (echo-109).
    first_unread: Option<LineKey>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConversationKind {
    Channel,
    /// Mit dem Fingerabdruck des Gegenuebers.
    Private(String),
}

/// Woran eine Zeile wiedererkannt wird: Archiv und Nummer, bei
/// Systemzeilen ihre Stelle beim Ankommen.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum LineKey {
    Archived(ChatArchive, i64),
    Local(u64),
}

/// Der Stand des Chats.
#[derive(Debug)]
pub struct ChatModel {
    lines: Vec<(LineKey, ChatLine)>,
    known: HashSet<(ChatArchive, i64)>,
    conversations: Vec<Conversation>,
    active: usize,
    current_channel: u64,
    new_since: Option<LineKey>,
    next_local: u64,
    /// Steigt mit jeder Aenderung, die die Anzeige betrifft; die Ansicht
    /// rechnet ihr Layout nur dann neu.
    revision: u64,
    /// Je Archiv, ob aeltere Nachrichten gerade kommen oder es keine gibt.
    older: HashMap<ChatArchive, Older>,
}

/// Wie es um das Nachladen eines Archivs steht.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Older {
    Loading,
    /// Der Server hatte nichts Aelteres mehr.
    Exhausted,
}

/// Stelle des Kanals in [`ChatModel::conversations`]: der Kanal ist das
/// uebliche Ziel und steht vorn. Einen Serverchat gibt es nicht mehr, ihn
/// ersetzt die Timeline (echo-287).
const CHANNEL: usize = 0;

impl Default for ChatModel {
    fn default() -> Self {
        Self {
            lines: Vec::new(),
            known: HashSet::new(),
            conversations: vec![Conversation::new(
                ConversationKind::Channel,
                &t!("chat.channel"),
            )],
            active: CHANNEL,
            current_channel: 0,
            new_since: None,
            next_local: 0,
            revision: 0,
            older: HashMap::new(),
        }
    }
}

impl Conversation {
    fn new(kind: ConversationKind, name: &str) -> Self {
        Self {
            kind,
            name: name.to_owned(),
            unread: 0,
            first_unread: None,
        }
    }
}

impl ChatModel {
    #[must_use]
    pub fn conversations(&self) -> &[Conversation] {
        &self.conversations
    }

    #[must_use]
    pub fn active(&self) -> usize {
        self.active
    }

    #[must_use]
    pub fn active_kind(&self) -> &ConversationKind {
        &self.conversations[self.active].kind
    }

    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Wo im offenen Gespraech die Linie "Neu" steht.
    #[must_use]
    pub fn new_since(&self) -> Option<&LineKey> {
        self.new_since.as_ref()
    }

    /// Der Kanal, in dem man ist: "Kanal" zeigt nur dessen Verlauf.
    pub fn set_current_channel(&mut self, channel: u64) {
        if self.current_channel != channel {
            self.current_channel = channel;
            self.revision += 1;
        }
    }

    /// Oeffnet ein Gespraech; es gilt als gelesen.
    pub fn activate(&mut self, index: usize) {
        if index >= self.conversations.len() || index == self.active {
            return;
        }
        self.active = index;
        self.mark_read();
    }

    /// Oeffnet das private Gespraech mit `peer` (und legt es an).
    pub fn open_private(&mut self, peer: &str, name: &str) {
        let index = self.private_index(peer, name);
        self.activate(index);
    }

    /// Das Archiv des offenen Gespraechs; `None` im Kanal ohne Kanal.
    #[must_use]
    pub fn active_archive(&self) -> Option<ChatArchive> {
        match self.active_kind() {
            ConversationKind::Channel => {
                (self.current_channel != 0).then(|| ChatArchive::channel(self.current_channel))
            }
            ConversationKind::Private(peer) => Some(ChatArchive::private(peer)),
        }
    }

    /// Ob im offenen Gespraech noch Aelteres kommen kann.
    #[must_use]
    pub fn has_older(&self) -> bool {
        self.active_archive()
            .is_some_and(|a| self.older.get(&a) != Some(&Older::Exhausted))
    }

    /// Die Seite vor der aeltesten Nachricht des offenen Gespraechs, wenn
    /// nicht schon eine unterwegs ist oder es nichts mehr gibt. Merkt sich
    /// die Anfrage, bis [`Self::add_older`] die Antwort bringt.
    pub fn want_older(&mut self) -> Option<(ChatArchive, i64)> {
        let archive = self.active_archive()?;
        if self.older.contains_key(&archive) {
            return None;
        }
        let before = self
            .lines
            .iter()
            .filter(|(_, l)| l.archive == archive && l.seq > 0)
            .map(|(_, l)| l.seq)
            .min()
            .unwrap_or(i64::MAX);
        self.older.insert(archive.clone(), Older::Loading);
        Some((archive, before))
    }

    /// Aeltere Nachrichten; leer heisst, es gibt keine mehr.
    pub fn add_older(&mut self, archive: ChatArchive, lines: Vec<ChatLine>) {
        if lines.is_empty() {
            self.older.insert(archive, Older::Exhausted);
            self.revision += 1;
            return;
        }
        self.older.remove(&archive);
        self.load(lines);
    }

    /// Schliesst ein privates Gespraech; der Kanal bleibt.
    pub fn close(&mut self, index: usize) {
        let private = self
            .conversations
            .get(index)
            .is_some_and(|c| matches!(c.kind, ConversationKind::Private(_)));
        if !private {
            return;
        }
        self.conversations.remove(index);
        if self.active == index {
            self.active = CHANNEL;
            self.new_since = None;
        } else if self.active > index {
            self.active -= 1;
        }
        self.revision += 1;
    }

    /// Vergisst alle Zeilen, etwa beim neuen Verbinden; die Gespraeche bleiben.
    pub fn clear(&mut self) {
        self.lines.clear();
        self.known.clear();
        self.older.clear();
        self.new_since = None;
        for c in &mut self.conversations {
            c.unread = 0;
            c.first_unread = None;
        }
        self.revision += 1;
    }

    /// Der Verlauf beim Verbinden: zaehlt nicht als ungelesen.
    pub fn load(&mut self, history: Vec<ChatLine>) {
        for line in history {
            self.insert(line, true);
        }
    }

    /// Eine neue Zeile; liefert false, wenn sie schon da war
    /// oder ein alter Server sie in den Serverchat schickt (echo-287).
    pub fn add(&mut self, line: ChatLine) -> bool {
        self.insert(line, false)
    }

    /// Der neue Stand der Reaktionen einer Nachricht; false, wenn sie
    /// nicht geladen ist.
    pub fn set_reactions(
        &mut self,
        archive: &ChatArchive,
        seq: i64,
        reactions: Vec<Reaction>,
    ) -> bool {
        let Some((_, line)) = self
            .lines
            .iter_mut()
            .find(|(_, l)| l.seq == seq && l.archive == *archive)
        else {
            return false;
        };
        line.reactions = reactions;
        self.revision += 1;
        true
    }

    /// Eine Meldung des Clients selbst.
    pub fn system(&mut self, kind: SystemKind, text: &str) {
        self.add(ChatLine::system(kind, text));
    }

    /// Die Zeilen des offenen Gespraechs in ihrer Reihenfolge.
    pub fn visible(&self) -> impl Iterator<Item = &(LineKey, ChatLine)> {
        let kind = &self.conversations[self.active].kind;
        self.lines
            .iter()
            .filter(move |(_, line)| self.belongs(line, kind))
    }

    fn insert(&mut self, line: ChatLine, silent: bool) -> bool {
        // Serverzeilen eines alten Servers verwerfen (echo-287), bevor sie
        // als ungelesen zaehlen, einen Ton ausloesen oder `MAX_LINES` belegen.
        if line.archive.scope == ChatScope::Server {
            return false;
        }
        let key = if line.seq > 0 {
            if !self.known.insert((line.archive.clone(), line.seq)) {
                return false;
            }
            LineKey::Archived(line.archive.clone(), line.seq)
        } else {
            self.next_local += 1;
            LineKey::Local(self.next_local)
        };
        if !silent && !line.own && line.archive.scope != ChatScope::System {
            let target = match line.archive.scope {
                ChatScope::Private => Some(self.private_index(&line.archive.peer, &line.peer_name)),
                ChatScope::Channel => Some(CHANNEL),
                ChatScope::Server | ChatScope::System => None,
            };
            if let Some(target) = target.filter(|t| *t != self.active) {
                let c = &mut self.conversations[target];
                c.unread += 1;
                c.first_unread.get_or_insert_with(|| key.clone());
            }
        } else if line.archive.scope == ChatScope::Private {
            // Auch eigene und alte Nachrichten oeffnen ihr Gespraech.
            self.private_index(&line.archive.peer, &line.peer_name);
        }
        let at = self.insertion_point(&line);
        self.lines.insert(at, (key, line));
        if self.lines.len() > MAX_LINES {
            let excess = self.lines.len() - MAX_LINES;
            self.lines.drain(..excess);
        }
        self.revision += 1;
        true
    }

    /// Ans Ende, ausser es stehen schon juengere Nachrichten desselben
    /// Archivs da (das Nachholen kam nach einer neuen).
    fn insertion_point(&self, line: &ChatLine) -> usize {
        let mut at = self.lines.len();
        if line.seq == 0 {
            return at;
        }
        for (i, (_, other)) in self.lines.iter().enumerate().rev() {
            if other.seq == 0 || other.archive != line.archive {
                continue;
            }
            if other.seq < line.seq {
                break;
            }
            at = i;
        }
        at
    }

    fn private_index(&mut self, peer: &str, name: &str) -> usize {
        let found = self
            .conversations
            .iter()
            .position(|c| c.kind == ConversationKind::Private(peer.to_owned()));
        let Some(i) = found else {
            let shown = if name.is_empty() { peer } else { name };
            self.conversations.push(Conversation::new(
                ConversationKind::Private(peer.to_owned()),
                shown,
            ));
            self.revision += 1;
            return self.conversations.len() - 1;
        };
        if !name.is_empty() && self.conversations[i].name != name {
            name.clone_into(&mut self.conversations[i].name);
            self.revision += 1;
        }
        i
    }

    fn mark_read(&mut self) {
        let c = &mut self.conversations[self.active];
        self.new_since = c.first_unread.take();
        c.unread = 0;
        self.revision += 1;
    }

    /// "Kanal" zeigt nur den Kanal, in dem man ist (echo-182);
    /// Systemzeilen gehoeren ueberall hin.
    fn belongs(&self, line: &ChatLine, kind: &ConversationKind) -> bool {
        match (&line.archive.scope, kind) {
            (ChatScope::System, _) => true,
            (ChatScope::Private, ConversationKind::Private(peer)) => &line.archive.peer == peer,
            (ChatScope::Channel, ConversationKind::Channel) => {
                line.archive.channel == 0 || line.archive.channel == self.current_channel
            }
            _ => false,
        }
    }
}

/// Der Platzhalter der Eingabe fuer das offene Gespraech.
#[must_use]
pub fn placeholder(conversation: &Conversation, connected: bool, sending: usize) -> String {
    if !connected {
        return t!("chat.not_connected").into_owned();
    }
    match sending {
        0 => {}
        1 => return t!("chat.sending_one").into_owned(),
        n => return t!("chat.sending_many", n = n).into_owned(),
    }
    match &conversation.kind {
        ConversationKind::Channel => t!("chat.to_channel").into_owned(),
        ConversationKind::Private(_) => t!("chat.to_person", name = conversation.name).into_owned(),
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use super::*;

    fn unread(chat: &ChatModel) -> u32 {
        chat.conversations().iter().map(|c| c.unread).sum()
    }

    fn line(archive: ChatArchive, from: &str, text: &str, seq: i64) -> ChatLine {
        ChatLine {
            time: SystemTime::UNIX_EPOCH + Duration::from_secs(u64::try_from(seq).unwrap() * 60),
            archive,
            from: from.to_owned(),
            text: text.to_owned(),
            own: false,
            peer_name: String::new(),
            kind: None,
            image: None,
            seq,
            reactions: Vec::new(),
        }
    }

    #[test]
    fn reactions_replace_those_of_their_message() {
        let mut chat = ChatModel::default();
        chat.set_current_channel(3);
        chat.add(line(ChatArchive::channel(3), "A", "gg", 1));
        let thumbs = vec![echo_core::Reaction {
            emoji: "👍".into(),
            by: vec!["B".into()],
            mine: false,
        }];
        let before = chat.revision();
        assert!(chat.set_reactions(&ChatArchive::channel(3), 1, thumbs.clone()));
        assert!(chat.revision() > before);
        assert_eq!(chat.visible().next().unwrap().1.reactions, thumbs);
        assert!(!chat.set_reactions(&ChatArchive::channel(4), 1, Vec::new()));
    }

    fn texts(chat: &ChatModel) -> Vec<String> {
        chat.visible().map(|(_, l)| l.text.clone()).collect()
    }

    #[test]
    fn the_channel_conversation_shows_only_the_current_channel() {
        let mut chat = ChatModel::default();
        chat.set_current_channel(5);
        chat.add(line(ChatArchive::channel(5), "Jaina", "hier", 1));
        chat.add(line(ChatArchive::channel(6), "Arthas", "woanders", 1));
        assert!(!chat.add(line(ChatArchive::server(), "Anduin", "server", 1)));
        chat.system(SystemKind::Info, "Verbunden");
        assert_eq!(texts(&chat), ["hier", "Verbunden"]);
        assert_eq!(*chat.active_kind(), ConversationKind::Channel);
        assert_eq!(unread(&chat), 0, "alte Serverzeilen zaehlen nicht");
    }

    #[test]
    fn older_pages_are_asked_once_and_end_when_empty() {
        let mut chat = ChatModel::default();
        chat.set_current_channel(5);
        let archive = ChatArchive::channel(5);
        chat.add(line(archive.clone(), "A", "neu", 7));
        assert_eq!(chat.want_older(), Some((archive.clone(), 7)));
        // Solange die Antwort fehlt, keine zweite Anfrage.
        assert_eq!(chat.want_older(), None);
        chat.add_older(archive.clone(), vec![line(archive.clone(), "A", "alt", 3)]);
        assert_eq!(texts(&chat), ["alt", "neu"]);
        assert_eq!(chat.want_older(), Some((archive.clone(), 3)));
        chat.add_older(archive, Vec::new());
        assert!(!chat.has_older());
        assert_eq!(chat.want_older(), None);
    }

    #[test]
    fn without_a_channel_nothing_older_is_asked() {
        let mut chat = ChatModel::default();
        assert_eq!(chat.active_archive(), None);
        assert_eq!(chat.want_older(), None);
        chat.open_private("abc", "Jaina");
        assert_eq!(
            chat.want_older(),
            Some((ChatArchive::private("abc"), i64::MAX))
        );
    }

    #[test]
    fn only_private_conversations_close() {
        let mut chat = ChatModel::default();
        chat.open_private("abc", "Jaina");
        chat.open_private("def", "Thrall");
        assert_eq!(chat.active(), 2);
        chat.close(CHANNEL);
        assert_eq!(chat.conversations().len(), 3);
        chat.close(1);
        assert_eq!(chat.active(), 1, "das offene Gespraech rueckt nach");
        assert_eq!(chat.conversations()[1].name, "Thrall");
        chat.close(1);
        assert_eq!(chat.active(), CHANNEL);
        assert_eq!(chat.conversations().len(), 1);
    }

    #[test]
    fn placeholders_name_the_conversation() {
        crate::locale::german_for_tests();
        let mut chat = ChatModel::default();
        chat.open_private("abc", "Jaina");
        let c = chat.conversations();
        assert_eq!(placeholder(&c[0], true, 0), "Nachricht an den Kanal");
        assert_eq!(placeholder(&c[1], true, 0), "Nachricht an Jaina");
        assert_eq!(placeholder(&c[1], false, 0), "Nicht verbunden");
        assert_eq!(placeholder(&c[0], true, 1), "Bild wird gesendet …");
        assert_eq!(placeholder(&c[0], true, 3), "3 Bilder werden gesendet …");
    }

    #[test]
    fn duplicates_are_dropped_and_late_lines_sorted_in() {
        let mut chat = ChatModel::default();
        let room = ChatArchive::channel(2);
        chat.set_current_channel(2);
        assert!(chat.add(line(room.clone(), "A", "zwei", 2)));
        assert!(!chat.add(line(room.clone(), "A", "zwei", 2)));
        chat.add(line(room.clone(), "A", "eins", 1));
        chat.add(line(room, "A", "drei", 3));
        assert_eq!(texts(&chat), ["eins", "zwei", "drei"]);
    }

    #[test]
    fn unread_counts_until_opened_and_marks_new() {
        let mut chat = ChatModel::default();
        let pm = ChatArchive::private("SHA256:x");
        chat.add(line(pm.clone(), "Anduin", "a", 1));
        chat.add(line(pm.clone(), "Anduin", "b", 2));
        assert_eq!(chat.conversations()[1].unread, 2);
        assert_eq!(unread(&chat), 2);
        chat.activate(1);
        assert_eq!(chat.conversations()[1].unread, 0);
        assert_eq!(chat.new_since(), Some(&LineKey::Archived(pm, 1)));
        let mut own = line(ChatArchive::channel(0), "Thrall", "selbst", 3);
        own.own = true;
        chat.add(own);
        assert_eq!(unread(&chat), 0, "eigene Zeilen sind gelesen");
    }

    #[test]
    fn private_lines_open_their_conversation() {
        let mut chat = ChatModel::default();
        let mut pm = line(ChatArchive::private("SHA256:x"), "Sylvanas", "hallo", 1);
        pm.peer_name = "Sylvanas".into();
        chat.load(vec![pm]);
        assert_eq!(chat.conversations().len(), 2);
        assert_eq!(chat.conversations()[1].name, "Sylvanas");
        assert_eq!(chat.conversations()[1].unread, 0, "Verlauf ist gelesen");
        let mut again = line(ChatArchive::private("SHA256:x"), "Sylvanas", "noch da?", 2);
        again.peer_name = "Sylvia".into();
        chat.add(again);
        assert_eq!(chat.conversations()[1].unread, 1);
        assert_eq!(chat.conversations()[1].name, "Sylvia");
        chat.open_private("SHA256:x", "");
        assert_eq!(texts(&chat), ["hallo", "noch da?"]);
        chat.open_private("SHA256:neu", "");
        assert_eq!(chat.conversations()[2].name, "SHA256:neu");
        chat.activate(99);
        assert_eq!(chat.active(), 2);
    }

    #[test]
    fn clear_keeps_conversations_and_old_lines_fall_out() {
        let mut chat = ChatModel::default();
        for i in 0..=i64::try_from(MAX_LINES).unwrap() {
            chat.add(line(ChatArchive::channel(0), "A", &i.to_string(), i + 1));
        }
        assert_eq!(chat.visible().count(), MAX_LINES);
        assert_eq!(texts(&chat)[0], "1");
        let before = chat.revision();
        chat.clear();
        assert!(chat.revision() > before);
        assert_eq!(chat.visible().count(), 0);
        assert_eq!(chat.conversations().len(), 1);
        assert!(chat.add(line(ChatArchive::channel(0), "A", "wieder", 5)));
    }
}
