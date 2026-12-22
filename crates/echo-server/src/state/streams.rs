//! Radio, Kino und Bildschirm (echo-16, echo-62, echo-18): Streams anmelden,
//! starten, beenden, zuschauen und Keyframes erbitten unter der Sperre;
//! Bilder und Ton weiterreichen ohne sie, aus dem Schnappschuss der
//! Kanalmitglieder und der Zuschauermenge des Streams.

use std::sync::Arc;
use std::time::Instant;

use bytes::Bytes;
use echo_protocol::{CinemaCommand, CinemaStateDto, Message, Rights, StreamKind};

use super::{Inner, Refusal, ServerState, broadcast};
use crate::client::Client;
use crate::streams::{MediaStream, SharedFrame};

impl ServerState {
    /// Meldet einen Stream an und gibt die Eintrittskarte aus. Die Kennung
    /// steht schon fest, damit der Client seine eigenen Rahmen erkennt.
    pub(crate) fn begin_stream(
        &self,
        by: &Client,
        kind: StreamKind,
        title: &str,
    ) -> Result<Message, Refusal> {
        let mut inner = self.inner.lock();
        if !Rights::may_stream(by.role()) {
            return Err("Keine Berechtigung.".into());
        }
        // Ein alter Stream derselben Art weicht dem neuen; die andere Art
        // laeuft weiter. Radio und Kino sind getrennte Features.
        for old in inner.streams.of(by.id()) {
            if old.kind == kind {
                end_stream_locked(&mut inner, &old);
            }
        }
        let stream_id = inner.clients.next_id().ok_or("Der Server ist voll.")?;
        let token = echo_protocol::new_nonce().map_err(|e| e.to_string())?;
        let pending = inner
            .streams
            .issue(token, stream_id, by.id(), kind, title.trim().to_owned());
        Ok(Message::StreamTicket {
            token: pending.token,
            stream_id,
        })
    }

    /// Loest ein Token der Medienverbindung ein; ab jetzt laeuft der Stream
    /// im Kanal seines Besitzers. `None`, wenn das Token nicht gilt oder der
    /// Besitzer schon fort ist.
    pub(crate) fn start_stream(&self, token: &str) -> Option<Arc<MediaStream>> {
        let mut inner = self.inner.lock();
        let pending = inner.streams.redeem(token)?;
        let owner = inner.clients.get(pending.owner)?;
        let stream = inner.streams.start(pending, owner.channel());
        broadcast(
            &inner,
            &Message::StreamStarted {
                stream: stream.to_dto(),
            },
            None,
        );
        inner.db.log_event(
            "stream",
            &format!(
                "{} startet {:?} '{}'",
                owner.name(),
                stream.kind,
                stream.title
            ),
        );
        Some(stream)
    }

    /// Die Medienverbindung ist zu: der Stream endet.
    pub(crate) fn end_stream(&self, stream: &MediaStream) {
        end_stream_locked(&mut self.inner.lock(), stream);
    }

    /// Bittet den Besitzer eines Videostreams um ein Keyframe (echo-83).
    /// `asker` ist der Zuschauer, der fragt, oder `None`, wenn der Server
    /// selbst einen Zuschauer zum Keyframe springen laesst.
    pub(crate) fn request_keyframe(&self, asker: Option<&Client>, stream_id: u16) {
        let mut inner = self.inner.lock();
        let Some(stream) = inner.streams.get(stream_id).filter(|s| s.has_video()) else {
            return;
        };
        if asker.is_none_or(|a| a.channel() == stream.channel()) {
            ask_for_keyframe(&mut inner, &stream);
        }
    }

    /// Traegt einen Zuschauer ein (echo-87) und laesst ihn mit einem ganzen
    /// Bild einsteigen, statt auf das naechste Keyframe zu warten. Beim Radio
    /// ist es ein Zuhoerer: auch Musik bekommt nur, wer reinhoert (echo-133).
    pub(crate) fn watch(&self, viewer: &Client, stream_id: u16) -> Result<(), Refusal> {
        let mut inner = self.inner.lock();
        let stream = inner
            .streams
            .get(stream_id)
            .ok_or("Diesen Stream gibt es nicht.")?;
        if stream.channel() != viewer.channel() {
            return Err("Der Stream läuft in einem anderen Kanal.".into());
        }
        if stream.add_viewer(viewer.id()) && stream.has_video() {
            ask_for_keyframe(&mut inner, &stream);
        }
        if stream.kind == StreamKind::Kino
            && let Some(state) = stream.cinema_state()
        {
            viewer.send(Message::CinemaState { state });
        }
        Ok(())
    }

    /// Aktualisiert den Zustand eines laufenden Kinostreams (nur durch den
    /// Besitzer) und verteilt ihn an alle Kanalmitglieder.
    pub(crate) fn update_cinema_state(
        &self,
        owner: &Client,
        state: CinemaStateDto,
    ) -> Result<(), Refusal> {
        let inner = self.inner.lock();
        let stream = inner
            .streams
            .get(state.stream_id)
            .filter(|s| s.kind == StreamKind::Kino && s.owner == owner.id())
            .ok_or("Diesen Kinostream besitzt du nicht.")?;
        stream.set_cinema_state(state.clone());
        let msg = Message::CinemaState { state };
        for member in inner.clients.in_channel(stream.channel()) {
            member.send(msg.clone());
        }
        Ok(())
    }

    /// WatchTogether-Steuerung: hat der Host sie freigegeben (echo-383), darf
    /// jedes Mitglied im selben Kanal abspielen, pausieren, springen oder die
    /// Tonspur wechseln. Der Server traegt den Namen des Ausloesers ein und
    /// reicht an den Host weiter.
    pub(crate) fn control_cinema(
        &self,
        actor: &Client,
        stream_id: u16,
        command: CinemaCommand,
    ) -> Result<(), Refusal> {
        let inner = self.inner.lock();
        let stream = inner
            .streams
            .get(stream_id)
            .filter(|s| s.kind == StreamKind::Kino)
            .ok_or("Diesen Kinostream gibt es nicht.")?;
        if stream.channel() != actor.channel() {
            return Err("Der Kinostream läuft in einem anderen Kanal.".into());
        }
        if !stream.cinema_state().is_some_and(|s| s.shared_control) {
            return Err("Diesen Film steuert nur, wer ihn zeigt.".into());
        }
        let Some(owner) = inner.clients.get(stream.owner) else {
            return Err("Der Host ist nicht mehr verbunden.".into());
        };
        owner.send(Message::CinemaControlEvent {
            stream_id,
            by_name: actor.name(),
            command,
        });
        Ok(())
    }

    /// Traegt einen Zuschauer aus. Einen Stream, der schon zu Ende ist,
    /// schaut ohnehin niemand mehr; das ist kein Fehler.
    pub(crate) fn unwatch(&self, viewer: &Client, stream_id: u16) {
        if let Some(stream) = self.inner.lock().streams.get(stream_id) {
            stream.remove_viewer(viewer.id());
        }
    }

    /// Der laufende Tonstream `stream_id` (Radio oder Kino), wenn er `owner`
    /// gehoert. Ton als Datagramm traegt die Kennung selbst und wird nur so
    /// dem Stream zugeordnet (echo-146, echo-147).
    pub(crate) fn sound_stream_of(
        &self,
        owner: &Client,
        stream_id: u16,
    ) -> Option<Arc<MediaStream>> {
        self.inner
            .lock()
            .streams
            .get(stream_id)
            .filter(|s| s.has_sound() && s.owner == owner.id())
    }

    /// Ein Tonpaket mit der Kennung des Streams als Absender, an die, die es
    /// wollen; ohne Sperre.
    pub(crate) fn forward_sound(&self, stream: &MediaStream, frame: &Bytes) {
        if stream.is_ended() || !stream.allow_sound() {
            return;
        }
        let viewers = stream.viewers();
        let members = self.members();
        for member in members.get(&stream.channel()).into_iter().flatten() {
            if !member.output_muted() && stream.wants_sound(&viewers, member.id()) {
                member.send_voice(frame);
            }
        }
    }

    /// Ein Bild an die Zuschauer, ohne Sperre; alle teilen sich den Puffer
    /// (echo-80).
    ///
    /// Zuschauer UND im Kanal: wer den Kanal wechselt, bleibt eingetragen,
    /// bekommt aber nichts mehr. Ziehen Besitzer und Zuschauer zusammen um,
    /// geht das Bild ohne neue Anmeldung weiter.
    pub(crate) fn forward_video(&self, stream: &MediaStream, frame: &SharedFrame) {
        let viewers = stream.viewers();
        if viewers.is_empty() || stream.is_ended() {
            return;
        }
        let members = self.members();
        for member in members.get(&stream.channel()).into_iter().flatten() {
            if viewers.contains(&member.id()) && member.queue_video(frame.clone()) {
                // Seine Warteschlange lief ueber; er steigt am naechsten
                // Keyframe wieder ein.
                self.request_keyframe(None, stream.id);
            }
        }
    }
}

/// Endet den Stream, und alle erfahren es.
pub(super) fn end_stream_locked(inner: &mut Inner, stream: &MediaStream) {
    if inner.streams.end(stream) {
        broadcast(
            inner,
            &Message::StreamEnded {
                stream_id: stream.id,
            },
            None,
        );
    }
}

/// Der Besitzer geht; seine Streams hoeren auf.
pub(super) fn end_streams_of(inner: &mut Inner, owner: u16) {
    for stream in inner.streams.of(owner) {
        end_stream_locked(inner, &stream);
    }
}

/// Wer geht, schaut nichts mehr. Seine Kennung kann spaeter ein anderer
/// bekommen, der sonst ungefragt Bilder erhielte.
pub(super) fn stop_watching(inner: &Inner, viewer: u16) {
    for stream in inner.streams.active() {
        stream.remove_viewer(viewer);
    }
}

/// Die Streams ziehen mit ihrem Besitzer in dessen neuen Kanal. Melden muss
/// man das niemandem: ein Stream laeuft immer im Kanal seines Besitzers.
pub(super) fn move_streams_of(inner: &Inner, owner: &Client) {
    for stream in inner.streams.of(owner.id()) {
        stream.set_channel(owner.channel());
    }
}

/// Schickt einem Client den aktuellen Zustand aller Kinostreams seines Kanals,
/// damit der Kino-Tab beim Beitreten oder Kanalwechsel direkt den Film zeigt.
pub(super) fn send_channel_cinema_states(inner: &Inner, client: &Client) {
    let channel = client.channel();
    for stream in inner.streams.active() {
        if stream.kind == StreamKind::Kino
            && stream.channel() == channel
            && let Some(state) = stream.cinema_state()
        {
            client.send(Message::CinemaState { state });
        }
    }
}

fn ask_for_keyframe(inner: &mut Inner, stream: &MediaStream) {
    let Some(owner) = inner.clients.get(stream.owner) else {
        return;
    };
    if inner.streams.keyframe_due(stream.id, Instant::now()) {
        owner.send(Message::KeyframeRequest {
            stream_id: stream.id,
        });
    }
}
