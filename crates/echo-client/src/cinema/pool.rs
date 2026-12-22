//! Mehrkern-Pools fuer Video-Dekodierung und H.264-Enkodierung im Kino-Host.
//!
//! Beide Pools arbeiten nach demselben **Streaming-GOP-Parallel**-Prinzip:
//! - Sobald das erste Bild eines GOP eintrifft, beginnt ein freier Worker sofort
//!   und schiebt fertige Bilder einzeln in einen GOP-Ausgabekanal — dadurch
//!   entsteht **keine zusaetzliche Start- oder Seek-Latenz**.
//! - Waehrend der Sammler (`collect`) noch GOP #0 bildweise ausliefert,
//!   arbeiten Worker 1..N bereits parallel an GOP #1..N.
//! - Der Dekodierer-Pool teilt nur an echten geschlossenen IDR-Schnitten
//!   (H.264 NAL 5, H.265 NAL 19/20), nie an offenen H.265-CRA-GOPs (NAL 21),
//!   damit keine RASL-Bilder verloren gehen.
//! - Der Enkodierer-Pool erzeugt immer eigene geschlossene IDR-GOPs (je ~1 s)
//!   und skaliert dadurch fuer jeden Film (auch offene H.265-Streams) linear
//!   ueber bis zu 4 Kerne.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use echo_media::cinema::{
    CinemaVideoDecoder, DecodedVideoFrame, VideoTrackInfo, is_closed_idr_packet, nal_length_size,
};
use echo_media::video::{VideoEncoder, VideoQuality, VideoSize};

use super::demux::{PipelineControl, RawVideoMsg, send_guarded};
use super::sender::{DecodedMsg, EncodedVideoMsg, ReadyVideo};

/// Mindestzahl Pakete im laufenden Decoder-GOP, bevor bei einem IDR auf den
/// naechsten Worker gewechselt wird (verhindert Mikro-GOPs bei Szenenschnitten).
const MIN_DECODE_GOP_PACKETS: usize = 12;

/// Puffer je Worker-Eingang; klein genug fuer schnelle Seek-Abbrueche.
const WORKER_INPUT_CAP: usize = 16;

/// Hoechstens so viele Worker laufen fuer den H.264-Encoder parallel.
const MAX_ENCODER_WORKERS: usize = 4;

/// Hoechstens so viele Worker laufen fuer geschlossene Decoder-GOPs parallel.
const MAX_DECODER_WORKERS: usize = 3;

#[must_use]
pub(super) fn encoder_worker_count() -> usize {
    let cores = thread::available_parallelism().map_or(2, std::num::NonZero::get);
    (cores / 2).clamp(2, MAX_ENCODER_WORKERS)
}

#[must_use]
pub(super) fn decoder_worker_count() -> usize {
    let cores = thread::available_parallelism().map_or(2, std::num::NonZero::get);
    (cores / 4).clamp(2, MAX_DECODER_WORKERS)
}

// --- Geschlossener GOP-paralleler Video-Decoder-Pool ------------------------

enum DecJob {
    StartGop {
        generation: u64,
        out_tx: SyncSender<DecodedVideoFrame>,
    },
    Packet {
        generation: u64,
        pts_ms: u64,
        keyframe: bool,
        data: Vec<u8>,
    },
    FlushGop {
        generation: u64,
    },
}

enum DecCollectorItem {
    Reset {
        generation: u64,
    },
    Gop {
        generation: u64,
        rx: Receiver<DecodedVideoFrame>,
    },
    Eof {
        generation: u64,
    },
}

pub(super) fn spawn_decoder_pool(
    track: &VideoTrackInfo,
    source_size: VideoSize,
    initial_quality: VideoQuality,
    raw_rx: Receiver<RawVideoMsg>,
    decoded_tx: SyncSender<DecodedMsg>,
    ctrl: &Arc<PipelineControl>,
) -> Result<Vec<JoinHandle<()>>, String> {
    let worker_count = decoder_worker_count();
    let target_size = initial_quality.fit(source_size);
    let length_size = nal_length_size(track);
    let codec = track.codec;

    let mut handles = Vec::with_capacity(worker_count + 2);
    let mut worker_txs = Vec::with_capacity(worker_count);

    for idx in 0..worker_count {
        let decoder = CinemaVideoDecoder::new(track, target_size).map_err(|e| e.to_string())?;
        let (tx, rx) = mpsc::sync_channel::<DecJob>(WORKER_INPUT_CAP);
        worker_txs.push(tx);
        let ctrl = Arc::clone(ctrl);
        let handle = thread::Builder::new()
            .name(format!("echo-cinema-vdec-{idx}"))
            .spawn(move || {
                run_decoder_worker(decoder, source_size, initial_quality, &rx, &ctrl);
            })
            .map_err(|e| format!("Decoder-Worker fehlgeschlagen: {e}"))?;
        handles.push(handle);
    }

    let (collect_tx, collect_rx) = mpsc::sync_channel::<DecCollectorItem>(worker_count + 1);
    {
        let ctrl = Arc::clone(ctrl);
        let handle = thread::Builder::new()
            .name("echo-cinema-vdec-dispatch".into())
            .spawn(move || {
                run_decoder_dispatch(codec, length_size, &raw_rx, &worker_txs, &collect_tx, &ctrl);
            })
            .map_err(|e| format!("Decoder-Dispatcher fehlgeschlagen: {e}"))?;
        handles.push(handle);
    }
    {
        let ctrl = Arc::clone(ctrl);
        let handle = thread::Builder::new()
            .name("echo-cinema-vdec-collect".into())
            .spawn(move || {
                run_decoder_collector(&collect_rx, &decoded_tx, &ctrl);
            })
            .map_err(|e| format!("Decoder-Sammler fehlgeschlagen: {e}"))?;
        handles.push(handle);
    }

    Ok(handles)
}

struct DecoderDispatch<'a> {
    codec: echo_media::cinema::VideoCodec,
    length_size: usize,
    workers: &'a [SyncSender<DecJob>],
    collect_tx: &'a SyncSender<DecCollectorItem>,
    ctrl: &'a PipelineControl,
    active_worker: usize,
    gop_open: bool,
    gop_gen: u64,
    packets_in_gop: usize,
}

impl DecoderDispatch<'_> {
    fn close_gop(&mut self) {
        if self.gop_open {
            let _ = send_guarded(
                &self.workers[self.active_worker],
                DecJob::FlushGop {
                    generation: self.gop_gen,
                },
                self.ctrl,
                self.gop_gen,
            );
            self.gop_open = false;
        }
    }

    fn open_gop(&mut self, generation: u64, rotate: bool) -> bool {
        if self.gop_open {
            self.close_gop();
            if rotate {
                self.active_worker = (self.active_worker + 1) % self.workers.len();
            }
        }
        let (out_tx, out_rx) = mpsc::sync_channel::<DecodedVideoFrame>(24);
        if !send_guarded(
            self.collect_tx,
            DecCollectorItem::Gop {
                generation,
                rx: out_rx,
            },
            self.ctrl,
            generation,
        ) {
            return false;
        }
        if !send_guarded(
            &self.workers[self.active_worker],
            DecJob::StartGop { generation, out_tx },
            self.ctrl,
            generation,
        ) {
            return false;
        }
        self.gop_open = true;
        self.gop_gen = generation;
        self.packets_in_gop = 0;
        true
    }

    fn handle(&mut self, msg: RawVideoMsg) {
        match msg {
            RawVideoMsg::Reset { generation } => {
                self.close_gop();
                self.packets_in_gop = 0;
                self.active_worker = 0;
                let _ = send_guarded(
                    self.collect_tx,
                    DecCollectorItem::Reset { generation },
                    self.ctrl,
                    generation,
                );
            }
            RawVideoMsg::Packet {
                generation,
                pts_ms,
                keyframe,
                data,
            } => {
                if generation != self.ctrl.current_gen() {
                    return;
                }
                let starts_closed_gop = self.gop_open
                    && self.packets_in_gop >= MIN_DECODE_GOP_PACKETS
                    && keyframe
                    && is_closed_idr_packet(self.codec, self.length_size, &data);

                if (!self.gop_open || self.gop_gen != generation || starts_closed_gop)
                    && !self.open_gop(generation, starts_closed_gop)
                {
                    return;
                }
                self.packets_in_gop += 1;
                let _ = send_guarded(
                    &self.workers[self.active_worker],
                    DecJob::Packet {
                        generation,
                        pts_ms,
                        keyframe,
                        data,
                    },
                    self.ctrl,
                    generation,
                );
            }
            RawVideoMsg::Eof { generation } => {
                if generation != self.ctrl.current_gen() {
                    return;
                }
                self.close_gop();
                let _ = send_guarded(
                    self.collect_tx,
                    DecCollectorItem::Eof { generation },
                    self.ctrl,
                    generation,
                );
            }
        }
    }
}

fn run_decoder_dispatch(
    codec: echo_media::cinema::VideoCodec,
    length_size: usize,
    raw_rx: &Receiver<RawVideoMsg>,
    workers: &[SyncSender<DecJob>],
    collect_tx: &SyncSender<DecCollectorItem>,
    ctrl: &PipelineControl,
) {
    let mut dispatch = DecoderDispatch {
        codec,
        length_size,
        workers,
        collect_tx,
        ctrl,
        active_worker: 0,
        gop_open: false,
        gop_gen: 0,
        packets_in_gop: 0,
    };

    while !ctrl.stopped() {
        match raw_rx.recv_timeout(Duration::from_millis(20)) {
            Ok(msg) => dispatch.handle(msg),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
}

fn run_decoder_worker(
    mut decoder: CinemaVideoDecoder,
    source_size: VideoSize,
    initial_quality: VideoQuality,
    jobs: &Receiver<DecJob>,
    ctrl: &PipelineControl,
) {
    let mut current_quality = initial_quality;
    let mut current_out: Option<(u64, SyncSender<DecodedVideoFrame>)> = None;

    while !ctrl.stopped() {
        let job = match jobs.recv_timeout(Duration::from_millis(20)) {
            Ok(j) => j,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };

        let want_quality = ctrl.quality();
        if want_quality != current_quality {
            current_quality = want_quality;
            decoder.set_target(want_quality.fit(source_size));
        }

        match job {
            DecJob::StartGop { generation, out_tx } => {
                decoder.reset();
                current_out = Some((generation, out_tx));
            }
            DecJob::Packet {
                generation,
                pts_ms,
                keyframe,
                data,
            } => {
                if generation != ctrl.current_gen() {
                    current_out = None;
                    continue;
                }
                let Some((out_gen, ref out_tx)) = current_out else {
                    continue;
                };
                if out_gen != generation {
                    continue;
                }
                if decoder.push(&data, pts_ms, keyframe).is_ok() {
                    while let Some(frame) = decoder.next_frame() {
                        if !send_guarded(out_tx, frame, ctrl, generation) {
                            current_out = None;
                            break;
                        }
                    }
                }
            }
            DecJob::FlushGop { generation } => {
                if let Some((out_gen, out_tx)) = current_out.take()
                    && out_gen == generation
                    && generation == ctrl.current_gen()
                {
                    decoder.flush();
                    while let Some(frame) = decoder.next_frame() {
                        if !send_guarded(&out_tx, frame, ctrl, generation) {
                            break;
                        }
                    }
                }
            }
        }
    }
}

fn run_decoder_collector(
    collect_rx: &Receiver<DecCollectorItem>,
    decoded_tx: &SyncSender<DecodedMsg>,
    ctrl: &PipelineControl,
) {
    while !ctrl.stopped() {
        let item = match collect_rx.recv_timeout(Duration::from_millis(20)) {
            Ok(i) => i,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };

        match item {
            DecCollectorItem::Reset { generation } => {
                if generation == ctrl.current_gen() {
                    let _ = send_guarded(decoded_tx, DecodedMsg::Reset, ctrl, generation);
                }
            }
            DecCollectorItem::Eof { generation } => {
                if generation == ctrl.current_gen() {
                    let _ =
                        send_guarded(decoded_tx, DecodedMsg::Eof { generation }, ctrl, generation);
                }
            }
            DecCollectorItem::Gop { generation, rx } => {
                while !ctrl.stopped() && generation == ctrl.current_gen() {
                    match rx.recv_timeout(Duration::from_millis(20)) {
                        Ok(frame) => {
                            if !send_guarded(
                                decoded_tx,
                                DecodedMsg::Frame { generation, frame },
                                ctrl,
                                generation,
                            ) {
                                break;
                            }
                        }
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
            }
        }
    }
}

// --- Streaming-GOP-paralleler H.264-Encoder-Pool ----------------------------

enum EncJob {
    StartGop {
        generation: u64,
        out_tx: SyncSender<ReadyVideo>,
    },
    Frame {
        generation: u64,
        frame: DecodedVideoFrame,
    },
    EndGop,
}

enum EncCollectorItem {
    Gop {
        generation: u64,
        rx: Receiver<ReadyVideo>,
    },
    Eof {
        generation: u64,
    },
}

pub(super) fn spawn_encoder_pool(
    initial_size: VideoSize,
    fps: u32,
    decoded_rx: Receiver<DecodedMsg>,
    encoded_tx: SyncSender<EncodedVideoMsg>,
    ctrl: &Arc<PipelineControl>,
    errors: &Sender<String>,
) -> Result<Vec<JoinHandle<()>>, String> {
    let worker_count = encoder_worker_count();
    let gop_frames = fps.clamp(12, 48) as usize;
    let mut handles = Vec::with_capacity(worker_count + 2);
    let mut worker_txs = Vec::with_capacity(worker_count);

    for idx in 0..worker_count {
        let encoder = VideoEncoder::new(initial_size, fps).map_err(|e| e.to_string())?;
        let (tx, rx) = mpsc::sync_channel::<EncJob>(WORKER_INPUT_CAP);
        worker_txs.push(tx);
        let ctrl = Arc::clone(ctrl);
        let errors = errors.clone();
        let handle = thread::Builder::new()
            .name(format!("echo-cinema-venc-{idx}"))
            .spawn(move || {
                run_encoder_worker(encoder, fps, &rx, &ctrl, &errors);
            })
            .map_err(|e| format!("Encoder-Worker fehlgeschlagen: {e}"))?;
        handles.push(handle);
    }

    let (collect_tx, collect_rx) = mpsc::sync_channel::<EncCollectorItem>(worker_count + 1);
    {
        let ctrl = Arc::clone(ctrl);
        let handle = thread::Builder::new()
            .name("echo-cinema-venc-dispatch".into())
            .spawn(move || {
                run_encoder_dispatch(gop_frames, &decoded_rx, &worker_txs, &collect_tx, &ctrl);
            })
            .map_err(|e| format!("Encoder-Dispatcher fehlgeschlagen: {e}"))?;
        handles.push(handle);
    }
    {
        let ctrl = Arc::clone(ctrl);
        let handle = thread::Builder::new()
            .name("echo-cinema-venc-collect".into())
            .spawn(move || {
                run_encoder_collector(&collect_rx, &encoded_tx, &ctrl);
            })
            .map_err(|e| format!("Encoder-Sammler fehlgeschlagen: {e}"))?;
        handles.push(handle);
    }

    Ok(handles)
}

fn run_encoder_dispatch(
    gop_frames: usize,
    decoded_rx: &Receiver<DecodedMsg>,
    workers: &[SyncSender<EncJob>],
    collect_tx: &SyncSender<EncCollectorItem>,
    ctrl: &PipelineControl,
) {
    let mut active_worker = 0usize;
    let mut gop_open = false;
    let mut gop_gen = 0u64;
    let mut frames_in_gop = 0usize;
    let mut gop_size = (0usize, 0usize);

    while !ctrl.stopped() {
        let msg = match decoded_rx.recv_timeout(Duration::from_millis(20)) {
            Ok(m) => m,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };

        match msg {
            DecodedMsg::Reset => {
                if gop_open {
                    let _ = send_guarded(&workers[active_worker], EncJob::EndGop, ctrl, gop_gen);
                    gop_open = false;
                }
                frames_in_gop = 0;
                active_worker = 0;
            }
            DecodedMsg::Eof { generation } => {
                if generation != ctrl.current_gen() {
                    continue;
                }
                if gop_open {
                    let _ = send_guarded(&workers[active_worker], EncJob::EndGop, ctrl, gop_gen);
                    gop_open = false;
                }
                let _ = send_guarded(
                    collect_tx,
                    EncCollectorItem::Eof { generation },
                    ctrl,
                    generation,
                );
            }
            DecodedMsg::Frame { generation, frame } => {
                if generation != ctrl.current_gen() {
                    continue;
                }
                let frame_dim = (frame.picture.width, frame.picture.height);
                let need_new_gop = !gop_open
                    || gop_gen != generation
                    || frames_in_gop >= gop_frames
                    || frame_dim != gop_size
                    || ctrl.take_keyframe();

                if need_new_gop {
                    if gop_open {
                        let _ =
                            send_guarded(&workers[active_worker], EncJob::EndGop, ctrl, gop_gen);
                        active_worker = (active_worker + 1) % workers.len();
                    }
                    let (out_tx, out_rx) = mpsc::sync_channel::<ReadyVideo>(gop_frames + 2);
                    if !send_guarded(
                        collect_tx,
                        EncCollectorItem::Gop {
                            generation,
                            rx: out_rx,
                        },
                        ctrl,
                        generation,
                    ) {
                        gop_open = false;
                        continue;
                    }
                    if !send_guarded(
                        &workers[active_worker],
                        EncJob::StartGop { generation, out_tx },
                        ctrl,
                        generation,
                    ) {
                        gop_open = false;
                        continue;
                    }
                    gop_open = true;
                    gop_gen = generation;
                    frames_in_gop = 0;
                    gop_size = frame_dim;
                }

                frames_in_gop += 1;
                let _ = send_guarded(
                    &workers[active_worker],
                    EncJob::Frame { generation, frame },
                    ctrl,
                    generation,
                );
            }
        }
    }
}

fn run_encoder_worker(
    mut encoder: VideoEncoder,
    fps: u32,
    jobs: &Receiver<EncJob>,
    ctrl: &PipelineControl,
    errors: &Sender<String>,
) {
    let mut current_out: Option<(u64, SyncSender<ReadyVideo>)> = None;

    while !ctrl.stopped() {
        let job = match jobs.recv_timeout(Duration::from_millis(20)) {
            Ok(j) => j,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };

        match job {
            EncJob::StartGop { generation, out_tx } => {
                // Jeder parallele GOP beginnt zwingend mit einem IDR-Keyframe + SPS/PPS.
                encoder.request_keyframe();
                current_out = Some((generation, out_tx));
            }
            EncJob::EndGop => {
                current_out = None;
            }
            EncJob::Frame { generation, frame } => {
                if generation != ctrl.current_gen() {
                    current_out = None;
                    continue;
                }
                let Some((out_gen, ref out_tx)) = current_out else {
                    continue;
                };
                if out_gen != generation {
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
                };
                if !send_guarded(out_tx, ready, ctrl, generation) {
                    current_out = None;
                }
            }
        }
    }
}

fn run_encoder_collector(
    collect_rx: &Receiver<EncCollectorItem>,
    encoded_tx: &SyncSender<EncodedVideoMsg>,
    ctrl: &PipelineControl,
) {
    while !ctrl.stopped() {
        let item = match collect_rx.recv_timeout(Duration::from_millis(20)) {
            Ok(i) => i,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };

        match item {
            EncCollectorItem::Eof { generation } => {
                if generation == ctrl.current_gen() {
                    let _ = send_guarded(
                        encoded_tx,
                        EncodedVideoMsg::Eof { generation },
                        ctrl,
                        generation,
                    );
                }
            }
            EncCollectorItem::Gop { generation, rx } => {
                while !ctrl.stopped() && generation == ctrl.current_gen() {
                    match rx.recv_timeout(Duration::from_millis(20)) {
                        Ok(ready) => {
                            if !send_guarded(
                                encoded_tx,
                                EncodedVideoMsg::Frame(ready),
                                ctrl,
                                generation,
                            ) {
                                break;
                            }
                        }
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use echo_media::cinema::{ColorTransfer, VideoCodec};
    use echo_media::video::{I420, VideoDecoder};

    use super::*;

    #[test]
    fn encoder_pool_preserves_order_and_starts_every_gop_with_keyframe() {
        let size = VideoSize {
            width: 64,
            height: 48,
        };
        let fps = 12u32;
        let ctrl = PipelineControl::new(VideoQuality::P720);
        let (dec_tx, dec_rx) = mpsc::sync_channel(8);
        let (enc_tx, enc_rx) = mpsc::sync_channel(32);
        let (err_tx, _err_rx) = mpsc::channel();

        let handles = spawn_encoder_pool(size, fps, dec_rx, enc_tx, &ctrl, &err_tx).unwrap();

        // 30 Bilder -> 3 GOPs a 12/12/6 Bilder ueber mehrere Worker.
        for i in 0..30u64 {
            let mut pic = I420::black(64, 48);
            #[allow(clippy::cast_possible_truncation)]
            pic.y.fill(20 + (i as u8) * 4);
            dec_tx
                .send(DecodedMsg::Frame {
                    generation: 0,
                    frame: DecodedVideoFrame {
                        pts_ms: i * 40,
                        picture: pic,
                    },
                })
                .unwrap();
        }
        dec_tx.send(DecodedMsg::Eof { generation: 0 }).unwrap();

        let mut received = Vec::new();
        let mut saw_eof = false;
        while let Ok(msg) = enc_rx.recv_timeout(Duration::from_secs(5)) {
            match msg {
                EncodedVideoMsg::Frame(f) => received.push(f),
                EncodedVideoMsg::Eof { .. } => {
                    saw_eof = true;
                    break;
                }
            }
        }

        ctrl.stop();
        drop(dec_tx);
        drop(enc_rx);
        for h in handles {
            h.join().unwrap();
        }

        assert!(saw_eof);
        assert_eq!(received.len(), 30);
        // Strikte Reihenfolge + jedes GOP (Index 0, 12, 24) beginnt mit IDR.
        let mut viewer = VideoDecoder::default();
        for (idx, frame) in received.iter().enumerate() {
            assert_eq!(frame.pts_ms, idx as u64 * 40);
            if idx % 12 == 0 {
                assert!(frame.encoded.keyframe, "GOP-Anfang #{idx} muss IDR sein");
            }
            assert!(viewer.decode(&frame.encoded.data).unwrap().is_some());
        }
    }

    #[test]
    fn decoder_pool_splits_closed_h264_gops_and_preserves_order() {
        let size = VideoSize {
            width: 64,
            height: 48,
        };
        let mut source_enc = VideoEncoder::new(size, 24).unwrap();
        let mut packets = Vec::new();
        for i in 0..30u64 {
            if i == 15 {
                source_enc.request_keyframe();
            }
            let mut pic = I420::black(64, 48);
            #[allow(clippy::cast_possible_truncation)]
            pic.y.fill(30 + (i as u8) * 5);
            let encoded = source_enc.encode(&pic).unwrap();
            packets.push((i * 40, encoded.keyframe, encoded.data));
        }

        let track = VideoTrackInfo {
            track_id: 1,
            codec: VideoCodec::H264,
            width: 64,
            height: 48,
            rotation: echo_media::cinema::Rotation::None,
            fps: 24,
            color: ColorTransfer::Sdr,
            extradata: Vec::new(),
        };
        let ctrl = PipelineControl::new(VideoQuality::P720);
        let (raw_tx, raw_rx) = mpsc::sync_channel(16);
        let (dec_tx, dec_rx) = mpsc::sync_channel(32);

        let handles =
            spawn_decoder_pool(&track, size, VideoQuality::P720, raw_rx, dec_tx, &ctrl).unwrap();

        for (pts_ms, keyframe, data) in packets {
            raw_tx
                .send(RawVideoMsg::Packet {
                    generation: 0,
                    pts_ms,
                    keyframe,
                    data,
                })
                .unwrap();
        }
        raw_tx.send(RawVideoMsg::Eof { generation: 0 }).unwrap();

        let mut decoded = Vec::new();
        let mut saw_eof = false;
        while let Ok(msg) = dec_rx.recv_timeout(Duration::from_secs(5)) {
            match msg {
                DecodedMsg::Frame { frame, .. } => decoded.push(frame),
                DecodedMsg::Eof { .. } => {
                    saw_eof = true;
                    break;
                }
                DecodedMsg::Reset => {}
            }
        }

        ctrl.stop();
        drop(raw_tx);
        drop(dec_rx);
        for h in handles {
            h.join().unwrap();
        }

        assert!(saw_eof);
        assert_eq!(decoded.len(), 30);
        for (idx, frame) in decoded.iter().enumerate() {
            assert_eq!(frame.pts_ms, idx as u64 * 40);
        }
    }
}
