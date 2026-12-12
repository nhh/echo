//! Der Weg vom Mikrofon zum Netz, ohne Geraet:
//!
//! ```text
//! Geraetebytes -> Float -> mono -> 48 kHz -> Verstaerkung -> 20-ms-Frames
//!   -> [Hochpass -> RNNoise -> Formung] -> Aktivierung -> Opus -> Host
//! ```
//!
//! Der Geraete-Layer (WASAPI) ruft `push_device` aus seinem
//! Aufnahme-Thread; Session, Push-to-Talk-Taste und Uhr erreicht die
//! Pipeline nur ueber `CaptureHost`.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use super::codec::{
    CodecError, FRAME_SAMPLES, FrameEncoder, MAX_PACKET_BYTES, StreamKind, VOICE_BITRATE,
    VoiceCodec,
};
use super::sources::AtomicF32;
use crate::dsp::{
    DEFAULT_ACTIVATION_DB, DeviceFormat, HighPass, Leveler, LinearResampler, NoiseSuppressor,
    SAMPLE_RATE, SOFT_CLIP_KNEE, SpeechActivity, SpeechWeight, TransmitMode, VoiceGate,
    db_to_meter, decode_to_float, rms_db, soft_clip, to_mono,
};

/// So viele Geraeteframes werden auf einmal gewandelt; groessere Bloecke
/// laufen in Stuecken durch, damit die Puffer fest bleiben.
const CHUNK_FRAMES: usize = 1024;

/// Abweichung von 1, ab der die Eingangsverstaerkung angewandt wird.
const UNITY_GAIN_TOLERANCE: f32 = 0.001;

/// Was die Pipeline von aussen braucht. Wird je 20-ms-Frame gefragt, auf
/// dem Aufnahme-Thread: nichts davon darf warten.
pub trait CaptureHost {
    /// Ist die Session verbunden? Ohne Verbindung wird nicht kodiert.
    fn is_connected(&self) -> bool;

    /// Ist die Push-to-Talk-Taste gedrueckt?
    fn push_to_talk(&self) -> bool;

    fn now(&self) -> Instant;

    /// Ein Opus-Paket an die Session; leer ist das Ende des Sprechens.
    fn send_voice(&mut self, opus: &[u8]);
}

/// Die Einstellungen, die die Aufnahme betreffen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CaptureSettings {
    pub transmit_mode: TransmitMode,
    pub activation_db: f32,
    pub input_gain: f32,
    pub noise_suppression: bool,
}

impl Default for CaptureSettings {
    fn default() -> Self {
        Self {
            transmit_mode: TransmitMode::default(),
            activation_db: DEFAULT_ACTIVATION_DB,
            input_gain: 1.0,
            noise_suppression: false,
        }
    }
}

/// Was die Oberflaeche von der Aufnahme liest und schaltet, ohne Lock.
#[derive(Debug)]
pub struct CaptureControls {
    input_level: AtomicF32,
    transmitting: AtomicBool,
    mic_muted: AtomicBool,
}

impl CaptureControls {
    /// Pegel 0..1 fuer die Anzeige.
    #[must_use]
    pub fn input_level(&self) -> f32 {
        self.input_level.get()
    }

    /// Gerade wird gesendet (Aktivierung offen, Taste gehalten).
    #[must_use]
    pub fn transmitting(&self) -> bool {
        self.transmitting.load(Ordering::Relaxed)
    }

    pub fn set_mic_muted(&self, muted: bool) {
        self.mic_muted.store(muted, Ordering::Relaxed);
    }

    #[must_use]
    pub fn mic_muted(&self) -> bool {
        self.mic_muted.load(Ordering::Relaxed)
    }
}

/// Was ein Aufruf veraendert hat, das die Oberflaeche sehen soll.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CaptureEvents {
    /// Senden hat angefangen oder aufgehoert.
    pub transmitting_changed: bool,
}

/// Gehoert dem Aufnahme-Thread. Puffer, Encoder und RNNoise werden beim
/// Anlegen allokiert; `push_device` und `push_mono` allokieren nicht.
#[derive(Debug)]
pub struct CapturePipeline {
    format: DeviceFormat,
    settings: CaptureSettings,
    controls: Arc<CaptureControls>,
    resampler: LinearResampler,
    device: Vec<f32>,
    mono: Vec<f32>,
    resampled: Vec<f32>,
    frame: [f32; FRAME_SAMPLES],
    fill: usize,
    gate: VoiceGate,
    activity: SpeechActivity,
    high_pass: HighPass,
    weight: SpeechWeight,
    leveler: Leveler,
    suppressor: NoiseSuppressor,
    encoder: Box<dyn FrameEncoder>,
    packet: [u8; MAX_PACKET_BYTES],
    /// Das zuletzt kodierte Paket: beim Einsatz geht es vorweg, weil die
    /// Aktivierung den Anlaut erst merkt, wenn er schon laeuft.
    pre_roll: [u8; MAX_PACKET_BYTES],
    pre_roll_len: usize,
    was_transmitting: bool,
}

impl CapturePipeline {
    /// `format` ist das Format des Aufnahmegeraets.
    pub fn new(
        codec: &dyn VoiceCodec,
        format: DeviceFormat,
        settings: CaptureSettings,
    ) -> Result<Self, CodecError> {
        let channels = format.channels.max(1);
        let resampler = LinearResampler::new(format.sample_rate, SAMPLE_RATE, 1);
        let output_frames = resampler.output_frames(CHUNK_FRAMES);
        let mut pipeline = Self {
            format,
            settings,
            controls: Arc::new(CaptureControls {
                input_level: AtomicF32::new(0.0),
                transmitting: AtomicBool::new(false),
                mic_muted: AtomicBool::new(false),
            }),
            resampler,
            device: vec![0.0; CHUNK_FRAMES * channels],
            mono: vec![0.0; CHUNK_FRAMES],
            resampled: vec![0.0; output_frames],
            frame: [0.0; FRAME_SAMPLES],
            fill: 0,
            gate: VoiceGate::default(),
            activity: SpeechActivity::default(),
            high_pass: HighPass::default(),
            weight: SpeechWeight::default(),
            leveler: Leveler::default(),
            suppressor: NoiseSuppressor::default(),
            encoder: codec.encoder(StreamKind::Voice, VOICE_BITRATE)?,
            packet: [0; MAX_PACKET_BYTES],
            pre_roll: [0; MAX_PACKET_BYTES],
            pre_roll_len: 0,
            was_transmitting: false,
        };
        pipeline.apply(settings);
        Ok(pipeline)
    }

    #[must_use]
    pub fn controls(&self) -> Arc<CaptureControls> {
        Arc::clone(&self.controls)
    }

    /// Uebernimmt Einstellungen; allokiert nicht.
    pub fn apply(&mut self, settings: CaptureSettings) {
        self.settings = settings;
        self.gate.mode = settings.transmit_mode;
        self.gate.threshold_db = settings.activation_db;
        self.activity.open_db = settings.activation_db;
    }

    /// Ein Block vom Geraet in dessen Format.
    pub fn push_device(
        &mut self,
        bytes: &[u8],
        host: &mut dyn CaptureHost,
    ) -> Result<CaptureEvents, CodecError> {
        let chunk_bytes = CHUNK_FRAMES * self.format.block_align().max(1);
        let mut events = CaptureEvents::default();
        for chunk in bytes.chunks(chunk_bytes) {
            let frames = self.convert(chunk);
            // Ausleihen, weil `push_mono` die ganze Pipeline braucht; ein
            // leerer Vec allokiert nicht.
            let block = std::mem::take(&mut self.resampled);
            let result = self.push_mono(&block[..frames], host);
            self.resampled = block;
            events.transmitting_changed |= result?.transmitting_changed;
        }
        Ok(events)
    }

    /// Ein Block schon in 48 kHz mono (-1..1); sammelt 960 Samples und
    /// behandelt je vollen Frame.
    pub fn push_mono(
        &mut self,
        mono: &[f32],
        host: &mut dyn CaptureHost,
    ) -> Result<CaptureEvents, CodecError> {
        let mut events = CaptureEvents::default();
        let mut rest = mono;
        while !rest.is_empty() {
            let take = (FRAME_SAMPLES - self.fill).min(rest.len());
            self.frame[self.fill..self.fill + take].copy_from_slice(&rest[..take]);
            self.fill += take;
            rest = &rest[take..];
            if self.fill == FRAME_SAMPLES {
                self.fill = 0;
                let changed = self.handle_frame(host).inspect_err(|_| {
                    self.controls.transmitting.store(false, Ordering::Relaxed);
                })?;
                events.transmitting_changed |= changed;
            }
        }
        Ok(events)
    }

    /// Geraetebytes -> 48 kHz mono in `self.resampled`, mit Verstaerkung.
    /// Liefert die Zahl der Frames.
    fn convert(&mut self, chunk: &[u8]) -> usize {
        let samples = decode_to_float(chunk, self.format.sample, &mut self.device);
        let frames = to_mono(
            &self.device[..samples],
            self.format.channels,
            &mut self.mono,
        );
        let frames = self
            .resampler
            .process(&self.mono[..frames], &mut self.resampled);
        let gain = self.settings.input_gain;
        if (gain - 1.0).abs() > UNITY_GAIN_TOLERANCE {
            for sample in &mut self.resampled[..frames] {
                *sample = (*sample * gain).clamp(-1.0, 1.0);
            }
        }
        frames
    }

    /// Ein 20-ms-Frame: formen, entscheiden, kodieren, senden. Mit
    /// Rauschunterdrueckung laeuft die Kette aus der iOS-App und die
    /// Aktivierung nach Sprachwahrscheinlichkeit, sonst der reine Pegel.
    /// Kodiert wird jeder Frame, solange verbunden ist, auch in Pausen:
    /// sonst beginnt der Encoder nach einer Pause mit dem Zustand von vor
    /// Sekunden, und ein lauter Einsatz kratzt. True, wenn sich das Senden
    /// geaendert hat.
    fn handle_frame(&mut self, host: &mut dyn CaptureHost) -> Result<bool, CodecError> {
        let (db, probability) = self.shape();
        let open = self.decide(db, probability, host);
        let connected = host.is_connected();
        let transmit = !self.controls.mic_muted() && connected && open;
        self.controls
            .transmitting
            .store(transmit, Ordering::Relaxed);
        let changed = transmit != self.was_transmitting;

        if !connected {
            self.was_transmitting = false;
            self.pre_roll_len = 0;
            return Ok(changed);
        }

        for sample in &mut self.frame {
            *sample = sample.clamp(-1.0, 1.0);
        }
        let len = self.encoder.encode(&self.frame, &mut self.packet)?;
        self.send(transmit, len, host);
        self.pre_roll[..len].copy_from_slice(&self.packet[..len]);
        self.pre_roll_len = len;
        self.was_transmitting = transmit;
        Ok(changed)
    }

    /// Formt den Frame und liefert Pegel (vor der Formung, nach dem
    /// Entrauschen) und Sprachwahrscheinlichkeit.
    fn shape(&mut self) -> (f32, f32) {
        let suppress = self.settings.noise_suppression;
        let mut probability = 1.0;
        if suppress {
            self.high_pass.apply(&mut self.frame);
            probability = self.suppressor.process(&mut self.frame);
        }

        let db = rms_db(&self.frame);
        self.controls.input_level.set(db_to_meter(db));
        if suppress {
            self.weight.apply(&mut self.frame, probability);
            self.leveler.apply(&mut self.frame);
            soft_clip(&mut self.frame, SOFT_CLIP_KNEE);
        }
        (db, probability)
    }

    fn decide(&mut self, db: f32, probability: f32, host: &dyn CaptureHost) -> bool {
        if self.settings.noise_suppression
            && self.settings.transmit_mode == TransmitMode::VoiceActivation
        {
            self.activity.update(db, probability)
        } else {
            self.gate
                .should_transmit(db, host.push_to_talk(), host.now())
        }
    }

    fn send(&self, transmit: bool, len: usize, host: &mut dyn CaptureHost) {
        if transmit {
            if !self.was_transmitting && self.pre_roll_len > 0 {
                host.send_voice(&self.pre_roll[..self.pre_roll_len]);
            }
            host.send_voice(&self.packet[..len]);
        } else if self.was_transmitting {
            // Ende des Sprechens: leerer Frame, die Gegenseite schliesst den
            // Decoder.
            host.send_voice(&[]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::{SampleFormat, sine};
    use crate::voice::codec::Opus;

    /// Ein Host zum Mitschreiben.
    struct Recorder {
        connected: bool,
        key: bool,
        start: Instant,
        frames: u64,
        sent: Vec<Vec<u8>>,
    }

    impl Recorder {
        fn new() -> Self {
            Self {
                connected: true,
                key: false,
                start: Instant::now(),
                frames: 0,
                sent: Vec::new(),
            }
        }

        /// Ende-Marken zaehlen als "E", Pakete als "P".
        fn log(&self) -> String {
            self.sent
                .iter()
                .map(|p| if p.is_empty() { 'E' } else { 'P' })
                .collect()
        }
    }

    impl CaptureHost for Recorder {
        fn is_connected(&self) -> bool {
            self.connected
        }

        fn push_to_talk(&self) -> bool {
            self.key
        }

        fn now(&self) -> Instant {
            self.start + std::time::Duration::from_millis(self.frames * 20)
        }

        fn send_voice(&mut self, opus: &[u8]) {
            self.sent.push(opus.to_vec());
        }
    }

    fn mono_48k() -> DeviceFormat {
        DeviceFormat {
            sample_rate: 48_000,
            channels: 1,
            sample: SampleFormat::F32,
        }
    }

    fn pipeline(settings: CaptureSettings) -> CapturePipeline {
        CapturePipeline::new(&Opus, mono_48k(), settings).unwrap()
    }

    fn feed(
        pipeline: &mut CapturePipeline,
        host: &mut Recorder,
        amplitude: f32,
        frames: usize,
    ) -> bool {
        let mut changed = false;
        for f in 0..frames {
            let samples = sine(440.0, amplitude, f);
            changed |= pipeline
                .push_mono(&samples, host)
                .unwrap()
                .transmitting_changed;
            host.frames += 1;
        }
        changed
    }

    #[test]
    fn speech_sends_with_pre_roll_and_ends_with_an_empty_frame() {
        let mut capture = pipeline(CaptureSettings::default());
        let mut host = Recorder::new();
        let controls = capture.controls();

        assert!(
            !feed(&mut capture, &mut host, 0.0, 3),
            "Stille sendet nicht"
        );
        assert_eq!(host.sent, [] as [std::vec::Vec<u8>; 0]);

        assert!(feed(&mut capture, &mut host, 0.3, 2));
        assert!(controls.transmitting());
        assert!(controls.input_level() > 0.5);
        assert_eq!(host.log(), "PPP", "Vorlauf, dann zwei Frames");

        // 400 ms Nachlauf, dann das Ende.
        feed(&mut capture, &mut host, 0.0, 25);
        assert!(!controls.transmitting());
        assert!(host.log().ends_with("PE"));
        assert_eq!(host.log().matches('E').count(), 1);
    }

    #[test]
    fn a_muted_or_disconnected_microphone_sends_nothing() {
        let mut capture = pipeline(CaptureSettings::default());
        let mut host = Recorder::new();
        capture.controls().set_mic_muted(true);
        assert!(capture.controls().mic_muted());
        feed(&mut capture, &mut host, 0.3, 5);
        assert_eq!(host.sent, [] as [std::vec::Vec<u8>; 0]);

        capture.controls().set_mic_muted(false);
        host.connected = false;
        feed(&mut capture, &mut host, 0.3, 5);
        assert_eq!(host.sent, [] as [std::vec::Vec<u8>; 0]);

        host.connected = true;
        feed(&mut capture, &mut host, 0.3, 1);
        assert_eq!(host.log(), "P", "ohne Verbindung gibt es keinen Vorlauf");
    }

    #[test]
    fn push_to_talk_follows_the_key() {
        let mut capture = pipeline(CaptureSettings {
            transmit_mode: TransmitMode::PushToTalk,
            ..CaptureSettings::default()
        });
        let mut host = Recorder::new();
        feed(&mut capture, &mut host, 0.3, 3);
        assert_eq!(host.sent, [] as [std::vec::Vec<u8>; 0]);

        host.key = true;
        feed(&mut capture, &mut host, 0.0, 2);
        host.key = false;
        feed(&mut capture, &mut host, 0.0, 10);
        assert_eq!(host.log().matches('E').count(), 1);
        assert!(host.log().starts_with("PP"));
    }

    #[test]
    fn noise_suppression_keeps_noise_off_the_line() {
        let mut capture = pipeline(CaptureSettings {
            noise_suppression: true,
            ..CaptureSettings::default()
        });
        let mut host = Recorder::new();
        let mut state = 7u32;
        for _ in 0..50 {
            #[allow(clippy::cast_precision_loss)]
            let noise: Vec<f32> = (0..FRAME_SAMPLES)
                .map(|_| {
                    state ^= state << 13;
                    state ^= state >> 17;
                    state ^= state << 5;
                    (state as f32 / u32::MAX as f32 * 2.0 - 1.0) * 0.03
                })
                .collect();
            capture.push_mono(&noise, &mut host).unwrap();
            host.frames += 1;
        }
        assert!(
            host.sent.len() < 10,
            "Rauschen ging als Sprache durch: {}",
            host.sent.len()
        );
    }

    #[test]
    fn device_blocks_are_converted_resampled_and_framed() {
        let format = DeviceFormat {
            sample_rate: 44_100,
            channels: 2,
            sample: SampleFormat::I16,
        };
        let mut capture = CapturePipeline::new(
            &Opus,
            format,
            CaptureSettings {
                transmit_mode: TransmitMode::Continuous,
                input_gain: 2.0,
                ..CaptureSettings::default()
            },
        )
        .unwrap();
        let mut host = Recorder::new();
        // 100 ms Stereo bei 44,1 kHz in einem Block, groesser als ein Stueck.
        let bytes: Vec<u8> = (0..4410u16)
            .flat_map(|i| {
                let v = (f32::from(i) * 0.06).sin() * 8000.0;
                #[allow(clippy::cast_possible_truncation)]
                let v = v as i16;
                [v.to_le_bytes(), v.to_le_bytes()].concat()
            })
            .collect();
        let events = capture.push_device(&bytes, &mut host).unwrap();
        assert!(events.transmitting_changed);
        assert!(
            (4..=5).contains(&host.sent.len()),
            "{} Frames",
            host.sent.len()
        );

        capture.apply(CaptureSettings::default());
        assert!(format!("{capture:?}").contains("CapturePipeline"));
    }
}
