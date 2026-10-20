//! Gleich grosse Frames aus Paketen beliebiger Groesse.

/// Teilt einen Strom von Werten in Frames fester Laenge, egal wie gross die
/// Pakete des Geraets sind. Gehoert einem Thread; `push` allokiert nicht.
#[derive(Debug)]
pub struct FrameCollector {
    buffer: Vec<f32>,
    fill: usize,
}

impl FrameCollector {
    /// `frame_values` Werte je Frame, ueber alle Kanaele gezaehlt.
    #[must_use]
    pub fn new(frame_values: usize) -> Self {
        Self {
            buffer: vec![0.0; frame_values.max(1)],
            fill: 0,
        }
    }

    /// Haengt Werte an und ruft `frame` fuer jeden vollen Frame, im selben
    /// Puffer: wer ihn behalten will, kopiert ihn.
    pub fn push(&mut self, mut values: &[f32], frame: &mut dyn FnMut(&[f32])) {
        while !values.is_empty() {
            let take = values.len().min(self.buffer.len() - self.fill);
            self.buffer[self.fill..self.fill + take].copy_from_slice(&values[..take]);
            self.fill += take;
            values = &values[take..];
            if self.fill == self.buffer.len() {
                frame(&self.buffer);
                self.fill = 0;
            }
        }
    }

    /// Wie `push`, aber Stille: Windows meldet stille Pakete ohne Daten.
    pub fn push_silence(&mut self, mut count: usize, frame: &mut dyn FnMut(&[f32])) {
        while count > 0 {
            let take = count.min(self.buffer.len() - self.fill);
            self.buffer[self.fill..self.fill + take].fill(0.0);
            self.fill += take;
            count -= take;
            if self.fill == self.buffer.len() {
                frame(&self.buffer);
                self.fill = 0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn packets_of_any_size_become_whole_frames() {
        let mut collector = FrameCollector::new(4);
        let mut frames = Vec::new();
        let mut sink = |f: &[f32]| frames.push(f.to_vec());
        collector.push(&[1.0, 2.0, 3.0], &mut sink);
        collector.push(&[4.0, 5.0, 6.0, 7.0, 8.0, 9.0], &mut sink);
        collector.push_silence(3, &mut sink);
        assert_eq!(
            frames,
            vec![
                vec![1.0, 2.0, 3.0, 4.0],
                vec![5.0, 6.0, 7.0, 8.0],
                vec![9.0, 0.0, 0.0, 0.0]
            ]
        );
        assert!(format!("{collector:?}").contains("FrameCollector"));
    }

    proptest! {
        #[test]
        fn nothing_is_lost_or_reordered(sizes in proptest::collection::vec(0usize..50, 0..30)) {
            let mut collector = FrameCollector::new(7);
            let mut seen = Vec::new();
            let mut next = 0u16;
            for size in sizes {
                let packet: Vec<f32> = (0..size).map(|_| { next += 1; f32::from(next) }).collect();
                collector.push(&packet, &mut |f| seen.extend_from_slice(f));
            }
            let whole = usize::from(next) / 7 * 7;
            prop_assert_eq!(seen.len(), whole);
            for (i, v) in seen.iter().enumerate() {
                prop_assert!((v - f32::from(u16::try_from(i + 1).unwrap())).abs() < f32::EPSILON);
            }
        }
    }
}
