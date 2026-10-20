//! Verteilt empfangene Sprachframes: Sprache an Mixer und Sprechanzeige,
//! Musik an den Musik-Mixer. Laeuft auf dem Netz-Thread.

use std::sync::Arc;
use std::time::Instant;

use echo_protocol::{FrameKind, VoiceFrame};

use super::codec::CodecError;
use super::mixer::VoiceInput;
use super::music::MusicInput;
use super::talking::TalkingTracker;

/// Die Netz-Seite der Wiedergabe als Ganzes.
#[derive(Debug)]
pub struct VoiceReceiver {
    voice: VoiceInput,
    music: MusicInput,
    talking: Arc<TalkingTracker>,
    speaker_muted: bool,
}

impl VoiceReceiver {
    #[must_use]
    pub fn new(voice: VoiceInput, music: MusicInput, talking: Arc<TalkingTracker>) -> Self {
        Self {
            voice,
            music,
            talking,
            speaker_muted: false,
        }
    }

    /// Ein Frame vom Server. True, wenn sich die Sprechanzeige geaendert
    /// hat (die Oberflaeche soll neu zeichnen). Bei stummem Lautsprecher
    /// leuchtet die Anzeige weiter, gespielt wird nichts.
    pub fn receive(&mut self, frame: &VoiceFrame<'_>, now: Instant) -> Result<bool, CodecError> {
        match frame.kind {
            FrameKind::Voice if frame.is_end() => {
                let changed = self.talking.end(frame.sender);
                self.voice.end(frame.sender, frame.sequence);
                Ok(changed)
            }
            FrameKind::Voice => {
                let changed = self.talking.mark(frame.sender, now);
                if !self.speaker_muted {
                    self.voice.push(frame.sender, frame.sequence, frame.opus)?;
                }
                Ok(changed)
            }
            FrameKind::Music => {
                if !self.speaker_muted && !frame.is_end() {
                    self.music.push(
                        frame.sender,
                        frame.sequence,
                        frame.opus,
                        frame.timestamp_ms,
                    )?;
                }
                Ok(false)
            }
        }
    }

    pub fn set_speaker_muted(&mut self, muted: bool) {
        self.speaker_muted = muted;
    }

    /// Ein Sitzungswechsel: die Musik des alten Servers und die
    /// Sprechanzeige fallen weg. True, wenn sich die Anzeige geaendert hat.
    pub fn reset(&mut self) -> bool {
        self.music.clear();
        self.talking.clear()
    }

    pub fn voice(&mut self) -> &mut VoiceInput {
        &mut self.voice
    }

    pub fn music(&mut self) -> &mut MusicInput {
        &mut self.music
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voice::codec::{Opus, StreamKind, tests::encoded_tone};
    use crate::voice::{music_mixer, voice_mixer};

    fn frame(kind: FrameKind, sequence: u16, opus: &[u8]) -> VoiceFrame<'_> {
        VoiceFrame {
            kind,
            sender: 3,
            sequence,
            timestamp_ms: 0,
            opus,
        }
    }

    #[test]
    fn routes_voice_music_and_the_end_marker() {
        let (voice, _voice_mixer) = voice_mixer(Arc::new(Opus));
        let (music, _music_mixer) = music_mixer(Arc::new(Opus), None);
        let talking = Arc::new(TalkingTracker::default());
        let mut receiver = VoiceReceiver::new(voice, music, Arc::clone(&talking));
        let now = Instant::now();
        let voice_packet = &encoded_tone(StreamKind::Voice, 1)[0];
        let music_packet = &encoded_tone(StreamKind::Music, 1)[0];

        assert!(
            receiver
                .receive(&frame(FrameKind::Voice, 0, voice_packet), now)
                .unwrap()
        );
        assert!(
            !receiver
                .receive(&frame(FrameKind::Voice, 1, voice_packet), now)
                .unwrap()
        );
        assert!(talking.is_talking(3, now));
        assert!(receiver.voice().is_active(3));

        assert!(
            !receiver
                .receive(&frame(FrameKind::Music, 0, music_packet), now)
                .unwrap()
        );
        assert!(receiver.music().active());

        assert!(
            receiver
                .receive(&frame(FrameKind::Voice, 2, &[]), now)
                .unwrap()
        );
        assert!(!talking.is_talking(3, now));

        assert!(!receiver.reset(), "niemand spricht mehr");
        assert!(!receiver.music().active());
    }

    #[test]
    fn a_muted_speaker_still_shows_who_talks() {
        let (voice, _voice_mixer) = voice_mixer(Arc::new(Opus));
        let (music, _music_mixer) = music_mixer(Arc::new(Opus), None);
        let talking = Arc::new(TalkingTracker::default());
        let mut receiver = VoiceReceiver::new(voice, music, Arc::clone(&talking));
        receiver.set_speaker_muted(true);
        let now = Instant::now();

        assert!(
            receiver
                .receive(&frame(FrameKind::Voice, 0, b"x"), now)
                .unwrap()
        );
        assert!(
            !receiver
                .receive(&frame(FrameKind::Music, 0, b"x"), now)
                .unwrap()
        );
        assert!(!receiver.voice().is_active(3));
        assert!(!receiver.music().active());
        assert!(receiver.reset());
    }
}
