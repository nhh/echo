//! Der eigene Bildschirm hinaus in einer 2-Stufen-Pipeline:
//! 1. `echo-screen-prep`: skaliert und wandelt BGRA -> I420 parallel in
//!    recycelte Puffer und liefert bei aktiver Eigen-Vorschau das Original-BGRA
//!    ohne Rueckwandlung an die UI.
//! 2. `echo-screen-encode`: kodiert das fertige I420 mit `VideoEncoder`,
//!    reiht Pakete in den `VideoUplink` ein (mit gemeinsamem `KeyframeCooldown`
//!    gegen Keyframe-Stuerme) und bedient Keyframe-Wuensche bei Stillstand.

use rust_i18n::t;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU16, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use echo_core::{Queued, Session, VideoUplink};
use echo_devices::video::{BgraFrame, CaptureOptions, FrameSink, ScreenCapture, ScreenSource};
use echo_media::video::{
    Bgra, DecodedPicture, EncodedPicture, I420, KeyframeCooldown, STANDARD_FPS, VideoEncoder,
    VideoQuality, VideoSize, bgra_to_i420, i420_to_bgra,
};
use echo_protocol::StreamKind;
use parking_lot::Mutex;

use super::super::voice::WakeCell;

/// So oft schauen die Threads nach Haltesignal, Fenster-Ende und
/// Keyframe-Wunsch, wenn Windows bei Stillstand kein neues Bild liefert.
const IDLE_TICK: Duration = Duration::from_millis(200);

/// Ein aufgenommenes Bild, kopiert aus dem Puffer von Windows.
pub(super) struct Captured {
    width: u32,
    height: u32,
    data: Vec<u8>,
}

/// Legt jedes Bild ab, wenn die Vorbereitungsstufe das letzte schon genommen
/// hat; sonst faellt es weg (Encoder kommt nicht nach).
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

/// Skaliert ein aufgenommenes BGRA-Bild in einen moeglichst wiederverwendeten
/// `I420`-Puffer in der zur Qualitaetsstufe passenden Zielgroesse.
pub(super) fn prepare_i420(frame: &Captured, quality: VideoQuality, reuse: Option<I420>) -> I420 {
    let target = quality.fit(VideoSize {
        width: frame.width,
        height: frame.height,
    });
    let (w, h) = (target.width as usize, target.height as usize);
    let mut picture = match reuse {
        Some(buf) if buf.width == w && buf.height == h => buf,
        _ => I420::black(w, h),
    };
    let bgra = Bgra {
        width: frame.width,
        height: frame.height,
        data: &frame.data,
    };
    bgra_to_i420(&bgra, &mut picture);
    picture
}

/// Kodiert fertige `I420`-Bilder und behaelt das letzte Bild fuer Keyframes
/// bei Stillstand. Eine neue Zielgroesse (Fenster gezogen oder Qualitaet
/// umgestellt) baut den Encoder neu.
pub(super) struct Encoding {
    fps: u32,
    encoder: Option<VideoEncoder>,
    picture: Option<I420>,
}

impl Encoding {
    pub(super) fn new(fps: u32) -> Self {
        Self {
            fps,
            encoder: None,
            picture: None,
        }
    }

    /// Ein fertiges `I420`-Bild; liefert das kodierte Paket und den vorherigen
    /// `I420`-Puffer zum Recycling zurueck.
    pub(super) fn encode_i420(
        &mut self,
        picture: I420,
        keyframe: bool,
    ) -> Result<(EncodedPicture, Option<I420>), String> {
        let size = VideoSize {
            width: u32::try_from(picture.width).unwrap_or(u32::MAX),
            height: u32::try_from(picture.height).unwrap_or(u32::MAX),
        };
        if self.size() != Some(size) {
            self.encoder = Some(VideoEncoder::new(size, self.fps).map_err(|e| encoder_failed(&e))?);
        }
        let recycled = self.picture.replace(picture);
        let encoded = self
            .again(keyframe)
            .unwrap_or_else(|| Err(t!("screen_sender.no_encoder").into_owned()))?;
        Ok((encoded, recycled))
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

    /// Fallback-Vorschau aus dem letzten I420-Bild, wenn die lokale Vorschau
    /// bei stehendem Bildschirm nachtraeglich eingeschaltet wird.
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

/// Stufe 1: wandelt BGRA -> I420 parallel um und fuettert bei aktiver Vorschau
/// das Original-BGRA direkt in den Vorschau-Puffer (ohne I420->BGRA-Rueckweg).
struct Prep {
    frames: Receiver<Captured>,
    ready: SyncSender<I420>,
    recycle: Receiver<I420>,
    quality: Arc<AtomicU8>,
    stop: Arc<AtomicBool>,
    closed: Arc<AtomicBool>,
    preview: Arc<Mutex<Option<Arc<DecodedPicture>>>>,
    previewing: Arc<AtomicBool>,
    preview_stale: Arc<AtomicBool>,
    wake: Arc<WakeCell>,
}

impl Prep {
    fn run(self) {
        let mut spare: Option<I420> = None;
        while !self.stop.load(Ordering::Acquire) {
            if self.closed.load(Ordering::Acquire) {
                return;
            }
            let frame = match self.frames.recv_timeout(IDLE_TICK) {
                Ok(frame) => frame,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            let quality = VideoQuality::from_u8(self.quality.load(Ordering::Acquire));
            let reuse = spare.take().or_else(|| self.recycle.try_recv().ok());
            let picture = prepare_i420(&frame, quality, reuse);

            if self.previewing.load(Ordering::Acquire) {
                // Zero-Copy-Uebergabe des Original-BGRA fuer scharfe Eigen-Vorschau.
                *self.preview.lock() = Some(Arc::new(DecodedPicture {
                    width: frame.width,
                    height: frame.height,
                    bgra: frame.data,
                }));
                self.preview_stale.store(false, Ordering::Release);
                self.wake.wake();
            } else {
                self.preview_stale.store(true, Ordering::Release);
            }

            if let Err(mpsc::TrySendError::Full(unused)) = self.ready.try_send(picture) {
                spare = Some(unused);
            }
        }
    }
}

/// Stufe 2: kodiert vorbereitete I420-Bilder und sendet sie ueber den Uplink.
struct Pump {
    ready: Receiver<I420>,
    recycle: SyncSender<I420>,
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
        let mut encoding = Encoding::new(STANDARD_FPS);
        let mut drop_cooldown = KeyframeCooldown::default();
        while !self.stop.load(Ordering::Acquire) {
            if self.closed.load(Ordering::Acquire) {
                return self.fail(t!("screen_sender.window_closed").into_owned());
            }
            let wanted = self.keyframe.swap(false, Ordering::AcqRel);
            let encoded = match self.ready.recv_timeout(IDLE_TICK) {
                Ok(picture) => match encoding.encode_i420(picture, wanted) {
                    Ok((pic, recycled)) => {
                        if let Some(buf) = recycled {
                            let _ = self.recycle.try_send(buf);
                        }
                        Some(Ok(pic))
                    }
                    Err(err) => Some(Err(err)),
                },
                Err(RecvTimeoutError::Timeout) => {
                    if self.previewing.load(Ordering::Acquire)
                        && self.preview_stale.swap(false, Ordering::AcqRel)
                    {
                        self.publish_preview(&encoding);
                    }
                    if wanted { encoding.again(true) } else { None }
                }
                Err(RecvTimeoutError::Disconnected) => {
                    if self.closed.load(Ordering::Acquire) {
                        return self.fail(t!("screen_sender.window_closed").into_owned());
                    }
                    return;
                }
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
                        Queued::Dropped => {
                            if drop_cooldown.on_drop(Instant::now()) {
                                self.keyframe.store(true, Ordering::Release);
                            }
                        }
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

/// Ein laufendes Teilen. Faellt es, enden Aufnahme, Pipeline-Threads und Stream.
pub(super) struct Sharing {
    capture: Option<ScreenCapture>,
    prep_thread: Option<JoinHandle<()>>,
    encode_thread: Option<JoinHandle<()>>,
    stop: Arc<AtomicBool>,
    keyframe: Arc<AtomicBool>,
    quality: Arc<AtomicU8>,
    stream_id: Arc<AtomicU16>,
    preview: Arc<Mutex<Option<Arc<DecodedPicture>>>>,
    previewing: Arc<AtomicBool>,
    preview_stale: Arc<AtomicBool>,
    finished: Arc<AtomicBool>,
}

impl Sharing {
    pub(super) fn start(
        source: &ScreenSource,
        quality: VideoQuality,
        session: &Session,
        runtime: &tokio::runtime::Handle,
        errors: mpsc::Sender<String>,
        wake: Arc<WakeCell>,
    ) -> Result<Self, String> {
        let (frames, frame_inbox) = mpsc::sync_channel(1);
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let (recycle_tx, recycle_rx) = mpsc::sync_channel(2);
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
        let quality_atom = Arc::new(AtomicU8::new(quality.to_u8()));
        let stream_id = Arc::new(AtomicU16::new(0));
        let preview = Arc::new(Mutex::new(None));
        let previewing = Arc::new(AtomicBool::new(false));
        let preview_stale = Arc::new(AtomicBool::new(false));
        let finished = Arc::new(AtomicBool::new(false));

        let prep = Prep {
            frames: frame_inbox,
            ready: ready_tx,
            recycle: recycle_rx,
            quality: Arc::clone(&quality_atom),
            stop: Arc::clone(&stop),
            closed: Arc::clone(&closed),
            preview: Arc::clone(&preview),
            previewing: Arc::clone(&previewing),
            preview_stale: Arc::clone(&preview_stale),
            wake: Arc::clone(&wake),
        };
        let prep_thread = std::thread::Builder::new()
            .name("echo-screen-prep".into())
            .spawn(move || prep.run())
            .map_err(|e| t!("screen_sender.thread", detail = e).into_owned())?;

        let pump = Pump {
            ready: ready_rx,
            recycle: recycle_tx,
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
        let encode_thread = match std::thread::Builder::new()
            .name("echo-screen-encode".into())
            .spawn(move || {
                pump.run();
                done.store(true, Ordering::Release);
            }) {
            Ok(thread) => thread,
            Err(e) => {
                stop.store(true, Ordering::Release);
                drop(capture);
                let _ = prep_thread.join();
                return Err(t!("screen_sender.thread", detail = e).into_owned());
            }
        };

        Ok(Self {
            capture: Some(capture),
            prep_thread: Some(prep_thread),
            encode_thread: Some(encode_thread),
            stop,
            keyframe,
            quality: quality_atom,
            stream_id,
            preview,
            previewing,
            preview_stale,
            finished,
        })
    }

    /// Aendert die Zielqualitaet im laufenden Stream; greift mit dem naechsten
    /// Bild und erzeugt dabei automatisch ein frisches Keyframe.
    pub(super) fn set_quality(&self, quality: VideoQuality) {
        self.quality.store(quality.to_u8(), Ordering::Release);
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

    /// Der Encoder-Thread hat aufgegeben (Fehler oder Fenster zu).
    pub(super) fn finished(&self) -> bool {
        self.finished.load(Ordering::Acquire)
    }
}

impl Drop for Sharing {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        // Erst die Aufnahme: dann kommen keine Bilder mehr nach.
        self.capture = None;
        if let Some(thread) = self.prep_thread.take() {
            let _ = thread.join();
        }
        if let Some(thread) = self.encode_thread.take() {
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
        let mut encoding = Encoding::new(30);
        assert!(encoding.again(true).is_none(), "noch kein Bild");
        let first_buf = prepare_i420(&captured(1280, 720), VideoQuality::P480, None);
        let (first, recycled) = encoding.encode_i420(first_buf, false).unwrap();
        assert!(first.keyframe);
        assert!(recycled.is_none());
        assert_eq!(
            encoding.size(),
            Some(VideoSize {
                width: 852,
                height: 480
            })
        );
        let second_buf = prepare_i420(&captured(1280, 720), VideoQuality::P480, None);
        let (second, recycled) = encoding.encode_i420(second_buf, false).unwrap();
        assert!(!second.keyframe);
        assert!(recycled.is_some(), "alter Puffer geht ins Recycling");
    }

    #[test]
    fn a_still_screen_gives_a_keyframe_on_request() {
        let mut encoding = Encoding::new(30);
        let pic = prepare_i420(&captured(64, 48), VideoQuality::P480, None);
        encoding.encode_i420(pic, false).unwrap();
        assert!(encoding.again(true).unwrap().unwrap().keyframe);
        assert!(!encoding.again(false).unwrap().unwrap().keyframe);
    }

    #[test]
    fn a_new_source_size_or_quality_starts_over_with_a_keyframe() {
        let mut encoding = Encoding::new(30);
        let p1 = prepare_i420(&captured(1280, 720), VideoQuality::P480, None);
        let (_, r1) = encoding.encode_i420(p1, false).unwrap();
        assert_eq!(
            encoding.size(),
            Some(VideoSize {
                width: 852,
                height: 480
            })
        );
        // Wechsel auf 720p baut Encoder neu und liefert sofort ein Keyframe.
        let p2 = prepare_i420(&captured(1280, 720), VideoQuality::P720, r1);
        let (resized, _) = encoding.encode_i420(p2, false).unwrap();
        assert!(resized.keyframe);
        assert_eq!(
            encoding.size(),
            Some(VideoSize {
                width: 1280,
                height: 720
            })
        );
    }

    #[test]
    fn encoding_preview_converts_the_fitted_picture_to_bgra() {
        let mut encoding = Encoding::new(30);
        assert!(encoding.preview().is_none());
        let p = prepare_i420(&captured(1280, 720), VideoQuality::P480, None);
        encoding.encode_i420(p, false).unwrap();
        let preview = encoding.preview().unwrap();
        assert_eq!((preview.width, preview.height), (852, 480));
        assert_eq!(preview.bgra.len(), (852 * 480 * 4) as usize);
    }
}
