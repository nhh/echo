//! Die Zeitachse fuer fremde Bildschirme (echo-360): jedes Paket ist zu
//! `Ankunft des ersten + Versatz + (Stempel - erster Stempel)` dran. Damit
//! laufen die Bilder im Takt des Senders, auch wenn das Netz sie in Schueben
//! liefert.
//!
//! Anders als im Kino zaehlt nicht, wie lange nichts kam: ein stehender
//! Bildschirm sendet keine Bilder, und das ist kein Aussetzer. Der Versatz
//! waechst nur, wenn ein Paket nach seinem Termin eintrifft, und schrumpft
//! nach ruhigen Phasen wieder. Gepuffert werden kodierte Pakete, nicht
//! Bilder: 5 s dekodiertes 1080p waeren Gigabytes.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Mit so viel Versatz beginnt jeder Stream.
pub(super) const START_DELAY: Duration = Duration::from_millis(400);

/// Mehr Versatz gibt es nie; was spaeter kommt, wird sofort gezeigt.
pub(super) const MAX_DELAY: Duration = Duration::from_secs(5);

/// Um so viel mehr als die Verspaetung waechst der Versatz, damit der
/// naechste Schub derselben Groesse nicht gleich wieder zu spaet kommt.
const GROWTH_MARGIN: Duration = Duration::from_millis(250);

/// Um so viel schrumpft der Versatz nach jeder ruhigen Phase.
const SHRINK_STEP: Duration = Duration::from_millis(100);

/// So lange ohne Verspaetung, dann darf der Versatz schrumpfen.
const CALM_INTERVAL: Duration = Duration::from_secs(30);

/// Mehr Pakete liegen nie bereit (5 s bei 60 fps und Reserve); darueber
/// wird das Aelteste sofort faellig statt verworfen, denn ohne es liesse
/// sich der Rest nicht dekodieren.
const MAX_QUEUE: usize = 480;

/// Weicht ein Paket um mehr als das von der Zeitachse ab, hat der Sender
/// neu begonnen: die Zeitachse setzt neu an.
const RESTART_JUMP: Duration = Duration::from_secs(10);

/// Ein Paket mit seiner Sendezeit.
struct Stamped<T> {
    stamp_ms: u32,
    item: T,
}

/// Wo die Zeitachse beginnt: Ankunft und Sendezeit des ersten Pakets.
#[derive(Debug, Clone, Copy)]
struct Anchor {
    wall: Instant,
    stamp_ms: u32,
}

/// Haelt Pakete bis zu ihrem Termin zurueck. Dekodiert nicht und kennt
/// keine Uhr ausser der, die man ihm gibt.
pub(super) struct Playout<T> {
    queue: VecDeque<Stamped<T>>,
    anchor: Option<Anchor>,
    delay: Duration,
    calm_since: Option<Instant>,
}

impl<T> Default for Playout<T> {
    fn default() -> Self {
        Self {
            queue: VecDeque::new(),
            anchor: None,
            delay: START_DELAY,
            calm_since: None,
        }
    }
}

impl<T> Playout<T> {
    /// Vergisst alles, etwa beim Wechsel des Streams.
    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    /// Wie weit das Bild gerade hinter der Leitung laeuft.
    pub(super) fn delay(&self) -> Duration {
        self.delay
    }

    /// Ein Paket kam `now` an.
    pub(super) fn push(&mut self, stamp_ms: u32, item: T, now: Instant) {
        match self.anchor {
            None => self.start(stamp_ms, now),
            Some(_) => self.track_lateness(stamp_ms, now),
        }
        self.queue.push_back(Stamped { stamp_ms, item });
    }

    /// Das naechste Paket, dessen Termin erreicht ist.
    pub(super) fn next_due(&mut self, now: Instant) -> Option<T> {
        self.shrink_when_calm(now);
        let front = self.queue.front()?;
        let overflowing = self.queue.len() > MAX_QUEUE;
        let due = self.due(front.stamp_ms).is_none_or(|at| at <= now);
        if overflowing || due {
            self.queue.pop_front().map(|stamped| stamped.item)
        } else {
            None
        }
    }

    /// So lange bis zum naechsten Termin; `None` ohne Pakete.
    pub(super) fn wait(&self, now: Instant) -> Option<Duration> {
        let front = self.queue.front()?;
        let at = self.due(front.stamp_ms)?;
        Some(at.saturating_duration_since(now))
    }

    /// Die Sendezeit, die gerade zu sehen ist; `None`, solange noch
    /// vorgepuffert wird. Laeuft auch weiter, wenn keine Bilder kommen,
    /// damit der Ton bei stehendem Bildschirm weiterspielt.
    pub(super) fn timeline(&self, now: Instant) -> Option<u32> {
        let anchor = self.anchor?;
        let start = anchor.wall + self.delay;
        let elapsed = now.checked_duration_since(start)?;
        let elapsed_ms = u32::try_from(elapsed.as_millis()).unwrap_or(u32::MAX);
        Some(anchor.stamp_ms.wrapping_add(elapsed_ms))
    }

    fn start(&mut self, stamp_ms: u32, now: Instant) {
        self.anchor = Some(Anchor {
            wall: now,
            stamp_ms,
        });
        self.calm_since = Some(now);
    }

    /// Kam das Paket nach seinem Termin, waechst der Versatz um die
    /// Verspaetung; ein Sprung weit neben die Zeitachse setzt sie neu an.
    fn track_lateness(&mut self, stamp_ms: u32, now: Instant) {
        let Some(due) = self.due(stamp_ms) else {
            return self.start(stamp_ms, now);
        };
        let late = now.saturating_duration_since(due);
        let early = due.saturating_duration_since(now);
        if late > RESTART_JUMP || early > RESTART_JUMP + self.delay {
            self.start(stamp_ms, now);
            return;
        }
        if late > Duration::ZERO {
            self.delay = (self.delay + late + GROWTH_MARGIN).min(MAX_DELAY);
            self.calm_since = Some(now);
        }
    }

    fn shrink_when_calm(&mut self, now: Instant) {
        if self.delay <= START_DELAY {
            return;
        }
        let calm_since = *self.calm_since.get_or_insert(now);
        if now.saturating_duration_since(calm_since) >= CALM_INTERVAL {
            self.delay = self.delay.saturating_sub(SHRINK_STEP).max(START_DELAY);
            self.calm_since = Some(now);
        }
    }

    /// Der Termin zur Sendezeit; `None` vor dem ersten Paket oder wenn er
    /// vor dem Beginn der Uhr laege.
    fn due(&self, stamp_ms: u32) -> Option<Instant> {
        let anchor = self.anchor?;
        let base = anchor.wall + self.delay;
        let offset = signed_diff(stamp_ms, anchor.stamp_ms);
        let distance = Duration::from_millis(u64::from(offset.unsigned_abs()));
        if offset >= 0 {
            Some(base + distance)
        } else {
            base.checked_sub(distance)
        }
    }
}

/// Vorzeichenbehafteter Abstand zweier umlaufender 32-Bit-Zeitstempel.
#[allow(clippy::cast_possible_wrap)] // genau das: Umlauf als negativer Abstand
fn signed_diff(a: u32, b: u32) -> i32 {
    a.wrapping_sub(b) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// Alle faelligen Pakete zu `now`.
    fn drain(p: &mut Playout<u32>, now: Instant) -> Vec<u32> {
        std::iter::from_fn(|| p.next_due(now)).collect()
    }

    #[test]
    fn packets_wait_for_the_start_delay_then_follow_the_sender_clock() {
        let mut p = Playout::default();
        let t0 = Instant::now();
        p.push(1_000, 1, t0);
        p.push(1_016, 2, t0 + ms(16));
        assert!(drain(&mut p, t0 + ms(399)).is_empty(), "noch im Vorlauf");
        assert_eq!(p.timeline(t0 + ms(399)), None);
        assert_eq!(drain(&mut p, t0 + START_DELAY), vec![1]);
        assert_eq!(p.wait(t0 + START_DELAY), Some(ms(16)));
        assert_eq!(drain(&mut p, t0 + START_DELAY + ms(16)), vec![2]);
        assert_eq!(p.timeline(t0 + START_DELAY + ms(50)), Some(1_050));
        assert_eq!(p.wait(t0), None, "nichts mehr da");
    }

    #[test]
    fn a_burst_is_spread_out_on_the_senders_cadence() {
        let mut p = Playout::default();
        let t0 = Instant::now();
        p.push(0, 0, t0);
        // Vier Bilder kommen 100 ms spaet auf einmal, aber vor ihrem Termin.
        for i in 1..=4u32 {
            p.push(i * 16, i, t0 + ms(100));
        }
        let start = t0 + START_DELAY;
        assert_eq!(drain(&mut p, start), vec![0]);
        for i in 1..=4u32 {
            let at = start + ms(u64::from(i) * 16);
            assert_eq!(drain(&mut p, at), vec![i], "Bild {i} zu seiner Zeit");
        }
        assert_eq!(p.delay(), START_DELAY, "nichts kam zu spaet");
    }

    #[test]
    fn a_still_screen_is_no_stall() {
        let mut p = Playout::default();
        let t0 = Instant::now();
        p.push(0, 0, t0);
        let _ = drain(&mut p, t0 + START_DELAY);
        // Zwei Sekunden kein Bild, dann eins puenktlich zur Sendezeit.
        p.push(2_000, 1, t0 + ms(2_000));
        assert_eq!(p.delay(), START_DELAY);
        assert_eq!(p.timeline(t0 + START_DELAY + ms(1_000)), Some(1_000));
        assert_eq!(drain(&mut p, t0 + START_DELAY + ms(2_000)), vec![1]);
    }

    #[test]
    fn a_late_packet_grows_the_delay_up_to_the_limit() {
        let mut p = Playout::default();
        let t0 = Instant::now();
        p.push(0, 0, t0);
        // 600 ms nach seinem Termin: 400 + 600 + Reserve.
        p.push(100, 1, t0 + START_DELAY + ms(700));
        assert_eq!(p.delay(), START_DELAY + ms(600) + GROWTH_MARGIN);
        // Weit zu spaet, aber kein Neustart: der Versatz bleibt bei 5 s.
        p.push(200, 2, t0 + ms(9_000));
        assert_eq!(p.delay(), MAX_DELAY);
    }

    #[test]
    fn the_delay_shrinks_after_calm_phases_but_not_below_the_start() {
        let mut p: Playout<u32> = Playout::default();
        let t0 = Instant::now();
        p.push(0, 0, t0);
        p.push(100, 1, t0 + ms(1_000));
        let grown = p.delay();
        assert!(grown > START_DELAY);
        let calm = t0 + ms(1_000) + CALM_INTERVAL;
        let _ = p.next_due(calm);
        assert_eq!(p.delay(), grown.saturating_sub(SHRINK_STEP));
        let mut at = calm;
        for _ in 0..100 {
            at += CALM_INTERVAL;
            let _ = p.next_due(at);
        }
        assert_eq!(p.delay(), START_DELAY);
    }

    #[test]
    fn a_restarted_sender_starts_a_new_timeline() {
        let mut p = Playout::default();
        let t0 = Instant::now();
        p.push(500_000, 0, t0);
        let _ = drain(&mut p, t0 + START_DELAY);
        p.push(10, 1, t0 + ms(1_000));
        assert_eq!(p.delay(), START_DELAY, "kein Wachstum durch den Sprung");
        assert!(drain(&mut p, t0 + ms(1_399)).is_empty());
        assert_eq!(drain(&mut p, t0 + ms(1_400)), vec![1]);
    }

    #[test]
    fn stamps_wrap_around() {
        let mut p = Playout::default();
        let t0 = Instant::now();
        p.push(u32::MAX - 5, 0, t0);
        p.push(10, 1, t0 + ms(16));
        assert_eq!(drain(&mut p, t0 + START_DELAY + ms(16)), vec![0, 1]);
        assert_eq!(p.delay(), START_DELAY);
    }

    #[test]
    fn an_overfull_queue_releases_the_oldest_at_once() {
        let mut p = Playout::default();
        let t0 = Instant::now();
        let count = u32::try_from(MAX_QUEUE).unwrap() + 3;
        for i in 0..count {
            p.push(i, i, t0);
        }
        assert_eq!(drain(&mut p, t0), vec![0, 1, 2]);
    }

    #[test]
    fn clear_forgets_the_timeline() {
        let mut p = Playout::default();
        let t0 = Instant::now();
        p.push(0, 0, t0);
        p.push(100, 1, t0 + ms(1_000));
        p.clear();
        assert_eq!(p.delay(), START_DELAY);
        assert_eq!(p.timeline(t0 + ms(5_000)), None);
        assert_eq!(p.next_due(t0 + ms(5_000)), None);
    }
}
