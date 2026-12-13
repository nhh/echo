//! Schutz vor Paketfluten auf dem Sprach- und Tonweg.
//!
//! Ein Client sendet fuer 20-ms-Opus-Rahmen 50 Pakete je Sekunde. Der
//! Begrenzer (GCRA) laesst dauerhaft etwas mehr fuer Taktabweichungen und
//! Endrahmen sowie kurze Schuebe bei Netz-Jitter durch, kappt aber Fluten,
//! bevor sie sich auf alle Zuhoerer im Kanal vervielfachen.

use std::time::{Duration, Instant};

use parking_lot::Mutex;

/// Mindestabstand im Dauerbetrieb: 80 Pakete je Sekunde (60 % Spielraum
/// ueber den 50 Rahmen/s bei 20-ms-Opus).
const AUDIO_INTERVAL: Duration = Duration::from_micros(12_500);

/// So viele Pakete duerfen nach einer Pause am Stueck eintreffen (~800 ms
/// Sprache nach einem kurzen Netzhaenger), bevor ueberschuessige fallen.
const AUDIO_BURST: u32 = 40;

/// Ratenbegrenzer fuer eine einzelne Quelle (Sprache eines Clients oder Ton
/// eines Streams).
#[derive(Debug)]
pub(crate) struct PacketLimiter {
    interval: Duration,
    /// `None`, wenn `burst == 0` (laesst nichts durch).
    burst_tolerance: Option<Duration>,
    /// Theoretische Ankunftszeit des naechsten Rahmens (GCRA).
    next_arrival: Mutex<Option<Instant>>,
}

impl PacketLimiter {
    #[must_use]
    pub(crate) fn new(interval: Duration, burst: u32) -> Self {
        let burst_tolerance = burst
            .checked_sub(1)
            .map(|extra| interval.saturating_mul(extra));
        Self {
            interval,
            burst_tolerance,
            next_arrival: Mutex::new(None),
        }
    }

    /// Standardbegrenzung fuer einen 20-ms-Audio-Strom (Sprache oder Musik).
    #[must_use]
    pub(crate) fn for_audio() -> Self {
        Self::new(AUDIO_INTERVAL, AUDIO_BURST)
    }

    /// `true`, wenn das Paket durchdarf; `false`, wenn der Sender ueber dem
    /// Limit liegt und das Paket verworfen wird.
    #[must_use]
    pub(crate) fn allow(&self) -> bool {
        self.allow_at(Instant::now())
    }

    #[must_use]
    pub(crate) fn allow_at(&self, now: Instant) -> bool {
        let Some(tolerance) = self.burst_tolerance else {
            return false;
        };
        let mut next_arrival = self.next_arrival.lock();
        let tat = next_arrival.unwrap_or(now).max(now);
        let Some(limit) = now.checked_add(tolerance) else {
            return false;
        };
        if tat > limit {
            return false;
        }
        let Some(updated) = tat.checked_add(self.interval) else {
            return false;
        };
        *next_arrival = Some(updated);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_burst_and_drops_excess_until_refilled() {
        let interval = Duration::from_millis(10);
        let limiter = PacketLimiter::new(interval, 3);
        let start = Instant::now();

        assert!(limiter.allow_at(start));
        assert!(limiter.allow_at(start));
        assert!(limiter.allow_at(start));
        assert!(!limiter.allow_at(start));
        assert!(!limiter.allow_at(start + Duration::from_millis(9)));

        // Nach einem Intervall ist wieder genau ein Paket frei.
        assert!(limiter.allow_at(start + Duration::from_millis(10)));
        assert!(!limiter.allow_at(start + Duration::from_millis(10)));
    }

    #[test]
    fn recovers_full_burst_after_idle_pause() {
        let interval = Duration::from_millis(10);
        let limiter = PacketLimiter::new(interval, 3);
        let start = Instant::now();

        for _ in 0..3 {
            assert!(limiter.allow_at(start));
        }
        assert!(!limiter.allow_at(start));

        let later = start + Duration::from_secs(1);
        for _ in 0..3 {
            assert!(limiter.allow_at(later));
        }
        assert!(!limiter.allow_at(later));
    }

    #[test]
    fn sustains_regular_opus_cadence_without_drops() {
        let limiter = PacketLimiter::for_audio();
        let start = Instant::now();
        for frame in 0..500u64 {
            let now = start + Duration::from_millis(frame * 20);
            assert!(limiter.allow_at(now), "Rahmen {frame} wurde verworfen");
        }
    }

    #[test]
    fn zero_burst_drops_everything() {
        let limiter = PacketLimiter::new(Duration::from_millis(10), 0);
        assert!(!limiter.allow_at(Instant::now()));
    }
}
