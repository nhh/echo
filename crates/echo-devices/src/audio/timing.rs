//! Zeiten und Puffergroessen der Stroeme.

use std::time::Duration;

/// So viel haelt Windows fuer die Aufnahme vor; ein Sprachframe.
pub const CAPTURE_BUFFER: Duration = Duration::from_millis(20);

/// So viel liegt in der Wiedergabe vor dem Lautsprecher. Weniger knackt
/// auf USB-Geraeten, mehr hoert man als Verzoegerung.
pub const RENDER_LATENCY: Duration = Duration::from_millis(60);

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

/// Bytes fuer einen Zwischenpuffer, der den ganzen Geraetepuffer fasst.
/// Er entsteht vor dem Start; danach allokiert der Strom nicht mehr.
#[must_use]
pub fn scratch_bytes(buffer_frames: u32, block_align: usize) -> usize {
    usize::try_from(buffer_frames)
        .unwrap_or(usize::MAX)
        .saturating_mul(block_align.max(1))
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
        assert_eq!(to_hundred_ns(CAPTURE_BUFFER), 200_000);
        assert_eq!(to_hundred_ns(RENDER_LATENCY), 600_000);
        assert_eq!(to_hundred_ns(Duration::from_nanos(150)), 1);
        assert_eq!(to_hundred_ns(Duration::MAX), i64::MAX);
    }

    #[test]
    fn the_scratch_buffer_holds_the_device_buffer() {
        assert_eq!(scratch_bytes(480, 8), 3840);
        assert_eq!(scratch_bytes(480, 0), 480, "nie null je Frame");
        assert_eq!(scratch_bytes(u32::MAX, usize::MAX), usize::MAX);
    }
}
