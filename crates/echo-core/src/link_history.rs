//! Wie gut die Leitung zum Server ist (echo-367): je Ping eine Messung mit
//! den Zaehlern von QUIC, aufgehoben fuer die letzte Minute. Geschrieben vom
//! Ping-Takt der Session, gelesen von der Oberflaeche. Was die Zahlen
//! bedeuten, entscheidet der Client.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;

/// Abstand zwischen zwei Messungen.
pub const LINK_SAMPLE_INTERVAL: Duration = Duration::from_secs(1);
/// Eine Minute und der Punkt davor, damit es 60 Abstaende sind.
pub const LINK_SAMPLES: usize = 61;

/// Eine Messung; die Zaehler laufen seit dem Verbinden.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LinkSample {
    /// Seit wann verbunden.
    pub at: Duration,
    /// Antwortzeit des Servers, ungeglaettet.
    pub ping: Duration,
    /// Kleinste Laufzeit der Leitung, wie QUIC sie kennt.
    pub min_ping: Duration,
    /// Pakete der Hauptverbindung. Verlust ist nur fuer Gesendetes bekannt.
    pub sent_packets: u64,
    pub lost_packets: u64,
    /// Bytes der Hauptverbindung und aller Datenverbindungen.
    pub sent_bytes: u64,
    pub received_bytes: u64,
    /// Groesstes Paket, das der Weg gerade traegt.
    pub mtu: u16,
}

#[derive(Debug, Default)]
pub(crate) struct LinkHistory(Mutex<VecDeque<LinkSample>>);

impl LinkHistory {
    pub(crate) fn add(&self, sample: LinkSample) {
        let mut samples = self.0.lock();
        if samples.len() == LINK_SAMPLES {
            samples.pop_front();
        }
        samples.push_back(sample);
    }

    pub(crate) fn clear(&self) {
        self.0.lock().clear();
    }

    /// Die Messungen, die aelteste zuerst.
    pub(crate) fn samples(&self) -> Vec<LinkSample> {
        self.0.lock().iter().copied().collect()
    }
}

/// Bytes in beide Richtungen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Bytes {
    pub(crate) sent: u64,
    pub(crate) received: u64,
}

impl Bytes {
    pub(crate) fn of(connection: &quinn::Connection) -> Self {
        let stats = connection.stats();
        Self {
            sent: stats.udp_tx.bytes,
            received: stats.udp_rx.bytes,
        }
    }

    pub(crate) fn plus(self, other: Self) -> Self {
        Self {
            sent: self.sent + other.sent,
            received: self.received + other.received,
        }
    }
}

/// Zaehlt die Bytes der Datenverbindungen mit, auch wenn sie laengst zu
/// sind; eine Uebertragung dauert oft kuerzer als eine Messung.
#[derive(Debug, Default)]
pub(crate) struct Traffic(Mutex<Counted>);

#[derive(Debug, Default)]
struct Counted {
    open: Vec<quinn::Connection>,
    closed: Bytes,
}

impl Traffic {
    /// Zaehlt `connection`, bis der Rueckgabewert faellt.
    pub(crate) fn count(self: &Arc<Self>, connection: &quinn::Connection) -> TrafficGuard {
        self.0.lock().open.push(connection.clone());
        TrafficGuard {
            traffic: Arc::clone(self),
            id: connection.stable_id(),
        }
    }

    pub(crate) fn total(&self) -> Bytes {
        let counted = self.0.lock();
        counted
            .open
            .iter()
            .map(Bytes::of)
            .fold(counted.closed, Bytes::plus)
    }
}

/// Haelt eine Verbindung im Zaehler, siehe [`Traffic::count`].
#[derive(Debug)]
pub(crate) struct TrafficGuard {
    traffic: Arc<Traffic>,
    id: usize,
}

impl Drop for TrafficGuard {
    fn drop(&mut self) {
        let mut counted = self.traffic.0.lock();
        if let Some(at) = counted.open.iter().position(|c| c.stable_id() == self.id) {
            let connection = counted.open.swap_remove(at);
            counted.closed = counted.closed.plus(Bytes::of(&connection));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_last_minute_stays_and_a_new_connection_starts_empty() {
        let history = LinkHistory::default();
        for second in 0..100 {
            history.add(LinkSample {
                at: Duration::from_secs(second),
                ..LinkSample::default()
            });
        }
        let samples = history.samples();
        assert_eq!(samples.len(), LINK_SAMPLES);
        assert_eq!(samples[0].at, Duration::from_secs(39));
        assert_eq!(samples[LINK_SAMPLES - 1].at, Duration::from_secs(99));
        history.clear();
        assert!(history.samples().is_empty());
    }
}
