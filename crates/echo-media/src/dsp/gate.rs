//! Entscheidet je Block, ob gesendet wird: Sprachaktivierung (Pegel ueber
//! der Schwelle, mit Nachlauf, damit Wortenden nicht abgeschnitten werden),
//! Push-to-Talk (Taste gehalten, kurzer Nachlauf) oder Dauersenden.

use std::time::{Duration, Instant};

/// Nachlauf der Sprachaktivierung nach dem letzten lauten Block.
const VOICE_HOLD: Duration = Duration::from_millis(400);

/// Nachlauf nach dem Loslassen der Push-to-Talk-Taste.
const PUSH_TO_TALK_HOLD: Duration = Duration::from_millis(120);

/// Die Schwelle der Sprachaktivierung ohne Einstellung, in dBFS.
pub const DEFAULT_ACTIVATION_DB: f32 = -35.0;

/// Wann das Mikrofon sendet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TransmitMode {
    #[default]
    VoiceActivation,
    PushToTalk,
    Continuous,
}

/// Sprachaktivierung nach dem reinen Pegel und Push-to-Talk. Mit
/// Rauschunterdrueckung entscheidet stattdessen `SpeechActivity`.
#[derive(Debug, Clone)]
pub struct VoiceGate {
    pub mode: TransmitMode,
    pub threshold_db: f32,
    open_until: Option<Instant>,
}

impl Default for VoiceGate {
    fn default() -> Self {
        Self {
            mode: TransmitMode::default(),
            threshold_db: DEFAULT_ACTIVATION_DB,
            open_until: None,
        }
    }
}

impl VoiceGate {
    /// `level_db` ist der Pegel des Blocks, `key_down` der Zustand der
    /// PTT-Taste, `now` die Uhr des Aufnahme-Threads.
    pub fn should_transmit(&mut self, level_db: f32, key_down: bool, now: Instant) -> bool {
        let hold = match self.mode {
            TransmitMode::Continuous => return true,
            TransmitMode::PushToTalk => key_down.then_some(PUSH_TO_TALK_HOLD),
            TransmitMode::VoiceActivation => (level_db >= self.threshold_db).then_some(VOICE_HOLD),
        };
        if let Some(hold) = hold {
            self.open_until = Some(now + hold);
        }
        self.open_until.is_some_and(|until| now < until)
    }

    pub fn reset(&mut self) {
        self.open_until = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(start: Instant, ms: u64) -> Instant {
        start + Duration::from_millis(ms)
    }

    #[test]
    fn voice_activation_holds_after_speech() {
        let start = Instant::now();
        let mut gate = VoiceGate {
            threshold_db: -30.0,
            ..VoiceGate::default()
        };

        assert!(!gate.should_transmit(-50.0, false, at(start, 0)));
        assert!(gate.should_transmit(-10.0, false, at(start, 100)));
        assert!(
            gate.should_transmit(-50.0, false, at(start, 300)),
            "within hold time"
        );
        assert!(
            !gate.should_transmit(-50.0, false, at(start, 1000)),
            "hold expired"
        );
    }

    #[test]
    fn push_to_talk_follows_the_key() {
        let start = Instant::now();
        let mut gate = VoiceGate {
            mode: TransmitMode::PushToTalk,
            ..VoiceGate::default()
        };

        assert!(!gate.should_transmit(0.0, false, at(start, 0)));
        assert!(gate.should_transmit(-80.0, true, at(start, 10)));
        assert!(
            gate.should_transmit(-80.0, false, at(start, 50)),
            "short hold"
        );
        assert!(!gate.should_transmit(-80.0, false, at(start, 500)));
    }

    #[test]
    fn continuous_always_sends_and_reset_closes() {
        let start = Instant::now();
        let mut gate = VoiceGate {
            mode: TransmitMode::Continuous,
            ..VoiceGate::default()
        };
        assert!(gate.should_transmit(-100.0, false, start));

        gate.mode = TransmitMode::VoiceActivation;
        assert!(gate.should_transmit(0.0, false, start));
        gate.reset();
        assert!(!gate.should_transmit(-100.0, false, at(start, 1)));
    }
}
