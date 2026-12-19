//! Echter Systemton-/Radio-Sender ueber WASAPI Process Loopback, Opus-Musik-
//! Encoder und die Medienverbindung (`StreamKind::Radio`, echo-218).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Instant;

use echo_core::{Session, VideoUplink};
use echo_devices::audio::{LoopbackCapture, LoopbackTarget, list_programs};
use echo_media::voice::{
    MAX_PACKET_BYTES, MUSIC_BITRATE, Opus, StreamKind as VoiceKind, VoiceCodec,
};
use echo_protocol::StreamKind;
use parking_lot::Mutex;
use rust_i18n::t;

use super::{Radio, RadioChoice};
use crate::voice::WakeCell;

struct ActiveRadio {
    title: String,
    stop: Arc<AtomicBool>,
    capture: Arc<Mutex<Option<LoopbackCapture>>>,
    uplink: Arc<Mutex<Option<Arc<VideoUplink>>>>,
    finished: Arc<AtomicBool>,
}

impl ActiveRadio {
    fn is_running(&self) -> bool {
        !self.finished.load(Ordering::Acquire)
    }
}

impl Drop for ActiveRadio {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        *self.capture.lock() = None;
        *self.uplink.lock() = None;
    }
}

pub struct LiveRadio {
    session: Session,
    runtime: tokio::runtime::Handle,
    wake: Arc<WakeCell>,
    active: Option<ActiveRadio>,
    errors: mpsc::Sender<String>,
    error_inbox: mpsc::Receiver<String>,
}

impl std::fmt::Debug for LiveRadio {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveRadio")
            .field("sharing", &self.sharing())
            .finish_non_exhaustive()
    }
}

impl LiveRadio {
    #[must_use]
    pub fn new(session: Session, runtime: tokio::runtime::Handle, wake: Arc<WakeCell>) -> Self {
        let (errors, error_inbox) = mpsc::channel();
        Self {
            session,
            runtime,
            wake,
            active: None,
            errors,
            error_inbox,
        }
    }
}

impl Radio for LiveRadio {
    fn sources(&self) -> Vec<RadioChoice> {
        let Ok(programs) = list_programs() else {
            return Vec::new();
        };
        let mut out: Vec<RadioChoice> = programs
            .into_iter()
            .map(|p| RadioChoice {
                label: p.name,
                target: LoopbackTarget::Program(p.process_id),
                playing: p.playing,
            })
            .collect();
        out.push(RadioChoice {
            label: t!("ui_radio.system_audio").into_owned(),
            target: LoopbackTarget::SystemWithoutEcho,
            playing: false,
        });
        out
    }

    fn start(&mut self, title: &str, target: LoopbackTarget) {
        self.active = None;
        let stop = Arc::new(AtomicBool::new(false));
        let finished = Arc::new(AtomicBool::new(false));
        let capture_slot: Arc<Mutex<Option<LoopbackCapture>>> = Arc::new(Mutex::new(None));
        let uplink_slot: Arc<Mutex<Option<Arc<VideoUplink>>>> = Arc::new(Mutex::new(None));

        let session = self.session.clone();
        let errors = self.errors.clone();
        let wake = Arc::clone(&self.wake);
        let stream_title = title.trim().to_owned();
        let stop_bg = Arc::clone(&stop);
        let finished_bg = Arc::clone(&finished);
        let capture_bg = Arc::clone(&capture_slot);
        let uplink_bg = Arc::clone(&uplink_slot);

        self.runtime.spawn(async move {
            let opened = session
                .open_video_uplink(StreamKind::Radio, &stream_title)
                .await;
            let uplink = match opened {
                Ok(u) => Arc::new(u),
                Err(e) => {
                    finished_bg.store(true, Ordering::Release);
                    let _ = errors.send(e.to_string());
                    wake.wake();
                    return;
                }
            };
            if stop_bg.load(Ordering::Acquire) {
                finished_bg.store(true, Ordering::Release);
                return;
            }
            let Ok(mut encoder) = Opus.encoder(VoiceKind::Music, MUSIC_BITRATE) else {
                finished_bg.store(true, Ordering::Release);
                wake.wake();
                return;
            };
            let mut packet = [0u8; MAX_PACKET_BYTES];
            let started = Instant::now();
            let send_uplink = Arc::clone(&uplink);
            let err_tx = errors.clone();
            let err_wake = Arc::clone(&wake);
            let err_done = Arc::clone(&finished_bg);
            match LoopbackCapture::start(
                target,
                move |pcm| {
                    if let Ok(len) = encoder.encode(pcm, &mut packet) {
                        #[allow(clippy::cast_possible_truncation)] // ms-Umlauf wie im Protokoll
                        let stamp = started.elapsed().as_millis() as u32;
                        let _ = send_uplink.send_sound(stamp, &packet[..len]);
                    }
                },
                move |e| {
                    err_done.store(true, Ordering::Release);
                    if let Some(error) = e {
                        let _ = err_tx.send(crate::texts::device_error(&error));
                    }
                    err_wake.wake();
                },
            ) {
                Ok(cap) => {
                    if stop_bg.load(Ordering::Acquire) {
                        finished_bg.store(true, Ordering::Release);
                        return;
                    }
                    *uplink_bg.lock() = Some(uplink);
                    *capture_bg.lock() = Some(cap);
                    wake.wake();
                }
                Err(e) => {
                    finished_bg.store(true, Ordering::Release);
                    let _ = errors.send(crate::texts::device_error(&e));
                    wake.wake();
                }
            }
        });

        self.active = Some(ActiveRadio {
            title: title.trim().to_owned(),
            stop,
            capture: capture_slot,
            uplink: uplink_slot,
            finished,
        });
    }

    fn stop(&mut self) {
        self.active = None;
    }

    fn sharing(&self) -> bool {
        self.active.as_ref().is_some_and(ActiveRadio::is_running)
    }

    fn title(&self) -> Option<&str> {
        self.active
            .as_ref()
            .filter(|a| a.is_running())
            .map(|a| a.title.as_str())
    }

    fn watch(&mut self, stream_id: u16) {
        let watched = self.session.watch(StreamKind::Radio, stream_id);
        let errors = self.errors.clone();
        let wake = Arc::clone(&self.wake);
        self.runtime.spawn(async move {
            if let Err(error) = watched.await {
                let _ = errors.send(crate::texts::request_error(&error));
                wake.wake();
            }
        });
    }

    fn unwatch(&mut self, _stream_id: u16) {
        let watched = self.session.watch(StreamKind::Radio, 0);
        self.runtime.spawn(async move {
            let _ = watched.await;
        });
    }

    fn poll(&mut self) -> Option<String> {
        if self.active.as_ref().is_some_and(|a| !a.is_running()) {
            self.active = None;
        }
        self.error_inbox.try_recv().ok()
    }
}
