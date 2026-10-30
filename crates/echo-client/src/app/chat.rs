//! Was der Chat weiss, ohne zu zeichnen (wie die Felder von `ChatPane.cs`):
//! die Zeilen aller Gespraeche in ihrer Reihenfolge, die Gespraeche selbst
//! (Kanal, Server, je Gegenueber ein privates) mit ungelesenen
//! Nachrichten, welches offen ist und wo die Linie "Neu" steht. Die
//! Zeichnung liest das in [`super::chat_view`].

use std::collections::HashSet;

use echo_core::{ChatArchive, ChatLine, ChatScope, SystemKind};

/// So viele Zeilen behaelt der Chat; aeltere fallen vorne heraus.
pub(crate) const MAX_LINES: usize = 2000;

/// Ein Gespraech in der Leiste ueber dem Verlauf.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Conversation {
    pub(crate) kind: ConversationKind,
    pub(crate) name: String,
    pub(crate) unread: u32,
    /// Die erste Nachricht, die ungelesen ankam; beim Oeffnen steht davor
    /// die Linie "Neu" (echo-109).
    first_unread: Option<LineKey>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ConversationKind {
    Channel,
    Server,
    /// Mit dem Fingerabdruck des Gegenuebers.
    Private(String),
}

/// Woran eine Zeile wiedererkannt wird: Archiv und Nummer, bei
/// Systemzeilen ihre Stelle beim Ankommen.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum LineKey {
    Archived(ChatArchive, i64),
    Local(u64),
}

/// Der Stand des Chats.
#[derive(Debug)]
pub(crate) struct ChatModel {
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
}

/// Stelle des Kanals und des Servers in [`ChatModel::conversations`]: der
/// Kanal ist das uebliche Ziel und steht vorn.
const CHANNEL: usize = 0;
const SERVER: usize = 1;

impl Default for ChatModel {
    fn default() -> Self {
        Self {
            lines: Vec::new(),
            known: HashSet::new(),
            conversations: vec![
                Conversation::new(ConversationKind::Channel, "Kanal"),
                Conversation::new(ConversationKind::Server, "Server"),
            ],
            active: CHANNEL,
            current_channel: 0,
            new_since: None,
            next_local: 0,
            revision: 0,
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
    pub(crate) fn conversations(&self) -> &[Conversation] {
        &self.conversations
    }

    pub(crate) fn active(&self) -> usize {
        self.active
    }

    pub(crate) fn active_kind(&self) -> &ConversationKind {
        &self.conversations[self.active].kind
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    /// Wo im offenen Gespraech die Linie "Neu" steht.
    pub(crate) fn new_since(&self) -> Option<&LineKey> {
        self.new_since.as_ref()
    }

    /// Ungelesen in allen Gespraechen ausser dem offenen.
    pub(crate) fn unread_elsewhere(&self) -> u32 {
        self.conversations
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != self.active)
            .map(|(_, c)| c.unread)
            .sum()
    }

    /// Der Kanal, in dem man ist: "Kanal" zeigt nur dessen Verlauf.
    pub(crate) fn set_current_channel(&mut self, channel: u64) {
        if self.current_channel != channel {
            self.current_channel = channel;
            self.revision += 1;
        }
    }

    /// Oeffnet ein Gespraech; es gilt als gelesen.
    pub(crate) fn activate(&mut self, index: usize) {
        if index >= self.conversations.len() || index == self.active {
            return;
        }
        self.active = index;
        self.mark_read();
    }

    /// Oeffnet das private Gespraech mit `peer` (und legt es an).
    pub(crate) fn open_private(&mut self, peer: &str, name: &str) {
        let index = self.private_index(peer, name);
        self.activate(index);
    }

    /// Vergisst alle Zeilen, etwa beim neuen Verbinden; die Gespraeche bleiben.
    pub(crate) fn clear(&mut self) {
        self.lines.clear();
        self.known.clear();
        self.new_since = None;
        for c in &mut self.conversations {
            c.unread = 0;
            c.first_unread = None;
        }
        self.revision += 1;
    }

    /// Der Verlauf beim Verbinden: zaehlt nicht als ungelesen.
    pub(crate) fn load(&mut self, history: Vec<ChatLine>) {
        for line in history {
            self.insert(line, true);
        }
    }

    /// Eine neue Zeile; liefert false, wenn sie schon da war.
    pub(crate) fn add(&mut self, line: ChatLine) -> bool {
        self.insert(line, false)
    }

    /// Eine Meldung des Clients selbst.
    pub(crate) fn system(&mut self, kind: SystemKind, text: &str) {
        self.add(ChatLine::system(kind, text));
    }

    /// Die Zeilen des offenen Gespraechs in ihrer Reihenfolge.
    pub(crate) fn visible(&self) -> impl Iterator<Item = &(LineKey, ChatLine)> {
        let kind = &self.conversations[self.active].kind;
        self.lines
            .iter()
            .filter(move |(_, line)| self.belongs(line, kind))
    }

    fn insert(&mut self, line: ChatLine, silent: bool) -> bool {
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
                ChatScope::Server => Some(SERVER),
                ChatScope::System => None,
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
            (ChatScope::System, _) | (ChatScope::Server, ConversationKind::Server) => true,
            (ChatScope::Private, ConversationKind::Private(peer)) => &line.archive.peer == peer,
            (ChatScope::Channel, ConversationKind::Channel) => {
                line.archive.channel == 0 || line.archive.channel == self.current_channel
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use super::*;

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
        }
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
        chat.add(line(ChatArchive::server(), "Anduin", "server", 1));
        chat.system(SystemKind::Info, "Verbunden");
        assert_eq!(texts(&chat), ["hier", "Verbunden"]);
        chat.activate(SERVER);
        assert_eq!(texts(&chat), ["server", "Verbunden"]);
        assert_eq!(*chat.active_kind(), ConversationKind::Server);
    }

    #[test]
    fn duplicates_are_dropped_and_late_lines_sorted_in() {
        let mut chat = ChatModel::default();
        let server = ChatArchive::server();
        chat.activate(SERVER);
        assert!(chat.add(line(server.clone(), "A", "zwei", 2)));
        assert!(!chat.add(line(server.clone(), "A", "zwei", 2)));
        chat.add(line(server.clone(), "A", "eins", 1));
        chat.add(line(server, "A", "drei", 3));
        assert_eq!(texts(&chat), ["eins", "zwei", "drei"]);
    }

    #[test]
    fn unread_counts_until_opened_and_marks_new() {
        let mut chat = ChatModel::default();
        let first = line(ChatArchive::server(), "Anduin", "a", 1);
        chat.add(first);
        chat.add(line(ChatArchive::server(), "Anduin", "b", 2));
        assert_eq!(chat.conversations()[SERVER].unread, 2);
        assert_eq!(chat.unread_elsewhere(), 2);
        chat.activate(SERVER);
        assert_eq!(chat.conversations()[SERVER].unread, 0);
        assert_eq!(
            chat.new_since(),
            Some(&LineKey::Archived(ChatArchive::server(), 1))
        );
        let mut own = line(ChatArchive::channel(0), "Thrall", "selbst", 3);
        own.own = true;
        chat.add(own);
        assert_eq!(chat.unread_elsewhere(), 0, "eigene Zeilen sind gelesen");
    }

    #[test]
    fn private_lines_open_their_conversation() {
        let mut chat = ChatModel::default();
        let mut pm = line(ChatArchive::private("SHA256:x"), "Sylvanas", "hallo", 1);
        pm.peer_name = "Sylvanas".into();
        chat.load(vec![pm]);
        assert_eq!(chat.conversations().len(), 3);
        assert_eq!(chat.conversations()[2].name, "Sylvanas");
        assert_eq!(chat.conversations()[2].unread, 0, "Verlauf ist gelesen");
        let mut again = line(ChatArchive::private("SHA256:x"), "Sylvanas", "noch da?", 2);
        again.peer_name = "Sylvia".into();
        chat.add(again);
        assert_eq!(chat.conversations()[2].unread, 1);
        assert_eq!(chat.conversations()[2].name, "Sylvia");
        chat.open_private("SHA256:x", "");
        assert_eq!(texts(&chat), ["hallo", "noch da?"]);
        chat.open_private("SHA256:neu", "");
        assert_eq!(chat.conversations()[3].name, "SHA256:neu");
        chat.activate(99);
        assert_eq!(chat.active(), 3);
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
        assert_eq!(chat.conversations().len(), 2);
        assert!(chat.add(line(ChatArchive::channel(0), "A", "wieder", 5)));
    }
}
