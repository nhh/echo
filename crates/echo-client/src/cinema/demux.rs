//! Die erste Stufe jeder Wiedergabe, fuer Kino und Videos im Chat: liest
//! Pakete aus der Datei, wandelt den Ton nach Opus und achtet auf
//! Spruenge. Dazu der gemeinsame Steuerzustand der Stufen dahinter.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, SyncSender, TrySendError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use echo_media::cinema::{
    CinemaAudioPipeline, EncodedAudioFrame, MediaFile, MediaInfo, MediaPacket,
};
use echo_media::video::VideoQuality;

/// Kurze Pause beim Rueckstau in einem vollen Pipeline-Kanal, damit Stop
/// oder Seek innerhalb von Millisekunden abbrechen koennen.
const BACKPRESSURE_POLL: Duration = Duration::from_millis(2);

pub(crate) struct PipelineControl {
    stop: AtomicBool,
    generation: AtomicU64,
    quality: AtomicU8,
    keyframe: AtomicBool,
}

impl PipelineControl {
    pub(crate) fn new(quality: VideoQuality) -> Arc<Self> {
        Arc::new(Self {
            stop: AtomicBool::new(false),
            generation: AtomicU64::new(0),
            quality: AtomicU8::new(quality.to_u8()),
            keyframe: AtomicBool::new(false),
        })
    }

    pub(crate) fn stop(&self) {
        self.stop.store(true, Ordering::Release);
    }

    pub(crate) fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    pub(crate) fn current_gen(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    pub(crate) fn bump_gen(&self) -> u64 {
        self.generation.fetch_add(1, Ordering::AcqRel) + 1
    }

    pub(crate) fn quality(&self) -> VideoQuality {
        VideoQuality::from_u8(self.quality.load(Ordering::Acquire))
    }

    pub(crate) fn set_quality(&self, quality: VideoQuality) {
        self.quality.store(quality.to_u8(), Ordering::Release);
    }

    pub(crate) fn request_keyframe(&self) {
        self.keyframe.store(true, Ordering::Release);
    }

    pub(crate) fn take_keyframe(&self) -> bool {
        self.keyframe.swap(false, Ordering::AcqRel)
    }
}

pub(crate) enum DemuxCmd {
    Seek {
        generation: u64,
        target_ms: u64,
        audio_track: Option<u32>,
    },
    Stop,
}

pub(crate) enum RawVideoMsg {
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

pub(crate) struct ReadyAudio {
    pub(crate) generation: u64,
    pub(crate) frame: EncodedAudioFrame,
}

/// Sendet in einen begrenzten Kanal, bricht aber sofort ab, wenn `stop` gesetzt
/// oder `generation` ueberholt wurde (verhindert Deadlocks bei Seek/Stop).
pub(crate) fn send_guarded<T>(
    tx: &SyncSender<T>,
    mut item: T,
    ctrl: &PipelineControl,
    item_gen: u64,
) -> bool {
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

/// Startet die Demux-Stufe auf eigenem Thread; `out` sind die Kanaele fuer
/// Bild und Ton.
pub(crate) fn spawn_demux(
    media: MediaFile,
    cmds: Receiver<DemuxCmd>,
    out: (SyncSender<RawVideoMsg>, SyncSender<ReadyAudio>),
    ctrl: Arc<PipelineControl>,
    errors: Sender<String>,
) -> Result<JoinHandle<()>, String> {
    let info = media.info().clone();
    let active_audio = media.active_audio();
    let audio = build_audio_pipeline(&info.audio_tracks, active_audio);
    let demux = DemuxStage {
        media,
        info,
        cmds,
        raw_video_tx: out.0,
        audio_tx: out.1,
        ctrl,
        errors,
        active_audio,
        audio,
        generation: 0,
        eof_sent: false,
        pending_cmd: None,
    };
    thread::Builder::new()
        .name("echo-cinema-demux".into())
        .spawn(move || demux.run())
        .map_err(|e| format!("Demux-Thread fehlgeschlagen: {e}"))
}

fn build_audio_pipeline(
    tracks: &[echo_media::cinema::AudioTrackInfo],
    selected: Option<u32>,
) -> Option<CinemaAudioPipeline> {
    let track_id = selected?;
    let track = tracks.iter().find(|t| t.track_id == track_id)?;
    CinemaAudioPipeline::new(track).ok()
}
