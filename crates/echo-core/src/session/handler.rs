//! Was der Server schickt: Antworten an ihre Anfrage, Ereignisse in Modell
//! und Queue, Nachrichten in den Spiegel.

use crate::chat::unix_millis;

use echo_protocol::{ChatMessageDto, Envelope, LeaveReason, Message, ReactionDto, VideoDto};
use echo_storage::{ArchivedImage, ArchivedMessage, ArchivedReaction, ArchivedVideo};

use super::Session;
use crate::chat::{
    ChatArchive, ChatImage, ChatLine, ChatScope, ChatVideo, CustomEmoji, Reaction, group_reactions,
};
use crate::events::EventKind;
use crate::mirror::Entry;
use crate::timeline::Post;
use crate::{DisconnectReason, Notice};

/// So viele Seiten holt ein Nachholen hoechstens; wer laenger weg war,
/// bekommt nur die neueste Seite, der Rest kommt beim Hochscrollen.
const MAX_SYNC_PAGES: u32 = 5;

/// So viele Nachrichten je Archiv zeigt der Verlauf beim Verbinden.
pub(crate) const SHOWN_ON_CONNECT: u32 = 200;

impl Session {
    pub(super) fn handle(&self, envelope: Envelope) {
        let Envelope {
            request_id,
            message,
        } = envelope;
        // Die Antwort auf OpenBoard vor den Formen, die gleich danach als
        // Ereignisse kommen: die Oberflaeche muss das Oeffnen zuerst sehen
        // (echo-183).
        if let Message::BoardSnapshot {
            board_id,
            name,
            participants,
        } = &message
        {
            self.publish(EventKind::BoardOpened {
                board_id: board_id.clone(),
                name: name.clone(),
                participants: participants.clone(),
            });
        }
        // Alles mit einer Anfrage-Id ist eine Antwort, egal welcher Typ;
        // Ereignisse tragen nie eine (echo-48).
        if request_id > 0 {
            self.resolve(request_id, message);
            return;
        }
        match message {
            Message::ChannelAdded { channel } | Message::ChannelChanged { channel } => {
                self.mutate(|m| {
                    m.channels.insert(channel.id, channel);
                });
            }
            Message::ChannelRemoved { channel_id } => self.mutate(|m| {
                m.channels.remove(&channel_id);
            }),
            Message::ClientChanged { client } => self.mutate(|m| {
                m.clients.insert(client.id, client);
            }),
            stream @ (Message::StreamStarted { .. }
            | Message::StreamEnded { .. }
            | Message::KeyframeRequest { .. }
            | Message::CinemaState { .. }
            | Message::CinemaControlEvent { .. }) => self.stream_event(stream),
            Message::ClientJoined { client } => self.client_joined(client),
            Message::ClientLeft {
                client_id,
                reason,
                detail,
            } => self.client_left(client_id, reason, detail.as_deref()),
            Message::ClientMoved {
                client_id,
                channel_id,
                invoker_id,
            } => {
                self.client_moved(client_id, channel_id, invoker_id);
            }
            Message::ChatEvent {
                archive, message, ..
            } => {
                let archive = ChatArchive::from_wire(&archive);
                self.take(&archive, vec![entry(&message)]);
            }
            Message::Reactions {
                archive,
                seq,
                reactions,
            } => self.reacted(&archive, seq, &reactions),
            Message::Emojis { emojis } => self.emojis(emojis),
            profile @ (Message::Avatars { .. }
            | Message::ProfileChanged { .. }
            | Message::ServerPicture { .. }) => self.profile_event(profile),
            Message::PostChanged { post } => {
                let post = Post::from_wire(&post, self.own_fingerprint());
                self.publish(EventKind::PostChanged(post));
            }
            Message::PostDeleted { post } => self.publish(EventKind::PostDeleted(post)),
            Message::DmConversations { conversations } => self.conversations(conversations),
            Message::Poked {
                from_id,
                from_name,
                text,
            } => {
                self.publish(EventKind::Poke {
                    from_id,
                    from: from_name,
                    text,
                });
            }
            Message::FilesChanged => self.publish(EventKind::FilesChanged),
            Message::ApprovalsChanged { pending } => {
                self.publish(EventKind::ApprovalsChanged { pending });
            }
            board @ (Message::BoardsChanged { .. }
            | Message::BoardEdited { .. }
            | Message::BoardPresence { .. }
            | Message::BoardPointerMoved { .. }) => self.board_event(board),
            Message::Kicked {
                from_server,
                reason,
                invoker_name,
                ..
            } => {
                self.kicked(from_server, &reason, invoker_name.as_deref());
            }
            // Alles andere gehoert zur Medienverbindung oder ist eine
            // Antwort ohne Anfrage.
            _ => {}
        }
    }

    /// Ereignisse laufender Streams (Radio, Kino, Bildschirm).
    fn stream_event(&self, message: Message) {
        match message {
            Message::StreamStarted { stream } => self.mutate(|m| {
                m.streams.insert(stream.id, stream);
            }),
            Message::StreamEnded { stream_id } => self.mutate(|m| {
                m.streams.remove(&stream_id);
            }),
            Message::KeyframeRequest { stream_id } => self.keyframe_requested(stream_id),
            Message::CinemaState { state } => self.publish(EventKind::CinemaState(state)),
            Message::CinemaControlEvent {
                stream_id,
                by_name,
                command,
            } => self.cinema_control_received(stream_id, by_name, command),
            _ => {}
        }
    }

    /// Nur fuer eigene Streams; um fremde muss sich ihr Besitzer kuemmern.
    fn keyframe_requested(&self, stream_id: u16) {
        let snapshot = self.snapshot();
        let own = snapshot
            .streams
            .iter()
            .find(|s| s.id == stream_id && s.owner == snapshot.own_client_id);
        if let Some(stream) = own {
            self.publish(EventKind::KeyframeRequested {
                stream_id,
                kind: stream.kind,
            });
        }
    }

    /// Nur fuer den eigenen Kinostream; der Server hat den Kanal geprueft.
    fn cinema_control_received(
        &self,
        stream_id: u16,
        by_name: String,
        command: echo_protocol::CinemaCommand,
    ) {
        let snapshot = self.snapshot();
        let is_own = snapshot
            .streams
            .iter()
            .any(|s| s.id == stream_id && s.owner == snapshot.own_client_id);
        if is_own {
            self.publish(EventKind::CinemaControl {
                stream_id,
                by_name,
                command,
            });
        }
    }

    /// Ereignisse der Tafeln (echo-183).
    fn board_event(&self, message: Message) {
        match message {
            Message::BoardsChanged { channel } => {
                self.publish(EventKind::BoardsChanged { channel });
            }
            Message::BoardEdited {
                board_id,
                by,
                changes,
            } => {
                let own = by != 0 && by == self.snapshot().own_client_id;
                self.publish(EventKind::BoardEdited {
                    board_id,
                    by,
                    own,
                    changes,
                });
            }
            Message::BoardPresence {
                board_id,
                participants,
            } => {
                self.publish(EventKind::BoardPresence {
                    board_id,
                    participants,
                });
            }
            Message::BoardPointerMoved {
                board_id,
                by,
                x,
                y,
                laser,
            } => {
                self.publish(EventKind::BoardPointer {
                    board_id,
                    by,
                    x,
                    y,
                    laser,
                });
            }
            _ => {}
        }
    }

    fn resolve(&self, request_id: u32, message: Message) {
        let Some(live) = self.live() else {
            return;
        };
        let waiting = live.pending.lock().remove(&request_id);
        if let Some(waiting) = waiting {
            // Der Wartende kann schon aufgegeben haben; dann ist die Antwort egal.
            let _ = waiting.send(message);
        }
    }

    fn client_joined(&self, client: echo_protocol::ClientDto) {
        let (id, name, channel) = (client.id, client.name.clone(), client.channel);
        self.mutate(|m| {
            m.clients.insert(client.id, client);
        });
        let snapshot = self.snapshot();
        if id != snapshot.own_client_id {
            self.publish(EventKind::ClientJoined {
                client_id: id,
                name,
                channel: snapshot.channel_name(channel),
            });
        }
    }

    fn client_left(&self, client_id: u16, reason: LeaveReason, detail: Option<&str>) {
        let name = self.client_name(client_id);
        self.mutate(|m| {
            m.clients.remove(&client_id);
        });
        self.publish(EventKind::ClientLeft {
            client_id,
            name,
            reason,
            detail: detail.unwrap_or_default().to_owned(),
        });
    }

    fn client_moved(&self, client_id: u16, channel_id: u64, invoker_id: u16) {
        let before = self.snapshot();
        let from = before
            .client(client_id)
            .map_or_default(|c| before.channel_name(c.channel));
        self.mutate(|m| {
            if let Some(client) = m.clients.get_mut(&client_id) {
                client.channel = channel_id;
            }
        });
        let invoker =
            (invoker_id != 0 && invoker_id != client_id).then(|| self.client_name(invoker_id));
        let is_self = client_id == before.own_client_id;
        self.publish(EventKind::ClientMoved {
            client_id,
            name: self.client_name(client_id),
            from,
            to: before.channel_name(channel_id),
            invoker,
            is_self,
        });
        if is_self {
            let session = self.clone();
            tokio::spawn(async move { session.sync(ChatArchive::channel(channel_id)).await });
        }
    }

    fn conversations(&self, conversations: Vec<echo_protocol::DmSummary>) {
        let mirror = self.mirror();
        for conversation in conversations {
            let archive = ChatArchive::private(&conversation.peer);
            self.shared
                .peer_names
                .lock()
                .insert(conversation.peer, conversation.peer_name);
            let known = mirror.as_ref().map_or(0, |m| m.last_seq(&archive));
            if conversation.last_seq > known {
                let session = self.clone();
                tokio::spawn(async move { session.sync(archive).await });
            }
        }
    }

    fn kicked(&self, from_server: bool, reason: &str, invoker: Option<&str>) {
        let invoker = invoker.map(str::to_owned);
        let reason = reason.to_owned();
        if from_server {
            if let Some(live) = self.live() {
                *live.kicked.lock() = Some(DisconnectReason::Kicked { invoker, reason });
            }
        } else {
            self.publish(EventKind::Info(Notice::KickedFromChannel {
                invoker,
                reason,
            }));
        }
    }

    fn client_name(&self, id: u16) -> String {
        self.snapshot()
            .client(id)
            .map_or_else(|| format!("#{id}"), |c| c.name.clone())
    }

    // --- Verlauf (echo-182) ---------------------------------------------------

    /// Holt nach, was seit der hoechsten Nummer im Spiegel dazukam. Ohne
    /// Spiegel oder nach zu langer Pause nur die neueste Seite.
    pub(super) async fn sync(&self, archive: ChatArchive) {
        let Some(wire) = archive.to_wire() else {
            return;
        };
        let mut after = self.mirror().map_or(0, |m| m.last_seq(&archive));
        let mut pages = 0;
        while after > 0 && pages < MAX_SYNC_PAGES {
            pages += 1;
            let Ok(Message::ChatHistory { messages, more, .. }) = self
                .ask(Message::SyncChat {
                    archive: wire.clone(),
                    after_seq: after,
                })
                .await
            else {
                return;
            };
            let Some(last) = messages.last().map(|m| m.seq) else {
                return;
            };
            self.take(&archive, messages.iter().map(entry).collect());
            if !more {
                return;
            }
            after = last;
        }
        if let Ok(Message::ChatHistory { messages, .. }) = self
            .ask(Message::LoadHistory {
                archive: wire,
                before_seq: i64::MAX,
            })
            .await
        {
            self.take(&archive, messages.iter().map(entry).collect());
        }
    }

    /// Neue Nachrichten: in den Spiegel und als Zeile in die Queue.
    fn take(&self, archive: &ChatArchive, entries: Vec<Entry>) {
        if let Some(mirror) = self.mirror() {
            // Der Spiegel ist nur ein Cache; ohne ihn laeuft der Chat weiter.
            let _ = mirror.store(archive, &entries);
        }
        for entry in entries {
            self.remember_peer(archive, &entry.message);
            self.publish(EventKind::Chat(self.line(archive, &entry)));
        }
    }

    /// Der Verlauf aus dem Spiegel, wie er beim Verbinden da ist:
    /// der eigene Kanal und die privaten Gespraeche, nach Zeit.
    /// Was seither neu ist, kommt danach als `Chat`-Ereignis.
    #[must_use]
    pub fn history(&self) -> Vec<ChatLine> {
        let Some(mirror) = self.mirror() else {
            return Vec::new();
        };
        // Den Serverchat ersetzt die Timeline (echo-287); sein Archiv wird
        // nicht mehr gezeigt.
        let mut archives: Vec<_> = self
            .snapshot()
            .own_channel()
            .map(|own| ChatArchive::channel(own.id))
            .into_iter()
            .collect();
        archives.extend(mirror.conversations());
        let mut lines: Vec<_> = archives
            .iter()
            .flat_map(|archive| {
                mirror
                    .before(archive, i64::MAX, SHOWN_ON_CONNECT)
                    .into_iter()
                    .map(|entry| self.line(archive, &entry))
                    .collect::<Vec<_>>()
            })
            .collect();
        lines.sort_by_key(|l| l.time);
        lines
    }

    /// Die Seite vor `before`: aus dem Spiegel, wenn er sie lueckenlos hat,
    /// sonst vom Server. Kommt als `OlderHistory`, auch leer — dann gibt es
    /// nichts Aelteres.
    pub async fn load_older(&self, archive: ChatArchive, before: i64) {
        let mirror = self.mirror();
        let mut entries = mirror
            .as_ref()
            .map_or_default(|m| m.before(&archive, before, SHOWN_ON_CONNECT));
        if !is_contiguous(&entries, before)
            && let Some(wire) = archive.to_wire()
        {
            entries = match self
                .ask(Message::LoadHistory {
                    archive: wire,
                    before_seq: before,
                })
                .await
            {
                Ok(Message::ChatHistory { messages, .. }) => messages.iter().map(entry).collect(),
                _ => Vec::new(),
            };
            if let Some(mirror) = mirror {
                let _ = mirror.store(&archive, &entries);
            }
        }
        let lines = entries.iter().map(|e| self.line(&archive, e)).collect();
        self.publish(EventKind::OlderHistory { archive, lines });
    }

    /// Der Name des Gegenuebers eines privaten Gespraechs, fuer den Reiter.
    fn remember_peer(&self, archive: &ChatArchive, message: &ArchivedMessage) {
        if archive.scope == ChatScope::Private && message.author == archive.peer {
            self.shared
                .peer_names
                .lock()
                .insert(archive.peer.clone(), message.author_name.clone());
        }
    }

    fn peer_name(&self, peer: &str) -> String {
        if let Some(name) = self.shared.peer_names.lock().get(peer) {
            return name.clone();
        }
        self.snapshot()
            .clients
            .iter()
            .find(|c| c.fingerprint == peer)
            .map_or_else(|| "Unbekannt".to_owned(), |c| c.name.clone())
    }

    fn line(&self, archive: &ChatArchive, entry: &Entry) -> ChatLine {
        let message = &entry.message;
        let own = message.author == self.own_fingerprint();
        let peer_name = match (archive.scope, own) {
            (ChatScope::Private, true) => self.peer_name(&archive.peer),
            (ChatScope::Private, false) => message.author_name.clone(),
            _ => String::new(),
        };
        ChatLine {
            time: unix_millis(message.time),
            archive: archive.clone(),
            from: message.author_name.clone(),
            author: message.author.clone(),
            text: message.text.clone(),
            own,
            peer_name,
            kind: None,
            images: entry
                .images
                .iter()
                .map(|i| ChatImage {
                    id: i.id.clone(),
                    width: u32::try_from(i.width).unwrap_or(0),
                    height: u32::try_from(i.height).unwrap_or(0),
                    size: i.size,
                })
                .collect(),
            videos: message.videos.iter().cloned().map(chat_video).collect(),
            seq: message.seq,
            reactions: self.reactions(&entry.reactions),
        }
    }

    /// Wer welches Profilbild hat (echo-372), und das des Servers (echo-379).
    fn profile_event(&self, message: Message) {
        match message {
            Message::Avatars { avatars } => {
                let avatars = avatars
                    .into_iter()
                    .map(|a| (a.fingerprint, a.image.into()))
                    .collect();
                self.publish(EventKind::Avatars(avatars));
            }
            Message::ProfileChanged {
                fingerprint,
                avatar,
            } => self.publish(EventKind::ProfileChanged {
                fingerprint,
                avatar: avatar.map(ChatImage::from),
            }),
            Message::ServerPicture { image } => {
                self.publish(EventKind::ServerPicture(image.map(ChatImage::from)));
            }
            _ => {}
        }
    }

    fn emojis(&self, emojis: Vec<echo_protocol::EmojiDto>) {
        let emojis = emojis
            .into_iter()
            .map(|e| CustomEmoji {
                name: e.name,
                image: e.image.into(),
            })
            .collect();
        self.publish(EventKind::Emojis(emojis));
    }

    /// Der neue Stand der Reaktionen: in den Spiegel und an die UI.
    fn reacted(&self, archive: &echo_protocol::ArchiveRef, seq: i64, reactions: &[ReactionDto]) {
        let archive = ChatArchive::from_wire(archive);
        let stored = archived_reactions(seq, reactions);
        if let Some(mirror) = self.mirror() {
            // Nur ein Cache, wie beim Chat.
            let _ = mirror.set_reactions(&archive, seq, &stored);
        }
        let reactions = self.reactions(&stored);
        self.publish(EventKind::Reactions {
            archive,
            seq,
            reactions,
        });
    }

    fn reactions(&self, stored: &[ArchivedReaction]) -> Vec<Reaction> {
        let own = self.own_fingerprint();
        group_reactions(
            stored
                .iter()
                .map(|r| (r.emoji.as_str(), r.author_name.as_str(), r.author == own)),
        )
    }
}

fn archived_reactions(seq: i64, reactions: &[ReactionDto]) -> Vec<ArchivedReaction> {
    reactions
        .iter()
        .flat_map(|r| {
            r.by.iter().map(move |by| ArchivedReaction {
                seq,
                emoji: r.emoji.clone(),
                author: by.fingerprint.clone(),
                author_name: by.name.clone(),
            })
        })
        .collect()
}

/// Hat der Spiegel die Seite vor `before` ohne Luecke?
fn is_contiguous(entries: &[Entry], before: i64) -> bool {
    let count = i64::try_from(entries.len()).unwrap_or(i64::MAX);
    match (entries.first(), entries.last()) {
        (Some(first), Some(last)) => {
            last.message.seq == before - 1 && first.message.seq == before - count
        }
        _ => false,
    }
}

fn archived_video(dto: VideoDto) -> ArchivedVideo {
    ArchivedVideo {
        file_id: dto.file_id,
        name: dto.name,
        size: dto.size,
        width: dto.width,
        height: dto.height,
        duration_ms: dto.duration_ms,
        poster: dto.poster,
    }
}

fn chat_video(stored: ArchivedVideo) -> ChatVideo {
    ChatVideo::from(VideoDto {
        file_id: stored.file_id,
        name: stored.name,
        size: stored.size,
        width: stored.width,
        height: stored.height,
        duration_ms: stored.duration_ms,
        poster: stored.poster,
    })
}

fn entry(message: &ChatMessageDto) -> Entry {
    Entry {
        message: ArchivedMessage {
            seq: message.seq,
            time: message.time,
            author: message.author.clone(),
            author_name: message.author_name.clone(),
            text: message.text.clone(),
            images: message.images.iter().map(|i| i.id.clone()).collect(),
            videos: message.videos.iter().cloned().map(archived_video).collect(),
        },
        images: message
            .images
            .iter()
            .map(|i| ArchivedImage {
                id: i.id.clone(),
                width: i64::from(i.width),
                height: i64::from(i.height),
                size: i.size,
            })
            .collect(),
        reactions: archived_reactions(message.seq, &message.reactions),
    }
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use super::*;

    fn at(seq: i64) -> Entry {
        entry(&ChatMessageDto {
            seq,
            time: -1000,
            author: "a".into(),
            author_name: "A".into(),
            text: String::new(),
            images: Vec::new(),
            videos: Vec::new(),
            reactions: Vec::new(),
        })
    }

    fn session(dir: &tempfile::TempDir) -> Session {
        use std::sync::Arc;
        let db = echo_storage::ClientDatabase::open(&dir.path().join("client.sqlite")).unwrap();
        Session::new(crate::session::SessionConfig {
            identity: Arc::new(echo_protocol::Identity::generate().unwrap()),
            client_db: Arc::new(db),
            mirror_root: None,
            image_cache: None,
        })
    }

    #[test]
    fn streams_come_and_go_and_only_own_ones_are_nudged() {
        use echo_protocol::{Role, StreamDto, StreamKind};

        let dir = tempfile::TempDir::new().unwrap();
        let session = session(&dir);
        session.apply_welcome(Message::Welcome {
            client_id: 7,
            server_name: "S".into(),
            welcome_message: String::new(),
            role: Role::Member,
            channels: Vec::new(),
            clients: Vec::new(),
            streams: Vec::new(),
        });
        let stream = |id, owner| StreamDto {
            id,
            owner,
            kind: StreamKind::Screen,
            title: "Bildschirm".into(),
        };
        for started in [stream(3, 7), stream(4, 8)] {
            session.handle(Envelope::event(Message::StreamStarted { stream: started }));
        }
        assert_eq!(session.snapshot().streams.len(), 2);
        assert!(
            session
                .snapshot()
                .stream_of(7, StreamKind::Screen)
                .is_some()
        );

        for stream_id in [4, 3, 99] {
            session.handle(Envelope::event(Message::KeyframeRequest { stream_id }));
        }
        let nudged: Vec<_> = std::iter::from_fn(|| session.next_event())
            .filter_map(|e| match e.kind {
                EventKind::KeyframeRequested { stream_id, kind } => Some((stream_id, kind)),
                _ => None,
            })
            .collect();
        assert_eq!(nudged, [(3, StreamKind::Screen)]);

        session.handle(Envelope::event(Message::StreamEnded { stream_id: 3 }));
        assert_eq!(session.snapshot().streams.len(), 1);
    }

    #[test]
    fn a_page_from_the_mirror_needs_no_gap() {
        assert!(is_contiguous(&[at(3), at(4)], 5));
        assert!(!is_contiguous(&[at(2), at(4)], 5));
        assert!(!is_contiguous(&[at(3)], 5));
        assert!(!is_contiguous(&[], 5));
        assert!(unix_millis(-1000) < SystemTime::UNIX_EPOCH);
    }
}
