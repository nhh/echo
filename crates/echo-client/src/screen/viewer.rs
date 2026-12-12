//! Fremde Bildschirme herein: der Netz-Thread reiht die Bilder des Streams,
//! dem man zuschaut, fuer einen eigenen Decoder-Thread ein; der legt das
//! neueste Bild ab und weckt die Oberflaeche. Gezeigt wird sofort, ohne
//! Puffer wie im C#-Client: im Gespraech zaehlt die Verzoegerung.

use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::time::{Duration, Instant};

use echo_core::{ReceivedVideo, Session};
use echo_media::video::{DecodedPicture, VideoDecoder};
use parking_lot::Mutex;

use super::super::voice::WakeCell;

/// So viele Bilder warten hoechstens auf den Decoder; mehr heisst, er kommt
/// nicht nach, und es geht am naechsten Keyframe weiter.
const DECODE_QUEUE: usize = 8;

/// So oft wird hoechstens um ein Keyframe gebeten (wie `VideoReceiver.cs`).
const KEYFRAME_RETRY: Duration = Duration::from_secs(1);

/// Was der Decoder-Thread bekommt.
enum Work {
    Picture(ReceivedVideo),
    /// Ein anderer Stream oder keiner: von vorn, am naechsten Keyframe.
    Restart,
    /// Die Warteschlange lief ueber: Bilder fehlen.
    Gap,
}

/// Ob ein Bild dekodiert wird und ob um ein Keyframe gebeten werden muss.
/// Nach einem Neustart oder einer Luecke geht es erst mit einem Keyframe
/// weiter; bis dahin wird hoechstens einmal je `KEYFRAME_RETRY` gefragt.
#[derive(Debug)]
pub(super) struct Gate {
    waiting: bool,
    asked: Option<Instant>,
}

impl Default for Gate {
    fn default() -> Self {
        Self {
            waiting: true,
            asked: None,
        }
    }
}

impl Gate {
    pub(super) fn restart(&mut self) {
        *self = Self::default();
    }

    /// Ein Bild kam; `(dekodieren, fragen)`.
    pub(super) fn admit(&mut self, keyframe: bool, now: Instant) -> (bool, bool) {
        if keyframe {
            self.waiting = false;
            self.asked = None;
            return (true, false);
        }
        if !self.waiting {
            return (true, false);
        }
        let ask = self
            .asked
            .is_none_or(|at| now.duration_since(at) >= KEYFRAME_RETRY);
        if ask {
            self.asked = Some(now);
        }
        (false, ask)
    }

    /// Der Decoder scheiterte: auf das naechste Keyframe warten.
    pub(super) fn broken(&mut self) {
        self.waiting = true;
    }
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
    let mut gate = Gate::default();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_shown_before_the_first_keyframe() {
        let mut gate = Gate::default();
        let start = Instant::now();
        assert_eq!(gate.admit(false, start), (false, true), "einmal fragen");
        assert_eq!(
            gate.admit(false, start + Duration::from_millis(300)),
            (false, false)
        );
        assert_eq!(
            gate.admit(false, start + KEYFRAME_RETRY),
            (false, true),
            "nach einer Sekunde wieder"
        );
        assert_eq!(gate.admit(true, start + KEYFRAME_RETRY), (true, false));
        assert_eq!(gate.admit(false, start + KEYFRAME_RETRY), (true, false));
    }

    #[test]
    fn a_broken_stream_waits_for_the_next_keyframe() {
        let mut gate = Gate::default();
        let now = Instant::now();
        gate.admit(true, now);
        gate.broken();
        assert_eq!(gate.admit(false, now), (false, true));
        gate.restart();
        assert_eq!(gate.admit(false, now), (false, true));
    }
}
