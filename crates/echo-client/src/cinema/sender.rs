//! Host-Wiedergabe fuer das gemeinsame Kino: liest MKV/MP4 lokal in reinem
//! Rust, transkodiert H.264/H.265 nach einheitlichem H.264 (Option A) sowie
//! alle Tonformate (AC-3, E-AC-3, DTS, AAC, MP3, FLAC, Vorbis, ALAC, Opus,
//! PCM) nach 48-kHz-Stereo-Opus, taktet alles an [`FilmClock`] und fuehrt
//! WatchTogether-Befehle aller Kanalmitglieder aus.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use echo_core::{Queued, Session, VideoUplink};
use echo_media::cinema::{
    CinemaAudioPipeline, CinemaVideoTranscoder, EncodedAudioFrame, FilmClock, MediaFile,
    MediaPacket, TranscodedVideoFrame,
};
use echo_media::video::{DecodedPicture, VideoQuality, i420_to_bgra};
use echo_media::voice::PictureClock as _;
use echo_protocol::{AudioTrackDto, CinemaActionDto, CinemaCommand, CinemaStateDto, StreamKind};
use parking_lot::Mutex;

use super::{CinemaAudioOut, CinemaPictureClock};
use crate::voice::WakeCell;

/// So oft wird der Filmzustand im Kanal aufgefrischt (Zeitleiste + Drift).
const STATE_HEARTBEAT: Duration = Duration::from_secs(2);

/// Ton laeuft dem Bild leicht voraus, damit `MusicMixer` immer Vorrat hat.
const AUDIO_LEAD_MS: u64 = 240;

/// Ziel-Vorrat an Videobildern im Host-Puffer.
const TARGET_VIDEO_BUFFER: usize = 4;

/// Harte Obergrenze fuer Video, wenn schlecht verschachtelte MKVs weit
/// vorlesen muessen, um den Ton-Puffer gefuellt zu halten.
const HARD_MAX_VIDEO_BUFFER: usize = 16;

/// Ziel-Vorrat an 20-ms-Opus-Rahmen im Host (~400 ms).
const TARGET_AUDIO_BUFFER: usize = 20;

/// Harte Obergrenze fuer vorgepufferte Tonrahmen (~1,6 s).
const HARD_MAX_AUDIO_BUFFER: usize = 80;

/// Mindestabstand zwischen automatisch erzwungenen Keyframes bei Upload-Stau,
/// damit schwache Leitungen nicht in einen Keyframe-Sturm geraten.
const DROP_KEYFRAME_COOLDOWN: Duration = Duration::from_millis(750);

/// Steuerbefehle an den laufenden Host-Thread.
pub(super) enum HostCommand {
    WatchTogether {
        by_name: String,
        command: CinemaCommand,
    },
    SetQuality(VideoQuality),
    Keyframe,
    Stop,
}

/// Ein laufender eigener Kinostream. Beim Fallen stoppt der Thread sauber.
pub(super) struct CinemaHost {
    stream_id: Arc<AtomicU16>,
    finished: Arc<AtomicBool>,
    commands: Sender<HostCommand>,
    preview: Arc<Mutex<Option<Arc<DecodedPicture>>>>,
    state: Arc<Mutex<Option<CinemaStateDto>>>,
    clock: Arc<CinemaPictureClock>,
    audio_out: Arc<dyn CinemaAudioOut>,
    worker: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for CinemaHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CinemaHost")
            .field("stream_id", &self.stream_id.load(Ordering::Relaxed))
            .field("finished", &self.finished.load(Ordering::Relaxed))
            .finish_non_exhaustive()
    }
}

pub(super) struct HostArgs {
    pub(super) path: PathBuf,
    pub(super) quality: VideoQuality,
    pub(super) session: Session,
    pub(super) runtime: tokio::runtime::Handle,
    pub(super) clock: Arc<CinemaPictureClock>,
    pub(super) audio_out: Arc<dyn CinemaAudioOut>,
    pub(super) errors: Sender<String>,
    pub(super) wake: Arc<WakeCell>,
}

impl CinemaHost {
    pub(super) fn start(args: HostArgs) -> Result<Self, String> {
        let title = title_from_path(&args.path);
        let stream_id = Arc::new(AtomicU16::new(0));
        let finished = Arc::new(AtomicBool::new(false));
        let preview = Arc::new(Mutex::new(None));
        let state = Arc::new(Mutex::new(None));
        let (commands, inbox) = mpsc::channel();

        let worker_ctx = WorkerContext {
            path: args.path,
            title,
            quality: args.quality,
            session: args.session,
            runtime: args.runtime,
            stream_id: Arc::clone(&stream_id),
            finished: Arc::clone(&finished),
            preview: Arc::clone(&preview),
            state: Arc::clone(&state),
            clock: Arc::clone(&args.clock),
            audio_out: Arc::clone(&args.audio_out),
            errors: args.errors,
            wake: args.wake,
            inbox,
        };

        let worker = thread::Builder::new()
            .name("echo-cinema-host".into())
            .spawn(move || worker_ctx.run())
            .map_err(|e| format!("Kino-Thread konnte nicht gestartet werden: {e}"))?;

        Ok(Self {
            stream_id,
            finished,
            commands,
            preview,
            state,
            clock: args.clock,
            audio_out: args.audio_out,
            worker: Some(worker),
        })
    }

    pub(super) fn stream_id(&self) -> Option<u16> {
        let id = self.stream_id.load(Ordering::Acquire);
        (id != 0).then_some(id)
    }

    pub(super) fn finished(&self) -> bool {
        self.finished.load(Ordering::Acquire)
    }

    pub(super) fn preview(&self) -> Option<Arc<DecodedPicture>> {
        self.preview.lock().clone()
    }

    pub(super) fn state(&self) -> Option<CinemaStateDto> {
        self.state.lock().clone()
    }

    pub(super) fn send_command(&self, command: HostCommand) {
        let _ = self.commands.send(command);
    }
}

impl Drop for CinemaHost {
    fn drop(&mut self) {
        let _ = self.commands.send(HostCommand::Stop);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        let id = self.stream_id.load(Ordering::Acquire);
        if id != 0 {
            self.audio_out.forget(id);
            self.clock.release(id);
        }
    }
}

struct WorkerContext {
    path: PathBuf,
    title: String,
    quality: VideoQuality,
    session: Session,
    runtime: tokio::runtime::Handle,
    stream_id: Arc<AtomicU16>,
    finished: Arc<AtomicBool>,
    preview: Arc<Mutex<Option<Arc<DecodedPicture>>>>,
    state: Arc<Mutex<Option<CinemaStateDto>>>,
    clock: Arc<CinemaPictureClock>,
    audio_out: Arc<dyn CinemaAudioOut>,
    errors: Sender<String>,
    wake: Arc<WakeCell>,
    inbox: Receiver<HostCommand>,
}

impl WorkerContext {
    fn run(self) {
        if let Err(err) = self.run_inner() {
            let _ = self.errors.send(err);
        }
        let id = self.stream_id.load(Ordering::Acquire);
        if id != 0 {
            self.audio_out.forget(id);
            self.clock.release(id);
        }
        self.finished.store(true, Ordering::Release);
        self.wake.wake();
    }

    fn run_inner(&self) -> Result<(), String> {
        let media = MediaFile::open(&self.path).map_err(|e| e.to_string())?;
        let info = media.info().clone();
        let transcoder =
            CinemaVideoTranscoder::new(&info.video, self.quality).map_err(|e| e.to_string())?;
        let active_audio = media.active_audio();
        let audio = build_audio_pipeline(&info.audio_tracks, active_audio);

        let uplink = self
            .runtime
            .block_on(
                self.session
                    .open_video_uplink(StreamKind::Kino, &self.title),
            )
            .map_err(|e| format!("Kinostream konnte nicht gestartet werden: {e}"))?;
        let stream_id = uplink.stream_id();
        self.stream_id.store(stream_id, Ordering::Release);
        self.clock.claim(stream_id);

        let audio_dtos: Vec<AudioTrackDto> = info
            .audio_tracks
            .iter()
            .map(|t| AudioTrackDto {
                id: t.track_id,
                label: t.display_label(),
            })
            .collect();

        let mut player = PlaybackLoop {
            ctx: self,
            stream_id,
            uplink,
            media,
            info,
            audio_dtos,
            transcoder,
            audio,
            active_audio,
            film_clock: FilmClock::default(),
            pending_video: VecDeque::new(),
            pending_audio: VecDeque::new(),
            local_audio_seq: 0,
            last_action: None,
            last_broadcast: Instant::now()
                .checked_sub(STATE_HEARTBEAT)
                .unwrap_or_else(Instant::now),
            last_drop_keyframe: None,
            eof: false,
            stopped: false,
        };
        let now = Instant::now();
        player.film_clock.begin(now);
        player.film_clock.run_from(Duration::ZERO, now);
        player.broadcast_state();
        player.drive();
        Ok(())
    }
}

struct PlaybackLoop<'a> {
    ctx: &'a WorkerContext,
    stream_id: u16,
    uplink: VideoUplink,
    media: MediaFile,
    info: echo_media::cinema::MediaInfo,
    audio_dtos: Vec<AudioTrackDto>,
    transcoder: CinemaVideoTranscoder,
    audio: Option<CinemaAudioPipeline>,
    active_audio: Option<u32>,
    film_clock: FilmClock,
    pending_video: VecDeque<TranscodedVideoFrame>,
    pending_audio: VecDeque<EncodedAudioFrame>,
    local_audio_seq: u16,
    last_action: Option<CinemaActionDto>,
    last_broadcast: Instant,
    last_drop_keyframe: Option<Instant>,
    eof: bool,
    stopped: bool,
}

impl PlaybackLoop<'_> {
    fn drive(&mut self) {
        while !self.stopped && self.uplink.is_open() {
            self.drain_commands();
            if self.stopped {
                break;
            }
            if !self.film_clock.is_running() {
                self.ctx.clock.pause(self.stream_id);
                if self.last_broadcast.elapsed() >= STATE_HEARTBEAT {
                    self.broadcast_state();
                }
                thread::sleep(Duration::from_millis(20));
                continue;
            }

            self.refill_buffers();
            self.emit_due_audio();
            let sent_video = self.emit_due_video();

            if self.eof && self.pending_video.is_empty() && self.pending_audio.is_empty() {
                self.film_clock
                    .hold_at(Duration::from_millis(self.info.duration_ms));
                self.ctx.clock.pause(self.stream_id);
                self.broadcast_state();
                continue;
            }

            if self.last_broadcast.elapsed() >= STATE_HEARTBEAT {
                self.broadcast_state();
            }

            if !sent_video {
                thread::sleep(self.sleep_duration());
            }
        }
    }

    fn drain_commands(&mut self) {
        while let Ok(cmd) = self.ctx.inbox.try_recv() {
            match cmd {
                HostCommand::Stop => {
                    self.stopped = true;
                    return;
                }
                HostCommand::Keyframe => self.transcoder.request_keyframe(),
                HostCommand::SetQuality(q) => {
                    if let Err(err) = self.transcoder.set_quality(q) {
                        let _ = self.ctx.errors.send(err.to_string());
                    }
                }
                HostCommand::WatchTogether { by_name, command } => {
                    self.apply_watch_together(by_name, command);
                }
            }
        }
    }

    fn apply_watch_together(&mut self, by_name: String, command: CinemaCommand) {
        let now = Instant::now();
        match &command {
            CinemaCommand::Play => {
                if !self.film_clock.is_running() {
                    let pos = if self.eof {
                        self.seek_to(0, false);
                        Duration::ZERO
                    } else {
                        self.film_clock.position(now)
                    };
                    self.film_clock.run_from(pos, now);
                    self.transcoder.request_keyframe();
                }
            }
            CinemaCommand::Pause => {
                let _ = self.film_clock.hold(now);
                self.ctx.clock.pause(self.stream_id);
                self.ctx.audio_out.forget(self.stream_id);
            }
            CinemaCommand::Seek { position_ms } => {
                let target = (*position_ms).min(self.info.duration_ms);
                let was_running = self.film_clock.is_running();
                self.seek_to(target, was_running);
            }
            CinemaCommand::SelectAudio { track_id } => {
                self.switch_audio(*track_id);
            }
        }
        self.last_action = Some(CinemaActionDto { by_name, command });
        self.broadcast_state();
    }

    fn seek_to(&mut self, target_ms: u64, resume: bool) {
        let target = Duration::from_millis(target_ms);
        if let Err(err) = self.media.seek(target) {
            let _ = self.ctx.errors.send(err.to_string());
            return;
        }
        self.transcoder.reset();
        if let Some(audio) = &mut self.audio {
            audio.reset();
        }
        self.pending_video.clear();
        self.pending_audio.clear();
        self.ctx.audio_out.forget(self.stream_id);
        self.eof = false;

        if resume {
            self.film_clock.run_from(target, Instant::now());
        } else {
            self.film_clock.hold_at(target);
            self.ctx.clock.pause(self.stream_id);
            // Im Pause-Modus sofort das neue Standbild fuer Host & Zuschauer senden.
            self.send_single_paused_frame();
        }
    }

    fn switch_audio(&mut self, track_id: u32) {
        if self.active_audio == Some(track_id) {
            return;
        }
        self.media.select_audio(track_id);
        self.active_audio = self.media.active_audio();
        self.audio = build_audio_pipeline(&self.info.audio_tracks, self.active_audio);
        self.pending_audio.clear();
        self.ctx.audio_out.forget(self.stream_id);
        let pos = self.position_ms();
        let running = self.film_clock.is_running();
        self.seek_to(pos, running);
    }

    fn send_single_paused_frame(&mut self) {
        for _ in 0..90 {
            let Ok(Some(pkt)) = self.media.next_packet() else {
                break;
            };
            if let MediaPacket::Video {
                pts_ms,
                keyframe,
                data,
            } = pkt
            {
                let _ = self.transcoder.push(&data, pts_ms, keyframe);
                if let Ok(Some(frame)) = self.transcoder.next_encoded() {
                    self.present_video(&frame, false);
                    return;
                }
            }
        }
    }

    fn refill_buffers(&mut self) {
        while !self.eof
            && self.needs_refill()
            && self.pending_video.len() < HARD_MAX_VIDEO_BUFFER
            && self.pending_audio.len() < HARD_MAX_AUDIO_BUFFER
        {
            match self.media.next_packet() {
                Ok(Some(MediaPacket::Video {
                    pts_ms,
                    keyframe,
                    data,
                })) => {
                    if self.transcoder.push(&data, pts_ms, keyframe).is_ok() {
                        while let Ok(Some(frame)) = self.transcoder.next_encoded() {
                            self.pending_video.push_back(frame);
                        }
                    }
                }
                Ok(Some(MediaPacket::Audio { pts_ms, data, .. })) => {
                    if let Some(audio) = &mut self.audio
                        && audio.push(&data, pts_ms).is_ok()
                    {
                        while let Some(frame) = audio.next_frame() {
                            self.pending_audio.push_back(frame);
                        }
                    }
                }
                Ok(None) => {
                    self.transcoder.flush();
                    while let Ok(Some(frame)) = self.transcoder.next_encoded() {
                        self.pending_video.push_back(frame);
                    }
                    self.eof = true;
                }
                Err(err) => {
                    let _ = self.ctx.errors.send(err.to_string());
                    self.eof = true;
                }
            }
        }
    }

    fn needs_refill(&self) -> bool {
        let need_video = self.pending_video.len() < TARGET_VIDEO_BUFFER;
        let need_audio = self.audio.is_some() && self.pending_audio.len() < TARGET_AUDIO_BUFFER;
        need_video || need_audio
    }

    fn position_ms(&self) -> u64 {
        u64::try_from(self.film_clock.position(Instant::now()).as_millis()).unwrap_or(u64::MAX)
    }

    fn emit_due_audio(&mut self) {
        let horizon = self.position_ms().saturating_add(AUDIO_LEAD_MS);
        while let Some(front) = self.pending_audio.front() {
            if front.pts_ms > horizon {
                break;
            }
            let Some(frame) = self.pending_audio.pop_front() else {
                break;
            };
            let stamp = self
                .film_clock
                .stamp_of(Duration::from_millis(frame.pts_ms));
            let _ = self.uplink.send_sound(stamp, &frame.opus);
            let seq = self.local_audio_seq;
            self.local_audio_seq = self.local_audio_seq.wrapping_add(1);
            // Schaut der Host gerade einem anderen Film zu, hoert er nur den.
            if self.ctx.clock.shows(self.stream_id) {
                self.ctx
                    .audio_out
                    .push(self.stream_id, seq, stamp, &frame.opus);
            }
        }
    }

    fn emit_due_video(&mut self) -> bool {
        let now_ms = self.position_ms();
        let Some(front) = self.pending_video.front() else {
            return false;
        };
        if front.pts_ms > now_ms {
            return false;
        }
        let Some(frame) = self.pending_video.pop_front() else {
            return false;
        };
        self.present_video(&frame, true);
        true
    }

    fn present_video(&mut self, frame: &TranscodedVideoFrame, update_clock: bool) {
        let stamp = self
            .film_clock
            .stamp_of(Duration::from_millis(frame.pts_ms));
        let w = u16::try_from(frame.width).unwrap_or(u16::MAX);
        let h = u16::try_from(frame.height).unwrap_or(u16::MAX);
        let queued = self
            .uplink
            .send_at(stamp, &frame.encoded.data, frame.encoded.keyframe, w, h);
        if queued == Queued::Dropped {
            let now = Instant::now();
            let may_request = self
                .last_drop_keyframe
                .is_none_or(|at| now.saturating_duration_since(at) >= DROP_KEYFRAME_COOLDOWN);
            if may_request {
                self.transcoder.request_keyframe();
                self.last_drop_keyframe = Some(now);
            }
        }
        let bgra = i420_to_bgra(&frame.preview);
        let picture = Arc::new(DecodedPicture {
            width: frame.width,
            height: frame.height,
            bgra,
        });
        *self.ctx.preview.lock() = Some(picture);
        if update_clock {
            self.ctx.clock.update(self.stream_id, stamp);
        }
        self.ctx.wake.wake();
    }

    fn sleep_duration(&self) -> Duration {
        let now_ms = self.position_ms();
        let next_video = self
            .pending_video
            .front()
            .map_or(10, |f| f.pts_ms.saturating_sub(now_ms));
        Duration::from_millis(next_video.clamp(2, 16))
    }

    fn broadcast_state(&mut self) {
        let dto = CinemaStateDto {
            stream_id: self.stream_id,
            title: self.ctx.title.clone(),
            duration_ms: self.info.duration_ms,
            position_ms: self.position_ms().min(self.info.duration_ms),
            paused: !self.film_clock.is_running(),
            audio_tracks: self.audio_dtos.clone(),
            active_audio: self.active_audio,
            last_action: self.last_action.clone(),
        };
        *self.ctx.state.lock() = Some(dto.clone());
        self.ctx.session.send_cinema_state(dto);
        self.last_broadcast = Instant::now();
        self.ctx.wake.wake();
    }
}

fn build_audio_pipeline(
    tracks: &[echo_media::cinema::AudioTrackInfo],
    selected: Option<u32>,
) -> Option<CinemaAudioPipeline> {
    let track_id = selected?;
    let track = tracks.iter().find(|t| t.track_id == track_id)?;
    CinemaAudioPipeline::new(track).ok()
}

fn title_from_path(path: &Path) -> String {
    path.file_stem()
        .and_then(|s| s.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Film")
        .to_owned()
}
