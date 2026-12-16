//! Streams im Kanal von der Steuerseite (echo-62, echo-83, echo-87): einen
//! eigenen Stream anmelden, fremden zuschauen und um ein Keyframe bitten.
//! Die Medienverbindung selbst, ihre Rahmen und Codecs, gehoeren nicht
//! hierher; sie bekommt das [`StreamTicket`].

use std::collections::HashMap;

use echo_protocol::{CinemaCommand, CinemaStateDto, Message, StreamKind};
use parking_lot::Mutex;
use tokio::sync::{mpsc, oneshot};

use super::Session;
use super::commands::refusal;
use crate::RequestError;

/// Die Eintrittskarte fuer die Medienverbindung eines eigenen Streams.
/// `stream_id` steht spaeter als Absender in seinen Rahmen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamTicket {
    pub token: String,
    pub stream_id: u16,
}

/// Ein Wechsel des Zuschauens, wie er an den Server geht.
pub(super) struct WatchReport {
    kind: StreamKind,
    before: u16,
    after: u16,
    done: oneshot::Sender<Result<(), RequestError>>,
}

/// Wem man je Art zuschaut, so wie der Server es kennt; fehlt = niemandem.
/// Gehoert zur Verbindung: ein neuer Server kennt keine Zuschauer.
pub(super) struct Watching {
    current: Mutex<HashMap<StreamKind, u16>>,
    reports: mpsc::UnboundedSender<WatchReport>,
}

impl Watching {
    pub(super) fn new() -> (Self, mpsc::UnboundedReceiver<WatchReport>) {
        let (reports, queue) = mpsc::unbounded_channel();
        let watching = Self {
            current: Mutex::new(HashMap::new()),
            reports,
        };
        (watching, queue)
    }
}

impl Session {
    /// Meldet einen eigenen Stream an; mit dem Ticket baut die
    /// Medienverbindung auf. Der Stream erscheint als `StreamStarted` im
    /// Schnappschuss, sobald sie steht.
    pub async fn request_stream(
        &self,
        kind: StreamKind,
        title: &str,
    ) -> Result<StreamTicket, RequestError> {
        match self
            .ask(Message::RequestStream {
                kind,
                title: title.to_owned(),
            })
            .await?
        {
            Message::StreamTicket { token, stream_id } => Ok(StreamTicket { token, stream_id }),
            answer => Err(refusal(answer)),
        }
    }

    /// Schaut dem Kino- oder Bildschirm-Stream zu, 0 = keinem dieser Art.
    /// Darf je Frame gerufen werden: gemeldet wird nur ein Wechsel. Bilder
    /// und Filmton schickt der Server nur Zuschauern.
    ///
    /// Bewusst keine `async fn`: die Meldung reiht sich beim Aufruf ein, nicht
    /// erst beim ersten Abfragen. Aus "ab A, an B, ab B, an A" darf beim
    /// Server nicht "an A, ab A" werden.
    pub fn watch(
        &self,
        kind: StreamKind,
        stream_id: u16,
    ) -> impl Future<Output = Result<(), RequestError>> + Send + 'static {
        let queued = self.queue_watch(kind, stream_id);
        async move {
            match queued {
                None => Ok(()),
                Some(Err(error)) => Err(error),
                Some(Ok(done)) => done.await.unwrap_or(Err(RequestError::NotConnected)),
            }
        }
    }

    /// Bittet den Sender eines Videostreams um ein Keyframe, etwa weil man
    /// neu einsteigt (echo-83).
    pub fn request_keyframe(&self, stream_id: u16) {
        self.tell(Message::KeyframeRequest { stream_id });
    }

    /// Meldet den aktuellen Filmzustand des eigenen Kinostreams an den Kanal.
    pub fn send_cinema_state(&self, state: CinemaStateDto) {
        self.tell(Message::CinemaState { state });
    }

    /// Sendet einen WatchTogether-Steuerbefehl fuer den laufenden Kinostream.
    pub fn send_cinema_control(&self, stream_id: u16, command: CinemaCommand) {
        self.tell(Message::CinemaControl { stream_id, command });
    }

    /// `None`, wenn es nichts zu melden gibt.
    fn queue_watch(
        &self,
        kind: StreamKind,
        after: u16,
    ) -> Option<Result<oneshot::Receiver<Result<(), RequestError>>, RequestError>> {
        let Some(live) = self.live() else {
            return Some(Err(RequestError::NotConnected));
        };
        let mut current = live.watching.current.lock();
        let before = current.get(&kind).copied().unwrap_or(0);
        if before == after {
            return None;
        }
        current.insert(kind, after);
        let (done, answer) = oneshot::channel();
        let report = WatchReport {
            kind,
            before,
            after,
            done,
        };
        // Unter der Sperre eingereiht: so bleibt die Reihenfolge der Aufrufe.
        if live.watching.reports.send(report).is_err() {
            return Some(Err(RequestError::NotConnected));
        }
        Some(Ok(answer))
    }

    /// Schickt die Wechsel nacheinander an den Server, solange die
    /// Verbindung steht.
    pub(super) async fn watch_loop(&self, mut queue: mpsc::UnboundedReceiver<WatchReport>) {
        while let Some(report) = queue.recv().await {
            let result = self.report_watch(&report).await;
            // Wer nicht mehr wartet, braucht die Antwort nicht.
            let _ = report.done.send(result);
        }
    }

    async fn report_watch(&self, report: &WatchReport) -> Result<(), RequestError> {
        if report.before != 0 {
            // Wer nicht mehr zuschaut, ist es auch, wenn der Server ablehnt.
            let _ = self
                .request(Message::UnwatchStream {
                    stream_id: report.before,
                })
                .await;
        }
        if report.after == 0 {
            return Ok(());
        }
        let result = self
            .request(Message::WatchStream {
                stream_id: report.after,
            })
            .await;
        if result.is_err()
            && let Some(live) = self.live()
        {
            // Abgelehnt, etwa weil der Kanalwechsel beim Server noch nicht
            // angekommen war: nicht als angemeldet merken, sonst bliebe das
            // Bild schwarz. Der naechste Aufruf meldet neu an.
            let mut current = live.watching.current.lock();
            if current.get(&report.kind) == Some(&report.after) {
                current.remove(&report.kind);
            }
        }
        result
    }
}
