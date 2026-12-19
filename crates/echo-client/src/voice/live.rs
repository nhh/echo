//! Der echte Ton (wie `AudioEngine.cs`): Mikrofon -> `CapturePipeline` ->
//! Session, Session -> `VoiceReceiver` -> Mixer -> Lautsprecher. Die
//! Pipelines und Stroeme bringen echo-media und echo-devices mit; hier
//! werden sie verdrahtet, bei Geraetewechseln neu geoeffnet und ihre
//! Fehler gesammelt.
//!
//! Faden fuer Faden: Der Aufnahme-Thread ruft die Pipeline und ueber
//! [`SessionHost`] `Session::send_voice`; der Netz-Thread gibt empfangene
//! Frames an den Empfaenger (ein kurzer Lock, nie auf dem Audio-Thread);
//! der Wiedergabe-Thread liest nur die Mixer. Alles andere laeuft auf dem
//! UI-Thread in `apply` und `poll`.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Instant;

use echo_core::{ConnectionState, ReceivedVoice, Session, VoiceSender};
use echo_devices::audio::{
    AudioDevice, CaptureStream, DeviceWatcher, Direction, RenderStream, VoiceCapture, list_devices,
    should_reopen,
};
use echo_devices::hotkey::{Edge, HotkeyPoller, SystemKeys};
use echo_devices::{DeviceError, OsContext};
use echo_media::voice::{
    CaptureControls, CaptureHost, CapturePipeline, CaptureSettings, Cue, CueTrigger, Opus,
    PictureClock, PlaybackControls, PlaybackPipeline, TalkingTracker, VoiceReceiver, cue_player,
    music_mixer, voice_mixer,
};
use echo_protocol::VoiceFrame;
use parking_lot::Mutex;
use rust_i18n::t;

use super::{Voice, WakeCell};
use crate::cinema::CinemaAudioOut;
use crate::settings::{Settings, Transmit};

/// Was die Aufnahme-Pipeline von der Session braucht. Laeuft auf dem
/// Aufnahme-Thread.
struct SessionHost {
    session: Session,
    /// Lockfrei ins Netz (echo-257); `session` nur fuer den Zustand.
    voice: VoiceSender,
    push_to_talk: Arc<AtomicBool>,
}

impl CaptureHost for SessionHost {
    fn is_connected(&self) -> bool {
        self.session.state() == ConnectionState::Connected
    }

    fn push_to_talk(&self) -> bool {
        self.push_to_talk.load(Ordering::Relaxed)
    }

    fn now(&self) -> Instant {
        Instant::now()
    }

    fn send_voice(&mut self, opus: &[u8]) {
        self.voice.send(opus);
    }
}

/// Was eine Aenderung der Einstellungen neu oeffnen muss.
#[derive(Debug, Clone, PartialEq)]
struct CaptureWish {
    device: Option<String>,
    settings: CaptureSettings,
}

impl CaptureWish {
    fn of(settings: &Settings) -> Self {
        Self {
            device: settings.input_device_id.clone(),
            settings: CaptureSettings {
                transmit_mode: settings.transmit_mode.into(),
                activation_db: settings.voice_activation_db,
                input_gain: settings.input_gain,
                noise_suppression: settings.noise_suppression,
            },
        }
    }
}

/// Das gewaehlte Wiedergabegeraet; `None` ist das Standardgeraet.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RenderWish {
    device: Option<String>,
}

/// Fehler aus Geraete-Threads. Sie kommen selten (der Strom meldet jeden
/// Text nur einmal hintereinander); dass das Senden in den Kanal dabei
/// allokieren kann, nimmt der Fehlerfall in Kauf.
type Errors = mpsc::Sender<String>;

pub struct LiveVoice {
    session: Session,
    wake: Arc<WakeCell>,
    talking: Arc<TalkingTracker>,
    receiver: Arc<Mutex<Option<VoiceReceiver>>>,
    push_to_talk: Arc<AtomicBool>,
    devices_changed: Arc<AtomicBool>,
    errors: Errors,
    error_inbox: mpsc::Receiver<String>,
    pending: VecDeque<String>,
    capture: Option<CaptureStream>,
    capture_controls: Option<Arc<CaptureControls>>,
    capture_wish: Option<CaptureWish>,
    render: Option<RenderStream>,
    playback_controls: Option<Arc<PlaybackControls>>,
    /// Fuer welches Geraet die Wiedergabe zuletzt geoeffnet wurde;
    /// `None`, solange noch nie.
    render_wish: Option<RenderWish>,
    cues: Option<CueTrigger>,
    hotkey: Option<(u16, HotkeyPoller)>,
    watcher: Option<DeviceWatcher>,
    picture_clock: Option<Arc<dyn PictureClock>>,
    voice_volumes: HashMap<u16, f32>,
    music_volumes: Arc<Mutex<HashMap<u16, f32>>>,
    settings: Settings,
}

impl std::fmt::Debug for LiveVoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveVoice")
            .field("capture", &self.capture.as_ref().map(CaptureStream::device))
            .field("render", &self.render.as_ref().map(RenderStream::device))
            .finish_non_exhaustive()
    }
}

impl LiveVoice {
    /// Haengt sich an die Session; Geraete oeffnet erst `apply`.
    #[must_use]
    pub fn new(session: Session, wake: Arc<WakeCell>) -> Self {
        let (errors, error_inbox) = mpsc::channel();
        let talking = Arc::new(TalkingTracker::default());
        let receiver: Arc<Mutex<Option<VoiceReceiver>>> = Arc::new(Mutex::new(None));
        let on_voice = {
            let receiver = Arc::clone(&receiver);
            let wake = Arc::clone(&wake);
            let errors = errors.clone();
            move |voice: ReceivedVoice| {
                receive(&receiver, &voice, &wake, &errors);
            }
        };
        session.on_voice(on_voice);
        let devices_changed = Arc::new(AtomicBool::new(false));
        let watcher = {
            let changed = Arc::clone(&devices_changed);
            let wake = Arc::clone(&wake);
            DeviceWatcher::start(move |_| {
                changed.store(true, Ordering::Release);
                wake.wake();
            })
        };
        let mut voice = Self {
            session,
            wake,
            talking,
            receiver,
            push_to_talk: Arc::new(AtomicBool::new(false)),
            devices_changed,
            errors,
            error_inbox,
            pending: VecDeque::new(),
            capture: None,
            capture_controls: None,
            capture_wish: None,
            render: None,
            playback_controls: None,
            render_wish: None,
            cues: None,
            hotkey: None,
            watcher: None,
            picture_clock: None,
            voice_volumes: HashMap::new(),
            music_volumes: Arc::new(Mutex::new(HashMap::new())),
            settings: Settings::default(),
        };
        match watcher {
            Ok(w) => voice.watcher = Some(w),
            // Ohne Wachposten bleiben Geraete stehen, bis man sie neu waehlt.
            Err(e) => voice.report(&t!("voice_live.device_change"), &e),
        }
        voice
    }

    /// Verbindet eine Bild-Uhr (Kino) mit dem Musik-Mixer, damit Filmton
    /// lippensynchron zum angezeigten Bild spielt.
    #[must_use]
    pub fn with_picture_clock(mut self, clock: Arc<dyn PictureClock>) -> Self {
        self.picture_clock = Some(clock);
        self
    }

    /// Griff auf den synchronisierten Musik-Mixer fuer das gemeinsame Kino
    /// (Host-Mithoeren und persoenliche Lautstaerke).
    #[must_use]
    pub fn cinema_audio(&self) -> Arc<dyn CinemaAudioOut> {
        Arc::new(VoiceCinemaAudio {
            receiver: Arc::clone(&self.receiver),
            volumes: Arc::clone(&self.music_volumes),
        })
    }

    fn report(&mut self, context: &str, error: &DeviceError) {
        self.pending.push_back(
            t!(
                "voice_live.error",
                context = context,
                error = crate::texts::device_error(error)
            )
            .into_owned(),
        );
    }

    fn start_capture(&mut self, wish: CaptureWish) {
        self.capture = None;
        self.capture_controls = None;
        let slot: Arc<Mutex<Option<Arc<CaptureControls>>>> = Arc::new(Mutex::new(None));
        let make_sink = {
            let slot = Arc::clone(&slot);
            let host = SessionHost {
                session: self.session.clone(),
                voice: self.session.voice_sender(),
                push_to_talk: Arc::clone(&self.push_to_talk),
            };
            let wake = Arc::clone(&self.wake);
            let settings = wish.settings;
            move |format| {
                let pipeline = CapturePipeline::new(&Opus, format, settings)
                    .map_err(|e| DeviceError::os(OsContext::Codec, e))?;
                *slot.lock() = Some(pipeline.controls());
                Ok(VoiceCapture::new(pipeline, host).on_change(move || wake.wake()))
            }
        };
        let errors = self.errors.clone();
        let wake = Arc::clone(&self.wake);
        let on_error = move |e: DeviceError| {
            let _ = errors.send(
                t!(
                    "voice_live.error",
                    context = t!("voice_live.capture"),
                    error = crate::texts::device_error(&e)
                )
                .into_owned(),
            );
            wake.wake();
        };
        match CaptureStream::start(wish.device.as_deref(), make_sink, on_error) {
            Ok(stream) => {
                self.capture = Some(stream);
                self.capture_controls = slot.lock().take();
            }
            Err(e) => self.report(&t!("voice_live.capture"), &e),
        }
        self.capture_wish = Some(wish);
    }

    fn start_render(&mut self, device: Option<String>) {
        self.render = None;
        self.playback_controls = None;
        let (mut voice_in, voice_mix) = voice_mixer(Arc::new(Opus));
        for (&sender, &volume) in &self.voice_volumes {
            voice_in.set_volume(sender, volume);
        }
        let (mut music_in, music_mix) = music_mixer(Arc::new(Opus), self.picture_clock.clone());
        for (&sender, &volume) in self.music_volumes.lock().iter() {
            music_in.set_volume(sender, volume);
        }
        let (trigger, player) = cue_player();
        let mut receiver = VoiceReceiver::new(voice_in, music_in, Arc::clone(&self.talking));
        receiver.set_speaker_muted(self.settings.speaker_muted);
        *self.receiver.lock() = Some(receiver);
        self.cues = Some(trigger);
        let slot: Arc<Mutex<Option<Arc<PlaybackControls>>>> = Arc::new(Mutex::new(None));
        let make_source = {
            let slot = Arc::clone(&slot);
            move |format| {
                let pipeline = PlaybackPipeline::new(voice_mix, music_mix, player, format);
                *slot.lock() = Some(pipeline.controls());
                Ok(pipeline)
            }
        };
        let errors = self.errors.clone();
        let wake = Arc::clone(&self.wake);
        let on_error = move |e: DeviceError| {
            let _ = errors.send(
                t!(
                    "voice_live.error",
                    context = t!("voice_live.playback"),
                    error = crate::texts::device_error(&e)
                )
                .into_owned(),
            );
            wake.wake();
        };
        match RenderStream::start(device.as_deref(), make_source, on_error) {
            Ok(stream) => {
                self.render = Some(stream);
                self.playback_controls = slot.lock().take();
            }
            Err(e) => self.report(&t!("voice_live.playback"), &e),
        }
        self.render_wish = Some(RenderWish { device });
    }

    /// Die Push-to-Talk-Taste wird nur abgefragt, solange der Modus gilt.
    fn follow_hotkey(&mut self) {
        let wanted = (self.settings.transmit_mode == Transmit::PushToTalk)
            .then_some(self.settings.push_to_talk_key);
        if self.hotkey.as_ref().map(|(key, _)| *key) == wanted {
            return;
        }
        self.hotkey = None;
        self.push_to_talk.store(false, Ordering::Relaxed);
        let Some(key) = wanted else {
            return;
        };
        let down = Arc::clone(&self.push_to_talk);
        let wake = Arc::clone(&self.wake);
        let on_edge = move |edge: Edge| {
            down.store(edge == Edge::Pressed, Ordering::Relaxed);
            wake.wake();
        };
        match HotkeyPoller::start(key, SystemKeys, on_edge) {
            Ok(poller) => self.hotkey = Some((key, poller)),
            Err(e) => self.report(&t!("voice_live.push_to_talk"), &e),
        }
    }

    /// Nach einem Geraetewechsel: neu oeffnen, wenn die Wahl jetzt auf ein
    /// anderes Geraet faellt oder der Strom stehen geblieben ist.
    fn reopen_changed_devices(&mut self) {
        let capture_running = self
            .capture
            .as_ref()
            .filter(|s| s.is_running())
            .map(|s| s.device().id.clone());
        if let Ok(devices) = list_devices(Direction::Capture)
            && should_reopen(
                &devices,
                self.settings.input_device_id.as_deref(),
                capture_running.as_deref(),
            )
        {
            self.start_capture(CaptureWish::of(&self.settings));
        }
        let render_running = self
            .render
            .as_ref()
            .filter(|s| s.is_running())
            .map(|s| s.device().id.clone());
        if let Ok(devices) = list_devices(Direction::Render)
            && should_reopen(
                &devices,
                self.settings.output_device_id.as_deref(),
                render_running.as_deref(),
            )
        {
            self.start_render(self.settings.output_device_id.clone());
        }
    }
}

/// Ein Frame vom Netz an den Empfaenger. Laeuft auf dem Netz-Thread.
fn receive(
    receiver: &Mutex<Option<VoiceReceiver>>,
    voice: &ReceivedVoice,
    wake: &WakeCell,
    errors: &Errors,
) {
    let frame = VoiceFrame {
        kind: voice.kind,
        sender: voice.sender,
        sequence: voice.sequence,
        timestamp_ms: voice.timestamp_ms,
        opus: &voice.opus,
    };
    let result = match receiver.lock().as_mut() {
        Some(r) => r.receive(&frame, Instant::now()),
        None => return,
    };
    match result {
        Ok(true) => wake.wake(),
        Ok(false) => {}
        Err(e) => {
            let _ = errors.send(
                t!(
                    "voice_live.error",
                    context = t!("voice_live.receive"),
                    error = e
                )
                .into_owned(),
            );
            wake.wake();
        }
    }
}

impl Voice for LiveVoice {
    fn apply(&mut self, settings: &Settings) {
        self.settings = settings.clone();
        let wish = CaptureWish::of(settings);
        if self.capture_wish.as_ref() != Some(&wish) {
            self.start_capture(wish);
        }
        let render = RenderWish {
            device: settings.output_device_id.clone(),
        };
        if self.render_wish.as_ref() != Some(&render) {
            self.start_render(settings.output_device_id.clone());
        }
        if let Some(c) = &self.capture_controls {
            c.set_mic_muted(settings.mic_muted);
        }
        if let Some(p) = &self.playback_controls {
            p.set_volume(settings.output_volume);
        }
        if let Some(r) = self.receiver.lock().as_mut() {
            r.set_speaker_muted(settings.speaker_muted);
        }
        self.follow_hotkey();
    }

    fn input_level(&self) -> f32 {
        self.capture_controls
            .as_ref()
            .map_or(0.0, |c| c.input_level())
    }

    fn transmitting(&self) -> bool {
        self.capture_controls
            .as_ref()
            .is_some_and(|c| c.transmitting())
    }

    fn talking(&self, client: u16) -> bool {
        self.talking.is_talking(client, Instant::now())
    }

    fn anyone_talking(&self) -> bool {
        self.talking.any_talking(Instant::now())
    }

    fn play(&mut self, cue: Cue) {
        if self.settings.speaker_muted {
            return;
        }
        if let Some(cues) = &mut self.cues {
            let _ = cues.play(cue, Instant::now());
        }
    }

    fn set_voice_volume(&mut self, client: u16, volume: f32) {
        let clamped = volume.clamp(0.0, 2.0);
        self.voice_volumes.insert(client, clamped);
        if let Some(r) = self.receiver.lock().as_mut() {
            r.voice().set_volume(client, clamped);
        }
    }

    fn set_music_volume(&mut self, stream_id: u16, volume: f32) {
        let clamped = volume.clamp(0.0, 1.0);
        self.music_volumes.lock().insert(stream_id, clamped);
        if let Some(r) = self.receiver.lock().as_mut() {
            r.music().set_volume(stream_id, clamped);
        }
    }

    fn forget_music(&mut self, stream_id: u16) {
        self.music_volumes.lock().remove(&stream_id);
        if let Some(r) = self.receiver.lock().as_mut() {
            r.music().forget(stream_id);
        }
    }

    fn reset(&mut self) {
        self.voice_volumes.clear();
        self.music_volumes.lock().clear();
        if let Some(r) = self.receiver.lock().as_mut() {
            r.reset();
        }
        self.talking.clear();
    }

    fn devices(&self, direction: Direction) -> Vec<AudioDevice> {
        // Ohne Liste bleibt im Dialog nur "Standard"; der Fehler kaeme beim
        // Oeffnen des Geraets ohnehin als Meldung.
        list_devices(direction).unwrap_or_default()
    }

    fn poll(&mut self) -> Option<String> {
        if self.devices_changed.swap(false, Ordering::AcqRel) {
            self.reopen_changed_devices();
        }
        while let Ok(e) = self.error_inbox.try_recv() {
            self.pending.push_back(e);
        }
        self.pending.pop_front()
    }
}

struct VoiceCinemaAudio {
    receiver: Arc<Mutex<Option<VoiceReceiver>>>,
    volumes: Arc<Mutex<HashMap<u16, f32>>>,
}

impl CinemaAudioOut for VoiceCinemaAudio {
    fn push(&self, sender: u16, sequence: u16, stamp_ms: u32, opus: &[u8]) {
        if let Some(receiver) = self.receiver.lock().as_mut() {
            let _ = receiver.music().push(sender, sequence, opus, stamp_ms);
        }
    }

    fn set_volume(&self, sender: u16, volume: f32) {
        let clamped = volume.clamp(0.0, 1.0);
        self.volumes.lock().insert(sender, clamped);
        if let Some(receiver) = self.receiver.lock().as_mut() {
            receiver.music().set_volume(sender, clamped);
        }
    }

    fn forget(&self, sender: u16) {
        if let Some(receiver) = self.receiver.lock().as_mut() {
            receiver.music().forget(sender);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use echo_core::{ChatImageCache, SessionConfig};
    use echo_protocol::{FrameKind, Identity};
    use echo_storage::ClientDatabase;

    use super::*;

    fn session(dir: &std::path::Path) -> Session {
        let db = ClientDatabase::open(&dir.join("client.sqlite")).unwrap();
        Session::new(SessionConfig {
            identity: Arc::new(Identity::generate().unwrap()),
            client_db: Arc::new(db),
            mirror_root: None,
            image_cache: Some(ChatImageCache::new(dir.join("images"))),
        })
    }

    fn counting_wake() -> (Arc<WakeCell>, Arc<AtomicUsize>) {
        let cell = WakeCell::new();
        let count = Arc::new(AtomicUsize::new(0));
        let c = Arc::clone(&count);
        cell.set(Box::new(move || {
            c.fetch_add(1, Ordering::Relaxed);
        }));
        (cell, count)
    }

    fn voice(sender: u16, opus: &[u8]) -> ReceivedVoice {
        ReceivedVoice {
            kind: FrameKind::Voice,
            sender,
            sequence: 1,
            timestamp_ms: 0,
            opus: opus.to_vec(),
        }
    }

    #[test]
    fn received_voice_lights_the_speaker_and_wakes_the_ui() {
        let (wake, count) = counting_wake();
        let (errors, inbox) = mpsc::channel();
        let receiver = Mutex::new(None);
        receive(&receiver, &voice(4, &[1, 2, 3]), &wake, &errors);
        assert_eq!(count.load(Ordering::Relaxed), 0, "ohne Empfaenger nichts");

        let talking = Arc::new(TalkingTracker::default());
        let (voice_in, _voice_mix) = voice_mixer(Arc::new(Opus));
        let (music_in, _music_mix) = music_mixer(Arc::new(Opus), None);
        *receiver.lock() = Some(VoiceReceiver::new(voice_in, music_in, Arc::clone(&talking)));
        receive(&receiver, &voice(4, &[0xF8, 0xFF, 0xFE]), &wake, &errors);
        assert!(talking.is_talking(4, Instant::now()));
        receive(&receiver, &voice(4, &[]), &wake, &errors);
        assert!(!talking.is_talking(4, Instant::now()));
        assert_eq!(count.load(Ordering::Relaxed), 2, "Anfang und Ende");
        assert!(inbox.try_recv().is_err());
    }

    #[test]
    fn capture_settings_decide_a_reopen() {
        let base = Settings::default();
        let same = CaptureWish::of(&base);
        assert_eq!(same, CaptureWish::of(&base));
        let muted = Settings {
            mic_muted: true,
            output_volume: 0.3,
            ..base.clone()
        };
        assert_eq!(
            same,
            CaptureWish::of(&muted),
            "Stumm schaltet ohne Neustart"
        );
        let ptt = Settings {
            transmit_mode: Transmit::PushToTalk,
            ..base
        };
        assert_ne!(same, CaptureWish::of(&ptt));
    }

    /// Mit Geraeten laufen beide Stroeme, ohne (CI, Linux) kommt je ein
    /// Fehler als Meldung. Der Lautsprecher ist stumm: der Test spielt nichts.
    #[test]
    fn opens_the_devices_or_says_why_not() {
        let dir = tempfile::tempdir().unwrap();
        let (wake, _count) = counting_wake();
        let mut live = LiveVoice::new(session(dir.path()), wake);
        let settings = Settings {
            speaker_muted: true,
            transmit_mode: Transmit::PushToTalk,
            push_to_talk_key: 0x7B,
            ..Settings::default()
        };
        live.apply(&settings);
        let mut errors = Vec::new();
        while let Some(e) = live.poll() {
            errors.push(e);
        }
        let capture_ok = live.capture.is_some() || errors.iter().any(|e| e.starts_with("Aufnahme"));
        let render_ok = live.render.is_some() || errors.iter().any(|e| e.starts_with("Wiedergabe"));
        assert!(capture_ok && render_ok, "{errors:?} {live:?}");
        assert!(
            !live.transmitting(),
            "nicht verbunden, Taste nicht gedrueckt"
        );
        assert!(live.input_level() >= 0.0);
        assert!(!live.anyone_talking() && !live.talking(1));
        let _ = live.devices(Direction::Render);

        // Gleiche Einstellungen oeffnen nichts neu; ein Geraetewechsel prueft.
        live.apply(&settings);
        live.devices_changed.store(true, Ordering::Release);
        let _ = live.poll();
        live.play(Cue::Join);
        live.reset();
        live.apply(&Settings {
            transmit_mode: Transmit::Continuous,
            ..settings
        });
        assert!(live.hotkey.is_none(), "Taste nur bei Push-to-Talk");
    }
}
