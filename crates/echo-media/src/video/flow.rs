//! Gemeinsame Flusskontrolle fuer H.264-Videostroeme (Bildschirm teilen und
//! gemeinsames Kino): Empfaenger warten nach Start, Luecke oder Fehler
//! gedrosselt auf das naechste Keyframe ([`KeyframeGate`]), Sender vermeiden
//! Keyframe-Stuerme bei Upload-Stau ([`KeyframeCooldown`]).

use std::time::{Duration, Instant};

/// So oft bittet ein Zuschauer hoechstens um ein Keyframe.
pub const KEYFRAME_RETRY: Duration = Duration::from_secs(1);

/// Mindestabstand zwischen automatisch erzwungenen Keyframes bei Upload-Stau,
/// damit schwache Leitungen nicht in einen Keyframe-Sturm geraten.
pub const DROP_KEYFRAME_COOLDOWN: Duration = Duration::from_millis(750);

/// Ob ein eingehendes Videobild dekodiert wird und ob um ein Keyframe gebeten
/// werden muss. Nach einem Neustart, einer Luecke oder einem Decoderfehler
/// geht es erst mit einem Keyframe weiter; bis dahin wird hoechstens einmal
/// je [`KEYFRAME_RETRY`] gefragt.
#[derive(Debug, Clone)]
pub struct KeyframeGate {
    waiting: bool,
    asked: Option<Instant>,
}

impl Default for KeyframeGate {
    fn default() -> Self {
        Self {
            waiting: true,
            asked: None,
        }
    }
}

impl KeyframeGate {
    /// Setzt auf Anfang zurueck (anderer Stream oder Neustart).
    pub fn restart(&mut self) {
        *self = Self::default();
    }

    /// Ein Bild traf ein; liefert `(dekodieren, keyframe_anfordern)`.
    #[must_use]
    pub fn admit(&mut self, keyframe: bool, now: Instant) -> (bool, bool) {
        if keyframe {
            self.waiting = false;
            self.asked = None;
            return (true, false);
        }
        if !self.waiting {
            return (true, false);
        }
        let ask = self
            .asked
            .is_none_or(|at| now.saturating_duration_since(at) >= KEYFRAME_RETRY);
        if ask {
            self.asked = Some(now);
        }
        (false, ask)
    }

    /// Der Decoder scheiterte oder die Warteschlange lief ueber: auf das
    /// naechste Keyframe warten.
    pub fn broken(&mut self) {
        self.waiting = true;
    }
}

/// Begrenzt automatische Keyframe-Anforderungen nach verworfenen
/// Upload-Paketen auf hoechstens eine je [`DROP_KEYFRAME_COOLDOWN`].
#[derive(Debug, Default, Clone)]
pub struct KeyframeCooldown {
    last: Option<Instant>,
}

impl KeyframeCooldown {
    /// Meldet ein verworfenes Upload-Paket; liefert `true`, wenn der Encoder
    /// jetzt ein frisches Keyframe erzeugen soll.
    #[must_use]
    pub fn on_drop(&mut self, now: Instant) -> bool {
        let allowed = self
            .last
            .is_none_or(|at| now.saturating_duration_since(at) >= DROP_KEYFRAME_COOLDOWN);
        if allowed {
            self.last = Some(now);
        }
        allowed
    }

    /// Verwirft die Sperrfrist (z. B. nach einem Seek oder Stream-Neustart).
    pub fn reset(&mut self) {
        self.last = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gate_waits_for_first_keyframe_and_throttles_requests() {
        let mut gate = KeyframeGate::default();
        let start = Instant::now();
        assert_eq!(gate.admit(false, start), (false, true), "einmal fragen");
        assert_eq!(
            gate.admit(false, start + Duration::from_millis(300)),
            (false, false)
        );
        assert_eq!(
            gate.admit(false, start + KEYFRAME_RETRY),
            (false, true),
            "nach einer Sekunde wieder"
        );
        assert_eq!(gate.admit(true, start + KEYFRAME_RETRY), (true, false));
        assert_eq!(gate.admit(false, start + KEYFRAME_RETRY), (true, false));
    }

    #[test]
    fn gate_recovers_after_broken_and_restart() {
        let mut gate = KeyframeGate::default();
        let now = Instant::now();
        assert_eq!(gate.admit(true, now), (true, false));
        gate.broken();
        assert_eq!(gate.admit(false, now), (false, true));
        gate.restart();
        assert_eq!(gate.admit(false, now), (false, true));
    }

    #[test]
    fn cooldown_throttles_drop_triggered_keyframes() {
        let mut cooldown = KeyframeCooldown::default();
        let t0 = Instant::now();
        assert!(cooldown.on_drop(t0));
        assert!(!cooldown.on_drop(t0 + Duration::from_millis(200)));
        assert!(
            !cooldown.on_drop(t0 + DROP_KEYFRAME_COOLDOWN.saturating_sub(Duration::from_millis(1)))
        );
        assert!(cooldown.on_drop(t0 + DROP_KEYFRAME_COOLDOWN));
        cooldown.reset();
        assert!(cooldown.on_drop(t0 + DROP_KEYFRAME_COOLDOWN));
    }
}
