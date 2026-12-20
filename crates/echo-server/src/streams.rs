//! Radio, Kino und Bildschirm (echo-16, echo-62, echo-18): die offenen
//! Eintrittskarten fuer Medienverbindungen und die laufenden Streams. Die
//! Registry selbst lebt unter der Sperre von `ServerState`; ein
//! [`MediaStream`] wird zusaetzlich von seiner Medienverbindung gehalten,
//! die Bilder und Ton ohne diese Sperre weiterreicht.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use arc_swap::ArcSwap;
use bytes::Bytes;
use echo_protocol::{CinemaStateDto, StreamDto, StreamKind};
use parking_lot::Mutex;
use tokio_util::sync::CancellationToken;

use crate::rate_limit::PacketLimiter;

/// So lange gilt eine Eintrittskarte, wie bei den Dateien.
const LIFETIME: Duration = Duration::from_secs(60);

/// Hoechstens so oft geht eine Bitte um ein Keyframe an den Sender; ein
/// Keyframe ist der groesste Schub auf der Leitung (echo-83).
const KEYFRAME_PAUSE: Duration = Duration::from_millis(500);

/// Wartet ein Bild laenger beim Server, kommt der Zuschauer nicht mehr
/// hinterher: der Film puffert nur gut eine Sekunde vor, und was spaeter
/// kommt, ist ohnehin zu spaet.
const MAX_VIDEO_DELAY: Duration = Duration::from_secs(1);

/// Ab diesem negativen Sequenzsprung gilt ein Frame als veraltet gegenueber
/// einem neueren GOP-Stream desselben Senders.
const STALE_VIDEO_SEQ_WINDOW: i32 = -10_000;

/// Eine angemeldete, noch nicht verbundene Medienverbindung.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PendingStream {
    pub(crate) token: String,
    pub(crate) stream_id: u16,
    pub(crate) owner: u16,
    pub(crate) kind: StreamKind,
    pub(crate) title: String,
    expires: Instant,
}

/// Ein laufender Stream. Er gehoert seinem Besitzer und laeuft in dessen
/// Kanal; im Baum steht er nicht als eigener Eintrag, sondern beim Besitzer.
/// Seine Kennung steht als Absender in den Rahmen, damit jeder Zuhoerer ihn
/// einzeln regeln kann.
///
/// Kanal, Zuschauer und Ende werden nur unter der Sperre von `ServerState`
/// geschrieben und beim Weiterreichen ohne sie gelesen.
#[derive(Debug)]
pub(crate) struct MediaStream {
    pub(crate) id: u16,
    pub(crate) owner: u16,
    pub(crate) kind: StreamKind,
    pub(crate) title: String,
    channel: AtomicU64,
    /// Wer zuschaut (echo-87): nur an sie gehen Bilder und Filmton, beim
    /// Radio nur an die, die reinhoeren (echo-133).
    viewers: ArcSwap<HashSet<u16>>,
    ended: AtomicBool,
    sound_limiter: PacketLimiter,
    /// Legt die Medienverbindung auf, sobald der Stream endet; sonst liefe
    /// ein ersetzter Stream unbemerkt weiter.
    closing: CancellationToken,
    /// Aktueller Filmzustand (nur fuer `StreamKind::Kino`).
    cinema_state: Mutex<Option<CinemaStateDto>>,
    /// Hoechste gesehene Keyframe-Sequenznummer dieses Streams (fuer parallele
    /// GOP-Streams vom Sender ohne Rueckwaertssprung).
    latest_keyframe_seq: Mutex<Option<u32>>,
}

impl MediaStream {
    fn new(pending: PendingStream, channel: u64) -> Self {
        Self {
            id: pending.stream_id,
            owner: pending.owner,
            kind: pending.kind,
            title: pending.title,
            channel: AtomicU64::new(channel),
            viewers: ArcSwap::from_pointee(HashSet::new()),
            ended: AtomicBool::new(false),
            sound_limiter: PacketLimiter::for_audio(),
            closing: CancellationToken::new(),
            cinema_state: Mutex::new(None),
            latest_keyframe_seq: Mutex::new(None),
        }
    }

    /// Prueft, ob das Bild eines eingehenden GOP-Streams noch aktuell ist.
    /// Liefert `false`, wenn ein neueres Keyframe bereits ueberholt hat.
    #[must_use]
    pub(crate) fn accept_video_frame(&self, sequence: u32, keyframe: bool) -> bool {
        let mut latest = self.latest_keyframe_seq.lock();
        if let Some(last_kf) = *latest {
            #[allow(clippy::cast_possible_wrap)]
            let delta = sequence.wrapping_sub(last_kf) as i32;
            if delta < 0 && delta > STALE_VIDEO_SEQ_WINDOW {
                return false;
            }
        }
        if keyframe {
            *latest = Some(sequence);
        }
        true
    }

    #[must_use]
    pub(crate) fn channel(&self) -> u64 {
        self.channel.load(Ordering::Acquire)
    }

    /// Der Besitzer wechselt den Kanal; der Stream zieht mit.
    pub(crate) fn set_channel(&self, channel: u64) {
        self.channel.store(channel, Ordering::Release);
    }

    /// Ein Kino- oder Bildschirm-Stream hat Bilder, Radio nicht.
    #[must_use]
    pub(crate) fn has_video(&self) -> bool {
        self.kind != StreamKind::Radio
    }

    /// Alle Stream-Arten (Radio, Kino, Bildschirm/Spiel) koennen Ton tragen.
    #[must_use]
    pub(crate) fn has_sound(&self) -> bool {
        matches!(
            self.kind,
            StreamKind::Radio | StreamKind::Kino | StreamKind::Screen
        )
    }

    #[must_use]
    pub(crate) fn viewers(&self) -> Arc<HashSet<u16>> {
        self.viewers.load_full()
    }

    /// `true`, wenn er neu zuschaut.
    pub(crate) fn add_viewer(&self, viewer: u16) -> bool {
        if self.viewers.load().contains(&viewer) {
            return false;
        }
        let mut next = HashSet::clone(&self.viewers.load());
        next.insert(viewer);
        self.viewers.store(Arc::new(next));
        true
    }

    pub(crate) fn remove_viewer(&self, viewer: u16) {
        if self.viewers.load().contains(&viewer) {
            let mut next = HashSet::clone(&self.viewers.load());
            next.remove(&viewer);
            self.viewers.store(Arc::new(next));
        }
    }

    /// Bekommt `member` diesen Ton? Filmton bekommen alle Zuschauer (inkl.
    /// Host fuer seine Netz-Vorschau, dort laeuft der Film sonst stumm).
    /// Bildschirm- und Radioton nur fremde Zuhoerer: der Sender hoert seinen
    /// System- oder Programmton schon lokal, ein Rueckweg waere ein Echo
    /// mit Netzverzoegerung (echo-343).
    #[must_use]
    pub(crate) fn wants_sound(&self, viewers: &HashSet<u16>, member: u16) -> bool {
        match self.kind {
            StreamKind::Radio | StreamKind::Screen => {
                member != self.owner && viewers.contains(&member)
            }
            StreamKind::Kino => viewers.contains(&member),
        }
    }

    #[must_use]
    pub(crate) fn is_ended(&self) -> bool {
        self.ended.load(Ordering::Acquire)
    }

    /// Prueft, ob der Stream gerade ein weiteres Tonpaket weiterreichen darf.
    #[must_use]
    pub(crate) fn allow_sound(&self) -> bool {
        self.sound_limiter.allow()
    }

    /// Wird abgebrochen, wenn der Stream endet.
    #[must_use]
    pub(crate) fn closing(&self) -> &CancellationToken {
        &self.closing
    }

    fn end(&self) {
        self.ended.store(true, Ordering::Release);
        self.closing.cancel();
    }

    #[must_use]
    pub(crate) fn cinema_state(&self) -> Option<CinemaStateDto> {
        self.cinema_state.lock().clone()
    }

    pub(crate) fn set_cinema_state(&self, state: CinemaStateDto) {
        *self.cinema_state.lock() = Some(state);
    }

    #[must_use]
    pub(crate) fn to_dto(&self) -> StreamDto {
        StreamDto {
            id: self.id,
            owner: self.owner,
            kind: self.kind,
            title: self.title.clone(),
        }
    }
}

/// Ein Videobild, das an mehrere Zuschauer zugleich geht (echo-80). Es liegt
/// so im Puffer, wie es auf die Leitung geht: Laenge, Kopf, Nutzlast, mit
/// eingetragenem Absender. Alle teilen sich denselben Puffer; `Bytes` zaehlt
/// die Halter, einen Pool wie im Vorgaenger braucht es nicht.
#[derive(Debug, Clone)]
pub(crate) struct SharedFrame {
    pub(crate) wire: Bytes,
    pub(crate) sender: u16,
    pub(crate) keyframe: bool,
    /// Wann der Server das Bild fertig gelesen hat; daran misst jeder
    /// Zuschauer, wie weit er hinterherhaengt.
    pub(crate) received_at: Instant,
}

/// Was mit einem Bild aus der Warteschlange eines Zuschauers geschieht.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Delivery {
    Send,
    Drop,
    /// Verwerfen, und der Sender soll ein Keyframe schicken.
    DropAndAskForKeyframe,
}

/// Die Streams, deren Bilder ein Zuschauer bis zum naechsten Keyframe
/// verwirft. Kommt er nicht hinterher, springt er dorthin, statt immer
/// weiter zurueckzufallen; ein Bild ohne seinen Vorgaenger waere ohnehin nur
/// Matsch (echo-80). Keyframes gehen immer durch, auch spaet: ab ihnen
/// stimmt das Bild wieder.
#[derive(Debug, Default)]
pub(crate) struct KeyframeSkip {
    skipping: Mutex<HashSet<u16>>,
}

impl KeyframeSkip {
    /// Verwirft ab jetzt bis zum naechsten Keyframe; `true`, wenn das neu
    /// ist und der Sender um eines gebeten werden muss. Von allein kommt
    /// mit Intra-Refresh keins mehr (echo-83).
    pub(crate) fn skip(&self, stream: u16) -> bool {
        self.skipping.lock().insert(stream)
    }

    #[must_use]
    pub(crate) fn delivery(&self, frame: &SharedFrame, now: Instant) -> Delivery {
        let mut skipping = self.skipping.lock();
        if frame.keyframe {
            skipping.remove(&frame.sender);
            return Delivery::Send;
        }
        if now.saturating_duration_since(frame.received_at) <= MAX_VIDEO_DELAY {
            return if skipping.contains(&frame.sender) {
                Delivery::Drop
            } else {
                Delivery::Send
            };
        }
        if skipping.insert(frame.sender) {
            Delivery::DropAndAskForKeyframe
        } else {
            Delivery::Drop
        }
    }
}

/// Eintrittskarten und laufende Streams.
#[derive(Debug, Default)]
pub(crate) struct StreamRegistry {
    pending: HashMap<String, PendingStream>,
    active: HashMap<u16, Arc<MediaStream>>,
    keyframe_asked: HashMap<u16, Instant>,
}

impl StreamRegistry {
    /// Stellt eine Eintrittskarte aus; `token` kommt vom Aufrufer, damit er
    /// den Zufall bestimmt.
    pub(crate) fn issue(
        &mut self,
        token: String,
        stream_id: u16,
        owner: u16,
        kind: StreamKind,
        title: String,
    ) -> PendingStream {
        self.expire();
        let pending = PendingStream {
            token: token.clone(),
            stream_id,
            owner,
            kind,
            title,
            expires: Instant::now() + LIFETIME,
        };
        self.pending.insert(token, pending.clone());
        pending
    }

    /// Loest ein Token ein; danach ist es verbraucht.
    pub(crate) fn redeem(&mut self, token: &str) -> Option<PendingStream> {
        self.expire();
        self.pending.remove(token)
    }

    /// Aus der eingeloesten Karte wird ein laufender Stream in `channel`.
    pub(crate) fn start(&mut self, pending: PendingStream, channel: u64) -> Arc<MediaStream> {
        let stream = Arc::new(MediaStream::new(pending, channel));
        self.active.insert(stream.id, Arc::clone(&stream));
        stream
    }

    #[must_use]
    pub(crate) fn get(&self, id: u16) -> Option<Arc<MediaStream>> {
        self.active.get(&id).cloned()
    }

    /// Nach Kennung sortiert, damit das `Welcome` stabil ist.
    #[must_use]
    pub(crate) fn active(&self) -> Vec<Arc<MediaStream>> {
        let mut streams: Vec<_> = self.active.values().cloned().collect();
        streams.sort_by_key(|s| s.id);
        streams
    }

    /// Alle Streams eines Nutzers; von jeder Art hoechstens einer, beim
    /// Wechseln ueberlappen sie aber kurz.
    #[must_use]
    pub(crate) fn of(&self, owner: u16) -> Vec<Arc<MediaStream>> {
        self.active()
            .into_iter()
            .filter(|s| s.owner == owner)
            .collect()
    }

    /// Beendet den Stream; `true`, wenn er bis eben lief.
    pub(crate) fn end(&mut self, stream: &MediaStream) -> bool {
        stream.end();
        self.keyframe_asked.remove(&stream.id);
        self.active.remove(&stream.id).is_some()
    }

    /// Darf jetzt um ein Keyframe gebeten werden? Fragen viele zugleich,
    /// etwa weil ein ganzer Kanal einsteigt, reicht eines fuer alle.
    pub(crate) fn keyframe_due(&mut self, stream_id: u16, now: Instant) -> bool {
        let due = self
            .keyframe_asked
            .get(&stream_id)
            .is_none_or(|asked| now.saturating_duration_since(*asked) >= KEYFRAME_PAUSE);
        if due {
            self.keyframe_asked.insert(stream_id, now);
        }
        due
    }

    fn expire(&mut self) {
        let now = Instant::now();
        self.pending.retain(|_, pending| pending.expires > now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn issue(registry: &mut StreamRegistry, token: &str, id: u16, kind: StreamKind) {
        registry.issue(token.into(), id, 1, kind, "Titel".into());
    }

    #[test]
    fn tokens_are_redeemed_once() {
        let mut registry = StreamRegistry::default();
        issue(&mut registry, "t", 5, StreamKind::Kino);
        let pending = registry.redeem("t").unwrap();
        assert_eq!((pending.stream_id, pending.owner), (5, 1));
        assert!(registry.redeem("t").is_none());
        assert!(registry.redeem("fremd").is_none());
    }

    #[test]
    fn expired_tokens_are_gone() {
        let mut registry = StreamRegistry::default();
        issue(&mut registry, "t", 5, StreamKind::Radio);
        let stale = registry.pending.get_mut("t").unwrap();
        stale.expires = Instant::now().checked_sub(Duration::from_secs(1)).unwrap();
        assert!(registry.redeem("t").is_none());
    }

    #[test]
    fn streams_run_until_they_end() {
        let mut registry = StreamRegistry::default();
        issue(&mut registry, "a", 7, StreamKind::Screen);
        issue(&mut registry, "b", 6, StreamKind::Radio);
        let screen = registry.start(registry.pending["a"].clone(), 3);
        let radio = registry.start(registry.pending["b"].clone(), 3);
        assert_eq!(
            registry.active().iter().map(|s| s.id).collect::<Vec<_>>(),
            [6, 7]
        );
        assert_eq!(registry.of(1).len(), 2);
        assert_eq!(registry.of(2).len(), 0);
        assert_eq!(registry.get(7).unwrap().to_dto().kind, StreamKind::Screen);

        assert!(registry.end(&screen));
        assert!(screen.is_ended());
        assert!(screen.closing().is_cancelled());
        assert!(!registry.end(&screen));
        assert!(!radio.is_ended());
        assert!(registry.get(7).is_none());
    }

    #[test]
    fn viewers_come_and_go() {
        let mut registry = StreamRegistry::default();
        issue(&mut registry, "a", 7, StreamKind::Kino);
        let stream = registry.start(registry.pending["a"].clone(), 3);
        assert!(stream.add_viewer(2));
        assert!(!stream.add_viewer(2));
        let before = stream.viewers();
        stream.remove_viewer(2);
        stream.remove_viewer(9);
        // Wer die alte Menge noch haelt, sieht sie unveraendert.
        assert!(before.contains(&2));
        assert!(stream.viewers().is_empty());
        stream.set_channel(4);
        assert_eq!(stream.channel(), 4);
    }

    #[test]
    fn sound_goes_to_viewers_but_never_back_to_a_radio_or_screen_owner() {
        let mut registry = StreamRegistry::default();
        issue(&mut registry, "r", 7, StreamKind::Radio);
        issue(&mut registry, "k", 8, StreamKind::Kino);
        issue(&mut registry, "s", 9, StreamKind::Screen);
        let radio = registry.start(registry.pending["r"].clone(), 3);
        let kino = registry.start(registry.pending["k"].clone(), 3);
        let screen = registry.start(registry.pending["s"].clone(), 3);
        let viewers = HashSet::from([1, 2]);
        // Besitzer ist 1: er hoert seinen Ton lokal, auch als Zuhoerer kein Rueckweg.
        assert!(!radio.wants_sound(&viewers, 1));
        assert!(radio.wants_sound(&viewers, 2));
        assert!(!radio.wants_sound(&viewers, 3));
        // Eigene Kino-Vorschau bekommt Filmton ueber das Netz; fremde Zuschauer auch.
        assert!(kino.wants_sound(&viewers, 1));
        assert!(kino.wants_sound(&viewers, 2));
        assert!(!kino.wants_sound(&HashSet::from([2]), 1));
        // Eigene Bildschirm-Vorschau bekommt keinen eigenen Desktop-Ton zurueck (kein Echo).
        assert!(!screen.wants_sound(&viewers, 1));
        assert!(screen.wants_sound(&viewers, 2));
        assert_eq!((radio.has_sound(), radio.has_video()), (true, false));
        assert_eq!((kino.has_sound(), kino.has_video()), (true, true));
        assert_eq!((screen.has_sound(), screen.has_video()), (true, true));
    }

    fn picture(sender: u16, keyframe: bool, received_at: Instant) -> SharedFrame {
        SharedFrame {
            wire: Bytes::from_static(b"bild"),
            sender,
            keyframe,
            received_at,
        }
    }

    #[test]
    fn a_late_viewer_skips_to_the_next_keyframe() {
        let skip = KeyframeSkip::default();
        let now = Instant::now();
        let late = now.checked_sub(MAX_VIDEO_DELAY * 2).unwrap();
        assert_eq!(skip.delivery(&picture(7, false, now), now), Delivery::Send);
        assert_eq!(
            skip.delivery(&picture(7, false, late), now),
            Delivery::DropAndAskForKeyframe
        );
        assert_eq!(skip.delivery(&picture(7, false, late), now), Delivery::Drop);
        assert_eq!(skip.delivery(&picture(7, false, now), now), Delivery::Drop);
        // Ein anderer Stream laeuft weiter.
        assert_eq!(skip.delivery(&picture(8, false, now), now), Delivery::Send);
        assert_eq!(skip.delivery(&picture(7, true, late), now), Delivery::Send);
        assert_eq!(skip.delivery(&picture(7, false, now), now), Delivery::Send);
        assert!(skip.skip(7));
        assert!(!skip.skip(7));
    }

    #[test]
    fn keyframe_requests_are_throttled_per_stream() {
        let mut registry = StreamRegistry::default();
        let start = Instant::now();
        assert!(registry.keyframe_due(7, start));
        assert!(!registry.keyframe_due(7, start + KEYFRAME_PAUSE / 2));
        assert!(registry.keyframe_due(8, start));
        assert!(registry.keyframe_due(7, start + KEYFRAME_PAUSE));
    }
}
