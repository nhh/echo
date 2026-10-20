//! RNNoise in Rust (nnnoiseless, echo-124): entfernt Rauschen und sagt je
//! Frame, wie wahrscheinlich darin gesprochen wird. Ein Pegel allein trennt
//! Sprache nicht von Tippen, Luefter oder Stimmen im Raum.

use nnnoiseless::DenoiseState;

/// RNNoise arbeitet in 10-ms-Stuecken (480 Samples bei 48 kHz); ein
/// Opus-Frame sind zwei Stuecke.
pub const CHUNK_SAMPLES: usize = DenoiseState::FRAME_SIZE;

/// RNNoise erwartet Werte im Bereich von 16-Bit-Samples.
const SCALE: f32 = 32_768.0;

/// Nicht thread-sicher teilbar: gehoert dem Aufnahme-Thread. Der Zustand
/// wird beim Anlegen allokiert, `process` allokiert nicht.
pub struct NoiseSuppressor {
    state: Box<DenoiseState<'static>>,
    input: [f32; CHUNK_SAMPLES],
    output: [f32; CHUNK_SAMPLES],
}

impl std::fmt::Debug for NoiseSuppressor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NoiseSuppressor").finish_non_exhaustive()
    }
}

impl Default for NoiseSuppressor {
    fn default() -> Self {
        Self {
            state: DenoiseState::new(),
            input: [0.0; CHUNK_SAMPLES],
            output: [0.0; CHUNK_SAMPLES],
        }
    }
}

impl NoiseSuppressor {
    /// Entrauscht den Frame an Ort und Stelle (Werte -1..1). Nur volle
    /// Stuecke zu 480 Samples werden bearbeitet, ein Rest bleibt, wie er ist.
    /// Antwort ist die hoechste Sprachwahrscheinlichkeit seiner Stuecke, 0
    /// bis 1.
    pub fn process(&mut self, frame: &mut [f32]) -> f32 {
        let mut probability = 0f32;
        for chunk in frame.as_chunks_mut::<CHUNK_SAMPLES>().0 {
            for (input, &sample) in self.input.iter_mut().zip(chunk.iter()) {
                *input = sample * SCALE;
            }
            let speech = self.state.process_frame(&mut self.output, &self.input);
            probability = probability.max(speech);
            for (sample, &output) in chunk.iter_mut().zip(self.output.iter()) {
                *sample = output / SCALE;
            }
        }
        probability
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::activity::SPEECH_PROBABILITY;

    const FRAME: usize = 960;

    /// Spitze des Rauschens; gleichverteilt sind das etwa -35 dBFS.
    const NOISE_FLOOR: f32 = 0.03;

    /// Ein einfacher, fester Zufallsgenerator (xorshift), damit der Test
    /// ohne weitere Crate reproduzierbar bleibt.
    struct Noise(u32);

    impl Noise {
        #[allow(clippy::cast_precision_loss)]
        fn next(&mut self) -> f32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 17;
            self.0 ^= self.0 << 5;
            self.0 as f32 / u32::MAX as f32 * 2.0 - 1.0
        }
    }

    fn energy(samples: &[f32]) -> f64 {
        samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum()
    }

    /// Rauschen in der Hoehe eines Grundrauschens (-35 dBFS). Fallstrick:
    /// nnnoiseless hat das Modell des ersten RNNoise; lautes weisses
    /// Rauschen (0,1 wie im C#-Test mit der rnnoise.dll) senkt es nur um
    /// etwa 5 dB, und die ersten 200 ms haelt es fuer Sprache.
    #[test]
    fn makes_white_noise_quieter_and_calls_it_no_speech() {
        let mut suppressor = NoiseSuppressor::default();
        let mut noise = Noise(7);
        let (mut before, mut after, mut speech_frames) = (0.0, 0.0, 0);
        for f in 0..100 {
            let mut frame: Vec<f32> = (0..FRAME).map(|_| noise.next() * NOISE_FLOOR).collect();
            let input = energy(&frame);
            let probability = suppressor.process(&mut frame);
            if f < 20 {
                continue;
            }
            before += input;
            after += energy(&frame);
            speech_frames += usize::from(probability >= SPEECH_PROBABILITY);
        }

        let reduction_db = 10.0 * (before / after).log10();
        assert!(reduction_db > 10.0, "nur {reduction_db:.1} dB leiser");
        assert!(
            speech_frames < 5,
            "{speech_frames} Rausch-Frames galten als Sprache"
        );
    }

    #[test]
    fn leaves_a_partial_chunk_alone() {
        let mut suppressor = NoiseSuppressor::default();
        let mut short = [0.5f32; 100];
        assert!(suppressor.process(&mut short).abs() < f32::EPSILON);
        assert!(short.iter().all(|&s| (s - 0.5).abs() < f32::EPSILON));
        assert!(format!("{suppressor:?}").contains("NoiseSuppressor"));
    }
}
