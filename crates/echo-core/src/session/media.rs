//! Bilder eines eigenen Streams hinaus und fremder Streams herein
//! (echo-264). Hinaus geht eine eigene QUIC-Verbindung je Stream, die sich
//! mit `StreamHello` anmeldet und die Bilder in einem einzigen geordneten
//! Stream schiebt, der mit [`VideoFrame::STREAM_START`] beginnt; so bremst
//! ein grosses Keyframe weder Sprache noch Chat. Herein kommen die Bilder
//! auf der Steuerverbindung in demselben Format.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, Ordering};
use std::time::Instant;

use bytes::{Bytes, BytesMut};
use echo_protocol::{FrameKind, Message, StreamKind, VideoCodec, VideoFrame, VoiceFrame};
use parking_lot::Mutex;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::Session;
use super::data_connection::{DataLink, DataProfile, TransferError};

/// So viele Bilder warten hoechstens bei "Bildschirm teilen" (geringe Latenz).
const SCREEN_UPLINK_QUEUE: usize = 8;

/// Im Kino zaehlt Gleichmaessigkeit mehr als Latenz: 32 Bilder (~1 s bei
/// 30 fps) fangen kurze WLAN-Schwaechen im Upload ohne Keyframe-Sturm ab.
const CINEMA_UPLINK_QUEUE: usize = 32;

/// Begrenztes QUIC-Sendefenster fuer Bildschirm/Spiel (~340 ms bei 12 Mbit/s):
/// verhindert mehrsekundigen Bufferbloat in QUIC vor Backpressure.
const SCREEN_SEND_WINDOW: u64 = 512 * 1024;

/// Sendefenster fuer Kino (~1,3 s bei 12 Mbit/s) fuer gleichmaessige Wiedergabe.
const CINEMA_SEND_WINDOW: u64 = 2 * 1024 * 1024;

/// Anfangsgroesse des wiederverwendeten Lese-Puffers fuer eingehende Bilder.
const VIDEO_READ_CAPACITY: usize = 64 * 1024;

/// Ab diesem negativen Sequenzsprung gilt ein Frame als veraltet gegenueber
/// einem bereits empfangenen neueren GOP; groessere Spruenge gelten als Neustart.
const STALE_SEQ_WINDOW: i32 = -10_000;

/// Puffer fuer begleitende 20-ms-Opus-Rahmen im Kino (~1,9 s).
const SOUND_UPLINK_QUEUE: usize = 96;

/// Hinter Sprache und Chat, wie beim Server (echo-179).
const VIDEO_PRIORITY: i32 = -1;

/// Filmton vor Videobildern, damit der Ton bei knappem Upload nicht abreisst.
const SOUND_PRIORITY: i32 = 0;

/// Ein Bild, wie es beim Zuschauer ankommt. `Bytes` macht das Weiterreichen
/// an mehrere Empfaenger (Bildschirm + Kino) kopierfrei.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceivedVideo {
    /// Die Kennung des Streams.
    pub sender: u16,
    pub sequence: u32,
    pub timestamp_ms: u32,
    pub keyframe: bool,
    pub codec: VideoCodec,
    pub width: u16,
    pub height: u16,
    /// Eine Access Unit in Annex B.
    pub payload: Bytes,
}

/// Ein gepacktes Videobild in der Sende-Warteschlange.
struct OutgoingVideo {
    wire: Vec<u8>,
    keyframe: bool,
}

/// Was dem Sender beim Einreihen eines Bilds passiert.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Queued {
    Sent,
    /// Die Leitung kommt nicht nach; das naechste Bild muss ein Keyframe
    /// sein, sonst sehen die Zuschauer Schlieren.
    Dropped,
    /// Die Medienverbindung ist zu; der Stream ist vorbei.
    Closed,
}

/// Ein laufender eigener Videostream. Faellt er, endet der Stream beim
/// Server und bei den Zuschauern.
#[derive(Debug)]
pub struct VideoUplink {
    stream_id: u16,
    frames: mpsc::Sender<OutgoingVideo>,
    sound: mpsc::Sender<Vec<u8>>,
    dropped: Arc<AtomicBool>,
    sequence: AtomicU32,
    sound_sequence: AtomicU16,
    started: Instant,
    stop: CancellationToken,
}

impl VideoUplink {
    #[must_use]
    pub fn stream_id(&self) -> u16 {
        self.stream_id
    }

    /// Reiht ein kodiertes Bild ein; blockiert nie, darf vom Encoder-Thread
    /// gerufen werden.
    pub fn send(
        &self,
        codec: VideoCodec,
        payload: &[u8],
        keyframe: bool,
        width: u16,
        height: u16,
    ) -> Queued {
        self.send_at(self.stamp_ms(), codec, payload, keyframe, width, height)
    }

    /// Die Sendezeit jetzt auf der Uhr dieses Streams. Begleitender Ton
    /// stempelt damit, damit der Zuschauer ihn zum Bild spielen kann.
    #[must_use]
    pub fn stamp_ms(&self) -> u32 {
        u32::try_from(self.started.elapsed().as_millis()).unwrap_or(u32::MAX)
    }

    /// Reiht ein kodiertes Bild mit festem Zeitstempel ein (z. B. FilmClock
    /// fuer lippensynchrones Kino).
    pub fn send_at(
        &self,
        timestamp_ms: u32,
        codec: VideoCodec,
        payload: &[u8],
        keyframe: bool,
        width: u16,
        height: u16,
    ) -> Queued {
        let frame = VideoFrame {
            sender: self.stream_id,
            sequence: self.sequence.fetch_add(1, Ordering::Relaxed),
            timestamp_ms,
            keyframe,
            codec,
            width,
            height,
            payload,
        };
        match self.frames.try_send(OutgoingVideo {
            wire: frame.pack_for_stream(),
            keyframe,
        }) {
            Ok(()) => Queued::Sent,
            Err(mpsc::error::TrySendError::Full(_)) => {
                self.dropped.store(true, Ordering::Release);
                Queued::Dropped
            }
            Err(mpsc::error::TrySendError::Closed(_)) => Queued::Closed,
        }
    }

    /// Reiht einen begleitenden 20-ms-Opus-Tonrahmen mit Film-Zeitstempel ein.
    /// Geht ueber dieselbe Medienverbindung, unabhaengig vom Videostream.
    pub fn send_sound(&self, timestamp_ms: u32, opus: &[u8]) -> Queued {
        let frame = VoiceFrame {
            kind: FrameKind::Music,
            sender: self.stream_id,
            sequence: self.sound_sequence.fetch_add(1, Ordering::Relaxed),
            timestamp_ms,
            opus,
        };
        match self.sound.try_send(frame.to_bytes()) {
            Ok(()) => Queued::Sent,
            Err(mpsc::error::TrySendError::Full(_)) => Queued::Dropped,
            Err(mpsc::error::TrySendError::Closed(_)) => Queued::Closed,
        }
    }

    #[must_use]
    pub fn is_open(&self) -> bool {
        !self.frames.is_closed()
    }
}

impl Drop for VideoUplink {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

impl Session {
    /// Meldet einen eigenen Videostream an und baut seine Medienverbindung
    /// auf. Muss in der Laufzeit von tokio gerufen werden.
    pub async fn open_video_uplink(
        &self,
        kind: StreamKind,
        title: &str,
    ) -> Result<VideoUplink, TransferError> {
        let target = self.data_target()?;
        let ticket = self
            .request_stream(kind, title)
            .await
            .map_err(TransferError::Request)?;
        let hello = Message::StreamHello {
            token: ticket.token,
        };
        let (video_cap, send_window) = match kind {
            StreamKind::Kino => (CINEMA_UPLINK_QUEUE, CINEMA_SEND_WINDOW),
            StreamKind::Screen | StreamKind::Radio => (SCREEN_UPLINK_QUEUE, SCREEN_SEND_WINDOW),
        };
        let link =
            DataLink::open_with(&target, hello, DataProfile::LiveMedia { send_window }).await?;
        let control = self.live().map(|live| live.connection.clone());
        let (frames, queue) = mpsc::channel(video_cap);
        let (sound, sound_queue) = mpsc::channel(SOUND_UPLINK_QUEUE);
        let dropped = Arc::new(AtomicBool::new(false));
        let stop = CancellationToken::new();
        tokio::spawn(pump(
            link,
            control,
            queue,
            sound_queue,
            Arc::clone(&dropped),
            stop.clone(),
        ));
        Ok(VideoUplink {
            stream_id: ticket.stream_id,
            frames,
            sound,
            dropped,
            sequence: AtomicU32::new(0),
            sound_sequence: AtomicU16::new(0),
            started: Instant::now(),
            stop,
        })
    }

    /// Wohin fremde Bilder gehen; laeuft auf dem Netzwerk-Thread und soll
    /// nur einreihen. Mehrere Empfaenger (z. B. Bildschirm und Kino) duerfen
    /// sich gleichzeitig anmelden und filtern nach ihrer Stream-ID.
    pub fn on_video(&self, sink: impl Fn(ReceivedVideo) + Send + Sync + 'static) {
        let mut next = Vec::clone(&self.shared.on_video.load());
        next.push(Arc::new(sink));
        self.shared.on_video.store(Arc::new(next));
    }

    /// Liest einen Bildstrom vom Server, bis er abbricht oder ein neuerer
    /// GOP-Stream ihn ueberholt hat. Ein Rahmen, der keiner ist, faellt weg;
    /// eine unmoegliche Laenge beendet den Strom.
    pub(super) async fn read_video(
        &self,
        stream: &mut quinn::RecvStream,
        keyframe_seq: &Mutex<HashMap<u16, u32>>,
    ) {
        let mut scratch = BytesMut::with_capacity(VIDEO_READ_CAPACITY);
        loop {
            let mut prefix = [0u8; VideoFrame::LENGTH_PREFIX];
            if stream.read_exact(&mut prefix).await.is_err() {
                return;
            }
            let Some(length) = VideoFrame::body_length(prefix) else {
                return;
            };
            scratch.clear();
            scratch.resize(length, 0);
            if stream.read_exact(&mut scratch).await.is_err() {
                return;
            }
            let body = scratch.split().freeze();
            if !self.deliver_video(&body, keyframe_seq) {
                // Neueres GOP ist bereits angekommen: alten Stream sofort stoppen.
                let _ = stream.stop(0u32.into());
                return;
            }
        }
    }

    /// Reicht das Bild kopierfrei an alle Empfaenger weiter; liefert `false`,
    /// wenn es aus einem veralteten GOP-Stream nach einem neueren Keyframe kam.
    fn deliver_video(&self, body: &Bytes, keyframe_seq: &Mutex<HashMap<u16, u32>>) -> bool {
        let Ok(frame) = VideoFrame::parse(body) else {
            return true;
        };
        if !accept_gop_frame(keyframe_seq, frame.sender, frame.sequence, frame.keyframe) {
            return false;
        }
        let sinks = self.shared.on_video.load();
        if sinks.is_empty() {
            return true;
        }
        let payload = body.slice_ref(frame.payload);
        let received = ReceivedVideo {
            sender: frame.sender,
            sequence: frame.sequence,
            timestamp_ms: frame.timestamp_ms,
            keyframe: frame.keyframe,
            codec: frame.codec,
            width: frame.width,
            height: frame.height,
            payload,
        };
        for sink in sinks.iter() {
            sink(received.clone());
        }
        true
    }
}

/// Filtert verspaetete Bilder eines aelteren GOP-Streams nach einem neueren
/// Keyframe heraus, damit Parallel-Streams den Decoder nie zurueckwerfen.
fn accept_gop_frame(
    latest_kf: &Mutex<HashMap<u16, u32>>,
    sender: u16,
    sequence: u32,
    keyframe: bool,
) -> bool {
    let mut map = latest_kf.lock();
    if let Some(&last_kf) = map.get(&sender) {
        #[allow(clippy::cast_possible_wrap)]
        let delta = sequence.wrapping_sub(last_kf) as i32;
        if delta < 0 && delta > STALE_SEQ_WINDOW {
            return false;
        }
    }
    if keyframe {
        map.insert(sender, sequence);
    }
    true
}

/// Schiebt Bilder in den geordneten QUIC-Stream; nur bei echtem Rueckstau/Drop
/// bricht das naechste Keyframe den gestauten Stream sofort per `reset` ab und
/// oeffnet einen frischen (kein Abschneiden von P-Frames im gesunden Betrieb).
/// Begleitende Tonrahmen gehen als QUIC-Datagramme mit Stream-Fallback.
async fn pump(
    link: DataLink,
    control: Option<quinn::Connection>,
    mut queue: mpsc::Receiver<OutgoingVideo>,
    mut sound_queue: mpsc::Receiver<Vec<u8>>,
    dropped: Arc<AtomicBool>,
    stop: CancellationToken,
) {
    let connection = link.connection.clone();
    let sound_conn = connection.clone();
    let written = async {
        let mut stream: Option<quinn::SendStream> = None;
        while let Some(frame) = queue.recv().await {
            if frame.keyframe
                && dropped.swap(false, Ordering::AcqRel)
                && let Some(mut stalled) = stream.take()
            {
                let _ = stalled.reset(0u32.into());
            }
            let active = if let Some(active) = stream.as_mut() {
                active
            } else {
                let mut fresh = connection.open_uni().await.ok()?;
                fresh.set_priority(VIDEO_PRIORITY).ok()?;
                fresh.write_all(&[VideoFrame::STREAM_START]).await.ok()?;
                stream.insert(fresh)
            };
            active.write_all(&frame.wire).await.ok()?;
        }
        if let Some(mut old) = stream.take() {
            let _ = old.finish();
        }
        Some(())
    };
    let sound_written = async {
        while let Some(frame) = sound_queue.recv().await {
            let bytes = Bytes::from(frame);
            if let Some(ctrl) = &control
                && ctrl.send_datagram(bytes.clone()).is_ok()
            {
                continue;
            }
            if sound_conn.send_datagram(bytes.clone()).is_ok() {
                continue;
            }
            let Ok(mut stream) = sound_conn.open_uni().await else {
                return;
            };
            let _ = stream.set_priority(SOUND_PRIORITY);
            if stream.write_all(&bytes).await.is_err() {
                return;
            }
            let _ = stream.finish();
        }
    };
    tokio::select! {
        () = stop.cancelled() => {}
        _ = written => {}
        () = sound_written => {}
    }
    // Schliesst die Warteschlangen, damit `is_open` das Ende sieht.
    queue.close();
    sound_queue.close();
    connection.close(0u32.into(), b"");
    drop(link);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gop_tracker_drops_stale_frames_from_older_streams() {
        let tracker = Mutex::new(HashMap::new());
        assert!(accept_gop_frame(&tracker, 7, 10, true));
        assert!(accept_gop_frame(&tracker, 7, 11, false));
        assert!(accept_gop_frame(&tracker, 7, 20, true));
        // Spaetes P-Frame vom vorherigen GOP wird abgewiesen.
        assert!(!accept_gop_frame(&tracker, 7, 15, false));
        assert!(!accept_gop_frame(&tracker, 7, 19, false));
        // Bilder ab dem neuen Keyframe gehen durch.
        assert!(accept_gop_frame(&tracker, 7, 20, true));
        assert!(accept_gop_frame(&tracker, 7, 21, false));
        // Fremder Stream ist unabhaengig.
        assert!(accept_gop_frame(&tracker, 8, 1, false));
    }
}
