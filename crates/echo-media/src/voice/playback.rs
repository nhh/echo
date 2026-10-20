//! Der Weg vom Mix zum Lautsprecher, ohne Geraet:
//!
//! ```text
//! VoiceMixer + MusicMixer + CuePlayer (48 kHz stereo) -> Resampler -> Lautstaerke
//!   -> Pegel -> Kanaele des Geraets -> Geraetebytes
//! ```
//!
//! Der Geraete-Layer (WASAPI) ruft `render` aus seinem Wiedergabe-Thread,
//! sobald das Geraet Daten will.

use std::sync::Arc;

use super::cues::CuePlayer;
use super::mixer::VoiceMixer;
use super::music::MusicMixer;
use super::sources::AtomicF32;
use crate::dsp::{
    DeviceFormat, LinearResampler, SAMPLE_RATE, db_to_meter, encode_from_float, rms_db,
    stereo_to_channels,
};

/// So viele Geraeteframes werden auf einmal berechnet; groessere Anfragen
/// laufen in Stuecken durch, damit die Puffer fest bleiben.
const CHUNK_FRAMES: usize = 2048;

/// Der Mix ist stereo.
const MIX_CHANNELS: usize = 2;

/// Was die Oberflaeche an der Wiedergabe liest und stellt, ohne Lock.
#[derive(Debug)]
pub struct PlaybackControls {
    volume: AtomicF32,
    output_level: AtomicF32,
}

impl PlaybackControls {
    /// Gesamtlautstaerke, 0..1.
    pub fn set_volume(&self, volume: f32) {
        self.volume.set(volume.clamp(0.0, 1.0));
    }

    #[must_use]
    pub fn volume(&self) -> f32 {
        self.volume.get()
    }

    /// Pegel 0..1 fuer die Anzeige.
    #[must_use]
    pub fn output_level(&self) -> f32 {
        self.output_level.get()
    }
}

/// Gehoert dem Wiedergabe-Thread. Die Puffer entstehen beim Anlegen;
/// `render` allokiert nicht und nimmt keinen Lock.
#[derive(Debug)]
pub struct PlaybackPipeline {
    voice: VoiceMixer,
    music: MusicMixer,
    cues: CuePlayer,
    format: DeviceFormat,
    controls: Arc<PlaybackControls>,
    resampler: LinearResampler,
    stereo: Vec<f32>,
    resampled: Vec<f32>,
    channels: Vec<f32>,
}

impl PlaybackPipeline {
    /// `format` ist das Format des Wiedergabegeraets.
    #[must_use]
    pub fn new(
        voice: VoiceMixer,
        music: MusicMixer,
        cues: CuePlayer,
        format: DeviceFormat,
    ) -> Self {
        let resampler = LinearResampler::new(SAMPLE_RATE, format.sample_rate, MIX_CHANNELS);
        let source_frames = resampler.input_frames(CHUNK_FRAMES);
        Self {
            voice,
            music,
            cues,
            format,
            controls: Arc::new(PlaybackControls {
                volume: AtomicF32::new(1.0),
                output_level: AtomicF32::new(0.0),
            }),
            resampler,
            stereo: vec![0.0; source_frames * MIX_CHANNELS],
            resampled: vec![0.0; CHUNK_FRAMES * MIX_CHANNELS],
            channels: vec![0.0; CHUNK_FRAMES * format.channels.max(1)],
        }
    }

    #[must_use]
    pub fn controls(&self) -> Arc<PlaybackControls> {
        Arc::clone(&self.controls)
    }

    /// Fuellt `output` im Geraeteformat; liefert die geschriebenen Bytes.
    pub fn render(&mut self, output: &mut [u8]) -> usize {
        let block_align = self.format.block_align().max(1);
        let usable = output.len() / block_align * block_align;
        let mut written = 0;
        for chunk in output[..usable].chunks_mut(CHUNK_FRAMES * block_align) {
            written += self.render_chunk(chunk, chunk.len() / block_align);
        }
        written
    }

    fn render_chunk(&mut self, output: &mut [u8], frames: usize) -> usize {
        let source_frames = if self.resampler.is_identity() {
            frames
        } else {
            self.resampler.input_frames(frames)
        };
        let stereo = &mut self.stereo[..source_frames * MIX_CHANNELS];
        self.voice.read(stereo);
        self.music.add(stereo);
        self.cues.add(stereo);

        let resampled = &mut self.resampled[..frames * MIX_CHANNELS];
        let produced = self.resampler.process(stereo, resampled);
        resampled[produced * MIX_CHANNELS..].fill(0.0);

        let gain = self.controls.volume();
        for sample in resampled.iter_mut() {
            *sample *= gain;
        }
        self.controls
            .output_level
            .set(db_to_meter(rms_db(resampled)));

        let channels = self.format.channels;
        let values = stereo_to_channels(resampled, channels, &mut self.channels);
        encode_from_float(&self.channels[..values], self.format.sample, output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::SampleFormat;
    use crate::voice::codec::{FRAME_SAMPLES, Opus, StreamKind, tests::encoded_tone};
    use crate::voice::{Cue, CueTrigger, cue_player, music_mixer, voice_mixer};

    fn pipeline_with_cues(
        format: DeviceFormat,
    ) -> (crate::voice::VoiceInput, CueTrigger, PlaybackPipeline) {
        let (input, voice) = voice_mixer(Arc::new(Opus));
        let (_music_input, music) = music_mixer(Arc::new(Opus), None);
        let (trigger, cues) = cue_player();
        (
            input,
            trigger,
            PlaybackPipeline::new(voice, music, cues, format),
        )
    }

    fn pipeline(format: DeviceFormat) -> (crate::voice::VoiceInput, PlaybackPipeline) {
        let (input, _trigger, playback) = pipeline_with_cues(format);
        (input, playback)
    }

    #[test]
    fn plays_an_action_sound_next_to_the_voices() {
        let format = DeviceFormat {
            sample_rate: 48_000,
            channels: 2,
            sample: SampleFormat::F32,
        };
        let (_input, mut trigger, mut playback) = pipeline_with_cues(format);
        let controls = playback.controls();
        let mut bytes = vec![0u8; FRAME_SAMPLES * format.block_align()];

        playback.render(&mut bytes);
        assert!(controls.output_level().abs() < f32::EPSILON, "Stille");

        assert!(trigger.play(Cue::Join, std::time::Instant::now()));
        playback.render(&mut bytes);
        playback.render(&mut bytes);
        assert!(controls.output_level() > 0.2, "der Gong klingt");
    }

    fn feed_tone(input: &mut crate::voice::VoiceInput, frames: usize) {
        for (sequence, packet) in (0..).zip(encoded_tone(StreamKind::Voice, frames)) {
            input.push(1, sequence, &packet).unwrap();
        }
    }

    #[test]
    fn plays_voice_on_a_float_stereo_device() {
        let format = DeviceFormat {
            sample_rate: 48_000,
            channels: 2,
            sample: SampleFormat::F32,
        };
        let (mut input, mut playback) = pipeline(format);
        feed_tone(&mut input, 4);
        let controls = playback.controls();

        let mut bytes = vec![0u8; FRAME_SAMPLES * format.block_align()];
        assert_eq!(playback.render(&mut bytes), bytes.len());
        assert!(controls.output_level() > 0.3);

        controls.set_volume(0.0);
        assert!(controls.volume().abs() < f32::EPSILON);
        playback.render(&mut bytes);
        assert!(controls.output_level().abs() < f32::EPSILON);
        let mut floats = vec![1f32; FRAME_SAMPLES * 2];
        crate::dsp::decode_to_float(&bytes, SampleFormat::F32, &mut floats);
        assert!(floats.iter().all(|&s| s == 0.0));
    }

    #[test]
    fn resamples_to_a_surround_device_in_chunks() {
        let format = DeviceFormat {
            sample_rate: 44_100,
            channels: 6,
            sample: SampleFormat::I16,
        };
        let (mut input, mut playback) = pipeline(format);
        feed_tone(&mut input, 20);

        // Mehr als ein Stueck, und ein angebrochener Frame am Ende.
        let frames = CHUNK_FRAMES + 500;
        let mut bytes = vec![0u8; frames * format.block_align() + 3];
        assert_eq!(playback.render(&mut bytes), frames * format.block_align());

        let samples: Vec<i16> = bytes[..frames * 12]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&b| i16::from_le_bytes(b))
            .collect();
        let speakers = samples.as_chunks::<6>().0;
        let left_loud = speakers.iter().any(|f| f[0].abs() > 1000);
        let rear_silent = speakers.iter().all(|f| f[2..].iter().all(|&s| s == 0));
        assert!(left_loud && rear_silent);
        assert!(format!("{playback:?}").contains("PlaybackPipeline"));
    }
}
