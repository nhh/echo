//! Das echte gemeinsame Kino im Client: verbindet Host-Transcoder
//! ([`CinemaHost`]), Zuschauer-Decoder ([`CinemaViewer`]), lippensynchrone
//! Bild-Uhr ([`CinemaPictureClock`]) und Tonausgabe ([`CinemaAudioOut`]).

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc;

use echo_core::Session;
use echo_devices::video::EncoderBackend;
use echo_media::video::VideoQuality;
use echo_protocol::{CinemaCommand, CinemaStateDto, StreamKind};
use gpui_kit::RenderImage;

use super::sender::{CinemaHost, HostArgs, HostCommand};
use super::viewer::CinemaViewer;
use super::{Cinema, CinemaAudioOut, CinemaPictureClock};
use crate::stream_stats::StreamStats;
use crate::voice::WakeCell;

pub struct LiveCinema {
    session: Session,
    runtime: tokio::runtime::Handle,
    wake: Arc<WakeCell>,
    clock: Arc<CinemaPictureClock>,
    audio_out: Arc<dyn CinemaAudioOut>,
    host: Option<CinemaHost>,
    viewer: CinemaViewer,
    watching: Option<u16>,
    /// Welcher Kinostream (fremd oder eigene Netz-Vorschau) gerade ueber den
    /// Server abonniert ist.
    active_viewer_stream: Option<u16>,
    /// Zustand je fremdem Film im Kanal, nach Stream-ID (echo-172).
    remote_states: HashMap<u16, CinemaStateDto>,
    quality: VideoQuality,
    volume: f32,
    muted: bool,
    errors: mpsc::Sender<String>,
    error_inbox: mpsc::Receiver<String>,
}

impl std::fmt::Debug for LiveCinema {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveCinema")
            .field("host", &self.host)
            .field("watching", &self.watching)
            .field("quality", &self.quality)
            .finish_non_exhaustive()
    }
}

impl LiveCinema {
    #[must_use]
    pub fn new(
        session: Session,
        runtime: tokio::runtime::Handle,
        clock: Arc<CinemaPictureClock>,
        audio_out: Arc<dyn CinemaAudioOut>,
        wake: Arc<WakeCell>,
    ) -> Self {
        let (errors, error_inbox) = mpsc::channel();
        let viewer = CinemaViewer::new(&session, Arc::clone(&clock), Arc::clone(&wake));
        Self {
            session,
            runtime,
            wake,
            clock,
            audio_out,
            host: None,
            viewer,
            watching: None,
            active_viewer_stream: None,
            remote_states: HashMap::new(),
            quality: VideoQuality::P720,
            volume: 0.85,
            muted: false,
            errors,
            error_inbox,
        }
    }

    fn effective_volume(&self) -> f32 {
        if self.muted { 0.0 } else { self.volume }
    }

    fn apply_volume(&self) {
        let vol = self.effective_volume();
        if let Some(id) = self.active_viewer_stream {
            self.audio_out.set_volume(id, vol);
        }
        if let Some(id) = self.hosted_stream() {
            self.audio_out.set_volume(id, vol);
        }
        if let Some(id) = self.watching {
            self.audio_out.set_volume(id, vol);
        }
    }

    fn desired_viewer_stream(&self) -> Option<u16> {
        self.watching.or_else(|| self.hosted_stream())
    }

    /// Synchronisiert Zuschauer-Decoder und Server-Abo fuer fremde Filme sowie
    /// die Netz-Vorschau des eigenen Kinostreams.
    fn sync_viewer(&mut self) {
        let target = self.desired_viewer_stream();
        if self.active_viewer_stream == target {
            return;
        }
        if let Some(prev) = self.active_viewer_stream {
            self.audio_out.forget(prev);
        }
        self.active_viewer_stream = target;
        if let Some(id) = target {
            self.audio_out.set_volume(id, self.effective_volume());
        }
        self.viewer.watch(target);
        if let Some(state) = target.and_then(|id| self.state_of(id)) {
            self.viewer.set_paused(state.paused);
        }
        let watched = self.session.watch(StreamKind::Kino, target.unwrap_or(0));
        let errors = self.errors.clone();
        let wake = Arc::clone(&self.wake);
        self.runtime.spawn(async move {
            if let Err(error) = watched.await {
                let _ = errors.send(crate::texts::request_error(&error));
                wake.wake();
            }
        });
    }
}

impl Cinema for LiveCinema {
    fn open_file(&mut self, path: &Path) {
        self.watching = None;
        self.host = None;
        self.sync_viewer();
        let args = HostArgs {
            path: path.to_path_buf(),
            quality: self.quality,
            session: self.session.clone(),
            runtime: self.runtime.clone(),
            clock: Arc::clone(&self.clock),
            audio_out: Arc::clone(&self.audio_out),
            errors: self.errors.clone(),
            wake: Arc::clone(&self.wake),
        };
        match CinemaHost::start(args) {
            Ok(host) => self.host = Some(host),
            Err(err) => {
                let _ = self.errors.send(err);
            }
        }
    }

    fn stop_hosting(&mut self) {
        self.host = None;
        self.sync_viewer();
    }

    fn hosting(&self) -> bool {
        self.host.as_ref().is_some_and(|h| !h.finished())
    }

    fn hosted_stream(&self) -> Option<u16> {
        self.host.as_ref().and_then(CinemaHost::stream_id)
    }

    fn watch(&mut self, stream: Option<u16>) {
        self.watching = stream;
        self.sync_viewer();
    }

    fn watching(&self) -> Option<u16> {
        self.watching
    }

    fn picture(&self) -> Option<Arc<RenderImage>> {
        self.viewer.picture()
    }

    fn stats(&self) -> Option<StreamStats> {
        let mut stats = self.viewer.stats()?;
        if self.watching.is_none() && self.hosting() {
            stats.encoder_backend = Some(EncoderBackend::Software);
        }
        Some(stats)
    }

    fn state(&self) -> Option<CinemaStateDto> {
        match self.watching {
            Some(id) => self.remote_states.get(&id).cloned(),
            None => self.host.as_ref().and_then(CinemaHost::state),
        }
    }

    fn state_of(&self, stream_id: u16) -> Option<CinemaStateDto> {
        if self.hosted_stream() == Some(stream_id) {
            return self.host.as_ref().and_then(CinemaHost::state);
        }
        self.remote_states.get(&stream_id).cloned()
    }

    fn retain_states(&mut self, alive: &[u16]) {
        self.remote_states.retain(|id, _| alive.contains(id));
    }

    fn apply_remote_state(&mut self, state: CinemaStateDto) {
        if self.active_viewer_stream == Some(state.stream_id) {
            self.viewer.set_paused(state.paused);
        }
        if self.hosted_stream() == Some(state.stream_id) {
            // Eigener Host-Zustand ist bereits autoritativ.
            return;
        }
        self.remote_states.insert(state.stream_id, state);
    }

    fn apply_control(&mut self, stream_id: u16, by_name: String, command: CinemaCommand) {
        if let Some(host) = &self.host
            && host.stream_id() == Some(stream_id)
        {
            host.send_command(HostCommand::WatchTogether { by_name, command });
        }
    }

    fn send_control(&mut self, actor_name: &str, command: CinemaCommand) {
        if let Some(stream_id) = self.watching {
            self.session.send_cinema_control(stream_id, command);
        } else if let Some(host) = &self.host {
            host.send_command(HostCommand::WatchTogether {
                by_name: actor_name.to_owned(),
                command,
            });
        }
    }

    fn keyframe_requested(&mut self, stream_id: u16) {
        if let Some(host) = &self.host
            && host.stream_id() == Some(stream_id)
        {
            host.send_command(HostCommand::Keyframe);
        }
    }

    fn quality(&self) -> VideoQuality {
        self.quality
    }

    fn set_quality(&mut self, quality: VideoQuality) {
        self.quality = quality;
        if let Some(host) = &self.host {
            host.send_command(HostCommand::SetQuality(quality));
        }
    }

    fn volume(&self) -> f32 {
        self.volume
    }

    fn set_volume(&mut self, volume: f32) {
        self.volume = volume.clamp(0.0, 1.0);
        if self.volume > 0.0 && self.muted {
            self.muted = false;
        }
        self.apply_volume();
    }

    fn muted(&self) -> bool {
        self.muted
    }

    fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
        self.apply_volume();
    }

    fn clear_remote(&mut self) {
        self.watching = None;
        self.remote_states.clear();
        self.sync_viewer();
    }

    fn poll(&mut self) -> Option<String> {
        if self.host.as_ref().is_some_and(CinemaHost::finished) {
            self.host = None;
        }
        self.sync_viewer();
        if let Some(id) = self.hosted_stream()
            && self.active_viewer_stream == Some(id)
            && let Some(state) = self.host.as_ref().and_then(CinemaHost::state)
        {
            self.viewer.set_paused(state.paused);
        }
        self.error_inbox.try_recv().ok()
    }
}
