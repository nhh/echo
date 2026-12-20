//! Zuschauer-Empfaenger fuer das gemeinsame Kino: dekodiert den
//! H.264-Strom in einem eigenen Thread, puffert ~350 ms fuer fluessige
//! 24/30/60-fps-Wiedergabe und meldet den angezeigten Zeitstempel an die
//! [`CinemaPictureClock`], damit `MusicMixer` den Filmton lippensynchron
//! ausspielt.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::time::{Duration, Instant};

use echo_core::{ReceivedVideo, Session};
use echo_devices::video::ScreenDecoder;
use echo_media::video::KeyframeGate;
use gpui_kit::RenderImage;
use parking_lot::Mutex;

use super::CinemaPictureClock;
use crate::screen::into_render_image;
use crate::stream_stats::{RxPacketSample, RxStatsTracker, StreamStats};
use crate::voice::WakeCell;

/// Groesse der Netz->Decoder-Warteschlange (~1 s bei 60 fps, ~2 s bei 30 fps).
const DECODE_QUEUE: usize = 64;

/// Start- und Mindest-Vorlauf fuer fluessige Wiedergabe bei ruhiger Leitung.
const MIN_PREBUFFER_MS: u32 = 400;

/// Maximaler adaptiver Vorlauf bei starkem WLAN-Jitter / Paketverlust.
const MAX_PREBUFFER_MS: u32 = 1_200;

/// Um so viel waechst der Ziel-Vorlauf nach jedem Rebuffering-Aussetzer.
const PREBUFFER_STEP_UP_MS: u32 = 150;

/// Um so viel sinkt der Ziel-Vorlauf nach einer ruhigen Phase wieder ab.
const PREBUFFER_STEP_DOWN_MS: u32 = 50;

/// Nach so langer stoerungsfreier Wiedergabe schrumpft der Puffer schrittweise.
const CALM_SHRINK_INTERVAL: Duration = Duration::from_secs(30);

/// Hoechste Anzahl dekodierter Bilder im Anzeige-Puffer (~1,6 s bei 60 fps, ~3,2 s bei 30 fps).
const MAX_PRESENT_QUEUE: usize = 96;

/// Ab diesem Zeitstempelsprung gilt ein Seek / Neustart; der alte Puffer
/// wird sofort geleert und das neue Bild ohne Verzoegerung gezeigt.
const SEEK_JUMP_MS: i32 = 1_500;

/// Nach so langer Funkstille ohne neue Bilder wechselt der Zuschauer sauber
/// zurueck ins Rebuffering und pausiert die Bild-Uhr fuer den Ton.
const REBUFFER_STALL: Duration = Duration::from_millis(350);

enum Work {
    Frame(ReceivedVideo),
    /// Weckt den Thread nach Stream-Wechsel, falls die Warteschlange leer ist.
    Wake,
}

struct ReadyFrame {
    stream_id: u16,
    stamp_ms: u32,
    picture: Arc<RenderImage>,
}

/// Adaptive Zeitsteuerung der Bildausgabe fuer den Zuschauer.
struct Presenter {
    queue: VecDeque<ReadyFrame>,
    anchor_wall: Option<Instant>,
    anchor_stamp: u32,
    buffering: bool,
    target_prebuffer_ms: u32,
    last_presented: Option<Instant>,
    calm_since: Option<Instant>,
}

impl Default for Presenter {
    fn default() -> Self {
        Self {
            queue: VecDeque::new(),
            anchor_wall: None,
            anchor_stamp: 0,
            buffering: true,
            target_prebuffer_ms: MIN_PREBUFFER_MS,
            last_presented: None,
            calm_since: None,
        }
    }
}

impl Presenter {
    fn clear(&mut self) {
        self.queue.clear();
        self.anchor_wall = None;
        self.buffering = true;
        self.target_prebuffer_ms = MIN_PREBUFFER_MS;
        self.last_presented = None;
        self.calm_since = None;
    }

    fn push(&mut self, frame: ReadyFrame) {
        // Seek oder Stream-Wechsel erkennen: bei grossem Zeitsprung sofort leeren.
        if let Some(last) = self.queue.back() {
            let delta = signed_diff(frame.stamp_ms, last.stamp_ms);
            if delta.abs() > SEEK_JUMP_MS || last.stream_id != frame.stream_id {
                self.queue.clear();
                self.anchor_wall = None;
                self.buffering = false;
            }
        }
        while self.queue.len() >= MAX_PRESENT_QUEUE {
            self.queue.pop_front();
        }
        self.queue.push_back(frame);
    }

    /// Prueft, ob das naechste Bild faellig ist, oder wann es soweit ist.
    fn poll(&mut self, now: Instant, paused: bool) -> (Option<ReadyFrame>, Duration) {
        if paused {
            self.anchor_wall = None;
            // Auch im Pause-Zustand nach einem Seek das neue Standbild zeigen.
            if let Some(frame) = self.queue.pop_back() {
                self.queue.clear();
                self.last_presented = Some(now);
                return (Some(frame), Duration::from_millis(25));
            }
            return (None, Duration::from_millis(25));
        }
        if self.queue.is_empty() {
            // Rebuffer-Hysterese: laeuft der Puffer laenger als REBUFFER_STALL
            // leer, wird sauber neu vorgepuffert und das Ziel adaptiv erhoeht.
            if !self.buffering
                && self
                    .last_presented
                    .is_some_and(|t| now.saturating_duration_since(t) >= REBUFFER_STALL)
            {
                self.buffering = true;
                self.anchor_wall = None;
                self.target_prebuffer_ms = self
                    .target_prebuffer_ms
                    .saturating_add(PREBUFFER_STEP_UP_MS)
                    .min(MAX_PREBUFFER_MS);
                self.calm_since = Some(now);
            }
            return (None, Duration::from_millis(12));
        }

        if self.buffering {
            let span = self.buffered_span_ms();
            if span < self.target_prebuffer_ms && self.queue.len() < 12 {
                return (None, Duration::from_millis(10));
            }
            self.buffering = false;
            self.anchor_wall = None;
            self.calm_since = Some(now);
        } else {
            self.maybe_shrink_prebuffer(now);
        }

        let front = &self.queue[0];
        let Some(anchor_wall) = self.anchor_wall else {
            self.anchor_wall = Some(now);
            self.anchor_stamp = front.stamp_ms;
            let frame = self.queue.pop_front();
            self.last_presented = Some(now);
            return (frame, Duration::from_millis(8));
        };

        let delta = signed_diff(front.stamp_ms, self.anchor_stamp);
        if delta.abs() > SEEK_JUMP_MS {
            self.anchor_wall = Some(now);
            self.anchor_stamp = front.stamp_ms;
            let frame = self.queue.pop_front();
            self.last_presented = Some(now);
            return (frame, Duration::from_millis(8));
        }

        let target = if delta <= 0 {
            anchor_wall
        } else {
            #[allow(clippy::cast_sign_loss)]
            {
                anchor_wall + Duration::from_millis(delta as u64)
            }
        };

        if now >= target {
            let frame = self.queue.pop_front();
            self.last_presented = Some(now);
            // Falls wir stark hinterherhaengen (> 250 ms), Anker sanft nachziehen.
            if now.saturating_duration_since(target) > Duration::from_millis(250) {
                self.anchor_wall = Some(now);
                if let Some(f) = &frame {
                    self.anchor_stamp = f.stamp_ms;
                }
            }
            return (frame, Duration::from_millis(4));
        }

        let wait = target.saturating_duration_since(now);
        (None, wait.min(Duration::from_millis(15)))
    }

    fn maybe_shrink_prebuffer(&mut self, now: Instant) {
        if self.target_prebuffer_ms <= MIN_PREBUFFER_MS {
            return;
        }
        let calm_since = *self.calm_since.get_or_insert(now);
        if now.saturating_duration_since(calm_since) >= CALM_SHRINK_INTERVAL {
            self.target_prebuffer_ms = self
                .target_prebuffer_ms
                .saturating_sub(PREBUFFER_STEP_DOWN_MS)
                .max(MIN_PREBUFFER_MS);
            self.calm_since = Some(now);
        }
    }

    fn buffered_span_ms(&self) -> u32 {
        let (Some(first), Some(last)) = (self.queue.front(), self.queue.back()) else {
            return 0;
        };
        let diff = signed_diff(last.stamp_ms, first.stamp_ms);
        if diff <= 0 {
            0
        } else {
            #[allow(clippy::cast_sign_loss)]
            {
                diff as u32
            }
        }
    }

    fn should_pause_clock(&self, now: Instant) -> bool {
        self.buffering
            || (self.queue.is_empty()
                && self
                    .last_presented
                    .is_some_and(|t| now.saturating_duration_since(t) >= REBUFFER_STALL))
    }
}

/// Vorzeichenbehafteter Abstand zweier umlaufender 32-Bit-Zeitstempel.
#[inline]
#[allow(clippy::cast_possible_wrap)]
fn signed_diff(a: u32, b: u32) -> i32 {
    a.wrapping_sub(b) as i32
}

struct Shared {
    watched: AtomicU16,
    paused: AtomicBool,
    /// Geht nie verloren, selbst wenn `work` beim Ueberlauf voll ist.
    gap_pending: AtomicBool,
    restart_pending: AtomicBool,
    latest: Mutex<Option<Arc<RenderImage>>>,
    stats: Mutex<Option<StreamStats>>,
}

/// Kino-Zuschauer mit eigenem Decoder- und Ausgabe-Thread.
pub(super) struct CinemaViewer {
    shared: Arc<Shared>,
    clock: Arc<CinemaPictureClock>,
    work: SyncSender<Work>,
}

impl std::fmt::Debug for CinemaViewer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CinemaViewer")
            .field("watched", &self.shared.watched.load(Ordering::Relaxed))
            .finish_non_exhaustive()
    }
}

impl CinemaViewer {
    pub(super) fn new(
        session: &Session,
        clock: Arc<CinemaPictureClock>,
        wake: Arc<WakeCell>,
    ) -> Self {
        let shared = Arc::new(Shared {
            watched: AtomicU16::new(0),
            paused: AtomicBool::new(false),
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
                if let Err(mpsc::TrySendError::Full(_)) = work.try_send(Work::Frame(video)) {
                    shared.gap_pending.store(true, Ordering::Release);
                }
            }
        };
        session.on_video(incoming);

        let thread_shared = Arc::clone(&shared);
        let thread_clock = Arc::clone(&clock);
        let asking = session.clone();
        let _ = std::thread::Builder::new()
            .name("echo-cinema-decode".into())
            .spawn(move || {
                decode_and_present(&inbox, &thread_shared, &thread_clock, &asking, &wake);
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
        self.shared.paused.store(false, Ordering::Release);
        self.shared.restart_pending.store(true, Ordering::Release);
        self.shared.gap_pending.store(false, Ordering::Release);
        *self.shared.latest.lock() = None;
        *self.shared.stats.lock() = None;
        if id == 0 {
            // Nur den eigenen Film freigeben: die Uhr kann gerade einem
            // Bildschirm gehoeren (echo-360).
            self.clock.release(previous);
        } else {
            self.clock.activate(id);
        }
        let _ = self.work.try_send(Work::Wake);
    }

    pub(super) fn set_paused(&self, paused: bool) {
        self.shared.paused.store(paused, Ordering::Release);
        let id = self.shared.watched.load(Ordering::Acquire);
        if paused && id != 0 {
            self.clock.pause(id);
        }
    }

    pub(super) fn picture(&self) -> Option<Arc<RenderImage>> {
        self.shared.latest.lock().clone()
    }

    pub(super) fn stats(&self) -> Option<StreamStats> {
        self.shared.stats.lock().clone()
    }
}

fn decode_and_present(
    inbox: &Receiver<Work>,
    shared: &Shared,
    clock: &CinemaPictureClock,
    session: &Session,
    wake: &WakeCell,
) {
    let mut decoder = ScreenDecoder::new();
    let mut gate = KeyframeGate::default();
    let mut presenter = Presenter::default();
    let mut stats = RxStatsTracker::default();

    loop {
        let paused = shared.paused.load(Ordering::Acquire);
        let now = Instant::now();
        let (due, wait) = presenter.poll(now, paused);
        if let Some(frame) = due {
            *shared.latest.lock() = Some(frame.picture);
            if paused {
                clock.pause(frame.stream_id);
            } else {
                clock.update(frame.stream_id, frame.stamp_ms);
            }
            wake.wake();
        } else if presenter.should_pause_clock(now) {
            let id = shared.watched.load(Ordering::Acquire);
            if id != 0 {
                clock.pause(id);
            }
        }

        let work = match inbox.recv_timeout(wait) {
            Ok(work) => work,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return,
        };

        handle_work(
            work,
            shared,
            session,
            &mut decoder,
            &mut gate,
            &mut presenter,
            &mut stats,
        );
    }
}

fn handle_work(
    work: Work,
    shared: &Shared,
    session: &Session,
    decoder: &mut ScreenDecoder,
    gate: &mut KeyframeGate,
    presenter: &mut Presenter,
    stats: &mut RxStatsTracker,
) {
    if shared.restart_pending.swap(false, Ordering::AcqRel) {
        decoder.reset();
        gate.restart();
        presenter.clear();
        stats.reset();
        *shared.stats.lock() = None;
    }
    if shared.gap_pending.swap(false, Ordering::AcqRel) {
        decoder.signal_data_loss();
        gate.broken();
        stats.note_drop();
    }
    let Work::Frame(video) = work else {
        return;
    };
    if video.sender != shared.watched.load(Ordering::Acquire) {
        return;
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
    stats.set_buffer_ms(Some(presenter.buffered_span_ms()));
    if !decode {
        stats.note_drop();
        stats.record_packet(now, pkt, decoder.backend(), None);
        if let Some(snap) = stats.maybe_snapshot(now) {
            *shared.stats.lock() = Some(snap);
        }
        return;
    }
    let started = Instant::now();
    let decode_dur = match decoder.decode(video.codec, &video.payload) {
        Ok(Some(picture)) => {
            let dur = started.elapsed();
            pkt.width = picture.width;
            pkt.height = picture.height;
            if let Some(image) = into_render_image(picture) {
                presenter.push(ReadyFrame {
                    stream_id: video.sender,
                    stamp_ms: video.timestamp_ms,
                    picture: image,
                });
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
    stats.set_buffer_ms(Some(presenter.buffered_span_ms()));
    stats.record_packet(done, pkt, decoder.backend(), decode_dur);
    if let Some(snap) = stats.maybe_snapshot(done) {
        *shared.stats.lock() = Some(snap);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_media::video::DecodedPicture;

    fn dummy_frame(stamp_ms: u32) -> ReadyFrame {
        ReadyFrame {
            stream_id: 4,
            stamp_ms,
            picture: into_render_image(DecodedPicture {
                width: 2,
                height: 2,
                bgra: vec![0; 16],
            })
            .unwrap(),
        }
    }

    #[test]
    fn presenter_buffers_then_paces_and_resets_on_seek() {
        let mut p = Presenter::default();
        let t0 = Instant::now();
        p.push(dummy_frame(1_000));
        assert!(p.poll(t0, false).0.is_none(), "wartet auf Vorlauf");

        p.push(dummy_frame(1_400));
        let (first, _) = p.poll(t0, false);
        assert_eq!(first.unwrap().stamp_ms, 1_000);
        // Zweites Bild ist erst nach 400 ms dran.
        assert!(p.poll(t0 + Duration::from_millis(100), false).0.is_none());
        let (second, _) = p.poll(t0 + Duration::from_millis(410), false);
        assert_eq!(second.unwrap().stamp_ms, 1_400);

        // Seek (+60 s) leert alten Puffer und zeigt sofort.
        p.push(dummy_frame(61_400));
        let (jumped, _) = p.poll(t0 + Duration::from_millis(420), false);
        assert_eq!(jumped.unwrap().stamp_ms, 61_400);
    }

    #[test]
    fn presenter_rebuffers_on_stall_grows_target_and_shrinks_when_calm() {
        let mut p = Presenter::default();
        let t0 = Instant::now();
        p.push(dummy_frame(0));
        p.push(dummy_frame(400));
        assert!(p.poll(t0, false).0.is_some());
        assert!(p.poll(t0 + Duration::from_millis(410), false).0.is_some());
        assert_eq!(p.target_prebuffer_ms, MIN_PREBUFFER_MS);

        // 400 ms Funkstille: Puffer schaltet sauber in Rebuffering und waechst.
        let t_stall = t0 + Duration::from_millis(820);
        assert!(p.poll(t_stall, false).0.is_none());
        assert!(p.buffering);
        assert!(p.should_pause_clock(t_stall));
        assert_eq!(
            p.target_prebuffer_ms,
            MIN_PREBUFFER_MS + PREBUFFER_STEP_UP_MS
        );

        // 400 ms reichen jetzt nicht mehr; erst >= 550 ms starten wieder.
        p.push(dummy_frame(1_000));
        p.push(dummy_frame(1_400));
        assert!(
            p.poll(t_stall + Duration::from_millis(10), false)
                .0
                .is_none()
        );
        p.push(dummy_frame(1_600));
        assert!(
            p.poll(t_stall + Duration::from_millis(20), false)
                .0
                .is_some()
        );
        assert!(!p.buffering);

        // Nach 30 s ruhiger Wiedergabe schrumpft der Ziel-Vorlauf wieder sanft.
        p.push(dummy_frame(2_000));
        let _ = p.poll(
            t_stall + CALM_SHRINK_INTERVAL + Duration::from_millis(50),
            false,
        );
        assert_eq!(
            p.target_prebuffer_ms,
            MIN_PREBUFFER_MS + PREBUFFER_STEP_UP_MS - PREBUFFER_STEP_DOWN_MS
        );
    }

    #[test]
    fn presenter_absorbs_60fps_burst_without_dropping() {
        let mut p = Presenter::default();
        for i in 0..60u32 {
            p.push(dummy_frame(i * 16));
        }
        assert_eq!(p.queue.len(), 60);
    }
}
