//! Die Wiedergabe eines Videos auf eigenen Threads: die Demux-Stufe des
//! Kinos liest, ein Decoder rechnet Bilder, und dieser Takter zeigt sie zur
//! richtigen Zeit und schiebt den Ton nach.
//!
//! Ein Decoder reicht: er schafft 1080p mit 60 Bildern gut doppelt so
//! schnell wie noetig. Der Mehrkern-Pool des Kinos hielte dafuer bis zu
//! hundert Bilder im Speicher, hier sind es [`FRAMES_AHEAD`].

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use echo_media::cinema::{
    CinemaError, CinemaVideoDecoder, EncodedAudioFrame, FilmClock, MediaFile, MediaSource,
    VideoTrackInfo,
};
use echo_media::video::{DecodedPicture, I420, VideoQuality, VideoSize, i420_to_bgra};
use gpui_kit::RenderImage;
use parking_lot::Mutex;

use super::{ClipCommand, ClipState};
use crate::cinema::demux::{
    DemuxCmd, PipelineControl, RawVideoMsg, ReadyAudio, send_guarded, spawn_demux,
};
use crate::cinema::{CinemaAudioOut, CinemaPictureClock};
use crate::screen::into_render_image;
use crate::voice::WakeCell;

/// Oeffnet die Quelle auf dem Thread der Wiedergabe; ein Fehler ist schon
/// lesbar.
pub(super) type OpenSource = Box<dyn FnOnce() -> Result<Box<dyn MediaSource>, String> + Send>;

/// Im Verlauf ist das Bild klein, gross darf es voll aufloesen.
const SMALL_QUALITY: VideoQuality = VideoQuality::P720;
const LARGE_QUALITY: VideoQuality = VideoQuality::P1080;

/// Gelesene, noch gepackte Bilder: einige Sekunden gegen eine zaehe
/// Leitung, im Speicher klein.
const PACKETS_AHEAD: usize = 240;
/// Fertige Bilder im Takter; dazu kommt eins im Kanal und eins im Decoder.
const FRAMES_AHEAD: usize = 4;
/// So viel Ton wartet zwischen Demuxer und Takter.
const AUDIO_QUEUE: usize = 128;
/// Eine Minute Ton: liegt er in der Datei weit vor dem Bild, darf er den
/// Demuxer nicht aufhalten.
const AUDIO_FRAMES_AHEAD: usize = 3_000;
/// Ton laeuft dem Bild leicht voraus, damit der Mischer immer Vorrat hat.
const AUDIO_LEAD_MS: u64 = 240;
/// Ton, der hoechstens so weit vor dem ersten Bild liegt, spielt noch mit.
const AUDIO_SLACK_MS: u64 = 40;

/// Mehr Bilder braucht der Anlauf nicht.
const START_FRAMES: usize = 3;
/// Danach geht es auch mit weniger los (sehr kurze Dateien).
const MAX_START_WAIT: Duration = Duration::from_millis(400);
/// Bleibt so lange ein neues Bild aus, haelt die Uhr an und sammelt nach.
const STALL: Duration = Duration::from_millis(300);
/// Kuerzeres Sammeln bekommt keinen Ladekreis, sonst flackert er bei jedem
/// Sprung.
const SPINNER_AFTER: Duration = Duration::from_millis(300);

const LOADING_TICK: Duration = Duration::from_millis(4);
const PAUSED_TICK: Duration = Duration::from_millis(30);
/// Laengster Schlaf zwischen zwei Bildern; so bleibt Ton nie liegen.
const PLAYING_TICK_MS: u64 = 8;
const DECODER_POLL: Duration = Duration::from_millis(20);

/// Was Oberflaeche und Wiedergabe teilen.
#[derive(Default)]
pub(super) struct Shared {
    pub(super) state: Mutex<ClipState>,
    pub(super) picture: Mutex<Option<Arc<RenderImage>>>,
    stop: AtomicBool,
}

impl Shared {
    pub(super) fn loading(duration_ms: u64) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(ClipState {
                duration_ms,
                loading: true,
                ..ClipState::default()
            }),
            ..Self::default()
        })
    }

    pub(super) fn stop(&self) {
        self.stop.store(true, Ordering::Release);
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }
}

/// Wohin Ton, Bildzeit und Fehler gehen.
#[derive(Clone)]
pub(super) struct Output {
    /// Unter dieser Nummer kennt der Tonmischer das Video.
    pub(super) sender: u16,
    pub(super) audio: Arc<dyn CinemaAudioOut>,
    pub(super) clock: Arc<CinemaPictureClock>,
    pub(super) errors: Sender<String>,
    pub(super) wake: Arc<WakeCell>,
}

pub(super) struct Worker {
    pub(super) shared: Arc<Shared>,
    pub(super) commands: Receiver<ClipCommand>,
    pub(super) output: Output,
    pub(super) min_loading: Duration,
}

impl Worker {
    /// Laeuft bis zum Stopp. Die Oberflaeche wartet nie auf diesen Thread:
    /// er kann gerade auf den Server warten.
    pub(super) fn start(self, open: OpenSource) -> std::io::Result<()> {
        thread::Builder::new()
            .name("echo-clip".into())
            .spawn(move || {
                let output = self.output.clone();
                let shared = Arc::clone(&self.shared);
                output.clock.activate(output.sender);
                let outcome = self.play(open);
                output.audio.forget(output.sender);
                output.clock.release(output.sender);
                if let Err(error) = outcome
                    && !shared.stopped()
                {
                    let _ = output.errors.send(error);
                    output.wake.wake();
                }
            })
            .map(drop)
    }

    fn play(self, open: OpenSource) -> Result<(), String> {
        let since = Instant::now();
        let media = MediaFile::read(open()?).map_err(|e| readable(&e))?;
        if self.shared.stopped() {
            return Ok(());
        }
        let duration_ms = media.info().duration_ms;
        self.shared.state.lock().duration_ms = duration_ms;
        let stages = Stages::spawn(media, self.output.errors.clone())?;
        let mut playback = Playback {
            worker: &self,
            stages: &stages,
            duration_ms,
            generation: 0,
            clock: FilmClock::new(),
            frames: VecDeque::with_capacity(FRAMES_AHEAD),
            audio: VecDeque::new(),
            sequence: 0,
            last_shown: since,
            phase: Phase::Buffering {
                since,
                // Beim Oeffnen steht der Ladekreis von Anfang an.
                spinner: Some(since),
            },
            read_all: false,
        };
        while !self.shared.stopped() {
            playback.step();
        }
        stages.finish();
        Ok(())
    }
}

/// Was der Demuxer an einer Datei nicht versteht, ist fuer den Nutzer immer
/// dasselbe: so ein Video kann echo nicht abspielen.
fn readable(error: &CinemaError) -> String {
    match error {
        CinemaError::Io(detail) => detail.clone(),
        _ => crate::chat_videos::VideoRefusal::Unplayable.to_string(),
    }
}

// --- Stufen vor dem Takter ----------------------------------------------------

struct Stages {
    ctrl: Arc<PipelineControl>,
    seeks: Sender<DemuxCmd>,
    /// Bilder davor rechnet der Decoder nur, damit das gesuchte stimmt.
    show_from: Arc<AtomicU64>,
    frames: Receiver<Decoded>,
    audio: Receiver<ReadyAudio>,
    threads: Vec<JoinHandle<()>>,
}

struct Frame {
    generation: u64,
    pts_ms: u64,
    picture: Arc<RenderImage>,
}

enum Decoded {
    Frame(Frame),
    End { generation: u64 },
}

impl Stages {
    fn spawn(media: MediaFile, errors: Sender<String>) -> Result<Self, String> {
        let track = media.info().video.clone();
        let size = VideoSize {
            width: track.width.max(2),
            height: track.height.max(2),
        };
        let decoder =
            CinemaVideoDecoder::new(&track, SMALL_QUALITY.fit(size)).map_err(|e| readable(&e))?;
        let ctrl = PipelineControl::new(SMALL_QUALITY);
        let show_from = Arc::new(AtomicU64::new(0));
        let (seeks, seek_inbox) = mpsc::channel();
        let (packets_out, packets) = mpsc::sync_channel(PACKETS_AHEAD);
        let (frames_out, frames) = mpsc::sync_channel(1);
        let (audio_out, audio) = mpsc::sync_channel(AUDIO_QUEUE);
        let demux = spawn_demux(
            media,
            seek_inbox,
            (packets_out, audio_out),
            Arc::clone(&ctrl),
            errors,
        )?;
        let stage = DecodeStage {
            decoder,
            track,
            size,
            quality: SMALL_QUALITY,
            packets,
            out: frames_out,
            ctrl: Arc::clone(&ctrl),
            show_from: Arc::clone(&show_from),
        };
        let decode = thread::Builder::new()
            .name("echo-clip-decode".into())
            .spawn(move || stage.run());
        let stages = Self {
            ctrl,
            seeks,
            show_from,
            frames,
            audio,
            threads: vec![demux],
        };
        match decode {
            Ok(thread) => Ok(Self {
                threads: stages.threads.into_iter().chain([thread]).collect(),
                ..stages
            }),
            Err(e) => {
                stages.finish();
                Err(e.to_string())
            }
        }
    }

    fn seek(&self, target_ms: u64) -> u64 {
        self.show_from.store(target_ms, Ordering::Release);
        let generation = self.ctrl.bump_gen();
        let _ = self.seeks.send(DemuxCmd::Seek {
            generation,
            target_ms,
            audio_track: None,
        });
        generation
    }

    fn finish(self) {
        self.ctrl.stop();
        let _ = self.seeks.send(DemuxCmd::Stop);
        for thread in self.threads {
            let _ = thread.join();
        }
    }
}

struct DecodeStage {
    decoder: CinemaVideoDecoder,
    track: VideoTrackInfo,
    size: VideoSize,
    quality: VideoQuality,
    packets: Receiver<RawVideoMsg>,
    out: SyncSender<Decoded>,
    ctrl: Arc<PipelineControl>,
    show_from: Arc<AtomicU64>,
}

impl DecodeStage {
    fn run(mut self) {
        while !self.ctrl.stopped() {
            match self.packets.recv_timeout(DECODER_POLL) {
                Ok(message) => self.handle(message),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
    }

    fn handle(&mut self, message: RawVideoMsg) {
        match message {
            RawVideoMsg::Reset { .. } => self.decoder.reset(),
            RawVideoMsg::Packet {
                generation,
                pts_ms,
                keyframe,
                data,
            } => {
                if generation != self.ctrl.current_gen() {
                    return;
                }
                self.follow_quality();
                // Ein kaputtes Paket kostet ein Bild, nicht das Video.
                if self.decoder.push(&data, pts_ms, keyframe).is_ok() {
                    self.emit(generation);
                }
            }
            RawVideoMsg::Eof { generation } => {
                self.decoder.flush();
                self.emit(generation);
                let end = Decoded::End { generation };
                let _ = send_guarded(&self.out, end, &self.ctrl, generation);
            }
        }
    }

    fn follow_quality(&mut self) {
        let wanted = self.ctrl.quality();
        if wanted != self.quality {
            self.quality = wanted;
            self.decoder.set_target(wanted.fit(self.size));
        }
    }

    fn emit(&mut self, generation: u64) {
        while let Some(frame) = self.decoder.next_frame() {
            if frame.pts_ms + frame_ms(&self.track) <= self.show_from.load(Ordering::Acquire) {
                continue;
            }
            let Some(picture) = render(&frame.picture) else {
                continue;
            };
            let ready = Decoded::Frame(Frame {
                generation,
                pts_ms: frame.pts_ms,
                picture,
            });
            if !send_guarded(&self.out, ready, &self.ctrl, generation) {
                return;
            }
        }
    }
}

fn frame_ms(track: &VideoTrackInfo) -> u64 {
    1_000 / u64::from(track.fps.max(1))
}

fn render(picture: &I420) -> Option<Arc<RenderImage>> {
    into_render_image(DecodedPicture {
        width: u32::try_from(picture.width).ok()?,
        height: u32::try_from(picture.height).ok()?,
        bgra: i420_to_bgra(picture),
    })
}

// --- Takter -------------------------------------------------------------------

#[derive(Clone, Copy)]
enum Phase {
    /// Sammelt Bilder; `spinner`, seit wann der Ladekreis steht.
    Buffering {
        since: Instant,
        spinner: Option<Instant>,
    },
    Playing,
    /// Haelt an; `wants_frame` nach einem Sprung, bis dessen Bild da ist.
    Paused {
        wants_frame: bool,
    },
    Ended,
}

struct Playback<'a> {
    worker: &'a Worker,
    stages: &'a Stages,
    duration_ms: u64,
    generation: u64,
    clock: FilmClock,
    frames: VecDeque<Frame>,
    audio: VecDeque<EncodedAudioFrame>,
    sequence: u16,
    last_shown: Instant,
    phase: Phase,
    /// Der Decoder hat das letzte Bild geliefert.
    read_all: bool,
}

impl Playback<'_> {
    fn step(&mut self) {
        self.take_commands();
        self.collect();
        match self.phase {
            Phase::Buffering { since, spinner } => self.buffer(since, spinner),
            Phase::Playing => self.play(),
            Phase::Paused { wants_frame } => {
                if wants_frame && let Some(frame) = self.frames.pop_front() {
                    self.phase = Phase::Paused { wants_frame: false };
                    self.clock.hold_at(Duration::from_millis(frame.pts_ms));
                    self.show(frame);
                }
                thread::sleep(PAUSED_TICK);
            }
            Phase::Ended => thread::sleep(PAUSED_TICK),
        }
    }

    /// Fuehrt Befehle aus; von mehreren Spruengen zaehlt nur der letzte,
    /// sonst liefe beim Ziehen am Regler jeder einzeln zum Server.
    fn take_commands(&mut self) {
        let mut seek = None;
        while let Ok(command) = self.worker.commands.try_recv() {
            match command {
                ClipCommand::Seek(ms) => seek = Some(ms.min(self.duration_ms)),
                ClipCommand::Toggle => self.toggle(),
                ClipCommand::Large(large) => {
                    let quality = if large { LARGE_QUALITY } else { SMALL_QUALITY };
                    self.stages.ctrl.set_quality(quality);
                    if matches!(self.phase, Phase::Paused { .. }) {
                        // Das stehende Bild in der neuen Schaerfe holen.
                        seek = seek.or(Some(self.position_ms()));
                    }
                }
            }
        }
        if let Some(target) = seek {
            let paused = matches!(self.phase, Phase::Paused { .. });
            self.seek(target, !paused);
        }
    }

    fn toggle(&mut self) {
        match self.phase {
            Phase::Ended => self.seek(0, true),
            Phase::Paused { wants_frame: true } => {
                self.phase = Phase::Buffering {
                    since: Instant::now(),
                    spinner: None,
                };
            }
            Phase::Paused { wants_frame: false } => {
                let now = Instant::now();
                self.clock.run_from(self.clock.position(now), now);
                self.last_shown = now;
                self.phase = Phase::Playing;
            }
            Phase::Buffering { .. } | Phase::Playing => {
                let _ = self.clock.hold(Instant::now());
                self.worker.output.clock.pause(self.worker.output.sender);
                self.phase = Phase::Paused {
                    wants_frame: matches!(self.phase, Phase::Buffering { .. }),
                };
            }
        }
        self.publish();
    }

    fn seek(&mut self, target_ms: u64, resume: bool) {
        self.generation = self.stages.seek(target_ms);
        self.frames.clear();
        self.audio.clear();
        self.read_all = false;
        let output = &self.worker.output;
        output.audio.forget(output.sender);
        output.clock.pause(output.sender);
        self.clock.hold_at(Duration::from_millis(target_ms));
        self.phase = if resume {
            Phase::Buffering {
                since: Instant::now(),
                spinner: None,
            }
        } else {
            Phase::Paused { wants_frame: true }
        };
        self.publish();
    }

    fn collect(&mut self) {
        while self.frames.len() < FRAMES_AHEAD {
            match self.stages.frames.try_recv() {
                Ok(Decoded::Frame(frame)) if frame.generation == self.generation => {
                    self.frames.push_back(frame);
                }
                Ok(Decoded::End { generation }) if generation == self.generation => {
                    self.read_all = true;
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
        while self.audio.len() < AUDIO_FRAMES_AHEAD {
            let Ok(ready) = self.stages.audio.try_recv() else {
                break;
            };
            if ready.generation == self.generation {
                self.audio.push_back(ready.frame);
            }
        }
    }

    fn buffer(&mut self, since: Instant, spinner: Option<Instant>) {
        if self.read_all && self.frames.is_empty() {
            self.end();
            return;
        }
        let enough = self.frames.len() >= START_FRAMES
            || (!self.frames.is_empty() && (self.read_all || since.elapsed() >= MAX_START_WAIT));
        let shown_long_enough = spinner.is_none_or(|s| s.elapsed() >= self.worker.min_loading);
        if enough && shown_long_enough {
            self.begin();
            return;
        }
        if spinner.is_none() && since.elapsed() >= SPINNER_AFTER {
            self.phase = Phase::Buffering {
                since,
                spinner: Some(Instant::now()),
            };
            self.publish();
        }
        thread::sleep(LOADING_TICK);
    }

    fn begin(&mut self) {
        let start_ms = self.frames.front().map_or(0, |f| f.pts_ms);
        while self
            .audio
            .front()
            .is_some_and(|a| a.pts_ms + AUDIO_SLACK_MS < start_ms)
        {
            self.audio.pop_front();
        }
        let now = Instant::now();
        self.clock.run_from(Duration::from_millis(start_ms), now);
        self.last_shown = now;
        self.phase = Phase::Playing;
        self.publish();
    }

    fn play(&mut self) {
        let now_ms = self.position_ms();
        let output = &self.worker.output;
        output.clock.update(output.sender, stamp(now_ms));
        self.push_audio(now_ms);
        let mut due = None;
        while self.frames.front().is_some_and(|f| f.pts_ms <= now_ms) {
            // Kommt der Rechner nicht nach, faellt das aeltere Bild weg.
            due = self.frames.pop_front();
        }
        if let Some(frame) = due {
            self.last_shown = Instant::now();
            self.show(frame);
        }
        if self.read_all && self.frames.is_empty() {
            // Der Ton darf laenger sein als das Bild.
            if self.audio.is_empty() {
                self.end();
                return;
            }
        } else if self.frames.is_empty() && self.last_shown.elapsed() >= STALL {
            self.stall();
            return;
        }
        let next = self.frames.front().map_or(PLAYING_TICK_MS, |f| {
            f.pts_ms.saturating_sub(self.position_ms())
        });
        thread::sleep(Duration::from_millis(next.clamp(1, PLAYING_TICK_MS)));
    }

    fn push_audio(&mut self, now_ms: u64) {
        let horizon = now_ms + AUDIO_LEAD_MS;
        let output = &self.worker.output;
        while self.audio.front().is_some_and(|a| a.pts_ms <= horizon) {
            let Some(frame) = self.audio.pop_front() else {
                break;
            };
            output.audio.push(
                output.sender,
                self.sequence,
                stamp(frame.pts_ms),
                &frame.opus,
            );
            self.sequence = self.sequence.wrapping_add(1);
        }
    }

    fn stall(&mut self) {
        let _ = self.clock.hold(Instant::now());
        self.worker.output.clock.pause(self.worker.output.sender);
        let now = Instant::now();
        self.phase = Phase::Buffering {
            since: now,
            spinner: Some(now),
        };
        self.publish();
    }

    fn end(&mut self) {
        self.clock.hold_at(Duration::from_millis(self.duration_ms));
        self.worker.output.clock.pause(self.worker.output.sender);
        self.phase = Phase::Ended;
        self.publish();
    }

    fn show(&mut self, frame: Frame) {
        *self.worker.shared.picture.lock() = Some(frame.picture);
        self.publish();
    }

    fn position_ms(&self) -> u64 {
        u64::try_from(self.clock.position(Instant::now()).as_millis()).unwrap_or(u64::MAX)
    }

    fn publish(&self) {
        *self.worker.shared.state.lock() = ClipState {
            position_ms: self.position_ms().min(self.duration_ms),
            duration_ms: self.duration_ms,
            paused: matches!(self.phase, Phase::Paused { .. } | Phase::Ended),
            ended: matches!(self.phase, Phase::Ended),
            loading: matches!(
                self.phase,
                Phase::Buffering {
                    spinner: Some(_),
                    ..
                }
            ),
        };
        self.worker.output.wake.wake();
    }
}

/// Zeitstempel fuer den Tonmischer; laeuft erst nach 49 Tagen Video ueber.
fn stamp(ms: u64) -> u32 {
    u32::try_from(ms).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SENDER: u16 = 900;
    const PATIENCE: Duration = Duration::from_secs(20);

    #[derive(Default)]
    struct Heard(Mutex<Vec<u32>>);

    impl CinemaAudioOut for Heard {
        fn push(&self, sender: u16, _: u16, stamp_ms: u32, _: &[u8]) {
            assert_eq!(sender, SENDER);
            self.0.lock().push(stamp_ms);
        }
        fn set_volume(&self, _: u16, _: f32) {}
        fn forget(&self, _: u16) {}
    }

    struct Running {
        shared: Arc<Shared>,
        commands: Sender<ClipCommand>,
        errors: Receiver<String>,
        heard: Arc<Heard>,
        clock: Arc<CinemaPictureClock>,
    }

    impl Drop for Running {
        fn drop(&mut self) {
            self.shared.stop();
        }
    }

    impl Running {
        fn start(open: OpenSource) -> Self {
            let (commands, inbox) = mpsc::channel();
            let (errors, error_inbox) = mpsc::channel();
            let shared = Shared::loading(0);
            let heard = Arc::new(Heard::default());
            let clock = CinemaPictureClock::new();
            Worker {
                shared: Arc::clone(&shared),
                commands: inbox,
                output: Output {
                    sender: SENDER,
                    audio: heard.clone(),
                    clock: Arc::clone(&clock),
                    errors,
                    wake: WakeCell::new(),
                },
                min_loading: Duration::ZERO,
            }
            .start(open)
            .unwrap();
            Self {
                shared,
                commands,
                errors: error_inbox,
                heard,
                clock,
            }
        }

        fn fixture(name: &str) -> Self {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../echo-media/tests/fixtures/video")
                .join(name);
            Self::start(Box::new(move || {
                let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
                Ok(Box::new(file) as Box<dyn MediaSource>)
            }))
        }

        fn until(&self, what: &str, done: impl Fn(&ClipState) -> bool) -> ClipState {
            let start = Instant::now();
            loop {
                let state = *self.shared.state.lock();
                if done(&state) {
                    return state;
                }
                assert!(start.elapsed() < PATIENCE, "{what}: {state:?}");
                thread::sleep(Duration::from_millis(2));
            }
        }
    }

    #[test]
    fn a_video_plays_to_its_end_with_sound_and_starts_over() {
        let clip = Running::fixture("quer.mp4");
        clip.until("laeuft", |s| !s.loading && s.position_ms > 0);
        let size = clip.shared.picture.lock().clone().unwrap().size(0);
        assert!(size.width.0 > size.height.0);
        let end = clip.until("endet", |s| s.ended);
        assert!(end.paused && end.duration_ms > 0);
        assert_eq!(end.position_ms, end.duration_ms);
        let heard = clip.heard.0.lock().len();
        assert!(heard > 10, "{heard} Tonrahmen");

        clip.commands.send(ClipCommand::Toggle).unwrap();
        clip.until("von vorn", |s| !s.ended && s.position_ms < end.duration_ms);
        clip.until("nochmal zu Ende", |s| s.ended);
        assert!(clip.heard.0.lock().len() > heard);
    }

    #[test]
    fn it_pauses_seeks_while_paused_and_sharpens_when_large() {
        let clip = Running::fixture("hochkant.mp4");
        clip.until("laeuft", |s| s.position_ms > 0);
        clip.commands.send(ClipCommand::Toggle).unwrap();
        let held = clip.until("haelt an", |s| s.paused);
        assert!(!held.ended);
        let target = held.duration_ms / 2;
        clip.commands.send(ClipCommand::Seek(0)).unwrap();
        clip.commands.send(ClipCommand::Seek(target)).unwrap();
        clip.commands.send(ClipCommand::Large(true)).unwrap();
        let there = clip.until("springt", |s| s.position_ms.abs_diff(target) < 60);
        assert!(there.paused);
        assert_eq!(
            echo_media::voice::PictureClock::now(&*clip.clock, SENDER),
            None,
            "der Ton wartet"
        );
        let size = clip.shared.picture.lock().clone().unwrap().size(0);
        assert!(size.height.0 > size.width.0, "hochkant bleibt hochkant");
        clip.commands.send(ClipCommand::Toggle).unwrap();
        clip.until("endet", |s| s.ended);
    }

    #[test]
    fn what_cannot_be_opened_is_reported() {
        let gone = Running::start(Box::new(|| Err("weg".into())));
        assert_eq!(gone.errors.recv_timeout(PATIENCE).unwrap(), "weg");
        let text = Running::start(Box::new(|| {
            Ok(Box::new(std::io::Cursor::new(vec![7u8; 4_000])) as Box<dyn MediaSource>)
        }));
        assert!(!text.errors.recv_timeout(PATIENCE).unwrap().is_empty());
    }
}
