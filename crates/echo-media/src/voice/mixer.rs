//! Empfangene Sprache je Sprecher ordnen, dekodieren und beim Abspielen zu
//! Stereo mischen. Das Netz legt die Pakete nur ab (`VoiceInput`); geordnet,
//! dekodiert und gemischt wird allein auf dem Render-Thread (`VoiceMixer`),
//! ohne Lock (echo-85). Was wann gespielt wird, entscheidet je Sprecher der
//! `JitterBuffer` (echo-141): nach Sequenz, mit wachsendem Vorlauf, fehlende
//! Frames aus dem FEC des naechsten Pakets oder geschaetzt.

use std::collections::HashMap;
use std::sync::Arc;

use super::codec::{CodecError, FRAME_SAMPLES, FrameDecoder, StreamKind, VoiceCodec};
use super::jitter::{JitterBuffer, Step, diff};
use super::sources::{Feeds, Live, Lives, sources};
use crate::dsp::soft_clip;

/// Mehr Pakete bleiben nicht zwischen Netz und Render-Thread liegen, etwa
/// wenn gerade nichts abspielt.
const INBOX_CAPACITY: usize = 64;

/// So viele Sprecher werden hoechstens gleichzeitig gemischt.
pub const MAX_SPEAKERS: usize = 64;

/// So weit zurueck gilt ein Paket nach der Endmarke noch als Nachzuegler des
/// beendeten Einsatzes.
const LATE_AFTER_END: i32 = 64;

/// Unter der Summe mehrerer lauter Sprecher rundet der Mix ab statt hart
/// bei 1 zu schneiden.
const MIX_KNEE: f32 = 0.9;

/// Der Zustand eines Sprechers auf dem Render-Thread.
#[derive(Debug)]
struct Voice {
    decoder: Box<dyn FrameDecoder>,
    jitter: JitterBuffer,
    pcm: [f32; FRAME_SAMPLES],
    offset: usize,
}

/// Legt Netz-Seite und Render-Seite eines Sprach-Mixers an.
#[must_use]
pub fn voice_mixer(codec: Arc<dyn VoiceCodec>) -> (VoiceInput, VoiceMixer) {
    let (feeds, lives) = sources(MAX_SPEAKERS, INBOX_CAPACITY);
    (
        VoiceInput {
            codec,
            feeds,
            last_end: HashMap::new(),
        },
        VoiceMixer { lives },
    )
}

/// Die Netz-Seite: nimmt Pakete und Endmarken an und stellt Lautstaerken
/// ein. Darf allokieren (neue Sprecher); wer sie von mehreren Threads aus
/// nutzt (Netz und UI), legt sie hinter einen Mutex.
#[derive(Debug)]
pub struct VoiceInput {
    codec: Arc<dyn VoiceCodec>,
    feeds: Feeds<Voice>,
    /// Die Sequenz der letzten Endmarke je Sprecher: Nachzuegler danach
    /// oeffnen keine neue Quelle.
    last_end: HashMap<u16, u16>,
}

impl VoiceInput {
    /// Legt das Paket ab. Fehlt der Decoder fuer einen neuen Sprecher, ist
    /// das ein Fehler; ein volles Postfach verwirft das Paket still.
    pub fn push(&mut self, sender: u16, sequence: u16, opus: &[u8]) -> Result<(), CodecError> {
        if self.feeds.live(sender).is_none() && self.is_straggler(sender, sequence) {
            return Ok(());
        }

        let codec = &self.codec;
        let feed = self.feeds.live_or_new(sender, || {
            Ok::<_, CodecError>(Voice {
                decoder: codec.decoder(StreamKind::Voice)?,
                jitter: JitterBuffer::default(),
                pcm: [0.0; FRAME_SAMPLES],
                offset: FRAME_SAMPLES,
            })
        })?;
        if let Some(feed) = feed {
            feed.inbox.post(opus, sequence, 0);
        }
        Ok(())
    }

    /// Ende des Sprechens. Kommt mit eigener Sequenz; was davor liegt, wird
    /// noch gespielt, auch wenn es erst nach der Marke ankommt.
    pub fn end(&mut self, sender: u16, sequence: u16) {
        self.last_end.insert(sender, sequence);
        if let Some(feed) = self.feeds.live(sender) {
            feed.inbox.post(&[], sequence, 0);
        }
    }

    #[must_use]
    pub fn is_active(&self, sender: u16) -> bool {
        self.feeds.is_active(sender)
    }

    /// Lautstaerke je Sprecher, 0..1, fuer diesen Zuhoerer allein (echo-128,
    /// echo-129); 0 ist stumm. Wer fehlt, hat 1.
    pub fn set_volume(&mut self, sender: u16, volume: f32) {
        self.feeds.set_volume(sender, volume);
    }

    fn is_straggler(&self, sender: u16, sequence: u16) -> bool {
        self.last_end
            .get(&sender)
            .is_some_and(|&end| (-LATE_AFTER_END + 1..0).contains(&diff(sequence, end)))
    }
}

/// Die Render-Seite: mischt alle Sprecher. Allokiert nicht, nimmt keinen
/// Lock und gehoert dem Wiedergabe-Thread.
#[derive(Debug)]
pub struct VoiceMixer {
    lives: Lives<Voice>,
}

impl VoiceMixer {
    /// Mischt alle Quellen nach `stereo` (interleaved, 48 kHz, -1..1). Der
    /// Puffer wird vorher geleert.
    pub fn read(&mut self, stereo: &mut [f32]) {
        stereo.fill(0.0);
        self.lives.mix_each(|source| {
            receive(source);
            mix(source, stereo)
        });
        soft_clip(stereo, MIX_KNEE);
    }
}

/// Ordnet, was das Netz abgelegt hat, in den Jitter-Puffer; eine leere
/// Nutzlast ist die Endmarke.
fn receive(source: &mut Live<Voice>) {
    while let Some(posted) = source.inbox.take() {
        let packet = posted.packet.as_slice();
        if packet.is_empty() {
            source.state.jitter.end(posted.sequence);
        } else {
            source.state.jitter.insert(posted.sequence, packet);
        }
    }
}

/// Traegt die Quelle in den Mix ein. False, wenn sie fertig ist.
fn mix(source: &mut Live<Voice>, stereo: &mut [f32]) -> bool {
    let volume = source.volume();
    let voice = &mut source.state;
    for pair in stereo.as_chunks_mut::<2>().0 {
        if voice.offset >= FRAME_SAMPLES {
            match voice.jitter.tick() {
                Step::Finished => return false,
                // Der Rest dieses Aufrufs bleibt still.
                Step::Wait => return true,
                step => decode(&mut *voice.decoder, step, &mut voice.pcm),
            }
            voice.offset = 0;
        }

        let sample = voice.pcm[voice.offset] * volume;
        voice.offset += 1;
        pair[0] += sample;
        pair[1] += sample;
    }
    true
}

/// Einen Frame nach `pcm`; ein kaputtes Paket wird zu Stille.
fn decode(decoder: &mut dyn FrameDecoder, step: Step<'_>, pcm: &mut [f32; FRAME_SAMPLES]) {
    let result = match step {
        Step::Play(packet) => decoder.decode(packet, pcm),
        Step::Recover(next) => decoder.recover(next, pcm),
        _ => decoder.conceal(pcm),
    };
    let samples = result.unwrap_or(0).min(FRAME_SAMPLES);
    pcm[samples..].fill(0.0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voice::codec::{MAX_PACKET_BYTES, Opus, VOICE_BITRATE, tests::encoded_tone};

    fn mixer() -> (VoiceInput, VoiceMixer) {
        voice_mixer(Arc::new(Opus))
    }

    fn peak(samples: &[f32]) -> f32 {
        samples.iter().fold(0f32, |p, s| p.max(s.abs()))
    }

    #[test]
    fn prebuffers_decodes_and_mixes_two_speakers() {
        let (mut input, mut mixer) = mixer();
        let frames = encoded_tone(StreamKind::Voice, 2);
        let mut stereo = vec![0f32; FRAME_SAMPLES * 2];

        input.push(1, 0, &frames[0]).unwrap();
        mixer.read(&mut stereo);
        assert!(
            stereo.iter().all(|&s| s == 0.0),
            "ein Frame reicht nicht zum Anlaufen"
        );

        input.push(1, 1, &frames[1]).unwrap();
        input.push(2, 0, &frames[0]).unwrap();
        input.push(2, 1, &frames[1]).unwrap();
        mixer.read(&mut stereo);
        assert!(peak(&stereo) > 0.05);
        assert!(
            stereo
                .as_chunks::<2>()
                .0
                .iter()
                .all(|p| (p[0] - p[1]).abs() < f32::EPSILON),
            "mono auf beide Kanaele"
        );

        input.end(1, 2);
        input.end(2, 2);
        for _ in 0..4 {
            mixer.read(&mut stereo);
        }
        assert!(!input.is_active(1));
        assert!(!input.is_active(2));
    }

    #[test]
    fn a_speaker_turned_down_or_muted_is_quieter_or_silent_for_me_alone() {
        let frames = encoded_tone(StreamKind::Voice, 2);
        let loudness = |volume: f32| {
            let (mut input, mut mixer) = mixer();
            input.set_volume(1, volume);
            input.push(1, 0, &frames[0]).unwrap();
            input.push(1, 1, &frames[1]).unwrap();
            let mut stereo = vec![0f32; FRAME_SAMPLES * 2];
            mixer.read(&mut stereo);
            peak(&stereo)
        };

        let full = loudness(1.0);
        assert!(full > 0.05);
        assert!((loudness(0.5) - full / 2.0).abs() < 0.01);
        assert!(loudness(0.0).abs() < f32::EPSILON);
    }

    #[test]
    fn stragglers_after_the_end_open_no_new_source() {
        let (mut input, mut mixer) = mixer();
        let frames = encoded_tone(StreamKind::Voice, 2);
        input.push(1, 10, &frames[0]).unwrap();
        input.end(1, 11);
        let mut stereo = vec![0f32; FRAME_SAMPLES * 2];
        for _ in 0..4 {
            mixer.read(&mut stereo);
        }
        assert!(!input.is_active(1));

        input.push(1, 9, &frames[1]).unwrap();
        assert!(!input.is_active(1), "Nachzuegler");
        input.push(1, 12, &frames[1]).unwrap();
        assert!(input.is_active(1), "neuer Einsatz");
    }

    #[test]
    fn a_broken_packet_plays_as_silence_and_the_mix_soft_clips() {
        let (mut input, mut mixer) = mixer();
        input.push(1, 0, &[0xff; 3]).unwrap();
        input.push(1, 1, &[0xff; 3]).unwrap();
        let mut stereo = vec![5f32; FRAME_SAMPLES * 2];
        mixer.read(&mut stereo);
        assert!(peak(&stereo) <= 1.0);
    }

    #[test]
    fn loud_speakers_together_are_rounded_off_below_one() {
        let mut encoder = Opus.encoder(StreamKind::Voice, VOICE_BITRATE).unwrap();
        let mut packet = [0u8; MAX_PACKET_BYTES];
        let frames: Vec<Vec<u8>> = (0..2)
            .map(|f| {
                let pcm = crate::voice::codec::tests::tone(StreamKind::Voice, 0.9, f);
                let len = encoder.encode(&pcm, &mut packet).unwrap();
                packet[..len].to_vec()
            })
            .collect();
        let (mut input, mut mixer) = mixer();
        for sender in 1..=4 {
            input.push(sender, 0, &frames[0]).unwrap();
            input.push(sender, 1, &frames[1]).unwrap();
        }
        let mut stereo = vec![0f32; FRAME_SAMPLES * 2];
        mixer.read(&mut stereo);
        mixer.read(&mut stereo);
        assert!(
            peak(&stereo) > MIX_KNEE,
            "vier laute Sprecher gehen ueber das Knie"
        );
        assert!(peak(&stereo) <= 1.0, "aber nie ueber 1");
    }

    /// Das Netz legt Pakete ab, waehrend der Render-Thread mischt; beide
    /// ohne gemeinsamen Lock (echo-85). Nichts darf verloren gehen, und der
    /// Render-Thread muss durchgehend Ton haben.
    #[test]
    fn the_network_pushes_while_the_render_thread_mixes() {
        const PACKETS: u16 = 300;
        let frames = encoded_tone(StreamKind::Voice, usize::from(PACKETS));
        let (mut input, mut mixer) = mixer();
        let (ahead_tx, ahead_rx) = std::sync::mpsc::sync_channel::<()>(3);
        let (pushed_tx, pushed_rx) = std::sync::mpsc::channel::<()>();
        for _ in 0..3 {
            ahead_tx.send(()).unwrap();
        }

        let network = std::thread::spawn(move || {
            for (sequence, frame) in (0..PACKETS).zip(&frames) {
                ahead_rx.recv().unwrap();
                input.push(1, sequence, frame).unwrap();
                pushed_tx.send(()).unwrap();
            }
            input
        });

        let mut stereo = vec![0f32; FRAME_SAMPLES * 2];
        let mut silent = 0;
        pushed_rx.recv().unwrap();
        for i in 0..PACKETS - 2 {
            pushed_rx.recv().unwrap();
            mixer.read(&mut stereo);
            let _ = ahead_tx.send(());
            if i > 2 && peak(&stereo) < 0.05 {
                silent += 1;
            }
        }

        let input = network.join().unwrap();
        assert!(input.is_active(1));
        assert_eq!(silent, 0);
    }
}
