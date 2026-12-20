//! Der echte Bildschirm: Aufnahme ueber echo-devices, Encoder und Decoder
//! aus echo-media, Netz ueber die Session.

use std::sync::Arc;
use std::sync::mpsc;

use echo_core::Session;
use echo_devices::audio::LoopbackTarget;
use echo_devices::video::{ScreenSource, list_monitors, list_windows, screen_label};
use echo_media::video::{STANDARD_FPS, VideoQuality};
use echo_protocol::StreamKind;
use gpui_kit::RenderImage;

use super::sender::{Sharing, StartConfig};
use super::viewer::Viewer;
use super::{Screen, ScreenChoice};
use crate::cinema::CinemaAudioOut;
use crate::stream_stats::StreamStats;
use crate::voice::WakeCell;

/// So lang darf ein Fenstertitel in der Auswahl sein.
const MAX_TITLE: usize = 60;

pub struct LiveScreen {
    session: Session,
    runtime: tokio::runtime::Handle,
    audio_out: Arc<dyn CinemaAudioOut>,
    wake: Arc<WakeCell>,
    sharing: Option<Sharing>,
    viewer: Viewer,
    watching: Option<u16>,
    previewing_own: bool,
    /// Welcher Stream (fremd oder eigene Netz-Vorschau) gerade ueber den
    /// Server abonniert ist.
    active_viewer_stream: Option<u16>,
    quality: VideoQuality,
    fps: u32,
    share_audio: bool,
    playback_volume: f32,
    playback_muted: bool,
    errors: mpsc::Sender<String>,
    error_inbox: mpsc::Receiver<String>,
}

impl std::fmt::Debug for LiveScreen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveScreen")
            .field("sharing", &self.sharing)
            .field("watching", &self.watching)
            .finish_non_exhaustive()
    }
}

impl LiveScreen {
    /// Haengt sich an die Session; aufgenommen wird erst mit `share`.
    #[must_use]
    pub fn new(
        session: Session,
        runtime: tokio::runtime::Handle,
        audio_out: Arc<dyn CinemaAudioOut>,
        wake: Arc<WakeCell>,
    ) -> Self {
        let (errors, error_inbox) = mpsc::channel();
        let viewer = Viewer::new(&session, Arc::clone(&wake));
        Self {
            session,
            runtime,
            audio_out,
            wake,
            sharing: None,
            viewer,
            watching: None,
            previewing_own: false,
            active_viewer_stream: None,
            quality: VideoQuality::default(),
            fps: STANDARD_FPS,
            share_audio: true,
            playback_volume: 1.0,
            playback_muted: false,
            errors,
            error_inbox,
        }
    }

    fn effective_volume(&self) -> f32 {
        if self.playback_muted {
            0.0
        } else {
            self.playback_volume
        }
    }

    fn desired_viewer_stream(&self) -> Option<u16> {
        if let Some(id) = self.watching {
            return Some(id);
        }
        if self.previewing_own() {
            return self.sharing.as_ref().and_then(Sharing::stream_id);
        }
        None
    }

    /// Synchronisiert Zuschauer-Decoder und Server-Abo fuer fremde Streams
    /// sowie die Netz-Vorschau des eigenen Streams.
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
            // Eigener Bildschirm-Ton laeuft beim Sender bereits lokal (kein Echo).
            let vol = if self.watching == Some(id) {
                self.effective_volume()
            } else {
                0.0
            };
            self.audio_out.set_volume(id, vol);
        }
        self.viewer.watch(target);
        let watched = self.session.watch(StreamKind::Screen, target.unwrap_or(0));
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

/// Ein Fenstertitel, auf `MAX_TITLE` Zeichen gekuerzt.
fn short(title: &str) -> String {
    let title = title.trim();
    if title.chars().count() <= MAX_TITLE {
        return title.to_owned();
    }
    let cut: String = title.chars().take(MAX_TITLE - 1).collect();
    format!("{cut}…")
}

impl Screen for LiveScreen {
    fn sources(&self) -> Vec<ScreenChoice> {
        let monitors = list_monitors().unwrap_or_default();
        let windows = list_windows().unwrap_or_default();
        let screens = monitors.iter().enumerate().map(|(at, m)| ScreenChoice {
            label: screen_label(at, m),
            source: ScreenSource::Monitor(m.id.clone()),
            audio_target: Some(LoopbackTarget::SystemWithoutEcho),
        });
        let windows = windows.into_iter().map(|w| ScreenChoice {
            label: short(&w.title),
            source: ScreenSource::Window(w.handle),
            audio_target: Some(LoopbackTarget::Program(w.process_id)),
        });
        screens.chain(windows).collect()
    }

    fn share(&mut self, source: &ScreenSource, audio_target: Option<LoopbackTarget>) {
        self.sharing = None;
        self.previewing_own = false;
        self.sync_viewer();
        match Sharing::start(
            StartConfig {
                source,
                audio_target,
                quality: self.quality,
                fps: self.fps,
                share_audio: self.share_audio,
            },
            &self.session,
            &self.runtime,
            self.errors.clone(),
            Arc::clone(&self.wake),
        ) {
            Ok(sharing) => self.sharing = Some(sharing),
            Err(error) => {
                let _ = self.errors.send(error);
            }
        }
    }

    fn stop_sharing(&mut self) {
        self.sharing = None;
        self.previewing_own = false;
        self.sync_viewer();
    }

    fn sharing(&self) -> bool {
        self.sharing.as_ref().is_some_and(|s| !s.finished())
    }

    fn keyframe_requested(&mut self, stream_id: u16) {
        if let Some(sharing) = &self.sharing {
            sharing.keyframe_requested(stream_id);
        }
    }

    fn quality(&self) -> VideoQuality {
        self.quality
    }

    fn set_quality(&mut self, quality: VideoQuality) {
        self.quality = quality;
        if let Some(sharing) = &self.sharing {
            sharing.set_quality(quality);
        }
    }

    fn fps(&self) -> u32 {
        self.fps
    }

    fn set_fps(&mut self, fps: u32) {
        let fps = fps.max(1);
        self.fps = fps;
        if let Some(sharing) = &mut self.sharing {
            sharing.set_fps(fps);
        }
    }

    fn share_audio(&self) -> bool {
        self.share_audio
    }

    fn set_share_audio(&mut self, on: bool) {
        self.share_audio = on;
        if let Some(sharing) = &self.sharing {
            sharing.set_share_audio(on);
        }
    }

    fn set_playback_volume(&mut self, volume: f32, muted: bool) {
        self.playback_volume = volume.clamp(0.0, 1.0);
        self.playback_muted = muted;
        if let Some(id) = self.watching {
            self.audio_out.set_volume(id, self.effective_volume());
        }
    }

    fn watch(&mut self, stream: Option<u16>) {
        if stream.is_some() {
            self.previewing_own = false;
        }
        self.watching = stream;
        self.sync_viewer();
    }

    fn watching(&self) -> Option<u16> {
        self.watching
    }

    fn set_preview_own(&mut self, on: bool) {
        let active = on && self.sharing();
        if active {
            self.watching = None;
        }
        self.previewing_own = active;
        self.sync_viewer();
    }

    fn previewing_own(&self) -> bool {
        self.previewing_own && self.sharing()
    }

    fn picture(&self) -> Option<Arc<RenderImage>> {
        self.viewer.picture()
    }

    fn stats(&self) -> Option<StreamStats> {
        let rx = self.viewer.stats();
        if self.watching.is_none()
            && self.previewing_own()
            && let Some(tx) = self.sharing.as_ref().and_then(Sharing::stats)
        {
            return Some(match rx {
                Some(rx) => rx.with_tx(tx),
                None => StreamStats::from_tx(tx),
            });
        }
        rx
    }

    fn poll(&mut self) -> Option<String> {
        if self.sharing.as_ref().is_some_and(Sharing::finished) {
            self.sharing = None;
            self.previewing_own = false;
        }
        self.sync_viewer();
        self.error_inbox.try_recv().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_window_titles_are_cut() {
        assert_eq!(short("  Editor  "), "Editor");
        let long = "x".repeat(100);
        assert_eq!(short(&long).chars().count(), MAX_TITLE);
        assert!(short(&long).ends_with('…'));
    }
}
