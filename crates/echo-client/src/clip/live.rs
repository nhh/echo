//! Der echte Player: holt das Video vom Server und spielt es auf den
//! Threads von [`super::worker`].

use std::io::Read as _;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use echo_core::{Session, TransferError};
use echo_media::cinema::MediaSource;
use gpui_kit::RenderImage;

use super::worker::{OpenSource, Output, Shared, Worker};
use super::{Clip, ClipCommand, ClipPlayer, ClipState, Loudness};
use crate::cinema::{CinemaAudioOut, CinemaPictureClock};
use crate::voice::WakeCell;

/// Nummern fuer den Tonmischer, weit ueber denen, die der Server vergibt.
/// Jedes Video bekommt die naechste: ein endendes stoert so nie das neue.
const FIRST_SENDER: u16 = 0xFFF0;

struct Running {
    clip: Clip,
    sender: u16,
    shared: Arc<Shared>,
    commands: mpsc::Sender<ClipCommand>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.shared.stop();
    }
}

pub struct LiveClips {
    session: Session,
    audio: Arc<dyn CinemaAudioOut>,
    clock: Arc<CinemaPictureClock>,
    wake: Arc<WakeCell>,
    running: Option<Running>,
    next_sender: u16,
    loudness: Loudness,
    errors: mpsc::Sender<String>,
    error_inbox: mpsc::Receiver<String>,
}

impl std::fmt::Debug for LiveClips {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveClips")
            .field("clip", &self.clip())
            .finish_non_exhaustive()
    }
}

impl LiveClips {
    #[must_use]
    pub fn new(
        session: Session,
        audio: Arc<dyn CinemaAudioOut>,
        clock: Arc<CinemaPictureClock>,
        wake: Arc<WakeCell>,
    ) -> Self {
        let (errors, error_inbox) = mpsc::channel();
        Self {
            session,
            audio,
            clock,
            wake,
            running: None,
            next_sender: FIRST_SENDER,
            loudness: Loudness::default(),
            errors,
            error_inbox,
        }
    }

    fn take_sender(&mut self) -> u16 {
        let sender = self.next_sender;
        self.next_sender = sender.checked_add(1).unwrap_or(FIRST_SENDER);
        sender
    }

    fn apply_loudness(&self) {
        if let Some(running) = &self.running {
            self.audio
                .set_volume(running.sender, self.loudness.effective());
        }
    }
}

/// Oeffnet die Datei auf dem Server und liest gleich ein Byte: so steht der
/// Grund fest, bevor der Demuxer ihn in einen Lesefehler verpackt.
fn from_server(session: Session, clip: &Clip) -> OpenSource {
    let (file_id, size) = (clip.video.file_id.clone(), clip.video.size);
    Box::new(move || {
        let mut file = session
            .remote_file(&file_id, size)
            .map_err(|e| crate::texts::transfer_error(&e))?;
        file.read_exact(&mut [0u8]).map_err(|e| why(&e))?;
        Ok(Box::new(file) as Box<dyn MediaSource>)
    })
}

fn why(error: &std::io::Error) -> String {
    error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<TransferError>())
        .map_or_else(|| error.to_string(), crate::texts::transfer_error)
}

impl ClipPlayer for LiveClips {
    fn open(&mut self, clip: Clip, min_loading: Duration) {
        self.stop();
        while self.error_inbox.try_recv().is_ok() {}
        let sender = self.take_sender();
        let shared = Shared::loading(clip.video.duration_ms);
        let (commands, inbox) = mpsc::channel();
        let worker = Worker {
            shared: Arc::clone(&shared),
            commands: inbox,
            output: Output {
                sender,
                audio: Arc::clone(&self.audio),
                clock: Arc::clone(&self.clock),
                errors: self.errors.clone(),
                wake: Arc::clone(&self.wake),
            },
            min_loading,
        };
        if let Err(e) = worker.start(from_server(self.session.clone(), &clip)) {
            let _ = self.errors.send(e.to_string());
            return;
        }
        self.running = Some(Running {
            clip,
            sender,
            shared,
            commands,
        });
        self.apply_loudness();
    }

    fn stop(&mut self) {
        self.running = None;
    }

    fn clip(&self) -> Option<&Clip> {
        self.running.as_ref().map(|r| &r.clip)
    }

    fn state(&self) -> Option<ClipState> {
        self.running.as_ref().map(|r| *r.shared.state.lock())
    }

    fn picture(&self) -> Option<Arc<RenderImage>> {
        self.running.as_ref()?.shared.picture.lock().clone()
    }

    fn control(&mut self, command: ClipCommand) {
        if let Some(running) = &self.running {
            let _ = running.commands.send(command);
        }
    }

    fn volume(&self) -> f32 {
        self.loudness.volume
    }

    fn set_volume(&mut self, volume: f32) {
        self.loudness.set_volume(volume);
        self.apply_loudness();
    }

    fn muted(&self) -> bool {
        self.loudness.muted
    }

    fn set_muted(&mut self, muted: bool) {
        self.loudness.muted = muted;
        self.apply_loudness();
    }

    fn poll(&mut self) -> Option<String> {
        let error = self.error_inbox.try_recv().ok()?;
        self.stop();
        Some(error)
    }
}
