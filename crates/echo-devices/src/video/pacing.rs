//! Der Takt der Bilder. Windows liefert, wann sich etwas aendert, bis zur
//! Bildwiederholrate des Bildschirms; echo will hoechstens `max_fps`.
//! Graphics Capture drosselt selbst (MinimumUpdateInterval), aber nur als
//! Untergrenze; der Pacer haelt den Takt auch dann, wenn Windows doch
//! schneller liefert.

use std::time::Duration;

/// So viel frueher darf ein Bild kommen und zaehlt doch: ein 60-Hz-Monitor
/// liefert alle 16,67 ms, und 30 fps sollen jedes zweite davon nehmen.
const TOLERANCE: Duration = Duration::from_millis(2);

/// Nanosekunden je Tick der Windows-Uhr (100 ns).
const NANOS_PER_TICK: u64 = 100;

/// Eine Zeit in Ticks (TimeSpan, 100 ns) als `Duration`; negative Zeiten
/// gibt es auf der Systemuhr nicht und werden null.
#[must_use]
pub fn ticks_to_duration(ticks: i64) -> Duration {
    Duration::from_nanos(
        u64::try_from(ticks)
            .unwrap_or(0)
            .saturating_mul(NANOS_PER_TICK),
    )
}

/// Laesst Bilder durch, die nach dem Takt dran sind.
#[derive(Debug, Clone, Copy)]
pub struct FramePacer {
    interval: Duration,
    next: Option<Duration>,
}

impl FramePacer {
    /// `max_fps` 0 heisst: jedes Bild.
    #[must_use]
    pub fn new(max_fps: u32) -> Self {
        let interval = if max_fps == 0 {
            Duration::ZERO
        } else {
            Duration::from_secs(1) / max_fps
        };
        Self {
            interval,
            next: None,
        }
    }

    #[must_use]
    pub fn interval(&self) -> Duration {
        self.interval
    }

    /// Ist das Bild mit diesem Zeitstempel dran? Nach einer Pause (stehender
    /// Bildschirm) beginnt der Takt beim naechsten Bild neu, statt Bilder
    /// nachzuholen.
    pub fn accept(&mut self, timestamp: Duration) -> bool {
        if let Some(next) = self.next
            && timestamp + TOLERANCE < next
        {
            return false;
        }
        let due = self.next.unwrap_or(timestamp);
        let next = due + self.interval;
        self.next = Some(if timestamp >= next {
            timestamp + self.interval
        } else {
            next
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(millis: f64) -> Duration {
        Duration::from_secs_f64(millis / 1000.0)
    }

    #[test]
    fn ticks_are_hundred_nanoseconds() {
        assert_eq!(ticks_to_duration(10_000_000), Duration::from_secs(1));
        assert_eq!(ticks_to_duration(-5), Duration::ZERO);
    }

    #[test]
    fn thirty_fps_takes_every_second_frame_of_a_60_hz_screen() {
        let mut pacer = FramePacer::new(30);
        let taken = (0..60)
            .filter(|&i| pacer.accept(at(f64::from(i) * 1000.0 / 60.0)))
            .count();
        assert_eq!(taken, 30);
    }

    #[test]
    fn after_a_pause_the_next_frame_is_taken_and_none_are_made_up() {
        let mut pacer = FramePacer::new(30);
        assert!(pacer.accept(at(0.0)));
        assert!(pacer.accept(at(1000.0)), "nach einer Sekunde Stillstand");
        assert!(!pacer.accept(at(1010.0)));
        assert!(pacer.accept(at(1034.0)));
    }

    #[test]
    fn zero_means_every_frame() {
        let mut pacer = FramePacer::new(0);
        assert_eq!(pacer.interval(), Duration::ZERO);
        assert!((0..10).all(|_| pacer.accept(at(5.0))));
    }
}
