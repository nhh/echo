//! Was mit dem Mikrofon geschieht, bevor Opus es sieht, wenn die
//! Rauschunterdrueckung an ist (echo-124). Uebertragen aus der iOS-App
//! (`VoiceActivity.swift`), wo jede Stufe einen gehoerten Fehler behoben hat:
//!
//! ```text
//! Hochpass -> RNNoise -> Gewichtung nach Sprache -> Begrenzer -> weiches Clipping
//! ```
//!
//! Alle Stufen halten Zustand ueber die Frames und gehoeren dem
//! Aufnahme-Thread; keine allokiert.

use std::f32::consts::PI;

/// Ab hier rundet das weiche Clipping vor dem Encoder ab.
pub const SOFT_CLIP_KNEE: f32 = 0.8;

/// Grenzfrequenz des Hochpasses: Wind, Pusten und Plopp-Laute liegen fast
/// ganz darunter, Sprache kaum.
const HIGH_PASS_CUTOFF_HZ: f32 = 80.0;

/// Guete nach Butterworth (1/sqrt 2): flach im Durchlass.
const HIGH_PASS_Q: f32 = 0.707;

/// Hochpass zweiter Ordnung (RBJ-Biquad). Haelt Zustand ueber die Frames,
/// sonst knackt es an jeder Framegrenze.
#[derive(Debug, Clone)]
pub struct HighPass {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    x1: f32,
    x2: f32,
    y1: f32,
    y2: f32,
}

impl Default for HighPass {
    #[allow(clippy::cast_precision_loss)] // 48 000 ist in f32 exakt.
    fn default() -> Self {
        Self::new(
            HIGH_PASS_CUTOFF_HZ,
            super::pcm::SAMPLE_RATE as f32,
            HIGH_PASS_Q,
        )
    }
}

impl HighPass {
    #[must_use]
    pub fn new(cutoff_hz: f32, sample_rate: f32, q: f32) -> Self {
        let w0 = 2.0 * PI * cutoff_hz / sample_rate;
        let alpha = w0.sin() / (2.0 * q);
        let c = w0.cos();
        let a0 = 1.0 + alpha;
        Self {
            b0: f32::midpoint(1.0, c) / a0,
            b1: -(1.0 + c) / a0,
            b2: f32::midpoint(1.0, c) / a0,
            a1: -2.0 * c / a0,
            a2: (1.0 - alpha) / a0,
            x1: 0.0,
            x2: 0.0,
            y1: 0.0,
            y2: 0.0,
        }
    }

    pub fn apply(&mut self, samples: &mut [f32]) {
        for sample in samples {
            let x = *sample;
            let y = self.b0 * x + self.b1 * self.x1 + self.b2 * self.x2
                - self.a1 * self.y1
                - self.a2 * self.y2;
            self.x2 = self.x1;
            self.x1 = x;
            self.y2 = self.y1;
            self.y1 = y;
            *sample = y;
        }
    }
}

/// Gewichtet jeden Frame mit der Sprachwahrscheinlichkeit: was RNNoise
/// nicht fuer Sprache haelt, wird leiser. Der Nachlauf der Aktivierung haelt
/// nach jedem Wort 600 ms offen; ohne Gewichtung ging darin Rascheln
/// ungebremst durch. Hoch geht es sofort (kein Anlaut fehlt), runter ueber
/// etwa 100 ms (Wortenden bleiben).
#[derive(Debug, Clone)]
pub struct SpeechWeight {
    gain: f32,
}

impl SpeechWeight {
    /// Darunter gilt ein Frame als sicher keine Sprache.
    const NO_SPEECH: f32 = 0.2;
    /// Darueber als sicher Sprache.
    const SPEECH: f32 = 0.6;
    /// So leise wird Nicht-Sprache (-60 dB, praktisch stumm).
    const FLOOR_GAIN: f32 = 0.001;
    /// Anteil, um den die Verstaerkung je Frame zum Ziel faellt.
    const FALL: f32 = 0.2;

    pub fn apply(&mut self, samples: &mut [f32], probability: f32) {
        let share =
            ((probability - Self::NO_SPEECH) / (Self::SPEECH - Self::NO_SPEECH)).clamp(0.0, 1.0);
        let wanted = Self::FLOOR_GAIN + (1.0 - Self::FLOOR_GAIN) * share;
        let next = if wanted > self.gain {
            wanted
        } else {
            self.gain + (wanted - self.gain) * Self::FALL
        };
        glide(samples, self.gain, next);
        self.gain = next;
    }
}

impl Default for SpeechWeight {
    fn default() -> Self {
        Self { gain: 1.0 }
    }
}

/// Macht nur leiser, nie lauter: Frames mit Spitzen ueber -12 dB (Pusten,
/// Schreien) werden abgesenkt, sofort rein, ueber eine halbe Sekunde wieder
/// raus, damit nichts pumpt. Bei -20 dB regelte er auf iOS normale Sprache
/// staendig herunter.
///
/// Die Verstaerkung gleitet ueber den Frame zum neuen Wert; ein Sprung an
/// der Framegrenze knackte (echo-141). Was am Frameanfang dadurch noch zu
/// laut ist, rundet das weiche Clipping danach ab.
#[derive(Debug, Clone)]
pub struct Leveler {
    target: f32,
    gain: f32,
}

impl Leveler {
    const TARGET_DB: f32 = -12.0;
    /// Nie mehr absenken als das (-20 dB).
    const FLOOR_GAIN: f32 = 0.1;
    /// Anteil, um den die Verstaerkung je Frame zurueck nach 1 steigt.
    const RISE: f32 = 0.04;
    /// Darueber gilt die Verstaerkung als 1; dann bleibt der Frame unberuehrt.
    const UNITY: f32 = 0.999;

    pub fn apply(&mut self, samples: &mut [f32]) {
        let peak = samples.iter().fold(0f32, |peak, s| peak.max(s.abs()));
        let wanted = if peak > self.target {
            (self.target / peak).max(Self::FLOOR_GAIN)
        } else {
            1.0
        };
        let next = if wanted < self.gain {
            wanted
        } else {
            self.gain + (wanted - self.gain) * Self::RISE
        };
        if self.gain < Self::UNITY || next < Self::UNITY {
            glide(samples, self.gain, next);
        }
        self.gain = next;
    }
}

impl Default for Leveler {
    fn default() -> Self {
        Self {
            target: 10f32.powf(Self::TARGET_DB / 20.0),
            gain: 1.0,
        }
    }
}

/// Verstaerkt von `from` am Frameanfang linear nach `to` am Ende.
#[allow(clippy::cast_precision_loss)] // Frames sind kurz.
fn glide(samples: &mut [f32], from: f32, to: f32) {
    let len = samples.len() as f32;
    for (i, sample) in samples.iter_mut().enumerate() {
        *sample *= from + (to - from) * i as f32 / len;
    }
}

/// Rundet ab, was ueber `knee` geht, statt es bei 1,0 hart abzuschneiden;
/// hart geschnittene Spitzen klingen nach Opus kratzig.
pub fn soft_clip(samples: &mut [f32], knee: f32) {
    for sample in samples {
        let magnitude = sample.abs();
        if magnitude > knee {
            let rounded = knee + (1.0 - knee) * ((magnitude - knee) / (1.0 - knee)).tanh();
            *sample = rounded.copysign(*sample);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const FRAME: usize = 960;
    const RATE: f32 = 48_000.0;

    #[allow(clippy::cast_precision_loss)]
    pub(crate) fn sine(hz: f32, amplitude: f32, frame_index: usize) -> Vec<f32> {
        (0..FRAME)
            .map(|i| amplitude * (2.0 * PI * hz * (frame_index * FRAME + i) as f32 / RATE).sin())
            .collect()
    }

    pub(crate) fn peak(samples: &[f32]) -> f32 {
        samples.iter().fold(0f32, |p, s| p.max(s.abs()))
    }

    #[test]
    fn high_pass_removes_rumble_and_keeps_speech() {
        let mut low = HighPass::default();
        let mut high = HighPass::default();
        let (mut rumble, mut voice) = (Vec::new(), Vec::new());
        for f in 0..20 {
            rumble = sine(20.0, 0.5, f);
            voice = sine(1000.0, 0.5, f);
            low.apply(&mut rumble);
            high.apply(&mut voice);
        }

        assert!(peak(&rumble) < 0.05, "20 Hz blieb bei {}", peak(&rumble));
        assert!(peak(&voice) > 0.45, "1 kHz fiel auf {}", peak(&voice));
    }

    #[test]
    fn leveler_only_tames_loud_frames() {
        let mut leveler = Leveler::default();
        let mut quiet = sine(440.0, 0.1, 0);
        leveler.apply(&mut quiet);
        assert!((peak(&quiet) - 0.1).abs() < 0.005);

        let mut onset = sine(440.0, 1.0, 1);
        leveler.apply(&mut onset);
        let tail = peak(&onset[FRAME * 7 / 8..]);
        assert!((0.2..=0.35).contains(&tail), "am Frameende {tail}");

        let mut loud = sine(440.0, 1.0, 2);
        leveler.apply(&mut loud);
        assert!((0.2..=0.3).contains(&peak(&loud)));
    }

    #[test]
    fn leveler_glides_across_the_frame_instead_of_jumping() {
        let mut leveler = Leveler::default();
        let mut dc = vec![1f32; FRAME];

        leveler.apply(&mut dc);

        for i in 1..dc.len() {
            assert!(dc[i - 1] - dc[i] < 0.01, "Sprung bei {i}");
        }
        assert!((0.2..=0.3).contains(&dc[FRAME - 1]));
    }

    #[test]
    fn leveler_recovers_slowly_after_a_loud_frame() {
        let mut leveler = Leveler::default();
        leveler.apply(&mut vec![1f32; FRAME]);
        let mut quiet = sine(440.0, 0.1, 0);
        leveler.apply(&mut quiet);
        assert!(peak(&quiet) < 0.05, "noch abgesenkt");
    }

    #[test]
    fn soft_clip_rounds_off_only_above_the_knee() {
        let mut samples = [0.5, -0.7, 0.95, -3.0];
        soft_clip(&mut samples, SOFT_CLIP_KNEE);
        assert!((samples[0] - 0.5).abs() < f32::EPSILON);
        assert!((samples[1] + 0.7).abs() < f32::EPSILON);
        assert!((0.8..=0.95).contains(&samples[2]));
        assert!((-1.0..=-0.8).contains(&samples[3]));
    }

    #[test]
    fn weight_silences_what_is_not_speech() {
        let mut weight = SpeechWeight::default();
        let mut frame = Vec::new();
        for f in 0..40 {
            frame = sine(440.0, 0.5, f);
            weight.apply(&mut frame, 0.0);
        }
        assert!(
            peak(&frame) < 0.01,
            "Nicht-Sprache blieb bei {}",
            peak(&frame)
        );

        let mut speech = sine(440.0, 0.5, 41);
        weight.apply(&mut speech, 1.0);
        let mut speech = sine(440.0, 0.5, 42);
        weight.apply(&mut speech, 1.0);
        assert!(peak(&speech) > 0.49, "Sprache muss sofort voll durch");
    }
}
