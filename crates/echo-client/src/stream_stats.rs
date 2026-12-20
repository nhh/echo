//! Live-Diagnosewerte (Codec, GPU/CPU-Backend, Aufloesung, FPS, Bitrate,
//! Jitter, Paketverlust, Drops, Decode-/Encode-Zeit) fuer Bildschirm-, Game-
//! und Kinostreams.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use echo_devices::video::VideoBackend;
use echo_protocol::VideoCodec;

/// Gleitendes Zeitfenster fuer FPS, Bitrate und prozentualen Paketverlust.
const RATE_WINDOW: Duration = Duration::from_secs(1);

/// Abstand zwischen Snapshot-Updates fuer die UI (4 Hz reicht fuer ruhige Zahlen).
const PUBLISH_INTERVAL: Duration = Duration::from_millis(250);

/// Maximale Sequenzluecke, die noch als Paketverlust gezaehlt wird (groessere
/// Spruenge zaehlen als Stream-Neustart).
const MAX_LOSS_GAP: u32 = 1_000;

/// Glaettungsfaktor fuer die Decode-/Encode-Zeit-EMA.
const TIME_EMA_ALPHA: f32 = 0.15;

/// Glaettung des Interarrival-Jitters nach RFC 3550, Abschnitt 6.4.1.
const RFC3550_JITTER_GAIN: f32 = 1.0 / 16.0;

/// Groessere Spruenge in Ankunft oder Zeitstempel (Seek, Pause) gehen nicht
/// in den Jitter ein.
const JITTER_RESET_GAP: Duration = Duration::from_millis(1_500);

/// Kuerzeste Fensterlaenge fuer Raten, damit die ersten Pakete nach dem Start
/// keine Fantasiewerte liefern.
const MIN_RATE_SPAN: Duration = Duration::from_millis(250);

/// Ab diesem Jitter ist Ruckeln wahrscheinlich; das Overlay hebt ihn hervor.
const JITTER_WARN_MS: f32 = 25.0;

/// Ab diesem Paketverlust im Fenster hebt das Overlay die Verluste hervor.
const LOSS_WARN_PERCENT: f32 = 1.0;

/// Gesendete Werte eines eigenen Streams, zum Einblenden in die Netz-Vorschau.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TxStats {
    pub encoder_backend: VideoBackend,
    pub codec: VideoCodec,
    pub tx_kbps: f32,
    pub tx_fps: f32,
    pub encode_ms: f32,
    pub tx_dropped: u64,
}

/// Vollstaendiger Diagnose-Schnappschuss fuer das Stream-Info-Overlay.
#[derive(Debug, Clone, PartialEq)]
pub struct StreamStats {
    pub codec: VideoCodec,
    pub decoder_backend: Option<VideoBackend>,
    pub encoder_backend: Option<VideoBackend>,
    pub width: u32,
    pub height: u32,
    pub fps: f32,
    pub rx_kbps: f32,
    pub tx_kbps: Option<f32>,
    pub tx_fps: Option<f32>,
    pub jitter_ms: f32,
    pub decode_ms: f32,
    pub encode_ms: Option<f32>,
    pub frames_lost: u64,
    pub loss_percent: f32,
    pub frames_dropped: u64,
    pub keyframe_requests: u64,
    pub frames_received: u64,
    pub buffer_ms: Option<u32>,
}

impl StreamStats {
    /// Ob der Jitter so hoch ist, dass Bilder spuerbar ungleichmaessig kommen.
    #[must_use]
    pub fn jitter_high(&self) -> bool {
        self.jitter_ms > JITTER_WARN_MS
    }

    /// Ob seit dem Start Bilder verloren oder verworfen wurden.
    #[must_use]
    pub fn has_losses(&self) -> bool {
        self.loss_percent > LOSS_WARN_PERCENT || self.frames_lost > 0 || self.frames_dropped > 0
    }

    /// Mischt die eigenen Sender-Werte (Encoder-Backend, TX-Bitrate/-FPS,
    /// Encode-Zeit) in die empfangenen Netz-Werte ein.
    #[must_use]
    pub fn with_tx(mut self, tx: TxStats) -> Self {
        self.encoder_backend = Some(tx.encoder_backend);
        self.tx_kbps = Some(tx.tx_kbps);
        self.tx_fps = Some(tx.tx_fps);
        self.encode_ms = Some(tx.encode_ms);
        self
    }

    /// Erzeugt einen reinen Sender-Schnappschuss, solange noch kein erstes Bild
    /// vom Server zurueckgekommen ist.
    #[must_use]
    pub fn from_tx(tx: TxStats) -> Self {
        Self {
            codec: tx.codec,
            decoder_backend: None,
            encoder_backend: Some(tx.encoder_backend),
            width: 0,
            height: 0,
            fps: 0.0,
            rx_kbps: 0.0,
            tx_kbps: Some(tx.tx_kbps),
            tx_fps: Some(tx.tx_fps),
            jitter_ms: 0.0,
            decode_ms: 0.0,
            encode_ms: Some(tx.encode_ms),
            frames_lost: 0,
            loss_percent: 0.0,
            frames_dropped: tx.tx_dropped,
            keyframe_requests: 0,
            frames_received: 0,
            buffer_ms: None,
        }
    }
}

/// Formatiert eine Bitrate in kbit/s kompakt als `kbit/s` oder `Mbit/s`.
#[must_use]
pub fn format_bitrate(kbps: f32) -> String {
    if kbps >= 1_000.0 {
        format!("{:.2} Mbit/s", kbps / 1_000.0)
    } else {
        format!("{kbps:.0} kbit/s")
    }
}

/// Kurze Bezeichnung des Codecs.
#[must_use]
pub const fn codec_label(codec: VideoCodec) -> &'static str {
    match codec {
        VideoCodec::H264 => "H.264",
        VideoCodec::H265 => "H.265",
    }
}

/// Kurze Bezeichnung eines Encoder- oder Decoder-Backends.
#[must_use]
pub const fn backend_label(backend: VideoBackend) -> &'static str {
    match backend {
        VideoBackend::Hardware => "GPU",
        VideoBackend::Software => "CPU",
    }
}

#[derive(Debug)]
struct RxSample {
    at: Instant,
    bytes: usize,
    decoded: bool,
    lost: u32,
}

/// Mess-Tracker im Empfaenger-/Decoder-Thread.
#[derive(Debug, Default)]
pub struct RxStatsTracker {
    samples: VecDeque<RxSample>,
    codec: VideoCodec,
    decoder_backend: Option<VideoBackend>,
    width: u32,
    height: u32,
    last_seq: Option<u32>,
    last_arrival: Option<(Instant, u32)>,
    jitter_ms: f32,
    decode_ms: f32,
    frames_lost: u64,
    frames_dropped: u64,
    keyframe_requests: u64,
    frames_received: u64,
    buffer_ms: Option<u32>,
    last_published: Option<Instant>,
}

/// Eingabewerte eines einzelnen empfangenen Video-Pakets.
#[derive(Debug, Clone, Copy)]
pub struct RxPacketSample {
    pub codec: VideoCodec,
    pub sequence: u32,
    pub timestamp_ms: u32,
    pub bytes: usize,
    pub width: u32,
    pub height: u32,
}

impl RxStatsTracker {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn note_drop(&mut self) {
        self.frames_dropped = self.frames_dropped.saturating_add(1);
    }

    pub fn note_keyframe_request(&mut self) {
        self.keyframe_requests = self.keyframe_requests.saturating_add(1);
    }

    pub fn set_buffer_ms(&mut self, buffer_ms: Option<u32>) {
        self.buffer_ms = buffer_ms;
    }

    /// Erfasst ein empfangenes Videopaket und optional die Dekodierzeit.
    pub fn record_packet(
        &mut self,
        now: Instant,
        pkt: RxPacketSample,
        decoder_backend: VideoBackend,
        decode_duration: Option<Duration>,
    ) {
        self.codec = pkt.codec;
        self.decoder_backend = Some(decoder_backend);
        if pkt.width > 0 && pkt.height > 0 {
            self.width = pkt.width;
            self.height = pkt.height;
        }
        self.frames_received = self.frames_received.saturating_add(1);

        let mut lost = 0u32;
        if let Some(prev) = self.last_seq {
            let expected = prev.wrapping_add(1);
            let gap = pkt.sequence.wrapping_sub(expected);
            if gap > 0 && gap < MAX_LOSS_GAP {
                lost = gap;
                self.frames_lost = self.frames_lost.saturating_add(u64::from(gap));
            }
        }
        self.last_seq = Some(pkt.sequence);

        // RFC-3550-Interarrival-Jitter: Abweichung zwischen Ankunfts- und
        // Stream-Zeitstempel-Differenz.
        if let Some((prev_at, prev_ts)) = self.last_arrival {
            let arrival_ms = duration_ms(now.saturating_duration_since(prev_at));
            #[allow(clippy::cast_possible_wrap, clippy::cast_precision_loss)]
            let ts_delta_ms = pkt.timestamp_ms.wrapping_sub(prev_ts) as i32 as f32;
            let reset_ms = duration_ms(JITTER_RESET_GAP);
            if ts_delta_ms.abs() < reset_ms && arrival_ms < reset_ms {
                let d = (arrival_ms - ts_delta_ms).abs();
                self.jitter_ms += (d - self.jitter_ms) * RFC3550_JITTER_GAIN;
            }
        }
        self.last_arrival = Some((now, pkt.timestamp_ms));

        if let Some(dur) = decode_duration {
            smooth(&mut self.decode_ms, duration_ms(dur));
        }

        self.samples.push_back(RxSample {
            at: now,
            bytes: pkt.bytes,
            decoded: decode_duration.is_some(),
            lost,
        });
        self.prune(now);
    }

    /// Liefert alle `PUBLISH_INTERVAL` (oder beim allerersten Paket) einen
    /// aktuellen Schnappschuss fuer die UI.
    pub fn maybe_snapshot(&mut self, now: Instant) -> Option<StreamStats> {
        let due = self
            .last_published
            .is_none_or(|prev| now.saturating_duration_since(prev) >= PUBLISH_INTERVAL);
        if !due {
            return None;
        }
        self.last_published = Some(now);
        Some(self.snapshot(now))
    }

    #[must_use]
    pub fn snapshot(&mut self, now: Instant) -> StreamStats {
        self.prune(now);
        let span_secs = window_secs(self.samples.front().map(|s| s.at), now);
        let mut bytes = 0usize;
        let mut decoded_frames = 0u32;
        let mut window_lost = 0u64;
        for sample in &self.samples {
            bytes = bytes.saturating_add(sample.bytes);
            if sample.decoded {
                decoded_frames = decoded_frames.saturating_add(1);
            }
            window_lost = window_lost.saturating_add(u64::from(sample.lost));
        }
        #[allow(clippy::cast_precision_loss)]
        let fps = decoded_frames as f32 / span_secs;
        #[allow(clippy::cast_precision_loss)]
        let rx_kbps = (bytes as f32 * 8.0) / 1_000.0 / span_secs;
        let expected = self.samples.len() as u64 + window_lost;
        #[allow(clippy::cast_precision_loss)]
        let loss_percent = if expected > 0 {
            (window_lost as f32 / expected as f32) * 100.0
        } else {
            0.0
        };
        StreamStats {
            codec: self.codec,
            decoder_backend: self.decoder_backend,
            encoder_backend: None,
            width: self.width,
            height: self.height,
            fps,
            rx_kbps,
            tx_kbps: None,
            tx_fps: None,
            jitter_ms: self.jitter_ms,
            decode_ms: self.decode_ms,
            encode_ms: None,
            frames_lost: self.frames_lost,
            loss_percent,
            frames_dropped: self.frames_dropped,
            keyframe_requests: self.keyframe_requests,
            frames_received: self.frames_received,
            buffer_ms: self.buffer_ms,
        }
    }

    fn prune(&mut self, now: Instant) {
        while let Some(front) = self.samples.front() {
            if now.saturating_duration_since(front.at) > RATE_WINDOW {
                self.samples.pop_front();
            } else {
                break;
            }
        }
    }
}

#[derive(Debug)]
struct TxSample {
    at: Instant,
    bytes: usize,
}

/// Mess-Tracker im Sender-/Encoder-Thread.
#[derive(Debug, Default)]
pub struct TxStatsTracker {
    samples: VecDeque<TxSample>,
    encoder_backend: Option<VideoBackend>,
    codec: VideoCodec,
    encode_ms: f32,
    tx_dropped: u64,
    last_published: Option<Instant>,
}

impl TxStatsTracker {
    pub fn note_drop(&mut self) {
        self.tx_dropped = self.tx_dropped.saturating_add(1);
    }

    pub fn record_frame(
        &mut self,
        now: Instant,
        backend: VideoBackend,
        codec: VideoCodec,
        bytes: usize,
        encode_duration: Duration,
    ) {
        self.encoder_backend = Some(backend);
        self.codec = codec;
        smooth(&mut self.encode_ms, duration_ms(encode_duration));
        self.samples.push_back(TxSample { at: now, bytes });
        self.prune(now);
    }

    pub fn maybe_snapshot(&mut self, now: Instant) -> Option<TxStats> {
        let due = self
            .last_published
            .is_none_or(|prev| now.saturating_duration_since(prev) >= PUBLISH_INTERVAL);
        if !due {
            return None;
        }
        let backend = self.encoder_backend?;
        self.last_published = Some(now);
        self.prune(now);
        let span_secs = window_secs(self.samples.front().map(|s| s.at), now);
        let bytes: usize = self.samples.iter().map(|s| s.bytes).sum();
        #[allow(clippy::cast_precision_loss)]
        let tx_fps = self.samples.len() as f32 / span_secs;
        #[allow(clippy::cast_precision_loss)]
        let tx_kbps = (bytes as f32 * 8.0) / 1_000.0 / span_secs;
        Some(TxStats {
            encoder_backend: backend,
            codec: self.codec,
            tx_kbps,
            tx_fps,
            encode_ms: self.encode_ms,
            tx_dropped: self.tx_dropped,
        })
    }

    fn prune(&mut self, now: Instant) {
        while let Some(front) = self.samples.front() {
            if now.saturating_duration_since(front.at) > RATE_WINDOW {
                self.samples.pop_front();
            } else {
                break;
            }
        }
    }
}

fn duration_ms(d: Duration) -> f32 {
    d.as_secs_f32() * 1_000.0
}

/// EMA mit `TIME_EMA_ALPHA`; der erste Wert (noch `0.0`) wird uebernommen,
/// damit die Anzeige nicht von null hochkriecht.
fn smooth(avg: &mut f32, sample: f32) {
    if *avg == 0.0 {
        *avg = sample;
    } else {
        *avg += (sample - *avg) * TIME_EMA_ALPHA;
    }
}

fn window_secs(oldest: Option<Instant>, now: Instant) -> f32 {
    let Some(first) = oldest else {
        return RATE_WINDOW.as_secs_f32();
    };
    now.saturating_duration_since(first)
        .as_secs_f32()
        .clamp(MIN_RATE_SPAN.as_secs_f32(), RATE_WINDOW.as_secs_f32())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rx_tracker_computes_fps_bitrate_loss_and_jitter() {
        let mut tracker = RxStatsTracker::default();
        let t0 = Instant::now();
        for i in 0..10u32 {
            // Sequenz 5 fehlt -> 1 verlorenes Paket.
            let seq = if i >= 5 { i + 1 } else { i };
            let arrival = t0 + Duration::from_millis(u64::from(i) * 100 + u64::from(i % 2) * 8);
            tracker.record_packet(
                arrival,
                RxPacketSample {
                    codec: VideoCodec::H264,
                    sequence: seq,
                    timestamp_ms: i * 100,
                    bytes: 10_000,
                    width: 1920,
                    height: 1080,
                },
                VideoBackend::Hardware,
                Some(Duration::from_millis(2)),
            );
        }
        tracker.note_drop();
        tracker.note_keyframe_request();
        tracker.set_buffer_ms(Some(420));

        let snap = tracker.snapshot(t0 + Duration::from_millis(950));
        assert_eq!(snap.codec, VideoCodec::H264);
        assert_eq!(snap.decoder_backend, Some(VideoBackend::Hardware));
        assert_eq!((snap.width, snap.height), (1920, 1080));
        assert_eq!(snap.frames_received, 10);
        assert_eq!(snap.frames_lost, 1);
        assert!(snap.loss_percent > 8.0 && snap.loss_percent < 10.0);
        assert!(snap.fps > 9.0 && snap.fps < 12.0);
        assert!(snap.rx_kbps > 700.0 && snap.rx_kbps < 950.0);
        assert!(snap.jitter_ms > 0.0);
        assert!((snap.decode_ms - 2.0).abs() < 0.01);
        assert_eq!(snap.frames_dropped, 1);
        assert_eq!(snap.keyframe_requests, 1);
        assert_eq!(snap.buffer_ms, Some(420));
    }

    #[test]
    fn tx_tracker_merges_into_stream_stats_and_formats_bitrates() {
        let mut tx = TxStatsTracker::default();
        let t0 = Instant::now();
        for i in 0..4u64 {
            tx.record_frame(
                t0 + Duration::from_millis(i * 100),
                VideoBackend::Hardware,
                VideoCodec::H264,
                25_000,
                Duration::from_millis(3),
            );
        }
        tx.note_drop();
        let snap = tx
            .maybe_snapshot(t0 + Duration::from_millis(300))
            .expect("erstes Snapshot sofort faellig");
        assert_eq!(snap.encoder_backend, VideoBackend::Hardware);
        assert_eq!(snap.tx_dropped, 1);
        assert!((snap.encode_ms - 3.0).abs() < 0.01);

        let merged = StreamStats::from_tx(snap).with_tx(snap);
        assert_eq!(merged.encoder_backend, Some(VideoBackend::Hardware));
        assert_eq!(codec_label(VideoCodec::H264), "H.264");
        assert_eq!(codec_label(VideoCodec::H265), "H.265");
        assert_eq!(backend_label(VideoBackend::Hardware), "GPU");
        assert_eq!(backend_label(VideoBackend::Software), "CPU");
        assert_eq!(format_bitrate(650.0), "650 kbit/s");
        assert_eq!(format_bitrate(4_250.0), "4.25 Mbit/s");
    }
}
