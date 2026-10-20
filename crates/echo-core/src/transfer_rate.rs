//! Die Rate einer Uebertragung, geglaettet ueber die letzten Sekunden
//! (echo-115): aus Proben (Zeitpunkt, Bytes bisher), nicht aus dem letzten
//! Paket, sonst springt die Anzeige mit jedem Takt. Gehoert der UI, die je
//! Frame eine Probe nimmt.

use std::collections::VecDeque;
use std::time::Duration;

/// Ueber so viel Zeit wird gemittelt.
pub const RATE_WINDOW: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Default)]
pub struct TransferRate {
    samples: VecDeque<(Duration, u64)>,
}

impl TransferRate {
    /// Eine Probe: seit dem Start vergangen `at`, bis dahin `bytes`.
    pub fn add(&mut self, at: Duration, bytes: u64) {
        self.samples.push_back((at, bytes));
        while self.samples.len() > 2
            && self
                .samples
                .front()
                .is_some_and(|(first, _)| at.saturating_sub(*first) > RATE_WINDOW)
        {
            self.samples.pop_front();
        }
    }

    /// 0, solange es weniger als zwei Proben gibt.
    #[must_use]
    #[allow(clippy::cast_precision_loss)]
    pub fn bytes_per_second(&self) -> f64 {
        let (Some(first), Some(last)) = (self.samples.front(), self.samples.back()) else {
            return 0.0;
        };
        let seconds = last.0.saturating_sub(first.0).as_secs_f64();
        if self.samples.len() < 2 || seconds <= 0.0 {
            return 0.0;
        }
        // Rueckwaerts zaehlende Bytes (Neustart) sind keine negative Rate.
        last.1.saturating_sub(first.1) as f64 / seconds
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(seconds: u64) -> Duration {
        Duration::from_secs(seconds)
    }

    #[test]
    fn needs_two_samples() {
        let mut rate = TransferRate::default();
        assert!(rate.bytes_per_second().abs() < f64::EPSILON);
        rate.add(s(0), 0);
        assert!(rate.bytes_per_second().abs() < f64::EPSILON);
    }

    #[test]
    fn averages_over_the_window() {
        let mut rate = TransferRate::default();
        rate.add(s(0), 0);
        rate.add(s(1), 100);
        rate.add(s(2), 400);
        assert!((rate.bytes_per_second() - 200.0).abs() < 1e-9);
    }

    #[test]
    fn forgets_samples_older_than_the_window() {
        let mut rate = TransferRate::default();
        rate.add(s(0), 0);
        rate.add(s(10), 10_000);
        rate.add(s(11), 10_100);
        rate.add(s(12), 10_200);
        assert!((rate.bytes_per_second() - 100.0).abs() < 1e-9);
    }
}
