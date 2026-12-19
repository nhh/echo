//! Der echte Bildschirm: Aufnahme ueber echo-devices, Encoder und Decoder
//! aus echo-media, Netz ueber die Session.

use std::sync::Arc;
use std::sync::mpsc;

use echo_core::Session;
use echo_devices::video::{ScreenSource, list_monitors, list_windows, screen_label};
use echo_media::video::{DecodedPicture, VideoQuality};
use echo_protocol::StreamKind;

use super::sender::Sharing;
use super::viewer::Viewer;
use super::{Screen, ScreenChoice};
use crate::voice::WakeCell;

/// So lang darf ein Fenstertitel in der Auswahl sein.
const MAX_TITLE: usize = 60;

pub struct LiveScreen {
    session: Session,
    runtime: tokio::runtime::Handle,
    wake: Arc<WakeCell>,
    sharing: Option<Sharing>,
    viewer: Viewer,
    watching: Option<u16>,
    previewing_own: bool,
    quality: VideoQuality,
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
    pub fn new(session: Session, runtime: tokio::runtime::Handle, wake: Arc<WakeCell>) -> Self {
        let (errors, error_inbox) = mpsc::channel();
        let viewer = Viewer::new(&session, Arc::clone(&wake));
        Self {
            session,
            runtime,
            wake,
            sharing: None,
            viewer,
            watching: None,
            previewing_own: false,
            quality: VideoQuality::default(),
            errors,
            error_inbox,
        }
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
        });
        let windows = windows.into_iter().map(|w| ScreenChoice {
            label: short(&w.title),
            source: ScreenSource::Window(w.handle),
        });
        screens.chain(windows).collect()
    }

    fn share(&mut self, source: &ScreenSource) {
        self.sharing = None;
        self.previewing_own = false;
        match Sharing::start(
            source,
            self.quality,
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

    fn watch(&mut self, stream: Option<u16>) {
        if stream.is_some() {
            self.set_preview_own(false);
        }
        if self.watching == stream {
            return;
        }
        self.watching = stream;
        self.viewer.watch(stream);
        let watched = self.session.watch(StreamKind::Screen, stream.unwrap_or(0));
        let errors = self.errors.clone();
        let wake = Arc::clone(&self.wake);
        self.runtime.spawn(async move {
            if let Err(error) = watched.await {
                let _ = errors.send(crate::texts::request_error(&error));
                wake.wake();
            }
        });
    }

    fn watching(&self) -> Option<u16> {
        self.watching
    }

    fn set_preview_own(&mut self, on: bool) {
        let active = on && self.sharing();
        if active {
            self.watch(None);
        }
        self.previewing_own = active;
        if let Some(sharing) = &self.sharing {
            sharing.set_previewing(active);
        }
    }

    fn previewing_own(&self) -> bool {
        self.previewing_own && self.sharing()
    }

    fn picture(&self) -> Option<Arc<DecodedPicture>> {
        if self.previewing_own() {
            self.sharing.as_ref().and_then(Sharing::preview)
        } else {
            self.viewer.picture()
        }
    }

    fn poll(&mut self) -> Option<String> {
        if self.sharing.as_ref().is_some_and(Sharing::finished) {
            self.sharing = None;
            self.previewing_own = false;
        }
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
