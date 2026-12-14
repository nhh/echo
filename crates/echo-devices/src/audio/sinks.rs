//! Wohin die Bytes eines Stroms gehen und woher sie kommen. Die Stroeme
//! kennen nur diese Traits; `echo-media` haengt sich mit `VoiceCapture` und
//! `PlaybackPipeline` daran.

use std::fmt;

use echo_media::voice::{CaptureHost, CapturePipeline, PlaybackPipeline};

use crate::DeviceError;

/// Nimmt die Bytes der Aufnahme im Geraeteformat. Laeuft auf dem
/// Aufnahme-Thread: nicht allokieren, nicht warten.
pub trait CaptureSink: Send {
    fn push(&mut self, bytes: &[u8]) -> Result<(), DeviceError>;
}

/// Fuellt den Puffer der Wiedergabe im Geraeteformat und liefert die
/// geschriebenen Bytes; was fehlt, spielt als Stille. Laeuft auf dem
/// Wiedergabe-Thread: nicht allokieren, nicht warten.
pub trait RenderSource: Send {
    fn render(&mut self, output: &mut [u8]) -> usize;
}

impl RenderSource for PlaybackPipeline {
    fn render(&mut self, output: &mut [u8]) -> usize {
        PlaybackPipeline::render(self, output)
    }
}

/// Die Sprachaufnahme am Mikrofon: Geraetebytes in die `CapturePipeline`,
/// Pakete an den `CaptureHost`.
pub struct VoiceCapture<H> {
    pipeline: CapturePipeline,
    host: H,
    changed: Option<Box<dyn FnMut() + Send>>,
}

impl<H: CaptureHost + Send> VoiceCapture<H> {
    #[must_use]
    pub fn new(pipeline: CapturePipeline, host: H) -> Self {
        Self {
            pipeline,
            host,
            changed: None,
        }
    }

    /// Wird gerufen, wenn das Senden anfaengt oder aufhoert; der Client weckt
    /// damit seine Frame-Schleife.
    #[must_use]
    pub fn on_change(mut self, changed: impl FnMut() + Send + 'static) -> Self {
        self.changed = Some(Box::new(changed));
        self
    }

    #[must_use]
    pub fn host(&self) -> &H {
        &self.host
    }
}

impl<H: CaptureHost + Send> CaptureSink for VoiceCapture<H> {
    fn push(&mut self, bytes: &[u8]) -> Result<(), DeviceError> {
        let events = self
            .pipeline
            .push_device(bytes, &mut self.host)
            .map_err(|e| DeviceError::os(crate::OsContext::Capture, e))?;
        if events.transmitting_changed
            && let Some(changed) = self.changed.as_mut()
        {
            changed();
        }
        Ok(())
    }
}

impl<H> fmt::Debug for VoiceCapture<H> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VoiceCapture")
            .field("pipeline", &self.pipeline)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Instant;

    use echo_media::dsp::{DeviceFormat, SampleFormat, TransmitMode};
    use echo_media::voice::{
        CaptureSettings, Opus, PlaybackPipeline, cue_player, music_mixer, voice_mixer,
    };

    use super::*;

    struct Host {
        sent: usize,
        start: Instant,
    }

    impl CaptureHost for Host {
        fn is_connected(&self) -> bool {
            true
        }

        fn push_to_talk(&self) -> bool {
            false
        }

        fn now(&self) -> Instant {
            self.start
        }

        fn send_voice(&mut self, _opus: &[u8]) {
            self.sent += 1;
        }
    }

    const FORMAT: DeviceFormat = DeviceFormat {
        sample_rate: 48_000,
        channels: 2,
        sample: SampleFormat::F32,
    };

    #[test]
    fn device_bytes_reach_the_session_and_wake_the_ui() {
        let settings = CaptureSettings {
            transmit_mode: TransmitMode::Continuous,
            ..CaptureSettings::default()
        };
        let pipeline = CapturePipeline::new(&Opus, FORMAT, settings).unwrap();
        let wakes = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&wakes);
        let mut capture = VoiceCapture::new(
            pipeline,
            Host {
                sent: 0,
                start: Instant::now(),
            },
        )
        .on_change(move || {
            counter.fetch_add(1, Ordering::Relaxed);
        });

        // 40 ms Stereo-Float mit einem Ton.
        let bytes: Vec<u8> = (0..1920u16)
            .flat_map(|i| {
                let v = (f32::from(i) * 0.05).sin() * 0.3;
                [v.to_le_bytes(), v.to_le_bytes()].concat()
            })
            .collect();
        capture.push(&bytes).unwrap();
        assert_eq!(capture.host().sent, 2);
        assert_eq!(wakes.load(Ordering::Relaxed), 1);
        assert!(format!("{capture:?}").contains("VoiceCapture"));
    }

    #[test]
    fn the_playback_pipeline_is_a_render_source() {
        let (_input, voice) = voice_mixer(Arc::new(Opus));
        let (_music_input, music) = music_mixer(Arc::new(Opus), None);
        let (_trigger, cues) = cue_player();
        let mut source: Box<dyn RenderSource> =
            Box::new(PlaybackPipeline::new(voice, music, cues, FORMAT));
        let mut out = vec![0u8; 960 * 8];
        assert_eq!(source.render(&mut out), out.len());
    }
}
