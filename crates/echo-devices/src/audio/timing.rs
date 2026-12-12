//! Zeiten und Puffergroessen der Stroeme.

use std::time::Duration;

/// So viel Ton haelt Windows beim Process Loopback vor, bis der Thread ihn
/// abholt.
pub const LOOPBACK_BUFFER: Duration = Duration::from_millis(100);

/// Spaetestens so oft schaut ein Strom nach, ob er aufhoeren soll, auch
/// wenn das Geraet nichts meldet (Loopback ohne Ton, abgestecktes Geraet).
pub const WAKE_UP: Duration = Duration::from_millis(100);

/// Einheiten von 100 ns je Nanosekunde.
const NANOS_PER_UNIT: u128 = 100;

/// Eine Dauer in den 100-ns-Einheiten von WASAPI (REFERENCE_TIME).
#[must_use]
pub fn to_hundred_ns(duration: Duration) -> i64 {
    i64::try_from(duration.as_nanos() / NANOS_PER_UNIT).unwrap_or(i64::MAX)
}

/// Abtastzeitpunkte in `duration` bei `sample_rate`, aufgerundet.
#[must_use]
pub fn frames_in(duration: Duration, sample_rate: u32) -> usize {
    let nanos = duration.as_nanos() * u128::from(sample_rate);
    usize::try_from(nanos.div_ceil(NANOS_PER_SECOND)).unwrap_or(usize::MAX)
}

const NANOS_PER_SECOND: u128 = 1_000_000_000;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_become_frames() {
        assert_eq!(frames_in(Duration::from_millis(20), 48_000), 960);
        assert_eq!(frames_in(Duration::from_millis(1), 44_100), 45);
        assert_eq!(frames_in(Duration::ZERO, 48_000), 0);
    }

    #[test]
    fn durations_become_reference_times() {
        assert_eq!(to_hundred_ns(LOOPBACK_BUFFER), 1_000_000);
        assert_eq!(to_hundred_ns(Duration::from_nanos(150)), 1);
        assert_eq!(to_hundred_ns(Duration::MAX), i64::MAX);
    }
}
