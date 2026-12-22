//! Was die Messungen der Leitung bedeuten (echo-367): Stufe des Pings,
//! Schwankung, Datenrate und Verlust der letzten Minute. Reine Rechnung;
//! gemessen wird in echo-core, gezeichnet in `ui`.

use std::time::Duration;

use echo_core::LinkSample;

/// Ab hier ist der Ping nicht mehr gut.
pub const MEDIUM_FROM: Duration = Duration::from_millis(80);
/// Darueber stoert er im Gespraech.
pub const BAD_FROM: Duration = Duration::from_millis(200);
/// So weit muss er wieder darunter, damit die Farbe an der Grenze nicht
/// flackert.
const HYSTERESIS: Duration = Duration::from_millis(10);
/// So weit zurueck reichen die Verlaeufe.
pub const HISTORY: Duration = Duration::from_secs(60);
/// So viele Sekunden fasst ein Balken des Verlusts zusammen.
pub const LOSS_SPAN: Duration = Duration::from_secs(5);
/// Balken in [`HISTORY`].
pub const LOSS_BARS: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Good,
    Medium,
    Bad,
}

impl Level {
    /// Die Stufe zu `ping`; `before` ist die bisherige.
    #[must_use]
    pub fn of(ping: Duration, before: Option<Level>) -> Self {
        let plain = |ping| {
            if ping >= BAD_FROM {
                Level::Bad
            } else if ping >= MEDIUM_FROM {
                Level::Medium
            } else {
                Level::Good
            }
        };
        let now = plain(ping);
        match before {
            Some(before) if now < before => plain(ping + HYSTERESIS).min(before),
            _ => now,
        }
    }
}

/// Ein Wert und wie lange er zurueckliegt.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub age: Duration,
    pub value: f64,
}

/// Alles fuer den Dialog, aus den Messungen gerechnet.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    /// Die letzte Messung mit den Zaehlern seit dem Verbinden.
    pub last: LinkSample,
    /// Mittlerer Unterschied aufeinanderfolgender Pings.
    pub jitter: Duration,
    /// Verlorene von gesendeten Paketen seit dem Verbinden, in Prozent.
    pub loss: f64,
    /// Ping in ms, der aelteste zuerst.
    pub pings: Vec<Point>,
    /// Datenraten in kbit/s.
    pub received: Vec<Point>,
    pub sent: Vec<Point>,
    /// Verlust in Prozent je [`LOSS_SPAN`], der aelteste zuerst.
    pub losses: [f64; LOSS_BARS],
}

impl Report {
    /// `None`, solange nichts gemessen ist.
    #[must_use]
    pub fn new(samples: &[LinkSample]) -> Option<Self> {
        let last = *samples.last()?;
        let age = |sample: &LinkSample| last.at.saturating_sub(sample.at);
        let recent: Vec<LinkSample> = samples
            .iter()
            .copied()
            .filter(|s| age(s) <= HISTORY)
            .collect();
        let rate = |bytes: fn(&LinkSample) -> u64| {
            steps(&recent)
                .map(|(from, to)| Point {
                    age: age(to),
                    value: kbit_per_second(
                        bytes(to).saturating_sub(bytes(from)),
                        to.at.saturating_sub(from.at),
                    ),
                })
                .collect()
        };
        Some(Self {
            last,
            jitter: jitter(&recent),
            loss: percent(last.lost_packets, last.sent_packets),
            pings: recent
                .iter()
                .map(|s| Point {
                    age: age(s),
                    value: s.ping.as_secs_f64() * 1000.0,
                })
                .collect(),
            received: rate(|s| s.received_bytes),
            sent: rate(|s| s.sent_bytes),
            losses: losses(&recent, last.at),
        })
    }
}

fn steps(samples: &[LinkSample]) -> impl Iterator<Item = (&LinkSample, &LinkSample)> {
    samples.iter().zip(samples.iter().skip(1))
}

fn jitter(samples: &[LinkSample]) -> Duration {
    let sum: Duration = steps(samples).map(|(a, b)| a.ping.abs_diff(b.ping)).sum();
    let count = u32::try_from(samples.len().saturating_sub(1)).unwrap_or(u32::MAX);
    sum.checked_div(count).unwrap_or_default()
}

fn losses(samples: &[LinkSample], now: Duration) -> [f64; LOSS_BARS] {
    let mut counted = [(0u64, 0u64); LOSS_BARS];
    for (from, to) in steps(samples) {
        let back = now.saturating_sub(to.at).as_secs() / LOSS_SPAN.as_secs();
        let bar = usize::try_from(back)
            .ok()
            .and_then(|back| (LOSS_BARS - 1).checked_sub(back));
        if let Some((lost, sent)) = bar.and_then(|bar| counted.get_mut(bar)) {
            *lost += to.lost_packets.saturating_sub(from.lost_packets);
            *sent += to.sent_packets.saturating_sub(from.sent_packets);
        }
    }
    counted.map(|(lost, sent)| percent(lost, sent))
}

/// Ein Paket gilt erst spaeter als verloren; in einem kurzen Abschnitt
/// koennen es darum mehr sein, als dort gesendet wurden.
fn percent(lost: u64, sent: u64) -> f64 {
    if lost == 0 {
        return 0.0;
    }
    (to_f64(lost) / to_f64(sent.max(1)) * 100.0).min(100.0)
}

fn kbit_per_second(bytes: u64, over: Duration) -> f64 {
    if over.is_zero() {
        return 0.0;
    }
    to_f64(bytes) * 8.0 / 1000.0 / over.as_secs_f64()
}

// Zaehler einer Verbindung liegen weit im genauen Bereich von f64.
#[allow(clippy::cast_precision_loss)]
fn to_f64(count: u64) -> f64 {
    count as f64
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    fn sample(second: u64, ping: u64, sent: u64, lost: u64) -> LinkSample {
        LinkSample {
            at: Duration::from_secs(second),
            ping: ms(ping),
            sent_packets: sent,
            lost_packets: lost,
            sent_bytes: sent * 100,
            received_bytes: sent * 1000,
            ..LinkSample::default()
        }
    }

    #[test]
    fn levels_rise_at_once_and_fall_with_some_slack() {
        assert_eq!(Level::of(ms(79), None), Level::Good);
        assert_eq!(Level::of(ms(80), None), Level::Medium);
        assert_eq!(Level::of(ms(200), None), Level::Bad);
        assert_eq!(Level::of(ms(80), Some(Level::Good)), Level::Medium);
        assert_eq!(Level::of(ms(75), Some(Level::Medium)), Level::Medium);
        assert_eq!(Level::of(ms(69), Some(Level::Medium)), Level::Good);
        assert_eq!(Level::of(ms(195), Some(Level::Bad)), Level::Bad);
        assert_eq!(Level::of(ms(75), Some(Level::Bad)), Level::Medium);
        assert_eq!(Level::of(ms(20), Some(Level::Bad)), Level::Good);
    }

    #[test]
    fn a_report_sums_up_the_last_minute() {
        assert_eq!(Report::new(&[]), None);
        let samples = [
            sample(0, 500, 0, 0),
            sample(100, 20, 1000, 0),
            sample(101, 30, 1100, 0),
            sample(102, 20, 1200, 10),
        ];
        let report = Report::new(&samples).unwrap();
        assert_eq!(report.jitter, ms(10));
        assert_eq!(report.pings.len(), 3, "die alte Messung zaehlt nicht mit");
        assert_eq!(report.pings[0].age, Duration::from_secs(2));
        assert!((report.sent[0].value - 80.0).abs() < 1e-9);
        assert!((report.received[1].value - 800.0).abs() < 1e-9);
        assert!((report.loss - 10.0 / 12.0).abs() < 1e-9);
        assert!((report.losses[LOSS_BARS - 1] - 5.0).abs() < 1e-9);
        assert!(report.losses[..LOSS_BARS - 1].iter().all(|l| *l == 0.0));
    }

    #[test]
    fn the_bars_fill_the_history() {
        assert_eq!(LOSS_SPAN * u32::try_from(LOSS_BARS).unwrap(), HISTORY);
    }

    #[test]
    fn a_single_sample_has_no_rates() {
        let report = Report::new(&[sample(1, 24, 10, 0)]).unwrap();
        assert_eq!(report.jitter, Duration::ZERO);
        assert!(report.sent.is_empty() && report.received.is_empty());
    }

    proptest! {
        /// Auch Zaehler, die zurueckspringen, ergeben brauchbare Zahlen.
        #[test]
        fn any_samples_give_finite_numbers(
            raw in proptest::collection::vec((0u64..200, 0u64..20_000, 0u64..1_000_000, 0u64..1_000_000), 1..80)
        ) {
            let samples: Vec<_> = raw.iter().map(|(at, ping, sent, lost)| sample(*at, *ping, *sent, *lost)).collect();
            let report = Report::new(&samples).unwrap();
            let percents = report.losses.iter().chain([&report.loss]);
            for loss in percents {
                prop_assert!((0.0..=100.0).contains(loss));
            }
            for point in report.pings.iter().chain(&report.sent).chain(&report.received) {
                prop_assert!(point.value.is_finite() && point.value >= 0.0);
                prop_assert!(point.age <= HISTORY);
            }
        }
    }
}
