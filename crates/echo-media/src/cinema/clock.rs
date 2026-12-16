//! Gemeinsame Uhr fuer einen gesendeten Film (wie `FilmClock.cs`, echo-163):
//! welche Filmstelle gerade dran ist und welche Sendezeit (`stamp_ms`) sie
//! traegt. Bild und Ton nutzen dieselbe Uhr, sodass Pausen und Spruenge
//! keinen Versatz erzeugen.

use std::time::{Duration, Instant};

use parking_lot::Mutex;

#[derive(Debug)]
struct ClockState {
    begin: Instant,
    anchor: Instant,
    running: bool,
    position: Duration,
}

/// Thread-sichere Uhr eines laufenden Films: der Video-Thread steuert sie,
/// Video- und Audio-Thread stempeln damit ihre Pakete.
#[derive(Debug)]
pub struct FilmClock {
    state: Mutex<ClockState>,
}

impl Default for FilmClock {
    fn default() -> Self {
        Self::new()
    }
}

impl FilmClock {
    #[must_use]
    pub fn new() -> Self {
        let now = Instant::now();
        Self {
            state: Mutex::new(ClockState {
                begin: now,
                anchor: now,
                running: false,
                position: Duration::ZERO,
            }),
        }
    }

    /// Beginnt eine neue Sendung; die Uhr steht bis zum ersten [`Self::run`].
    pub fn begin(&self, now: Instant) {
        let mut state = self.state.lock();
        state.begin = now;
        state.anchor = now;
        state.running = false;
        state.position = Duration::ZERO;
    }

    /// Laesst die Uhr ab Filmstelle `position` zur Echtzeit `now` laufen.
    pub fn run_from(&self, position: Duration, now: Instant) {
        let mut state = self.state.lock();
        state.position = position;
        // `anchor` ist der virtuelle Zeitpunkt von Filmstelle 0.
        state.anchor = now.checked_sub(position).unwrap_or(now);
        state.running = true;
    }

    /// Haelt die Uhr an (Anlauf, Pause, Sprung oder Ende) und merkt sich
    /// die aktuelle Filmstelle.
    pub fn hold(&self, now: Instant) -> Duration {
        let mut state = self.state.lock();
        if state.running {
            state.position = now.saturating_duration_since(state.anchor);
            state.running = false;
        }
        state.position
    }

    /// Haelt die Uhr explizit an Filmstelle `position` an (z. B. nach Seek im Pause-Modus).
    pub fn hold_at(&self, position: Duration) {
        let mut state = self.state.lock();
        state.position = position;
        state.running = false;
    }

    /// Ob der Film gerade laeuft (nicht pausiert).
    #[must_use]
    pub fn is_running(&self) -> bool {
        self.state.lock().running
    }

    /// Aktuelle Filmstelle; bei laufender Uhr fortgeschrieben, sonst die
    /// gehaltene Stelle.
    #[must_use]
    pub fn position(&self, now: Instant) -> Duration {
        let state = self.state.lock();
        if state.running {
            now.saturating_duration_since(state.anchor)
        } else {
            state.position
        }
    }

    /// Aktuelle Filmstelle, nur wenn die Uhr laeuft.
    #[must_use]
    pub fn running_position(&self, now: Instant) -> Option<Duration> {
        let state = self.state.lock();
        state
            .running
            .then(|| now.saturating_duration_since(state.anchor))
    }

    /// Sendezeit in Millisekunden seit Beginn der Sendung fuer Filmstelle
    /// `position`. Bleibt ueber Pausen und Spruenge hinweg stetig.
    #[must_use]
    pub fn stamp_of(&self, position: Duration) -> u32 {
        let state = self.state.lock();
        stamp(state.begin, state.anchor, position)
    }
}

/// Einheitliche Formel fuer Bild und Ton: Millisekunden seit `begin` fuer
/// Filmstelle `position` bei Anker `anchor`, ueberlaufsicher als `u32`.
#[must_use]
#[allow(clippy::cast_possible_truncation)] // u32-Ueberlauf nach ~49 Tagen ist Protokolldesign.
pub fn stamp(begin: Instant, anchor: Instant, position: Duration) -> u32 {
    let at = anchor + position;
    at.saturating_duration_since(begin).as_millis() as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_advances_holds_and_resumes_monotonically() {
        let clock = FilmClock::new();
        let t0 = Instant::now();
        clock.begin(t0);
        assert!(!clock.is_running());
        assert_eq!(clock.position(t0), Duration::ZERO);

        clock.run_from(Duration::ZERO, t0);
        assert!(clock.is_running());
        let t1 = t0 + Duration::from_secs(5);
        assert_eq!(clock.running_position(t1), Some(Duration::from_secs(5)));
        let s1 = clock.stamp_of(Duration::from_secs(5));
        assert_eq!(s1, 5_000);

        // Pause fuer 10 Sekunden: Filmstelle bleibt bei 5 s, Sendezeit steigt nach Weiterlaufen.
        let held = clock.hold(t1);
        assert_eq!(held, Duration::from_secs(5));
        assert!(!clock.is_running());
        assert_eq!(clock.running_position(t1 + Duration::from_secs(10)), None);

        let t2 = t1 + Duration::from_secs(10);
        clock.run_from(held, t2);
        let s2 = clock.stamp_of(Duration::from_secs(5));
        assert_eq!(s2, 15_000);

        // Sprung auf 60 s zur Zeit t2 + 1 s: Sendezeit bleibt stetig bei 16_000 ms.
        let t3 = t2 + Duration::from_secs(1);
        clock.run_from(Duration::from_secs(60), t3);
        assert_eq!(clock.stamp_of(Duration::from_secs(60)), 16_000);
    }
}
