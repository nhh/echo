//! Das Server-Abo eines Zuschauer-Streams, geteilt von Bildschirm und Kino.

use std::sync::Arc;
use std::sync::mpsc;

use echo_core::Session;
use echo_protocol::StreamKind;

use crate::cinema::CinemaAudioOut;
use crate::voice::WakeCell;

/// Haelt fest, welcher Stream einer Art gerade beim Server abonniert ist, und
/// wechselt Abo und Tonausgabe gemeinsam. Den Decoder kennt er nicht: der
/// Aufrufer schaltet ihn, wenn [`StreamSubscription::switch_to`] wechselt.
pub struct StreamSubscription {
    kind: StreamKind,
    active: Option<u16>,
    session: Session,
    runtime: tokio::runtime::Handle,
    audio_out: Arc<dyn CinemaAudioOut>,
    errors: mpsc::Sender<String>,
    wake: Arc<WakeCell>,
}

impl std::fmt::Debug for StreamSubscription {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StreamSubscription")
            .field("kind", &self.kind)
            .field("active", &self.active)
            .finish_non_exhaustive()
    }
}

impl StreamSubscription {
    #[must_use]
    pub fn new(
        kind: StreamKind,
        session: Session,
        runtime: tokio::runtime::Handle,
        audio_out: Arc<dyn CinemaAudioOut>,
        errors: mpsc::Sender<String>,
        wake: Arc<WakeCell>,
    ) -> Self {
        Self {
            kind,
            active: None,
            session,
            runtime,
            audio_out,
            errors,
            wake,
        }
    }

    /// Der gerade abonnierte Stream.
    #[must_use]
    pub const fn active(&self) -> Option<u16> {
        self.active
    }

    /// Abonniert `target` (oder nichts) mit Lautstaerke `volume`; `false`,
    /// wenn das Abo schon stimmte. Fehler des Servers landen als Toast-Text
    /// im Fehlerkanal.
    pub fn switch_to(&mut self, target: Option<u16>, volume: f32) -> bool {
        if self.active == target {
            return false;
        }
        if let Some(prev) = self.active {
            self.audio_out.forget(prev);
        }
        self.active = target;
        if let Some(id) = target {
            self.audio_out.set_volume(id, volume);
        }
        let watched = self.session.watch(self.kind, target.unwrap_or(0));
        let errors = self.errors.clone();
        let wake = Arc::clone(&self.wake);
        self.runtime.spawn(async move {
            if let Err(error) = watched.await {
                let _ = errors.send(crate::texts::request_error(&error));
                wake.wake();
            }
        });
        true
    }
}
