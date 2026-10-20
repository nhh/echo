//! Sprachaktivierung nach der Sprachwahrscheinlichkeit von RNNoise
//! (echo-124), wie in der iOS-App.

use super::gate::DEFAULT_ACTIVATION_DB;

/// Ab dieser Wahrscheinlichkeit gilt ein Frame als Sprache; 65 % liessen auf
/// iOS zu viel durch.
pub const SPEECH_PROBABILITY: f32 = 0.75;

/// So weit unter der Schwelle bleibt es offen, in dB.
pub const KEEP_BELOW_OPEN_DB: f32 = 15.0;

/// Nachlauf in Frames zu 20 ms. Laenger als der reine Pegel (400 ms): jeder
/// Neuanfang startet beim Empfaenger Puffer und Decoder neu.
pub const HOLD_FRAMES: u32 = 30;

/// Gesendet wird, solange Sprache wahrscheinlich ist und laut genug ankommt,
/// und noch 600 ms danach, damit Wortenden nicht abreissen. Ohne
/// Rauschunterdrueckung bleibt `VoiceGate` mit dem reinen Pegel.
///
/// Zwei Pegel: oeffnen erst ab `open_db` (so laut wie direkt am Mikro, die
/// Schwelle aus den Einstellungen), offen halten bis `KEEP_BELOW_OPEN_DB`
/// darunter; leisere Silben mitten im Satz reissen so nicht ab.
#[derive(Debug, Clone)]
pub struct SpeechActivity {
    pub open_db: f32,
    /// Frames seit der letzten Sprache; `None`, solange noch keine kam.
    quiet_frames: Option<u32>,
}

impl Default for SpeechActivity {
    fn default() -> Self {
        Self {
            open_db: DEFAULT_ACTIVATION_DB,
            quiet_frames: None,
        }
    }
}

impl SpeechActivity {
    /// Wahr, solange gesendet werden soll.
    pub fn update(&mut self, level_db: f32, probability: f32) -> bool {
        let needed = if self.is_open() {
            self.open_db - KEEP_BELOW_OPEN_DB
        } else {
            self.open_db
        };
        if probability >= SPEECH_PROBABILITY && level_db >= needed {
            self.quiet_frames = Some(0);
        } else if let Some(quiet) = &mut self.quiet_frames {
            *quiet = quiet.saturating_add(1);
        }
        self.is_open()
    }

    pub fn reset(&mut self) {
        self.quiet_frames = None;
    }

    fn is_open(&self) -> bool {
        self.quiet_frames.is_some_and(|quiet| quiet <= HOLD_FRAMES)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_on_speech_that_is_loud_enough() {
        let mut activity = SpeechActivity::default();
        assert!(!activity.update(-20.0, 0.5));
        assert!(!activity.update(-45.0, 0.9));
        assert!(activity.update(-20.0, 0.9));
    }

    #[test]
    fn holds_and_keeps_quieter_syllables() {
        let mut activity = SpeechActivity::default();
        activity.update(-20.0, 0.9);

        assert!(activity.update(-45.0, 0.9), "offen reicht weniger Pegel");
        for i in 0..HOLD_FRAMES {
            assert!(
                activity.update(-80.0, 0.0),
                "Nachlauf endete nach {i} Frames"
            );
        }
        assert!(!activity.update(-80.0, 0.0));
        assert!(
            !activity.update(-45.0, 0.9),
            "geschlossen braucht die volle Schwelle"
        );
    }

    #[test]
    fn reset_closes_at_once() {
        let mut activity = SpeechActivity::default();
        assert!(activity.update(-20.0, 0.9));
        activity.reset();
        assert!(!activity.update(-80.0, 0.0));
    }
}
