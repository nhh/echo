//! Fremde Bildschirme herein: der Netz-Thread reiht die Bilder des Streams,
//! dem man zuschaut, fuer einen eigenen Decoder-Thread ein; der legt das
//! neueste Bild ab und weckt die Oberflaeche. Gezeigt wird sofort, ohne
//! Puffer wie im C#-Client: im Gespraech zaehlt die Verzoegerung.

use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::time::Instant;

use echo_core::{ReceivedVideo, Session};
use echo_media::video::{DecodedPicture, KeyframeGate, VideoDecoder};
use parking_lot::Mutex;

use super::super::voice::WakeCell;

/// So viele Bilder warten hoechstens auf den Decoder; mehr heisst, er kommt
/// nicht nach, und es geht am naechsten Keyframe weiter.
const DECODE_QUEUE: usize = 8;

/// Was der Decoder-Thread bekommt.
enum Work {
    Picture(ReceivedVideo),
    /// Ein anderer Stream oder keiner: von vorn, am naechsten Keyframe.
    Restart,
    /// Die Warteschlange lief ueber: Bilder fehlen.
    Gap,
}

/// Was Netz-, Decoder- und UI-Thread teilen.
struct Shared {
    watched: AtomicU16,
    latest: Mutex<Option<Arc<DecodedPicture>>>,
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
            latest: Mutex::new(None),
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
                    // Blockiert nie den Netz-Thread; die Luecke meldet der
                    // naechste freie Platz.
                    let _ = work.try_send(Work::Gap);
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
        *self.shared.latest.lock() = None;
        let _ = self.work.try_send(Work::Restart);
    }

    pub(super) fn picture(&self) -> Option<Arc<DecodedPicture>> {
        self.shared.latest.lock().clone()
    }
}

fn decode_loop(inbox: &Receiver<Work>, shared: &Shared, session: &Session, wake: &WakeCell) {
    let mut decoder = VideoDecoder::default();
    let mut gate = KeyframeGate::default();
    while let Ok(work) = inbox.recv() {
        let video = match work {
            Work::Restart => {
                decoder = VideoDecoder::default();
                gate.restart();
                continue;
            }
            Work::Gap => {
                gate.broken();
                continue;
            }
            Work::Picture(video) => video,
        };
        if video.sender != shared.watched.load(Ordering::Acquire) {
            continue;
        }
        let (decode, ask) = gate.admit(video.keyframe, Instant::now());
        if ask {
            session.request_keyframe(video.sender);
        }
        if !decode {
            continue;
        }
        match decoder.decode(&video.payload) {
            Ok(Some(picture)) => {
                *shared.latest.lock() = Some(Arc::new(picture));
                wake.wake();
            }
            Ok(None) => {}
            Err(_) => gate.broken(),
        }
    }
}
