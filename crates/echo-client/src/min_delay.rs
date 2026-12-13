//! Ein Ladezustand, der mindestens eine feste Zeit steht (echo-290). Kommt
//! die Antwort frueher, wird sie geparkt und erst nach Ablauf frei, damit
//! „Lade …“ nicht nur aufblitzt. Der Typ kennt keine Uhr: wer ihn benutzt,
//! reicht `now` herein, damit sich das ohne Warten testen laesst.

use std::time::{Duration, Instant};

/// Wie lange ein Ladezustand mindestens steht, solange die Einstellungen
/// nichts anderes sagen.
pub const MIN_LOADING: Duration = Duration::from_millis(500);

/// Wann eine Anfrage beginnt und wie lange ihr Ladezustand mindestens
/// steht; ein Wert, damit Modelle ihn ohne zwei Parameter durchreichen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Start {
    pub now: Instant,
    pub min: Duration,
}

/// Eine laufende Anfrage und ihr geparktes Ergebnis. Zeichnet nichts und
/// plant keinen Timer; die UI fragt im Takt mit [`MinDelay::poll`] nach.
#[derive(Debug)]
pub struct MinDelay<T> {
    /// Ab wann ein Ergebnis gezeigt werden darf; `None`, solange nichts laedt.
    ready_at: Option<Instant>,
    parked: Option<T>,
}

impl<T> Default for MinDelay<T> {
    fn default() -> Self {
        Self {
            ready_at: None,
            parked: None,
        }
    }
}

impl<T> MinDelay<T> {
    /// Eine Anfrage beginnt jetzt und darf fruehestens nach `min` enden.
    /// Ein noch geparktes Ergebnis einer frueheren Anfrage verfaellt.
    pub fn start(&mut self, start: Start) {
        self.ready_at = Some(start.now + start.min);
        self.parked = None;
    }

    /// Laeuft eine Anfrage, auch wenn ihre Antwort schon geparkt ist?
    #[must_use]
    pub fn is_loading(&self) -> bool {
        self.ready_at.is_some()
    }

    /// Wartet ein Ergebnis auf seinen Zeitpunkt?
    #[must_use]
    pub fn is_parked(&self) -> bool {
        self.parked.is_some()
    }

    /// Die Antwort: sofort zurueck, wenn die Zeit um ist oder nichts lief,
    /// sonst geparkt bis [`MinDelay::poll`].
    pub fn finish(&mut self, value: T, now: Instant) -> Option<T> {
        match self.ready_at {
            Some(ready_at) if now < ready_at => {
                self.parked = Some(value);
                None
            }
            _ => {
                self.ready_at = None;
                self.parked = None;
                Some(value)
            }
        }
    }

    /// Das geparkte Ergebnis, sobald seine Zeit gekommen ist.
    pub fn poll(&mut self, now: Instant) -> Option<T> {
        let due = self.ready_at.is_some_and(|ready_at| now >= ready_at);
        if !due || self.parked.is_none() {
            return None;
        }
        self.ready_at = None;
        self.parked.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: Duration = Duration::from_millis(500);

    #[test]
    fn an_early_answer_waits_for_the_minimum() {
        let start = Instant::now();
        let mut delay = MinDelay::default();
        delay.start(Start {
            now: start,
            min: MIN,
        });
        assert!(delay.is_loading());
        assert_eq!(delay.finish(7, start + Duration::from_millis(100)), None);
        assert!(delay.is_parked());
        assert!(delay.is_loading(), "steht weiter als Ladezustand");
        assert_eq!(delay.poll(start + Duration::from_millis(499)), None);
        assert_eq!(delay.poll(start + MIN), Some(7));
        assert!(!delay.is_loading());
        assert_eq!(delay.poll(start + MIN), None, "nur einmal");
    }

    #[test]
    fn a_late_answer_passes_straight_through() {
        let start = Instant::now();
        let mut delay = MinDelay::default();
        delay.start(Start {
            now: start,
            min: MIN,
        });
        assert_eq!(delay.finish("a", start + Duration::from_secs(1)), Some("a"));
        assert!(!delay.is_loading());
    }

    #[test]
    fn an_answer_without_a_request_is_not_held() {
        let mut delay = MinDelay::default();
        assert_eq!(delay.finish(1, Instant::now()), Some(1));
    }

    #[test]
    fn a_new_request_drops_the_parked_answer() {
        let start = Instant::now();
        let mut delay = MinDelay::default();
        delay.start(Start {
            now: start,
            min: MIN,
        });
        assert_eq!(delay.finish(1, start), None);
        delay.start(Start {
            now: start + Duration::from_millis(10),
            min: MIN,
        });
        assert!(!delay.is_parked());
        assert_eq!(delay.poll(start + Duration::from_secs(1)), None);
        assert!(delay.is_loading(), "die neue Anfrage laeuft noch");
    }

    #[test]
    fn zero_minimum_never_parks() {
        let start = Instant::now();
        let mut delay = MinDelay::default();
        delay.start(Start {
            now: start,
            min: Duration::ZERO,
        });
        assert_eq!(delay.finish(3, start), Some(3));
    }
}
