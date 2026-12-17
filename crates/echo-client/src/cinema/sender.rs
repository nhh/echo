//! Host-Wiedergabe fuer das gemeinsame Kino: liest MKV/MP4 lokal in reinem
//! Rust, transkodiert H.264/H.265 nach einheitlichem H.264 (Option A) sowie
//! alle Tonformate (AC-3, E-AC-3, DTS, AAC, MP3, FLAC, Vorbis, ALAC, Opus,
//! PCM) nach 48-kHz-Stereo-Opus, taktet alles an [`FilmClock`] und fuehrt
//! WatchTogether-Befehle aller Kanalmitglieder aus.
//!
//! Die Verarbeitung laeuft in vier entkoppelten Stufen auf eigenen Threads:
//! 1. `echo-cinema-demux`: Datei/NAS-Lesen (4-MiB-Puffer) + Ton-Pipeline
//! 2. `echo-cinema-vdec`: H.264/H.265-Dekodierung + 10-Bit/HDR-Skalierung
//! 3. `echo-cinema-venc`: H.264-Enkodierung fuer das Netz
//! 4. `echo-cinema-host`: Taktung an `FilmClock`, Versand und lokale Vorschau
//!
//! So bestimmt nur noch die langsamste Einzelstufe den Durchsatz statt der
//! Summe aller Stufen, und NAS-Latenzen blockieren nie die Bildausgabe.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU16, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender, TrySendError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use echo_core::{Queued, Session, VideoUplink};
use echo_media::cinema::{
    CinemaAudioPipeline, CinemaVideoDecoder, DecodedVideoFrame, EncodedAudioFrame, FilmClock,
    MediaFile, MediaInfo, MediaPacket,
};
use echo_media::video::{
    DecodedPicture, EncodedPicture, I420, VideoEncoder, VideoQuality, VideoSize, i420_to_bgra,
};
use echo_media::voice::PictureClock as _;
use echo_protocol::{AudioTrackDto, CinemaActionDto, CinemaCommand, CinemaStateDto, StreamKind};
use parking_lot::Mutex;

use super::{CinemaAudioOut, CinemaPictureClock};
use crate::voice::WakeCell;

/// So oft wird der Filmzustand im Kanal aufgefrischt (Zeitleiste + Drift).
const STATE_HEARTBEAT: Duration = Duration::from_secs(2);

/// Ton laeuft dem Bild leicht voraus, damit `MusicMixer` immer Vorrat hat.
const AUDIO_LEAD_MS: u64 = 240;

/// Kapazitaet der Pipeline-Kanaele zwischen den Stufen.
const RAW_VIDEO_QUEUE: usize = 32;
const DECODED_VIDEO_QUEUE: usize = 12;
const ENCODED_VIDEO_QUEUE: usize = 16;
const ENCODED_AUDIO_QUEUE: usize = 128;

/// Hoechster lokaler Vorrat im Host-Takter, damit Pause keine unbegrenzte
/// Warteschlange aufbaut, sondern sauber Rueckstau in die Pipeline gibt.
const MAX_HOST_VIDEO_BUFFER: usize = 24;
const MAX_HOST_AUDIO_BUFFER: usize = 128;

/// Vorlauf an fertigen Videobildern vor dem Anlaufen (Start, Seek, Rebuffer).
const PREBUFFER_FRAMES: usize = 4;

/// Hoechste Wartezeit beim Anlaufen, falls eine sehr kurze Datei weniger
/// Bilder liefert als `PREBUFFER_FRAMES`.
const MAX_PREBUFFER_WAIT: Duration = Duration::from_millis(400);

/// Bleibt der Videopuffer laenger leer, pausiert die Filmuhr sauber zum
/// Nachpuffern, statt dem Bild davonzulaufen.
const REBUFFER_STALL: Duration = Duration::from_millis(300);

/// Kurze Pause beim Rueckstau in einem vollen Pipeline-Kanal, damit Stop
/// oder Seek innerhalb von Millisekunden abbrechen koennen.
const BACKPRESSURE_POLL: Duration = Duration::from_millis(2);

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

// --- Pipeline-Nachrichten & gemeinsamer Steuerzustand -----------------------

struct PipelineControl {
    stop: AtomicBool,
    generation: AtomicU64,
    quality: AtomicU8,
    keyframe: AtomicBool,
}

impl PipelineControl {
    fn new(quality: VideoQuality) -> Arc<Self> {
        Arc::new(Self {
            stop: AtomicBool::new(false),
            generation: AtomicU64::new(0),
            quality: AtomicU8::new(quality_to_u8(quality)),
            keyframe: AtomicBool::new(false),
        })
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    fn current_gen(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    fn bump_gen(&self) -> u64 {
        self.generation.fetch_add(1, Ordering::AcqRel) + 1
    }

    fn quality(&self) -> VideoQuality {
        quality_from_u8(self.quality.load(Ordering::Acquire))
    }

    fn set_quality(&self, quality: VideoQuality) {
        self.quality
            .store(quality_to_u8(quality), Ordering::Release);
    }

    fn request_keyframe(&self) {
        self.keyframe.store(true, Ordering::Release);
    }

    fn take_keyframe(&self) -> bool {
        self.keyframe.swap(false, Ordering::AcqRel)
    }
}

fn quality_to_u8(q: VideoQuality) -> u8 {
    match q {
        VideoQuality::P480 => 0,
        VideoQuality::P720 => 1,
        VideoQuality::P1080 => 2,
        VideoQuality::Source => 3,
    }
}

fn quality_from_u8(v: u8) -> VideoQuality {
    match v {
        0 => VideoQuality::P480,
        1 => VideoQuality::P720,
        3 => VideoQuality::Source,
        _ => VideoQuality::P1080,
    }
}

enum DemuxCmd {
    Seek {
        generation: u64,
        target_ms: u64,
        audio_track: Option<u32>,
    },
    Stop,
}

enum RawVideoMsg {
    Packet {
        generation: u64,
        pts_ms: u64,
        keyframe: bool,
        data: Vec<u8>,
    },
    Reset {
        generation: u64,
    },
    Eof {
        generation: u64,
    },
}

enum DecodedMsg {
    Frame {
        generation: u64,
        frame: DecodedVideoFrame,
    },
    Reset,
    Eof {
        generation: u64,
    },
}

struct ReadyVideo {
    generation: u64,
    pts_ms: u64,
    width: u32,
    height: u32,
    encoded: EncodedPicture,
    preview: I420,
}

enum EncodedVideoMsg {
    Frame(ReadyVideo),
    Eof { generation: u64 },
}

struct ReadyAudio {
    generation: u64,
    frame: EncodedAudioFrame,
}

/// Sendet in einen begrenzten Kanal, bricht aber sofort ab, wenn `stop` gesetzt
/// oder `generation` ueberholt wurde (verhindert Deadlocks bei Seek/Stop).
fn send_guarded<T>(tx: &SyncSender<T>, mut item: T, ctrl: &PipelineControl, item_gen: u64) -> bool {
    loop {
        if ctrl.stopped() || ctrl.current_gen() != item_gen {
            return false;
        }
        match tx.try_send(item) {
            Ok(()) => return true,
            Err(TrySendError::Full(returned)) => {
                item = returned;
                thread::sleep(BACKPRESSURE_POLL);
            }
            Err(TrySendError::Disconnected(_)) => return false,
        }
    }
}

/// Demux-Sendehelfer, der bei vollem Kanal zusaetzlich auf `DemuxCmd` achtet.
fn send_from_demux<T>(
    tx: &SyncSender<T>,
    mut item: T,
    ctrl: &PipelineControl,
    item_gen: u64,
    cmds: &Receiver<DemuxCmd>,
    pending_cmd: &mut Option<DemuxCmd>,
) -> bool {
    loop {
        if ctrl.stopped() || ctrl.current_gen() != item_gen {
            return false;
        }
        if let Ok(cmd) = cmds.try_recv() {
            *pending_cmd = Some(cmd);
            return false;
        }
        match tx.try_send(item) {
            Ok(()) => return true,
            Err(TrySendError::Full(returned)) => {
                item = returned;
                thread::sleep(BACKPRESSURE_POLL);
            }
            Err(TrySendError::Disconnected(_)) => return false,
        }
    }
}

// --- Stufe 1: Demux + Audio-Transkodierung ----------------------------------

struct DemuxStage {
    media: MediaFile,
    info: MediaInfo,
    cmds: Receiver<DemuxCmd>,
    raw_video_tx: SyncSender<RawVideoMsg>,
    audio_tx: SyncSender<ReadyAudio>,
    ctrl: Arc<PipelineControl>,
    errors: Sender<String>,
    active_audio: Option<u32>,
    audio: Option<CinemaAudioPipeline>,
    generation: u64,
    eof_sent: bool,
    pending_cmd: Option<DemuxCmd>,
}

impl DemuxStage {
    fn run(mut self) {
        while !self.ctrl.stopped() {
            if let Some(cmd) = self.next_command() {
                match cmd {
                    DemuxCmd::Stop => break,
                    DemuxCmd::Seek {
                        generation,
                        target_ms,
                        audio_track,
                    } => {
                        self.handle_seek(generation, target_ms, audio_track);
                        continue;
                    }
                }
            }
            if self.eof_sent {
                continue;
            }
            if self.ctrl.current_gen() != self.generation {
                thread::sleep(BACKPRESSURE_POLL);
                continue;
            }
            self.pump_packet();
        }
    }

    fn next_command(&mut self) -> Option<DemuxCmd> {
        if let Some(cmd) = self.pending_cmd.take() {
            return Some(cmd);
        }
        if self.eof_sent {
            match self.cmds.recv_timeout(Duration::from_millis(20)) {
                Ok(c) => Some(c),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => Some(DemuxCmd::Stop),
            }
        } else {
            self.cmds.try_recv().ok()
        }
    }

    fn handle_seek(&mut self, generation: u64, target_ms: u64, audio_track: Option<u32>) {
        self.generation = generation;
        self.eof_sent = false;
        if let Some(tid) = audio_track
            && self.active_audio != Some(tid)
        {
            self.media.select_audio(tid);
            self.active_audio = self.media.active_audio();
            self.audio = build_audio_pipeline(&self.info.audio_tracks, self.active_audio);
        }
        if let Err(err) = self.media.seek(Duration::from_millis(target_ms)) {
            let _ = self.errors.send(err.to_string());
        }
        if let Some(audio) = &mut self.audio {
            audio.reset();
        }
        let _ = send_from_demux(
            &self.raw_video_tx,
            RawVideoMsg::Reset { generation },
            &self.ctrl,
            generation,
            &self.cmds,
            &mut self.pending_cmd,
        );
    }

    fn pump_packet(&mut self) {
        let generation = self.generation;
        match self.media.next_packet() {
            Ok(Some(MediaPacket::Video {
                pts_ms,
                keyframe,
                data,
            })) => {
                let msg = RawVideoMsg::Packet {
                    generation,
                    pts_ms,
                    keyframe,
                    data,
                };
                send_from_demux(
                    &self.raw_video_tx,
                    msg,
                    &self.ctrl,
                    generation,
                    &self.cmds,
                    &mut self.pending_cmd,
                );
            }
            Ok(Some(MediaPacket::Audio { pts_ms, data, .. })) => {
                if let Some(audio) = &mut self.audio
                    && audio.push(&data, pts_ms).is_ok()
                {
                    while let Some(frame) = audio.next_frame() {
                        if !send_from_demux(
                            &self.audio_tx,
                            ReadyAudio { generation, frame },
                            &self.ctrl,
                            generation,
                            &self.cmds,
                            &mut self.pending_cmd,
                        ) {
                            break;
                        }
                    }
                }
            }
            Ok(None) => {
                let _ = send_from_demux(
                    &self.raw_video_tx,
                    RawVideoMsg::Eof { generation },
                    &self.ctrl,
                    generation,
                    &self.cmds,
                    &mut self.pending_cmd,
                );
                self.eof_sent = true;
            }
            Err(err) => {
                let _ = self.errors.send(err.to_string());
                let _ = send_from_demux(
                    &self.raw_video_tx,
                    RawVideoMsg::Eof { generation },
                    &self.ctrl,
                    generation,
                    &self.cmds,
                    &mut self.pending_cmd,
                );
                self.eof_sent = true;
            }
        }
    }
}

// --- Stufe 2: H.264/H.265-Dekodierung + Skalierung --------------------------

fn run_vdec_stage(
    mut decoder: CinemaVideoDecoder,
    source_size: VideoSize,
    initial_quality: VideoQuality,
    raw_rx: &Receiver<RawVideoMsg>,
    decoded_tx: &SyncSender<DecodedMsg>,
    ctrl: &PipelineControl,
) {
    let mut current_quality = initial_quality;
    let mut active_gen = 0u64;

    while !ctrl.stopped() {
        let msg = match raw_rx.recv_timeout(Duration::from_millis(20)) {
            Ok(m) => m,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };

        let want_quality = ctrl.quality();
        if want_quality != current_quality {
            current_quality = want_quality;
            decoder.set_target(want_quality.fit(source_size));
        }

        match msg {
            RawVideoMsg::Reset { generation } => {
                decoder.reset();
                active_gen = generation;
                let _ = send_guarded(decoded_tx, DecodedMsg::Reset, ctrl, generation);
            }
            RawVideoMsg::Packet {
                generation,
                pts_ms,
                keyframe,
                data,
            } => {
                if generation != ctrl.current_gen() {
                    continue;
                }
                if generation != active_gen {
                    decoder.reset();
                    active_gen = generation;
                }
                if decoder.push(&data, pts_ms, keyframe).is_ok() {
                    while let Some(frame) = decoder.next_frame() {
                        if !send_guarded(
                            decoded_tx,
                            DecodedMsg::Frame { generation, frame },
                            ctrl,
                            generation,
                        ) {
                            break;
                        }
                    }
                }
            }
            RawVideoMsg::Eof { generation } => {
                if generation != ctrl.current_gen() {
                    continue;
                }
                decoder.flush();
                while let Some(frame) = decoder.next_frame() {
                    if !send_guarded(
                        decoded_tx,
                        DecodedMsg::Frame { generation, frame },
                        ctrl,
                        generation,
                    ) {
                        break;
                    }
                }
                let _ = send_guarded(decoded_tx, DecodedMsg::Eof { generation }, ctrl, generation);
            }
        }
    }
}

// --- Stufe 3: H.264-Netz-Enkodierung ----------------------------------------

fn run_venc_stage(
    mut encoder: VideoEncoder,
    fps: u32,
    decoded_rx: &Receiver<DecodedMsg>,
    encoded_tx: &SyncSender<EncodedVideoMsg>,
    ctrl: &PipelineControl,
    errors: &Sender<String>,
) {
    while !ctrl.stopped() {
        let msg = match decoded_rx.recv_timeout(Duration::from_millis(20)) {
            Ok(m) => m,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };

        match msg {
            DecodedMsg::Reset => encoder.request_keyframe(),
            DecodedMsg::Eof { generation } => {
                if generation == ctrl.current_gen() {
                    let _ = send_guarded(
                        encoded_tx,
                        EncodedVideoMsg::Eof { generation },
                        ctrl,
                        generation,
                    );
                }
            }
            DecodedMsg::Frame { generation, frame } => {
                if generation != ctrl.current_gen() {
                    continue;
                }
                let want_size = VideoSize {
                    width: u32::try_from(frame.picture.width).unwrap_or(u32::MAX),
                    height: u32::try_from(frame.picture.height).unwrap_or(u32::MAX),
                };
                if encoder.size() != want_size {
                    match VideoEncoder::new(want_size, fps) {
                        Ok(fresh) => encoder = fresh,
                        Err(err) => {
                            let _ = errors.send(err.to_string());
                            continue;
                        }
                    }
                }
                if ctrl.take_keyframe() {
                    encoder.request_keyframe();
                }
                let packet = match encoder.encode(&frame.picture) {
                    Ok(enc) => enc,
                    Err(err) => {
                        let _ = errors.send(err.to_string());
                        continue;
                    }
                };
                let size = encoder.size();
                let ready = ReadyVideo {
                    generation,
                    pts_ms: frame.pts_ms,
                    width: size.width,
                    height: size.height,
                    encoded: packet,
                    preview: frame.picture,
                };
                let _ = send_guarded(encoded_tx, EncodedVideoMsg::Frame(ready), ctrl, generation);
            }
        }
    }
}

// --- Stufe 4: Host-Taktung & WatchTogether ----------------------------------

struct PipelineWorkers {
    ctrl: Arc<PipelineControl>,
    demux_cmds: Sender<DemuxCmd>,
    encoded_rx: Receiver<EncodedVideoMsg>,
    audio_rx: Receiver<ReadyAudio>,
    handles: [JoinHandle<()>; 3],
}

fn spawn_pipeline(
    media: MediaFile,
    info: &MediaInfo,
    quality: VideoQuality,
    errors: &Sender<String>,
) -> Result<PipelineWorkers, String> {
    let source_size = VideoSize {
        width: info.video.width.max(2),
        height: info.video.height.max(2),
    };
    let target_size = quality.fit(source_size);
    let fps = info.video.fps.clamp(1, 60);
    let decoder = CinemaVideoDecoder::new(&info.video, target_size).map_err(|e| e.to_string())?;
    let encoder = VideoEncoder::new(target_size, fps).map_err(|e| e.to_string())?;

    let ctrl = PipelineControl::new(quality);
    let (demux_cmds, demux_cmd_rx) = mpsc::channel();
    let (raw_video_tx, raw_video_rx) = mpsc::sync_channel(RAW_VIDEO_QUEUE);
    let (decoded_tx, decoded_rx) = mpsc::sync_channel(DECODED_VIDEO_QUEUE);
    let (encoded_tx, encoded_rx) = mpsc::sync_channel(ENCODED_VIDEO_QUEUE);
    let (audio_tx, audio_rx) = mpsc::sync_channel(ENCODED_AUDIO_QUEUE);

    let active_audio = media.active_audio();
    let audio = build_audio_pipeline(&info.audio_tracks, active_audio);
    let demux = DemuxStage {
        media,
        info: info.clone(),
        cmds: demux_cmd_rx,
        raw_video_tx,
        audio_tx,
        ctrl: Arc::clone(&ctrl),
        errors: errors.clone(),
        active_audio,
        audio,
        generation: 0,
        eof_sent: false,
        pending_cmd: None,
    };

    let demux_handle = thread::Builder::new()
        .name("echo-cinema-demux".into())
        .spawn(move || demux.run())
        .map_err(|e| format!("Demux-Thread fehlgeschlagen: {e}"))?;

    let vdec_handle = {
        let ctrl = Arc::clone(&ctrl);
        thread::Builder::new()
            .name("echo-cinema-vdec".into())
            .spawn(move || {
                run_vdec_stage(
                    decoder,
                    source_size,
                    quality,
                    &raw_video_rx,
                    &decoded_tx,
                    &ctrl,
                );
            })
            .map_err(|e| format!("Decoder-Thread fehlgeschlagen: {e}"))?
    };

    let venc_handle = {
        let ctrl = Arc::clone(&ctrl);
        let errors = errors.clone();
        thread::Builder::new()
            .name("echo-cinema-venc".into())
            .spawn(move || {
                run_venc_stage(encoder, fps, &decoded_rx, &encoded_tx, &ctrl, &errors);
            })
            .map_err(|e| format!("Encoder-Thread fehlgeschlagen: {e}"))?
    };

    Ok(PipelineWorkers {
        ctrl,
        demux_cmds,
        encoded_rx,
        audio_rx,
        handles: [demux_handle, vdec_handle, venc_handle],
    })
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
        let active_audio = media.active_audio();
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

        let workers = spawn_pipeline(media, &info, self.quality, &self.errors)?;
        let ctrl = Arc::clone(&workers.ctrl);
        let handles = workers.handles;

        let mut player = PlaybackLoop {
            ctx: self,
            stream_id,
            uplink,
            info,
            audio_dtos,
            active_audio,
            ctrl: workers.ctrl,
            demux_cmds: workers.demux_cmds,
            encoded_rx: workers.encoded_rx,
            audio_rx: workers.audio_rx,
            generation: 0,
            film_clock: FilmClock::default(),
            pending_video: VecDeque::new(),
            pending_audio: VecDeque::new(),
            local_audio_seq: 0,
            last_action: None,
            last_broadcast: Instant::now()
                .checked_sub(STATE_HEARTBEAT)
                .unwrap_or_else(Instant::now),
            last_drop_keyframe: None,
            last_presented: None,
            phase: PlaybackPhase::Buffering(Instant::now()),
            eof: false,
            stopped: false,
        };
        player.film_clock.begin(Instant::now());
        player.broadcast_state();
        player.drive();

        ctrl.stop.store(true, Ordering::Release);
        let _ = player.demux_cmds.send(DemuxCmd::Stop);
        drop(player);
        for handle in handles {
            let _ = handle.join();
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum PlaybackPhase {
    Buffering(Instant),
    Playing,
    Paused { awaiting_still: bool },
}

impl PlaybackPhase {
    fn is_paused(self) -> bool {
        matches!(self, Self::Paused { .. })
    }
}

struct PlaybackLoop<'a> {
    ctx: &'a WorkerContext,
    stream_id: u16,
    uplink: VideoUplink,
    info: MediaInfo,
    audio_dtos: Vec<AudioTrackDto>,
    active_audio: Option<u32>,
    ctrl: Arc<PipelineControl>,
    demux_cmds: Sender<DemuxCmd>,
    encoded_rx: Receiver<EncodedVideoMsg>,
    audio_rx: Receiver<ReadyAudio>,
    generation: u64,
    film_clock: FilmClock,
    pending_video: VecDeque<ReadyVideo>,
    pending_audio: VecDeque<EncodedAudioFrame>,
    local_audio_seq: u16,
    last_action: Option<CinemaActionDto>,
    last_broadcast: Instant,
    last_drop_keyframe: Option<Instant>,
    last_presented: Option<Instant>,
    phase: PlaybackPhase,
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
            self.drain_pipeline();

            match self.phase {
                PlaybackPhase::Paused { awaiting_still } => {
                    self.step_paused(awaiting_still);
                    continue;
                }
                PlaybackPhase::Buffering(since) => {
                    if !self.step_buffering(since) {
                        continue;
                    }
                }
                PlaybackPhase::Playing => {}
            }

            self.emit_due_audio();
            let sent_video = self.emit_due_video();

            if !sent_video
                && self.pending_video.is_empty()
                && !self.eof
                && self
                    .last_presented
                    .is_some_and(|t| t.elapsed() >= REBUFFER_STALL)
            {
                let _ = self.film_clock.hold(Instant::now());
                self.ctx.clock.pause(self.stream_id);
                self.ctx.audio_out.forget(self.stream_id);
                self.phase = PlaybackPhase::Buffering(Instant::now());
                continue;
            }

            if self.eof && self.pending_video.is_empty() && self.pending_audio.is_empty() {
                self.finish_playback();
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

    fn step_paused(&mut self, awaiting_still: bool) {
        self.ctx.clock.pause(self.stream_id);
        if awaiting_still && let Some(frame) = self.pending_video.pop_front() {
            self.phase = PlaybackPhase::Paused {
                awaiting_still: false,
            };
            self.film_clock.hold_at(Duration::from_millis(frame.pts_ms));
            self.present_video(&frame, false);
            self.broadcast_state();
        }
        if self.last_broadcast.elapsed() >= STATE_HEARTBEAT {
            self.broadcast_state();
        }
        thread::sleep(Duration::from_millis(16));
    }

    /// Prueft ob genug Vorlauf da ist; liefert `true`, sobald die Wiedergabe startet.
    fn step_buffering(&mut self, since: Instant) -> bool {
        let enough = self.pending_video.len() >= PREBUFFER_FRAMES
            || (self.eof && !self.pending_video.is_empty())
            || (!self.pending_video.is_empty() && since.elapsed() >= MAX_PREBUFFER_WAIT);
        if enough {
            let start_ms = self.pending_video.front().map_or(0, |f| f.pts_ms);
            self.drop_audio_before(start_ms);
            self.film_clock
                .run_from(Duration::from_millis(start_ms), Instant::now());
            self.phase = PlaybackPhase::Playing;
            self.last_presented = Some(Instant::now());
            self.broadcast_state();
            return true;
        }
        self.ctx.clock.pause(self.stream_id);
        if self.eof && self.pending_video.is_empty() {
            self.finish_playback();
            return false;
        }
        if self.last_broadcast.elapsed() >= STATE_HEARTBEAT {
            self.broadcast_state();
        }
        thread::sleep(Duration::from_millis(4));
        false
    }

    fn finish_playback(&mut self) {
        self.phase = PlaybackPhase::Paused {
            awaiting_still: false,
        };
        self.film_clock
            .hold_at(Duration::from_millis(self.info.duration_ms));
        self.ctx.clock.pause(self.stream_id);
        self.broadcast_state();
    }

    fn drain_pipeline(&mut self) {
        let video_limit = match self.phase {
            PlaybackPhase::Paused { awaiting_still } => usize::from(awaiting_still),
            PlaybackPhase::Buffering(_) | PlaybackPhase::Playing => MAX_HOST_VIDEO_BUFFER,
        };
        while self.pending_video.len() < video_limit {
            let Ok(msg) = self.encoded_rx.try_recv() else {
                break;
            };
            match msg {
                EncodedVideoMsg::Frame(frame) if frame.generation == self.generation => {
                    self.pending_video.push_back(frame);
                }
                EncodedVideoMsg::Eof { generation } if generation == self.generation => {
                    self.eof = true;
                }
                _ => {}
            }
        }
        if !self.phase.is_paused() {
            while self.pending_audio.len() < MAX_HOST_AUDIO_BUFFER {
                let Ok(audio) = self.audio_rx.try_recv() else {
                    break;
                };
                if audio.generation == self.generation {
                    self.pending_audio.push_back(audio.frame);
                }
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
                HostCommand::Keyframe => self.ctrl.request_keyframe(),
                HostCommand::SetQuality(q) => self.ctrl.set_quality(q),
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
                if self.phase.is_paused() {
                    if self.eof && self.pending_video.is_empty() {
                        self.seek_to(0, true, None);
                    } else {
                        let pos = self.film_clock.position(now);
                        self.film_clock.run_from(pos, now);
                        self.phase = PlaybackPhase::Playing;
                        self.last_presented = Some(now);
                        self.ctrl.request_keyframe();
                    }
                }
            }
            CinemaCommand::Pause => {
                self.phase = PlaybackPhase::Paused {
                    awaiting_still: false,
                };
                let _ = self.film_clock.hold(now);
                self.ctx.clock.pause(self.stream_id);
                self.ctx.audio_out.forget(self.stream_id);
            }
            CinemaCommand::Seek { position_ms } => {
                let target = (*position_ms).min(self.info.duration_ms);
                self.seek_to(target, !self.phase.is_paused(), None);
            }
            CinemaCommand::SelectAudio { track_id } => {
                self.switch_audio(*track_id);
            }
        }
        self.last_action = Some(CinemaActionDto { by_name, command });
        self.broadcast_state();
    }

    fn seek_to(&mut self, target_ms: u64, resume: bool, audio_track: Option<u32>) {
        self.generation = self.ctrl.bump_gen();
        self.pending_video.clear();
        self.pending_audio.clear();
        self.ctx.audio_out.forget(self.stream_id);
        self.ctx.clock.pause(self.stream_id);
        self.eof = false;
        self.last_presented = None;

        let target = Duration::from_millis(target_ms);
        self.film_clock.hold_at(target);
        self.phase = if resume {
            PlaybackPhase::Buffering(Instant::now())
        } else {
            PlaybackPhase::Paused {
                awaiting_still: true,
            }
        };

        let _ = self.demux_cmds.send(DemuxCmd::Seek {
            generation: self.generation,
            target_ms,
            audio_track,
        });
    }

    fn switch_audio(&mut self, track_id: u32) {
        if self.active_audio == Some(track_id) {
            return;
        }
        if !self
            .info
            .audio_tracks
            .iter()
            .any(|t| t.track_id == track_id)
        {
            return;
        }
        self.active_audio = Some(track_id);
        let pos = self.position_ms();
        let resume = !self.phase.is_paused();
        self.seek_to(pos, resume, Some(track_id));
    }

    fn drop_audio_before(&mut self, pts_ms: u64) {
        while let Some(front) = self.pending_audio.front() {
            if front.pts_ms + 40 < pts_ms {
                self.pending_audio.pop_front();
            } else {
                break;
            }
        }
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
        self.last_presented = Some(Instant::now());
        true
    }

    fn present_video(&mut self, frame: &ReadyVideo, update_clock: bool) {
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
                self.ctrl.request_keyframe();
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
            .map_or(4, |f| f.pts_ms.saturating_sub(now_ms));
        Duration::from_millis(next_video.clamp(1, 8))
    }

    fn broadcast_state(&mut self) {
        let dto = CinemaStateDto {
            stream_id: self.stream_id,
            title: self.ctx.title.clone(),
            duration_ms: self.info.duration_ms,
            position_ms: self.position_ms().min(self.info.duration_ms),
            paused: self.phase.is_paused(),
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
