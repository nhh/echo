//! Der eigene Bildschirm hinaus: die Aufnahme legt Bilder in einen Platz
//! fuer eines, ein eigener Thread verkleinert, kodiert und reiht sie in den
//! `VideoUplink` ein. Steht das Bild still, schickt Windows nichts; dann
//! kodiert der Thread das letzte Bild neu, wenn jemand ein Keyframe will.

use rust_i18n::t;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::thread::JoinHandle;
use std::time::Duration;

use echo_core::{Queued, Session, VideoUplink};
use echo_devices::video::{BgraFrame, CaptureOptions, FrameSink, ScreenCapture, ScreenSource};
use echo_media::video::{
    Bgra, DecodedPicture, EncodedPicture, I420, STANDARD_FPS, VideoEncoder, VideoQuality,
    VideoSize, bgra_to_i420, i420_to_bgra,
};
use echo_protocol::StreamKind;
use parking_lot::Mutex;

use super::super::voice::WakeCell;

/// So oft schaut der Thread nach Haltesignal und Keyframe-Wunsch, wenn
/// keine Bilder kommen.
const IDLE_TICK: Duration = Duration::from_millis(200);

/// Ein aufgenommenes Bild, kopiert aus dem Puffer von Windows.
pub(super) struct Captured {
    width: u32,
    height: u32,
    data: Vec<u8>,
}

/// Legt jedes Bild ab, wenn der Thread das letzte schon genommen hat; sonst
/// faellt es weg (der Encoder kommt nicht nach).
struct Slot {
    frames: SyncSender<Captured>,
    closed: Arc<AtomicBool>,
}

impl FrameSink for Slot {
    fn frame(&mut self, frame: &BgraFrame<'_>) {
        let _ = self.frames.try_send(Captured {
            width: frame.width,
            height: frame.height,
            data: frame.data.to_vec(),
        });
    }

    fn closed(&mut self) {
        self.closed.store(true, Ordering::Release);
    }
}

/// Verkleinert und kodiert; behaelt das letzte Bild fuer Keyframes bei
/// Stillstand. Eine neue Quellgroesse (Fenster gezogen) baut den Encoder neu.
pub(super) struct Encoding {
    quality: VideoQuality,
    fps: u32,
    source: Option<VideoSize>,
    encoder: Option<VideoEncoder>,
    picture: Option<I420>,
}

impl Encoding {
    pub(super) fn new(quality: VideoQuality, fps: u32) -> Self {
        Self {
            quality,
            fps,
            source: None,
            encoder: None,
            picture: None,
        }
    }

    /// Ein neues Bild der Aufnahme.
    pub(super) fn encode(
        &mut self,
        frame: &Captured,
        keyframe: bool,
    ) -> Result<EncodedPicture, String> {
        let source = VideoSize {
            width: frame.width,
            height: frame.height,
        };
        if self.source != Some(source) {
            let size = self.quality.fit(source);
            self.encoder = Some(VideoEncoder::new(size, self.fps).map_err(|e| encoder_failed(&e))?);
            self.picture = Some(I420::black(size.width as usize, size.height as usize));
            self.source = Some(source);
        }
        if let Some(picture) = self.picture.as_mut() {
            let bgra = Bgra {
                width: frame.width,
                height: frame.height,
                data: &frame.data,
            };
            bgra_to_i420(&bgra, picture);
        }
        self.again(keyframe)
            .unwrap_or_else(|| Err(t!("screen_sender.no_encoder").into_owned()))
    }

    /// Das letzte Bild noch einmal, etwa als Keyframe fuer einen neuen
    /// Zuschauer; `None`, solange es keines gab.
    pub(super) fn again(&mut self, keyframe: bool) -> Option<Result<EncodedPicture, String>> {
        let (encoder, picture) = (self.encoder.as_mut()?, self.picture.as_ref()?);
        if keyframe {
            encoder.request_keyframe();
        }
        Some(encoder.encode(picture).map_err(|e| encoder_failed(&e)))
    }

    pub(super) fn size(&self) -> Option<VideoSize> {
        self.encoder.as_ref().map(VideoEncoder::size)
    }

    /// Wandelt das aktuelle skalierte Bild fuer die lokale Vorschau in BGRA.
    pub(super) fn preview(&self) -> Option<Arc<DecodedPicture>> {
        let picture = self.picture.as_ref()?;
        let size = self.size()?;
        Some(Arc::new(DecodedPicture {
            width: size.width,
            height: size.height,
            bgra: i420_to_bgra(picture),
        }))
    }
}

/// Was der Thread braucht.
struct Pump {
    frames: Receiver<Captured>,
    uplink: Receiver<Result<VideoUplink, String>>,
    keyframe: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    closed: Arc<AtomicBool>,
    stream_id: Arc<AtomicU16>,
    preview: Arc<Mutex<Option<Arc<DecodedPicture>>>>,
    previewing: Arc<AtomicBool>,
    preview_stale: Arc<AtomicBool>,
    errors: mpsc::Sender<String>,
    wake: Arc<WakeCell>,
}

impl Pump {
    fn fail(&self, error: String) {
        let _ = self.errors.send(error);
        self.wake.wake();
    }

    fn publish_preview(&self, encoding: &Encoding) {
        if let Some(picture) = encoding.preview() {
            *self.preview.lock() = Some(picture);
            self.preview_stale.store(false, Ordering::Release);
            self.wake.wake();
        }
    }

    fn run(self) {
        let uplink = match self.uplink.recv() {
            Ok(Ok(uplink)) => uplink,
            Ok(Err(error)) => return self.fail(error),
            Err(_) => return,
        };
        self.stream_id.store(uplink.stream_id(), Ordering::Release);
        self.wake.wake();
        let mut encoding = Encoding::new(VideoQuality::default(), STANDARD_FPS);
        while !self.stop.load(Ordering::Acquire) {
            if self.closed.load(Ordering::Acquire) {
                return self.fail(t!("screen_sender.window_closed").into_owned());
            }
            let wanted = self.keyframe.swap(false, Ordering::AcqRel);
            let encoded = match self.frames.recv_timeout(IDLE_TICK) {
                Ok(frame) => {
                    let result = encoding.encode(&frame, wanted);
                    if result.is_ok() {
                        if self.previewing.load(Ordering::Acquire) {
                            self.publish_preview(&encoding);
                        } else {
                            self.preview_stale.store(true, Ordering::Release);
                        }
                    }
                    Some(result)
                }
                Err(RecvTimeoutError::Timeout) => {
                    if self.previewing.load(Ordering::Acquire)
                        && self.preview_stale.swap(false, Ordering::AcqRel)
                    {
                        self.publish_preview(&encoding);
                    }
                    if wanted { encoding.again(true) } else { None }
                }
                Err(RecvTimeoutError::Disconnected) => return,
            };
            match encoded {
                Some(Ok(picture)) => {
                    let size = encoding.size().unwrap_or(VideoSize {
                        width: 0,
                        height: 0,
                    });
                    let (width, height) = (
                        u16::try_from(size.width).unwrap_or(u16::MAX),
                        u16::try_from(size.height).unwrap_or(u16::MAX),
                    );
                    match uplink.send(&picture.data, picture.keyframe, width, height) {
                        Queued::Sent => {}
                        Queued::Dropped => self.keyframe.store(true, Ordering::Release),
                        Queued::Closed => {
                            return self.fail(t!("screen_sender.connection_lost").into_owned());
                        }
                    }
                }
                Some(Err(error)) => return self.fail(error),
                None => {}
            }
        }
    }
}

/// Ein laufendes Teilen. Faellt es, enden Aufnahme, Thread und Stream.
pub(super) struct Sharing {
    capture: Option<ScreenCapture>,
    thread: Option<JoinHandle<()>>,
    stop: Arc<AtomicBool>,
    keyframe: Arc<AtomicBool>,
    stream_id: Arc<AtomicU16>,
    preview: Arc<Mutex<Option<Arc<DecodedPicture>>>>,
    previewing: Arc<AtomicBool>,
    preview_stale: Arc<AtomicBool>,
    finished: Arc<AtomicBool>,
}

impl Sharing {
    pub(super) fn start(
        source: &ScreenSource,
        session: &Session,
        runtime: &tokio::runtime::Handle,
        errors: mpsc::Sender<String>,
        wake: Arc<WakeCell>,
    ) -> Result<Self, String> {
        let (frames, frame_inbox) = mpsc::sync_channel(1);
        let closed = Arc::new(AtomicBool::new(false));
        let options = CaptureOptions {
            cursor: true,
            max_fps: STANDARD_FPS,
        };
        let slot = Slot {
            frames,
            closed: Arc::clone(&closed),
        };
        let capture = ScreenCapture::start(source, options, slot)
            .map_err(|e| crate::texts::device_error(&e))?;
        let (uplink_ready, uplink) = mpsc::channel();
        let opening = session.clone();
        runtime.spawn(async move {
            let opened = opening
                .open_video_uplink(StreamKind::Screen, &t!("screen_sender.title"))
                .await
                .map_err(|e| e.to_string());
            let _ = uplink_ready.send(opened);
        });
        let stop = Arc::new(AtomicBool::new(false));
        let keyframe = Arc::new(AtomicBool::new(false));
        let stream_id = Arc::new(AtomicU16::new(0));
        let preview = Arc::new(Mutex::new(None));
        let previewing = Arc::new(AtomicBool::new(false));
        let preview_stale = Arc::new(AtomicBool::new(false));
        let finished = Arc::new(AtomicBool::new(false));
        let pump = Pump {
            frames: frame_inbox,
            uplink,
            keyframe: Arc::clone(&keyframe),
            stop: Arc::clone(&stop),
            closed,
            stream_id: Arc::clone(&stream_id),
            preview: Arc::clone(&preview),
            previewing: Arc::clone(&previewing),
            preview_stale: Arc::clone(&preview_stale),
            errors,
            wake,
        };
        let done = Arc::clone(&finished);
        let thread = std::thread::Builder::new()
            .name("echo-screen-encode".into())
            .spawn(move || {
                pump.run();
                done.store(true, Ordering::Release);
            })
            .map_err(|e| t!("screen_sender.thread", detail = e).into_owned())?;
        Ok(Self {
            capture: Some(capture),
            thread: Some(thread),
            stop,
            keyframe,
            stream_id,
            preview,
            previewing,
            preview_stale,
            finished,
        })
    }

    /// Schaltet die lokale Vorschau an oder aus; ausgeschaltet entsteht kein
    /// Umwandlungsaufwand und kein Bild bleibt im Speicher.
    pub(super) fn set_previewing(&self, on: bool) {
        self.previewing.store(on, Ordering::Release);
        if on {
            self.preview_stale.store(true, Ordering::Release);
        } else {
            *self.preview.lock() = None;
        }
    }

    /// Das zuletzt aufbereitete Vorschaubild des eigenen Bildschirms.
    pub(super) fn preview(&self) -> Option<Arc<DecodedPicture>> {
        self.preview.lock().clone()
    }

    /// Ein Keyframe, wenn die Bitte dem eigenen Stream gilt.
    pub(super) fn keyframe_requested(&self, stream_id: u16) {
        if self.stream_id.load(Ordering::Acquire) == stream_id {
            self.keyframe.store(true, Ordering::Release);
        }
    }

    /// Der Thread hat aufgegeben (Fehler oder Fenster zu).
    pub(super) fn finished(&self) -> bool {
        self.finished.load(Ordering::Acquire)
    }
}

impl Drop for Sharing {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        // Erst die Aufnahme: dann kommen keine Bilder mehr nach.
        self.capture = None;
        if let Some(thread) = self.thread.take() {
            // Ein Thread, der in Panik endete, hat nichts mehr zu melden.
            let _ = thread.join();
        }
    }
}

impl std::fmt::Debug for Sharing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sharing")
            .field("stream_id", &self.stream_id.load(Ordering::Relaxed))
            .finish_non_exhaustive()
    }
}

/// Der Kodierer scheiterte; sein Grund ist technisch und bleibt Detail.
fn encoder_failed(error: &impl std::fmt::Display) -> String {
    t!("screen_sender.encoder", detail = error).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn captured(width: u32, height: u32) -> Captured {
        Captured {
            width,
            height,
            data: vec![90; (width * height * 4) as usize],
        }
    }

    #[test]
    fn the_first_picture_is_a_keyframe_in_the_fitted_size() {
        let mut encoding = Encoding::new(VideoQuality::P480, 30);
        assert!(encoding.again(true).is_none(), "noch kein Bild");
        let first = encoding.encode(&captured(1280, 720), false).unwrap();
        assert!(first.keyframe);
        assert_eq!(
            encoding.size(),
            Some(VideoSize {
                width: 852,
                height: 480
            })
        );
        assert!(
            !encoding
                .encode(&captured(1280, 720), false)
                .unwrap()
                .keyframe
        );
    }

    #[test]
    fn a_still_screen_gives_a_keyframe_on_request() {
        let mut encoding = Encoding::new(VideoQuality::P480, 30);
        encoding.encode(&captured(64, 48), false).unwrap();
        assert!(encoding.again(true).unwrap().unwrap().keyframe);
        assert!(!encoding.again(false).unwrap().unwrap().keyframe);
    }

    #[test]
    fn a_new_source_size_starts_over_with_a_keyframe() {
        let mut encoding = Encoding::new(VideoQuality::Source, 30);
        encoding.encode(&captured(64, 48), false).unwrap();
        let resized = encoding.encode(&captured(96, 64), false).unwrap();
        assert!(resized.keyframe);
        assert_eq!(
            encoding.size(),
            Some(VideoSize {
                width: 96,
                height: 64
            })
        );
    }

    #[test]
    fn encoding_preview_converts_the_fitted_picture_to_bgra() {
        let mut encoding = Encoding::new(VideoQuality::P480, 30);
        assert!(encoding.preview().is_none());
        encoding.encode(&captured(1280, 720), false).unwrap();
        let preview = encoding.preview().unwrap();
        assert_eq!((preview.width, preview.height), (852, 480));
        assert_eq!(preview.bgra.len(), (852 * 480 * 4) as usize);
    }
}
