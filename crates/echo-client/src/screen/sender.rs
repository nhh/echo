//! Der eigene Bildschirm (inkl. Spiele mit bis zu 60 fps und Ton) in einer
//! 2-Stufen-Video-Pipeline plus optionalem WASAPI-Process-Loopback-Ton:
//! 1. `echo-screen-prep`: skaliert und wandelt BGRA -> I420 parallel in
//!    recycelte Puffer, recycelt BGRA-Aufnahmepuffer (null Allokation pro
//!    Frame) und liefert bei aktiver Eigen-Vorschau das Original-BGRA ohne
//!    Rueckwandlung an die UI.
//! 2. `echo-screen-encode`: kodiert das fertige I420 mit `ScreenEncoder`
//!    (Hardware-H.264 ueber Vulkan Video / VideoToolbox mit automatischem
//!    CPU-Fallback auf `rusty_h264`), reiht Pakete in den `VideoUplink` ein
//!    (mit gemeinsamem `KeyframeCooldown` gegen Keyframe-Stuerme) und bedient
//!    Keyframe-Wuensche bei Stillstand.
//! 3. Optional `echo-loopback`: nimmt System- oder Programmton (ohne echo)
//!    als 20-ms-Stereo-Frames auf, kodiert direkt per Opus und sendet ueber
//!    denselben `VideoUplink::send_sound`.

use rust_i18n::t;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU16, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use echo_core::{Queued, Session, VideoUplink};
use echo_devices::audio::{LoopbackCapture, LoopbackTarget};
use echo_devices::video::{
    BgraFrame, CaptureOptions, FrameSink, ScreenCapture, ScreenEncoder, ScreenSource,
};
use echo_media::video::{
    Bgra, DecodedPicture, I420, KeyframeCooldown, VideoQuality, VideoSize, bgra_to_i420,
    i420_to_bgra,
};
use echo_media::voice::{
    MAX_PACKET_BYTES, MUSIC_BITRATE, Opus, StreamKind as VoiceStreamKind, VoiceCodec as _,
};
use echo_protocol::{StreamKind, VideoCodec};
use gpui_kit::RenderImage;
use parking_lot::Mutex;

use super::super::voice::WakeCell;
use super::into_render_image;

/// So oft schauen die Threads nach Haltesignal, Fenster-Ende und
/// Keyframe-Wunsch, wenn Windows bei Stillstand kein neues Bild liefert.
const IDLE_TICK: Duration = Duration::from_millis(200);

/// Hoechste Zahl vorgehaltener BGRA-Aufnahmepuffer fuer Zero-Alloc-Capture.
const BGRA_POOL_CAP: usize = 2;

/// Ein aufgenommenes Bild, kopiert aus dem Puffer von Windows.
pub(super) struct Captured {
    width: u32,
    height: u32,
    data: Vec<u8>,
}

/// Kleiner Puffer-Pool fuer aufgenommene BGRA-Frames, damit bei 60 fps nicht
/// 480 MB/s auf dem Heap allokiert und freigegeben werden.
#[derive(Default)]
struct BgraPool {
    free: Mutex<Vec<Vec<u8>>>,
}

impl BgraPool {
    fn take(&self, bytes: &[u8]) -> Vec<u8> {
        let mut buf = self.free.lock().pop().unwrap_or_default();
        buf.clear();
        buf.extend_from_slice(bytes);
        buf
    }

    fn recycle(&self, buf: Vec<u8>) {
        let mut free = self.free.lock();
        if free.len() < BGRA_POOL_CAP {
            free.push(buf);
        }
    }
}

/// Legt jedes Bild ab, wenn die Vorbereitungsstufe das letzte schon genommen
/// hat; sonst faellt es weg (Encoder kommt nicht nach) und der Puffer geht
/// direkt zurueck in den Pool.
struct Slot {
    frames: SyncSender<Captured>,
    pool: Arc<BgraPool>,
    closed: Arc<AtomicBool>,
}

impl FrameSink for Slot {
    fn frame(&mut self, frame: &BgraFrame<'_>) {
        let data = self.pool.take(frame.data);
        if let Err(mpsc::TrySendError::Full(dropped)) = self.frames.try_send(Captured {
            width: frame.width,
            height: frame.height,
            data,
        }) {
            self.pool.recycle(dropped.data);
        }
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
/// bei Stillstand. Eine neue Zielgroesse oder Bildrate baut den Encoder neu.
pub(super) struct Encoding {
    encoder: Option<ScreenEncoder>,
    picture: Option<I420>,
}

/// Ein geliehenes kodiertes Bild aus dem Puffer des Encoders (null Allokation).
pub(super) struct EncodedRef<'a> {
    pub(super) data: &'a [u8],
    pub(super) keyframe: bool,
    pub(super) codec: VideoCodec,
    pub(super) size: VideoSize,
}

impl Encoding {
    pub(super) fn new() -> Self {
        Self {
            encoder: None,
            picture: None,
        }
    }

    /// Ein fertiges `I420`-Bild; liefert das kodierte Paket geliehen aus dem
    /// Encoder-Scratchpuffer und den vorherigen `I420`-Puffer zum Recycling.
    pub(super) fn encode_i420(
        &mut self,
        picture: I420,
        fps: u32,
        keyframe: bool,
    ) -> Result<(EncodedRef<'_>, Option<I420>), String> {
        let size = VideoSize {
            width: u32::try_from(picture.width).unwrap_or(u32::MAX),
            height: u32::try_from(picture.height).unwrap_or(u32::MAX),
        };
        let fps = fps.max(1);
        if self.size() != Some(size) || self.fps() != Some(fps) {
            self.encoder = Some(ScreenEncoder::new(size, fps).map_err(|e| encoder_failed(&e))?);
        }
        let recycled = self.picture.replace(picture);
        let encoded = self
            .again(keyframe)
            .unwrap_or_else(|| Err(t!("screen_sender.no_encoder").into_owned()))?;
        Ok((encoded, recycled))
    }

    /// Das letzte Bild noch einmal, etwa als Keyframe fuer einen neuen
    /// Zuschauer; `None`, solange es keines gab.
    pub(super) fn again(&mut self, keyframe: bool) -> Option<Result<EncodedRef<'_>, String>> {
        let (encoder, picture) = (self.encoder.as_mut()?, self.picture.as_ref()?);
        if keyframe {
            encoder.request_keyframe();
        }
        let size = encoder.size();
        Some(
            encoder
                .encode_i420(picture)
                .map(|chunk| EncodedRef {
                    data: chunk.data,
                    keyframe: chunk.keyframe,
                    codec: chunk.codec,
                    size,
                })
                .map_err(|e| encoder_failed(&e)),
        )
    }

    pub(super) fn size(&self) -> Option<VideoSize> {
        self.encoder.as_ref().map(ScreenEncoder::size)
    }

    pub(super) fn fps(&self) -> Option<u32> {
        self.encoder.as_ref().map(ScreenEncoder::fps)
    }

    /// Fallback-Vorschau aus dem letzten I420-Bild, wenn die lokale Vorschau
    /// bei stehendem Bildschirm nachtraeglich eingeschaltet wird.
    pub(super) fn preview(&self) -> Option<Arc<RenderImage>> {
        let picture = self.picture.as_ref()?;
        let size = self.size()?;
        into_render_image(DecodedPicture {
            width: size.width,
            height: size.height,
            bgra: i420_to_bgra(picture),
        })
    }
}

/// Startet oder stoppt die begleitende WASAPI-Loopback-Tonaufnahme fuer den
/// geteilten Bildschirm/das Spiel; Fehler (z. B. `Unsupported` auf Linux/macOS)
/// beenden den Videostream nicht.
fn sync_audio_capture(
    slot: &Mutex<Option<LoopbackCapture>>,
    target: Option<LoopbackTarget>,
    uplink: Option<&Arc<VideoUplink>>,
    enabled: bool,
) {
    let mut guard = slot.lock();
    if !enabled {
        *guard = None;
        return;
    }
    if guard.as_ref().is_some_and(LoopbackCapture::is_running) {
        return;
    }
    let (Some(target), Some(uplink)) = (target, uplink.map(Arc::clone)) else {
        return;
    };
    let Ok(mut encoder) = Opus.encoder(VoiceStreamKind::Music, MUSIC_BITRATE) else {
        return;
    };
    let mut packet = [0u8; MAX_PACKET_BYTES];
    let started = Instant::now();
    if let Ok(capture) = LoopbackCapture::start(
        target,
        move |pcm| {
            if let Ok(len) = encoder.encode(pcm, &mut packet) {
                #[allow(clippy::cast_possible_truncation)] // ms-Umlauf wie im Protokoll
                let stamp = started.elapsed().as_millis() as u32;
                let _ = uplink.send_sound(stamp, &packet[..len]);
            }
        },
        |_| {},
    ) {
        *guard = Some(capture);
    }
}

/// Geteilter Zustand der lokalen Eigen-Vorschau zwischen UI, Prep- und
/// Encoder-Thread.
#[derive(Default)]
struct PreviewState {
    picture: Mutex<Option<Arc<RenderImage>>>,
    active: AtomicBool,
    stale: AtomicBool,
}

impl PreviewState {
    fn set_active(&self, on: bool) {
        self.active.store(on, Ordering::Release);
        if on {
            self.stale.store(true, Ordering::Release);
        } else {
            *self.picture.lock() = None;
        }
    }

    fn is_active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    fn take_stale(&self) -> bool {
        self.stale.swap(false, Ordering::AcqRel)
    }

    fn mark_stale(&self) {
        self.stale.store(true, Ordering::Release);
    }

    fn publish(&self, picture: Arc<RenderImage>, wake: &WakeCell) {
        *self.picture.lock() = Some(picture);
        self.stale.store(false, Ordering::Release);
        wake.wake();
    }

    fn get(&self) -> Option<Arc<RenderImage>> {
        self.picture.lock().clone()
    }
}

/// Stufe 1: wandelt BGRA -> I420 parallel um, recycelt BGRA-Puffer und
/// fuettert bei aktiver Vorschau das Original-BGRA direkt in die Vorschau.
struct Prep {
    frames: Receiver<Captured>,
    bgra_pool: Arc<BgraPool>,
    ready: SyncSender<I420>,
    recycle: Receiver<I420>,
    quality: Arc<AtomicU8>,
    stop: Arc<AtomicBool>,
    closed: Arc<AtomicBool>,
    preview: Arc<PreviewState>,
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

            if self.preview.is_active() {
                // Zero-Copy-Uebergabe des Original-BGRA direkt in ein RenderImage.
                if let Some(image) = into_render_image(DecodedPicture {
                    width: frame.width,
                    height: frame.height,
                    bgra: frame.data,
                }) {
                    self.preview.publish(image, &self.wake);
                }
            } else {
                self.preview.mark_stale();
                self.bgra_pool.recycle(frame.data);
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
    shared_uplink: Arc<Mutex<Option<Arc<VideoUplink>>>>,
    audio_capture: Arc<Mutex<Option<LoopbackCapture>>>,
    audio_target: Option<LoopbackTarget>,
    share_audio: Arc<AtomicBool>,
    fps: Arc<AtomicU32>,
    keyframe: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    closed: Arc<AtomicBool>,
    stream_id: Arc<AtomicU16>,
    preview: Arc<PreviewState>,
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
            self.preview.publish(picture, &self.wake);
        }
    }

    fn run(self) {
        let uplink = match self.uplink.recv() {
            Ok(Ok(uplink)) => Arc::new(uplink),
            Ok(Err(error)) => return self.fail(error),
            Err(_) => return,
        };
        {
            let mut slot = self.shared_uplink.lock();
            *slot = Some(Arc::clone(&uplink));
            sync_audio_capture(
                &self.audio_capture,
                self.audio_target,
                slot.as_ref(),
                self.share_audio.load(Ordering::Acquire),
            );
        }
        self.stream_id.store(uplink.stream_id(), Ordering::Release);
        self.wake.wake();
        let mut encoding = Encoding::new();
        let mut drop_cooldown = KeyframeCooldown::default();
        while !self.stop.load(Ordering::Acquire) {
            if self.closed.load(Ordering::Acquire) {
                return self.fail(t!("screen_sender.window_closed").into_owned());
            }
            let wanted = self.keyframe.swap(false, Ordering::AcqRel);
            let target_fps = self.fps.load(Ordering::Acquire);
            let encoded = match self.ready.recv_timeout(IDLE_TICK) {
                Ok(picture) => match encoding.encode_i420(picture, target_fps, wanted) {
                    Ok((pic, recycled)) => {
                        if let Some(buf) = recycled {
                            let _ = self.recycle.try_send(buf);
                        }
                        Some(Ok(pic))
                    }
                    Err(err) => Some(Err(err)),
                },
                Err(RecvTimeoutError::Timeout) => {
                    if self.preview.is_active() && self.preview.take_stale() {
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
                    let (width, height) = (
                        u16::try_from(picture.size.width).unwrap_or(u16::MAX),
                        u16::try_from(picture.size.height).unwrap_or(u16::MAX),
                    );
                    match uplink.send(picture.codec, picture.data, picture.keyframe, width, height)
                    {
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

/// Ein laufendes Teilen. Faellt es, enden Aufnahme, Ton, Pipeline-Threads und Stream.
pub(super) struct Sharing {
    source: ScreenSource,
    frames_tx: SyncSender<Captured>,
    bgra_pool: Arc<BgraPool>,
    closed: Arc<AtomicBool>,
    capture: Option<ScreenCapture>,
    audio_capture: Arc<Mutex<Option<LoopbackCapture>>>,
    audio_target: Option<LoopbackTarget>,
    shared_uplink: Arc<Mutex<Option<Arc<VideoUplink>>>>,
    prep_thread: Option<JoinHandle<()>>,
    encode_thread: Option<JoinHandle<()>>,
    stop: Arc<AtomicBool>,
    keyframe: Arc<AtomicBool>,
    quality: Arc<AtomicU8>,
    fps: Arc<AtomicU32>,
    share_audio: Arc<AtomicBool>,
    stream_id: Arc<AtomicU16>,
    preview: Arc<PreviewState>,
    finished: Arc<AtomicBool>,
}

/// Optionen zum Starten eines Screen-/Game-Streams.
#[derive(Clone, Copy)]
pub(super) struct StartConfig<'a> {
    pub(super) source: &'a ScreenSource,
    pub(super) audio_target: Option<LoopbackTarget>,
    pub(super) quality: VideoQuality,
    pub(super) fps: u32,
    pub(super) share_audio: bool,
}

/// Oeffnet den Video-/Audio-Uplink asynchron auf der tokio-Laufzeit.
fn open_uplink_async(
    session: &Session,
    runtime: &tokio::runtime::Handle,
) -> Receiver<Result<VideoUplink, String>> {
    let (ready, rx) = mpsc::channel();
    let opening = session.clone();
    runtime.spawn(async move {
        let opened = opening
            .open_video_uplink(StreamKind::Screen, &t!("screen_sender.title"))
            .await
            .map_err(|e| e.to_string());
        let _ = ready.send(opened);
    });
    rx
}

impl Sharing {
    pub(super) fn start(
        cfg: StartConfig<'_>,
        session: &Session,
        runtime: &tokio::runtime::Handle,
        errors: mpsc::Sender<String>,
        wake: Arc<WakeCell>,
    ) -> Result<Self, String> {
        let (frames_tx, frame_inbox) = mpsc::sync_channel(1);
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let (recycle_tx, recycle_rx) = mpsc::sync_channel(2);
        let bgra_pool = Arc::new(BgraPool::default());
        let closed = Arc::new(AtomicBool::new(false));
        let fps_val = cfg.fps.max(1);
        let slot = Slot {
            frames: frames_tx.clone(),
            pool: Arc::clone(&bgra_pool),
            closed: Arc::clone(&closed),
        };
        let capture = ScreenCapture::start(
            cfg.source,
            CaptureOptions {
                cursor: true,
                max_fps: fps_val,
            },
            slot,
        )
        .map_err(|e| crate::texts::device_error(&e))?;
        let uplink = open_uplink_async(session, runtime);
        let stop = Arc::new(AtomicBool::new(false));
        let keyframe = Arc::new(AtomicBool::new(false));
        let quality_atom = Arc::new(AtomicU8::new(cfg.quality.to_u8()));
        let fps_atom = Arc::new(AtomicU32::new(fps_val));
        let share_audio_atom = Arc::new(AtomicBool::new(cfg.share_audio));
        let stream_id = Arc::new(AtomicU16::new(0));
        let shared_uplink = Arc::new(Mutex::new(None));
        let audio_capture = Arc::new(Mutex::new(None));
        let preview = Arc::new(PreviewState::default());
        let finished = Arc::new(AtomicBool::new(false));

        let prep = Prep {
            frames: frame_inbox,
            bgra_pool: Arc::clone(&bgra_pool),
            ready: ready_tx,
            recycle: recycle_rx,
            quality: Arc::clone(&quality_atom),
            stop: Arc::clone(&stop),
            closed: Arc::clone(&closed),
            preview: Arc::clone(&preview),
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
            shared_uplink: Arc::clone(&shared_uplink),
            audio_capture: Arc::clone(&audio_capture),
            audio_target: cfg.audio_target,
            share_audio: Arc::clone(&share_audio_atom),
            fps: Arc::clone(&fps_atom),
            keyframe: Arc::clone(&keyframe),
            stop: Arc::clone(&stop),
            closed: Arc::clone(&closed),
            stream_id: Arc::clone(&stream_id),
            preview: Arc::clone(&preview),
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
            source: cfg.source.clone(),
            frames_tx,
            bgra_pool,
            closed,
            capture: Some(capture),
            audio_capture,
            audio_target: cfg.audio_target,
            shared_uplink,
            prep_thread: Some(prep_thread),
            encode_thread: Some(encode_thread),
            stop,
            keyframe,
            quality: quality_atom,
            fps: fps_atom,
            share_audio: share_audio_atom,
            stream_id,
            preview,
            finished,
        })
    }

    /// Aendert die Zielqualitaet im laufenden Stream; greift mit dem naechsten
    /// Bild und erzeugt dabei automatisch ein frisches Keyframe.
    pub(super) fn set_quality(&self, quality: VideoQuality) {
        self.quality.store(quality.to_u8(), Ordering::Release);
    }

    /// Aendert die Bildrate im laufenden Stream (z. B. 30 <-> 60 fps): startet
    /// die Aufnahme mit dem neuen Takt neu, waehrend der Stream fuer Zuschauer
    /// unterbrechungsfrei offen bleibt.
    pub(super) fn set_fps(&mut self, fps: u32) {
        let fps = fps.max(1);
        if self.fps.swap(fps, Ordering::AcqRel) == fps {
            return;
        }
        let options = CaptureOptions {
            cursor: true,
            max_fps: fps,
        };
        let slot = Slot {
            frames: self.frames_tx.clone(),
            pool: Arc::clone(&self.bgra_pool),
            closed: Arc::clone(&self.closed),
        };
        if let Ok(next) = ScreenCapture::start(&self.source, options, slot) {
            self.capture = Some(next);
        }
    }

    /// Schaltet den begleitenden Desktop-/Spielton im laufenden Stream an/aus.
    pub(super) fn set_share_audio(&self, on: bool) {
        self.share_audio.store(on, Ordering::Release);
        let uplink = self.shared_uplink.lock();
        sync_audio_capture(&self.audio_capture, self.audio_target, uplink.as_ref(), on);
    }

    /// Schaltet die lokale Vorschau an oder aus; ausgeschaltet entsteht kein
    /// Umwandlungsaufwand und kein Bild bleibt im Speicher.
    pub(super) fn set_previewing(&self, on: bool) {
        self.preview.set_active(on);
    }

    /// Das zuletzt aufbereitete Vorschaubild des eigenen Bildschirms.
    pub(super) fn preview(&self) -> Option<Arc<RenderImage>> {
        self.preview.get()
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
        // Erst Ton- und Bildaufnahme beenden, bevor die Pipeline-Threads enden.
        *self.audio_capture.lock() = None;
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
        let mut encoding = Encoding::new();
        assert!(encoding.again(true).is_none(), "noch kein Bild");
        let first_buf = prepare_i420(&captured(1280, 720), VideoQuality::P480, None);
        let (first, recycled) = encoding.encode_i420(first_buf, 30, false).unwrap();
        assert!(first.keyframe);
        assert!(recycled.is_none());
        assert_eq!(
            encoding.size(),
            Some(VideoSize {
                width: 852,
                height: 480
            })
        );
        assert_eq!(encoding.fps(), Some(30));
        let second_buf = prepare_i420(&captured(1280, 720), VideoQuality::P480, None);
        let (second, recycled) = encoding.encode_i420(second_buf, 30, false).unwrap();
        assert!(!second.keyframe);
        assert!(recycled.is_some(), "alter Puffer geht ins Recycling");
    }

    #[test]
    fn a_still_screen_gives_a_keyframe_on_request() {
        let mut encoding = Encoding::new();
        let pic = prepare_i420(&captured(64, 48), VideoQuality::P480, None);
        encoding.encode_i420(pic, 30, false).unwrap();
        assert!(encoding.again(true).unwrap().unwrap().keyframe);
        assert!(!encoding.again(false).unwrap().unwrap().keyframe);
    }

    #[test]
    fn a_new_source_size_quality_or_fps_starts_over_with_a_keyframe() {
        let mut encoding = Encoding::new();
        let p1 = prepare_i420(&captured(1280, 720), VideoQuality::P480, None);
        let (_, r1) = encoding.encode_i420(p1, 30, false).unwrap();
        // Wechsel auf 720p baut Encoder neu und liefert sofort ein Keyframe.
        let p2 = prepare_i420(&captured(1280, 720), VideoQuality::P720, r1);
        let (resized, r2) = encoding.encode_i420(p2, 30, false).unwrap();
        assert!(resized.keyframe);
        assert_eq!(
            encoding.size(),
            Some(VideoSize {
                width: 1280,
                height: 720
            })
        );
        // Wechsel auf 60 fps baut Encoder ebenfalls sauber mit Keyframe neu.
        let p3 = prepare_i420(&captured(1280, 720), VideoQuality::P720, r2);
        let (fast, _) = encoding.encode_i420(p3, 60, false).unwrap();
        assert!(fast.keyframe);
        assert_eq!(encoding.fps(), Some(60));
    }

    #[test]
    fn encoding_preview_converts_the_fitted_picture_to_bgra() {
        let mut encoding = Encoding::new();
        assert!(encoding.preview().is_none());
        let p = prepare_i420(&captured(1280, 720), VideoQuality::P480, None);
        encoding.encode_i420(p, 30, false).unwrap();
        let preview = encoding.preview().unwrap();
        let size = preview.size(0);
        assert_eq!((size.width.0, size.height.0), (852, 480));
    }

    #[test]
    fn bgra_pool_reuses_buffers_up_to_cap() {
        let pool = BgraPool::default();
        let first = pool.take(&[1, 2, 3, 4]);
        let ptr = first.as_ptr();
        pool.recycle(first);
        let second = pool.take(&[5, 6, 7, 8]);
        assert_eq!(second.as_ptr(), ptr);
        assert_eq!(second, [5, 6, 7, 8]);
    }
}
