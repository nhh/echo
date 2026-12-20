//! Fremde Bildschirme herein: der Netz-Thread reiht die Bilder des Streams,
//! dem man zuschaut, fuer einen eigenen Decoder-Thread ein; der legt das
//! neueste Bild ab und weckt die Oberflaeche. Gezeigt wird sofort, ohne
//! Puffer wie im C#-Client: im Gespraech zaehlt die Verzoegerung.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::time::Instant;

use echo_core::{ReceivedVideo, Session};
use echo_devices::video::ScreenDecoder;
use echo_media::video::KeyframeGate;
use gpui_kit::RenderImage;
use parking_lot::Mutex;

use super::super::voice::WakeCell;
use super::into_render_image;
use crate::stream_stats::{RxPacketSample, RxStatsTracker, StreamStats};

/// So viele Bilder warten hoechstens auf den Decoder; mehr heisst, er kommt
/// nicht nach, und es geht am naechsten Keyframe weiter.
const DECODE_QUEUE: usize = 8;

/// Was der Decoder-Thread bekommt.
enum Work {
    Picture(ReceivedVideo),
    /// Weckt den Thread nach Stream-Wechsel, falls die Warteschlange leer ist.
    Wake,
}

/// Was Netz-, Decoder- und UI-Thread teilen.
struct Shared {
    watched: AtomicU16,
    /// Geht nie verloren, selbst wenn `work` beim Ueberlauf voll ist.
    gap_pending: AtomicBool,
    restart_pending: AtomicBool,
    latest: Mutex<Option<Arc<RenderImage>>>,
    stats: Mutex<Option<StreamStats>>,
}

/// Das Zuschauen; lebt so lange wie der Client.
pub(super) struct Viewer {
    shared: Arc<Shared>,
    work: SyncSender<Work>,
}

impl std::fmt::Debug for Viewer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Viewer")
            .field("watched", &self.shared.watched.load(Ordering::Relaxed))
            .finish_non_exhaustive()
    }
}

impl Viewer {
    pub(super) fn new(session: &Session, wake: Arc<WakeCell>) -> Self {
        let shared = Arc::new(Shared {
            watched: AtomicU16::new(0),
            gap_pending: AtomicBool::new(false),
            restart_pending: AtomicBool::new(false),
            latest: Mutex::new(None),
            stats: Mutex::new(None),
        });
        let (work, inbox) = mpsc::sync_channel(DECODE_QUEUE);
        let incoming = {
            let shared = Arc::clone(&shared);
            let work = work.clone();
            move |video: ReceivedVideo| {
                if video.sender != shared.watched.load(Ordering::Acquire) {
                    return;
                }
                if let Err(mpsc::TrySendError::Full(_)) = work.try_send(Work::Picture(video)) {
                    // Blockiert nie den Netz-Thread; die Luecke geht ueber das
                    // Atomic-Flag nie verloren, auch wenn die Queue voll ist.
                    shared.gap_pending.store(true, Ordering::Release);
                }
            }
        };
        session.on_video(incoming);
        let decoding = Arc::clone(&shared);
        let asking = session.clone();
        // Ohne Thread gibt es kein Bild, aber der Client laeuft weiter.
        let _ = std::thread::Builder::new()
            .name("echo-screen-decode".into())
            .spawn(move || decode_loop(&inbox, &decoding, &asking, &wake));
        Self { shared, work }
    }

    pub(super) fn watch(&self, stream: Option<u16>) {
        self.shared
            .watched
            .store(stream.unwrap_or(0), Ordering::Release);
        self.shared.restart_pending.store(true, Ordering::Release);
        self.shared.gap_pending.store(false, Ordering::Release);
        *self.shared.latest.lock() = None;
        *self.shared.stats.lock() = None;
        let _ = self.work.try_send(Work::Wake);
    }

    pub(super) fn picture(&self) -> Option<Arc<RenderImage>> {
        self.shared.latest.lock().clone()
    }

    pub(super) fn stats(&self) -> Option<StreamStats> {
        self.shared.stats.lock().clone()
    }
}

fn decode_loop(inbox: &Receiver<Work>, shared: &Shared, session: &Session, wake: &WakeCell) {
    let mut decoder = ScreenDecoder::new();
    let mut gate = KeyframeGate::default();
    let mut stats = RxStatsTracker::default();
    while let Ok(work) = inbox.recv() {
        if shared.restart_pending.swap(false, Ordering::AcqRel) {
            decoder.reset();
            gate.restart();
            stats.reset();
            *shared.stats.lock() = None;
        }
        if shared.gap_pending.swap(false, Ordering::AcqRel) {
            decoder.signal_data_loss();
            gate.broken();
            stats.note_drop();
        }
        let Work::Picture(video) = work else {
            continue;
        };
        if video.sender != shared.watched.load(Ordering::Acquire) {
            continue;
        }
        let now = Instant::now();
        let (decode, ask) = gate.admit(video.keyframe, now);
        if ask {
            stats.note_keyframe_request();
            session.request_keyframe(video.sender);
        }
        let mut pkt = RxPacketSample {
            codec: video.codec,
            sequence: video.sequence,
            timestamp_ms: video.timestamp_ms,
            bytes: video.payload.len(),
            width: u32::from(video.width),
            height: u32::from(video.height),
        };
        if !decode {
            stats.note_drop();
            stats.record_packet(now, pkt, decoder.backend(), None);
            if let Some(snap) = stats.maybe_snapshot(now) {
                *shared.stats.lock() = Some(snap);
            }
            continue;
        }
        let started = Instant::now();
        let decode_dur = match decoder.decode(video.codec, &video.payload) {
            Ok(Some(picture)) => {
                let dur = started.elapsed();
                pkt.width = picture.width;
                pkt.height = picture.height;
                if let Some(image) = into_render_image(picture) {
                    *shared.latest.lock() = Some(image);
                    wake.wake();
                }
                Some(dur)
            }
            Ok(None) => None,
            Err(_) => {
                decoder.signal_data_loss();
                gate.broken();
                stats.note_drop();
                None
            }
        };
        let done = Instant::now();
        stats.record_packet(done, pkt, decoder.backend(), decode_dur);
        if let Some(snap) = stats.maybe_snapshot(done) {
            *shared.stats.lock() = Some(snap);
        }
    }
}
