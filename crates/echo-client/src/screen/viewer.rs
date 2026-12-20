//! Fremde Bildschirme herein: der Netz-Thread reiht die Pakete des Streams,
//! dem man zuschaut, fuer einen eigenen Decoder-Thread ein. Der haelt sie
//! auf einer Zeitachse ([`Playout`]) zurueck, bis sie dran sind, dekodiert
//! sie dann, legt das neueste Bild ab und weckt die Oberflaeche (echo-360).
//! Er stellt auch die Bild-Uhr, damit der Ton des Streams zum Bild spielt.
//!
//! Frueher wurde wie im C#-Client sofort gezeigt; das stockte bei jedem
//! Schub im Netz. Ein Bildschirm darf bis zu 5 s hinter der Leitung laufen.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::time::{Duration, Instant};

use echo_core::{ReceivedVideo, Session};
use echo_devices::video::ScreenDecoder;
use echo_media::video::KeyframeGate;
use gpui_kit::RenderImage;
use parking_lot::Mutex;

use super::super::voice::WakeCell;
use super::into_render_image;
use super::playout::Playout;
use crate::cinema::CinemaPictureClock;
use crate::stream_stats::{RxPacketSample, RxStatsTracker, StreamStats};

/// So viele Pakete warten hoechstens zwischen Netz und Decoder-Thread; der
/// leert die Schlange laufend in seine Zeitachse.
const DECODE_QUEUE: usize = 64;

/// So oft stellt der Thread die Bild-Uhr nach, auch ohne neues Bild: sie
/// rechnet hoechstens 250 ms selbst weiter.
const CLOCK_TICK: Duration = Duration::from_millis(50);

/// Was der Decoder-Thread bekommt.
enum Work {
    Picture(ReceivedVideo),
    /// Weckt den Thread nach Stream-Wechsel, falls die Warteschlange leer ist.
    Wake,
}

/// Was auf der Zeitachse liegt.
enum Entry {
    Picture {
        video: ReceivedVideo,
        arrived: Instant,
    },
    /// Hier fehlen Pakete; der Decoder muss auf ein Keyframe warten.
    Gap,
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
    clock: Arc<CinemaPictureClock>,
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
    pub(super) fn new(
        session: &Session,
        clock: Arc<CinemaPictureClock>,
        wake: Arc<WakeCell>,
    ) -> Self {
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
        let ticking = Arc::clone(&clock);
        let asking = session.clone();
        // Ohne Thread gibt es kein Bild, aber der Client laeuft weiter.
        let _ = std::thread::Builder::new()
            .name("echo-screen-decode".into())
            .spawn(move || {
                let mut decoding = Decoding::new(&decoding, &ticking, &asking, &wake);
                decoding.run(&inbox);
            });
        Self {
            shared,
            clock,
            work,
        }
    }

    pub(super) fn watch(&self, stream: Option<u16>) {
        let id = stream.unwrap_or(0);
        let previous = self.shared.watched.swap(id, Ordering::AcqRel);
        if previous != 0 && previous != id {
            self.clock.release(previous);
        }
        if id != 0 {
            // Was vorn ist, bestimmt den Takt des Tons.
            self.clock.activate(id);
        }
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

/// Der Zustand des Decoder-Threads.
struct Decoding<'a> {
    shared: &'a Shared,
    clock: &'a CinemaPictureClock,
    session: &'a Session,
    wake: &'a WakeCell,
    decoder: ScreenDecoder,
    gate: KeyframeGate,
    stats: RxStatsTracker,
    playout: Playout<Entry>,
}

impl<'a> Decoding<'a> {
    fn new(
        shared: &'a Shared,
        clock: &'a CinemaPictureClock,
        session: &'a Session,
        wake: &'a WakeCell,
    ) -> Self {
        Self {
            shared,
            clock,
            session,
            wake,
            decoder: ScreenDecoder::new(),
            gate: KeyframeGate::default(),
            stats: RxStatsTracker::default(),
            playout: Playout::default(),
        }
    }

    fn run(&mut self, inbox: &Receiver<Work>) {
        loop {
            let now = Instant::now();
            self.present_due(now);
            self.tick_clock(now);
            let wait = self
                .playout
                .wait(now)
                .map_or(CLOCK_TICK, |w| w.min(CLOCK_TICK));
            match inbox.recv_timeout(wait) {
                Ok(work) => self.receive(work),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    /// Nimmt ein Paket aus dem Netz auf die Zeitachse.
    fn receive(&mut self, work: Work) {
        if self.shared.restart_pending.swap(false, Ordering::AcqRel) {
            self.restart();
        }
        let Work::Picture(video) = work else {
            return;
        };
        let watched = self.shared.watched.load(Ordering::Acquire);
        if video.sender != watched {
            return;
        }
        let now = Instant::now();
        if self.shared.gap_pending.swap(false, Ordering::AcqRel) {
            // Sofort fragen, nicht erst, wenn die Luecke dran ist: das
            // Keyframe liegt dann schon auf der Zeitachse bereit.
            self.stats.note_keyframe_request();
            self.session.request_keyframe(watched);
            self.playout.push(video.timestamp_ms, Entry::Gap, now);
        }
        let stamp = video.timestamp_ms;
        let arrived = now;
        self.playout
            .push(stamp, Entry::Picture { video, arrived }, now);
    }

    fn restart(&mut self) {
        self.decoder.reset();
        self.gate.restart();
        self.playout.clear();
        self.stats.reset();
        *self.shared.stats.lock() = None;
    }

    /// Dekodiert alles, was dran ist, und zeigt das neueste Bild.
    fn present_due(&mut self, now: Instant) {
        let mut shown = None;
        while let Some(entry) = self.playout.next_due(now) {
            match entry {
                Entry::Gap => {
                    self.decoder.signal_data_loss();
                    self.gate.broken();
                    self.stats.note_drop();
                }
                Entry::Picture { video, arrived } => {
                    if let Some(image) = self.decode(&video, arrived) {
                        shown = Some(image);
                    }
                }
            }
        }
        if let Some(image) = shown {
            *self.shared.latest.lock() = Some(image);
            self.wake.wake();
        }
    }

    /// Laesst den Ton auf der Zeitachse des Bildes laufen; im Vorlauf wartet er.
    fn tick_clock(&self, now: Instant) {
        let watched = self.shared.watched.load(Ordering::Acquire);
        if watched == 0 {
            return;
        }
        match self.playout.timeline(now) {
            Some(stamp) => self.clock.update(watched, stamp),
            None => self.clock.pause(watched),
        }
    }

    fn decode(&mut self, video: &ReceivedVideo, arrived: Instant) -> Option<Arc<RenderImage>> {
        let (decode, ask) = self.gate.admit(video.keyframe, Instant::now());
        if ask {
            self.stats.note_keyframe_request();
            self.session.request_keyframe(video.sender);
        }
        let mut pkt = RxPacketSample {
            codec: video.codec,
            sequence: video.sequence,
            timestamp_ms: video.timestamp_ms,
            bytes: video.payload.len(),
            width: u32::from(video.width),
            height: u32::from(video.height),
        };
        let mut image = None;
        let mut decode_dur = None;
        if decode {
            let started = Instant::now();
            match self.decoder.decode(video.codec, &video.payload) {
                Ok(Some(picture)) => {
                    decode_dur = Some(started.elapsed());
                    pkt.width = picture.width;
                    pkt.height = picture.height;
                    image = into_render_image(picture);
                }
                Ok(None) => {}
                Err(_) => {
                    self.decoder.signal_data_loss();
                    self.gate.broken();
                    self.stats.note_drop();
                }
            }
        } else {
            self.stats.note_drop();
        }
        self.record(arrived, pkt, decode_dur);
        image
    }

    /// Jitter zaehlt nach Ankunft, nicht nach Ausgabe: die ist ja glatt.
    fn record(&mut self, arrived: Instant, pkt: RxPacketSample, decode_dur: Option<Duration>) {
        let delay_ms = u32::try_from(self.playout.delay().as_millis()).unwrap_or(u32::MAX);
        self.stats.set_buffer_ms(Some(delay_ms));
        self.stats
            .record_packet(arrived, pkt, self.decoder.backend(), decode_dur);
        if let Some(snap) = self.stats.maybe_snapshot(Instant::now()) {
            *self.shared.stats.lock() = Some(snap);
        }
    }
}
