//! Wer gerade spricht, fuer die Sprechanzeige der Oberflaeche.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use parking_lot::Mutex;

/// So lange nach dem letzten Frame gilt jemand noch als sprechend.
const TALKING_TIMEOUT: Duration = Duration::from_millis(250);

/// Merkt sich je Client, wann zuletzt Sprache von ihm kam. Die UI fragt
/// `is_talking`; ein Ende-des-Sprechens-Frame loescht sofort.
///
/// Die Methoden melden nur die Flanken (jemand faengt an, jemand hoert auf),
/// nicht jeden Frame — davon kommen 50 je Sekunde und Sprecher. Der Aufrufer
/// weckt damit die Frame-Schleife; ohne das leuchtet die Anzeige erst, wenn
/// die Oberflaeche aus einem anderen Grund zeichnet (echo-25).
///
/// Geschrieben vom Netz-Thread, gelesen von der UI; der Mutex ist nur kurz
/// gehalten und nie auf einem Audio-Thread.
#[derive(Debug, Default)]
pub struct TalkingTracker {
    last_seen: Mutex<HashMap<u16, Instant>>,
}

impl TalkingTracker {
    /// Ein Frame von `client`. True, wenn er damit anfaengt zu sprechen.
    pub fn mark(&self, client: u16, now: Instant) -> bool {
        let mut last_seen = self.last_seen.lock();
        let was_talking = last_seen
            .get(&client)
            .is_some_and(|&seen| is_recent(seen, now));
        last_seen.insert(client, now);
        !was_talking
    }

    /// Ende des Sprechens. True, wenn er bis eben als sprechend galt.
    pub fn end(&self, client: u16) -> bool {
        self.last_seen.lock().remove(&client).is_some()
    }

    #[must_use]
    pub fn is_talking(&self, client: u16, now: Instant) -> bool {
        self.last_seen
            .lock()
            .get(&client)
            .is_some_and(|&seen| is_recent(seen, now))
    }

    #[must_use]
    pub fn any_talking(&self, now: Instant) -> bool {
        self.last_seen
            .lock()
            .values()
            .any(|&seen| is_recent(seen, now))
    }

    /// Vergisst alle. True, wenn jemand vermerkt war.
    pub fn clear(&self) -> bool {
        let mut last_seen = self.last_seen.lock();
        let had_any = !last_seen.is_empty();
        last_seen.clear();
        had_any
    }
}

fn is_recent(seen: Instant, now: Instant) -> bool {
    now.saturating_duration_since(seen) < TALKING_TIMEOUT
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expires_and_ends_on_the_marker() {
        let tracker = TalkingTracker::default();
        let now = Instant::now();

        tracker.mark(7, now);
        assert!(tracker.is_talking(7, now));
        assert!(!tracker.is_talking(8, now));
        assert!(tracker.any_talking(now));
        assert!(!tracker.is_talking(7, now + TALKING_TIMEOUT));
        assert!(!tracker.any_talking(now + TALKING_TIMEOUT));

        tracker.end(7);
        assert!(!tracker.is_talking(7, now));
    }

    #[test]
    fn reports_only_the_edges() {
        let tracker = TalkingTracker::default();
        let now = Instant::now();

        assert!(tracker.mark(7, now), "der Beginn");
        assert!(!tracker.mark(7, now), "nicht jeder Frame");
        assert!(!tracker.mark(7, now));
        assert!(tracker.mark(8, now));

        assert!(tracker.end(7));
        assert!(!tracker.end(7), "war schon still");

        assert!(tracker.clear());
        assert!(!tracker.clear(), "war schon leer");

        tracker.mark(9, now);
        assert!(tracker.mark(9, now + TALKING_TIMEOUT), "nach der Pause neu");
    }
}
