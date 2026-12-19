//! Die Quellen eines Mixers, aufgeteilt auf zwei Threads: das Netz legt
//! Pakete ab und legt neue Quellen an (`Feeds`), der Render-Thread mischt
//! (`Lives`). Dazwischen laufen nur lockfreie Ringpuffer und Atomics.
//!
//! Eine neue Quelle wird auf der Netz-Seite gebaut (dort darf allokiert
//! werden) und als `Box` zum Render-Thread geschickt. Ist sie fertig, schickt
//! der Render-Thread sie zurueck, und die Netz-Seite gibt sie frei: so
//! allokiert und befreit der Render-Thread nie. Weil hoechstens
//! `max_sources` Quellen unterwegs sind, laeuft keiner der beiden
//! Ringpuffer ueber.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use rtrb::{Consumer, Producer, RingBuffer};

use super::inbox::{InboxReader, InboxWriter, inbox};

/// Lautstaerke ohne Einstellung.
pub(crate) const FULL_VOLUME: f32 = 1.0;

/// Hoechste Lautstaerke je Quelle (200 %, fuer leise Mikrofone; echo-129).
pub(crate) const MAX_VOLUME: f32 = 2.0;

/// Ein `f32` zum Teilen zwischen Threads, ohne Lock.
#[derive(Debug)]
pub struct AtomicF32(AtomicU32);

impl AtomicF32 {
    #[must_use]
    pub fn new(value: f32) -> Self {
        Self(AtomicU32::new(value.to_bits()))
    }

    #[must_use]
    pub fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }

    pub fn set(&self, value: f32) {
        self.0.store(value.to_bits(), Ordering::Relaxed);
    }
}

/// Was beide Seiten einer Quelle teilen.
#[derive(Debug)]
struct Shared {
    /// Gesetzt vom Render-Thread (fertig) oder von der Netz-Seite
    /// (vergessen); danach nimmt die Quelle nichts mehr an.
    retired: AtomicBool,
    volume: AtomicF32,
}

/// Eine Quelle auf dem Render-Thread.
#[derive(Debug)]
pub(crate) struct Live<S> {
    pub(crate) sender: u16,
    pub(crate) inbox: InboxReader,
    shared: Arc<Shared>,
    pub(crate) state: S,
}

impl<S> Live<S> {
    pub(crate) fn volume(&self) -> f32 {
        self.shared.volume.get()
    }
}

/// Eine Quelle auf der Netz-Seite.
#[derive(Debug)]
pub(crate) struct Feed {
    pub(crate) inbox: InboxWriter,
    shared: Arc<Shared>,
}

impl Feed {
    fn is_live(&self) -> bool {
        !self.shared.retired.load(Ordering::Acquire)
    }
}

/// Die Netz-Seite: legt Quellen an, nimmt Pakete und Lautstaerken an und
/// gibt fertige Quellen frei.
#[derive(Debug)]
pub(crate) struct Feeds<S> {
    by_sender: HashMap<u16, Feed>,
    volumes: HashMap<u16, f32>,
    to_render: Producer<Box<Live<S>>>,
    from_render: Consumer<Box<Live<S>>>,
    outstanding: usize,
    max_sources: usize,
    inbox_capacity: usize,
}

/// Die Seite des Render-Threads.
#[derive(Debug)]
pub(crate) struct Lives<S> {
    live: Vec<Box<Live<S>>>,
    from_feeds: Consumer<Box<Live<S>>>,
    to_feeds: Producer<Box<Live<S>>>,
}

/// Hoechstens `max_sources` Quellen gleichzeitig, je mit einem Postfach fuer
/// `inbox_capacity` Pakete.
pub(crate) fn sources<S>(max_sources: usize, inbox_capacity: usize) -> (Feeds<S>, Lives<S>) {
    let (to_render, from_feeds) = RingBuffer::new(max_sources);
    let (to_feeds, from_render) = RingBuffer::new(max_sources);
    (
        Feeds {
            by_sender: HashMap::new(),
            volumes: HashMap::new(),
            to_render,
            from_render,
            outstanding: 0,
            max_sources,
            inbox_capacity,
        },
        Lives {
            live: Vec::with_capacity(max_sources),
            from_feeds,
            to_feeds,
        },
    )
}

impl<S> Feeds<S> {
    /// Die lebende Quelle von `sender`, falls es eine gibt.
    pub(crate) fn live(&mut self, sender: u16) -> Option<&mut Feed> {
        self.collect();
        self.by_sender.get_mut(&sender)
    }

    /// Die lebende Quelle von `sender`; fehlt sie, baut `make` eine neue.
    /// `None`, wenn schon `max_sources` Quellen unterwegs sind.
    pub(crate) fn live_or_new<E>(
        &mut self,
        sender: u16,
        make: impl FnOnce() -> Result<S, E>,
    ) -> Result<Option<&mut Feed>, E> {
        self.collect();
        if !self.by_sender.contains_key(&sender) {
            if self.outstanding >= self.max_sources {
                return Ok(None);
            }
            let state = make()?;
            if !self.open(sender, state) {
                return Ok(None);
            }
        }
        Ok(self.by_sender.get_mut(&sender))
    }

    /// Die Quelle soll weg; frei wird sie, wenn der Render-Thread sie
    /// zurueckgibt.
    pub(crate) fn retire(&mut self, sender: u16) {
        if let Some(feed) = self.by_sender.remove(&sender) {
            feed.shared.retired.store(true, Ordering::Release);
        }
        self.collect();
    }

    pub(crate) fn retire_all(&mut self) {
        let senders: Vec<u16> = self.by_sender.keys().copied().collect();
        for sender in senders {
            self.retire(sender);
        }
    }

    /// 0..2; gilt auch fuer Quellen, die erst spaeter kommen.
    pub(crate) fn set_volume(&mut self, sender: u16, volume: f32) {
        let volume = volume.clamp(0.0, MAX_VOLUME);
        self.volumes.insert(sender, volume);
        if let Some(feed) = self.by_sender.get(&sender) {
            feed.shared.volume.set(volume);
        }
    }

    pub(crate) fn volume_of(&self, sender: u16) -> f32 {
        self.volumes.get(&sender).copied().unwrap_or(FULL_VOLUME)
    }

    pub(crate) fn is_active(&self, sender: u16) -> bool {
        self.by_sender.get(&sender).is_some_and(Feed::is_live)
    }

    pub(crate) fn senders(&self) -> Vec<u16> {
        let mut senders: Vec<u16> = self
            .by_sender
            .iter()
            .filter(|(_, feed)| feed.is_live())
            .map(|(&sender, _)| sender)
            .collect();
        senders.sort_unstable();
        senders
    }

    /// Gibt frei, was der Render-Thread zurueckgeschickt hat, und vergisst
    /// Quellen, die fertig sind.
    fn collect(&mut self) {
        while let Ok(done) = self.from_render.pop() {
            drop(done);
            self.outstanding -= 1;
        }
        self.by_sender.retain(|_, feed| feed.is_live());
    }

    fn open(&mut self, sender: u16, state: S) -> bool {
        let shared = Arc::new(Shared {
            retired: AtomicBool::new(false),
            volume: AtomicF32::new(self.volume_of(sender)),
        });
        let (writer, reader) = inbox(self.inbox_capacity);
        let live = Box::new(Live {
            sender,
            inbox: reader,
            shared: Arc::clone(&shared),
            state,
        });
        if self.to_render.push(live).is_err() {
            return false;
        }
        self.outstanding += 1;
        self.by_sender.insert(
            sender,
            Feed {
                inbox: writer,
                shared,
            },
        );
        true
    }
}

impl<S> Lives<S> {
    /// Nimmt neue Quellen auf und laesst `mix` ueber jede laufen; liefert
    /// `mix` false, ist die Quelle fertig und geht zurueck. Vergessene
    /// Quellen gehen zurueck, ohne gemischt zu werden.
    pub(crate) fn mix_each(&mut self, mut mix: impl FnMut(&mut Live<S>) -> bool) {
        self.admit();
        let mut i = 0;
        while i < self.live.len() {
            let source = &mut self.live[i];
            let keep = !source.shared.retired.load(Ordering::Acquire) && mix(source);
            if keep {
                i += 1;
            } else {
                self.give_back(i);
            }
        }
    }

    fn admit(&mut self) {
        while let Ok(source) = self.from_feeds.pop() {
            // Hoechstens `max_sources` sind unterwegs, die Kapazitaet reicht.
            self.live.push(source);
        }
    }

    fn give_back(&mut self, index: usize) {
        let source = self.live.swap_remove(index);
        source.shared.retired.store(true, Ordering::Release);
        // Kann nicht voll sein: hoechstens `max_sources` sind unterwegs. Waere
        // er es doch, wird die Quelle hier frei statt verloren.
        let _ = self.to_feeds.push(source);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_source_travels_to_the_render_thread_and_back() {
        let (mut feeds, mut lives) = sources::<u32>(2, 4);
        let feed = feeds.live_or_new(5, || Ok::<_, ()>(0)).unwrap().unwrap();
        assert!(feed.inbox.post(b"x", 1, 0));
        assert!(feeds.is_active(5));
        assert_eq!(feeds.senders(), [5]);

        let mut seen = Vec::new();
        lives.mix_each(|live| {
            seen.push((live.sender, live.inbox.take().is_some()));
            false
        });
        assert_eq!(seen, [(5, true)]);
        assert!(!feeds.is_active(5));
        assert!(feeds.live(5).is_none(), "fertig heisst vergessen");
        assert_eq!(feeds.senders(), [] as [u16; 0]);
    }

    #[test]
    fn no_more_than_the_maximum_sources_are_out() {
        let (mut feeds, mut lives) = sources::<()>(1, 4);
        assert!(feeds.live_or_new(1, || Ok::<_, ()>(())).unwrap().is_some());
        assert!(feeds.live_or_new(2, || Ok::<_, ()>(())).unwrap().is_none());

        feeds.retire(1);
        assert!(
            feeds.live_or_new(2, || Ok::<_, ()>(())).unwrap().is_none(),
            "noch nicht zurueck"
        );
        let mut mixed = 0;
        lives.mix_each(|_| {
            mixed += 1;
            true
        });
        assert_eq!(mixed, 0, "vergessene Quellen werden nicht gemischt");
        assert!(feeds.live_or_new(2, || Ok::<_, ()>(())).unwrap().is_some());
    }

    #[test]
    fn volumes_apply_before_and_after_a_source_exists() {
        let (mut feeds, mut lives) = sources::<()>(4, 4);
        feeds.set_volume(1, 3.0);
        assert!((feeds.volume_of(1) - MAX_VOLUME).abs() < f32::EPSILON);
        feeds.set_volume(1, 0.25);
        feeds.live_or_new(1, || Ok::<_, ()>(())).unwrap();
        feeds.live_or_new(2, || Ok::<_, ()>(())).unwrap();
        feeds.set_volume(2, 0.5);

        let mut volumes = Vec::new();
        lives.mix_each(|live| {
            volumes.push((live.sender, live.volume()));
            true
        });
        volumes.sort_by_key(|&(sender, _)| sender);
        assert_eq!(volumes, [(1, 0.25), (2, 0.5)]);

        feeds.retire_all();
        assert_eq!(feeds.senders(), [] as [u16; 0]);
    }

    #[test]
    fn a_failing_constructor_is_reported() {
        let (mut feeds, _lives) = sources::<()>(1, 1);
        assert_eq!(
            feeds.live_or_new(1, || Err("kaputt")).unwrap_err(),
            "kaputt"
        );
        assert!(!feeds.is_active(1));
    }

    #[test]
    fn atomic_f32_keeps_the_value() {
        let value = AtomicF32::new(0.5);
        value.set(-0.25);
        assert!((value.get() + 0.25).abs() < f32::EPSILON);
    }
}
