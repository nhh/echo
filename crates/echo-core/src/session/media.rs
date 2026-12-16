//! Bilder eines eigenen Streams hinaus und fremder Streams herein
//! (echo-264). Hinaus geht eine eigene QUIC-Verbindung je Stream, die sich
//! mit `StreamHello` anmeldet und die Bilder in einem einzigen geordneten
//! Stream schiebt, der mit [`VideoFrame::STREAM_START`] beginnt; so bremst
//! ein grosses Keyframe weder Sprache noch Chat. Herein kommen die Bilder
//! auf der Steuerverbindung in demselben Format.

use std::sync::Arc;
use std::sync::atomic::{AtomicU16, AtomicU32, Ordering};
use std::time::Instant;

use echo_protocol::{FrameKind, Message, StreamKind, VideoFrame, VoiceFrame};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::Session;
use super::data_connection::{DataLink, TransferError};

/// So viele Bilder warten hoechstens bei "Bildschirm teilen" (geringe Latenz).
const SCREEN_UPLINK_QUEUE: usize = 8;

/// Im Kino zaehlt Gleichmaessigkeit mehr als Latenz: 32 Bilder (~1 s bei
/// 30 fps) fangen kurze WLAN-Schwaechen im Upload ohne Keyframe-Sturm ab.
const CINEMA_UPLINK_QUEUE: usize = 32;

/// Puffer fuer begleitende 20-ms-Opus-Rahmen im Kino (~1,9 s).
const SOUND_UPLINK_QUEUE: usize = 96;

/// Hinter Sprache und Chat, wie beim Server (echo-179).
const VIDEO_PRIORITY: i32 = -1;

/// Filmton vor Videobildern, damit der Ton bei knappem Upload nicht abreisst.
const SOUND_PRIORITY: i32 = 0;

/// Ein Bild, wie es beim Zuschauer ankommt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceivedVideo {
    /// Die Kennung des Streams.
    pub sender: u16,
    pub sequence: u32,
    pub timestamp_ms: u32,
    pub keyframe: bool,
    pub width: u16,
    pub height: u16,
    /// Eine Access Unit in Annex B.
    pub payload: Vec<u8>,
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
    frames: mpsc::Sender<Vec<u8>>,
    sound: mpsc::Sender<Vec<u8>>,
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
    pub fn send(&self, payload: &[u8], keyframe: bool, width: u16, height: u16) -> Queued {
        let timestamp_ms = u32::try_from(self.started.elapsed().as_millis()).unwrap_or(u32::MAX);
        self.send_at(timestamp_ms, payload, keyframe, width, height)
    }

    /// Reiht ein kodiertes Bild mit festem Zeitstempel ein (z. B. FilmClock
    /// fuer lippensynchrones Kino).
    pub fn send_at(
        &self,
        timestamp_ms: u32,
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
            width,
            height,
            payload,
        };
        match self.frames.try_send(frame.pack_for_stream()) {
            Ok(()) => Queued::Sent,
            Err(mpsc::error::TrySendError::Full(_)) => Queued::Dropped,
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
        let link = DataLink::open_with(&target, hello).await?;
        let video_cap = match kind {
            StreamKind::Kino => CINEMA_UPLINK_QUEUE,
            StreamKind::Screen | StreamKind::Radio => SCREEN_UPLINK_QUEUE,
        };
        let (frames, queue) = mpsc::channel(video_cap);
        let (sound, sound_queue) = mpsc::channel(SOUND_UPLINK_QUEUE);
        let stop = CancellationToken::new();
        tokio::spawn(pump(link, queue, sound_queue, stop.clone()));
        Ok(VideoUplink {
            stream_id: ticket.stream_id,
            frames,
            sound,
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
        self.shared.on_video.lock().push(Arc::new(sink));
    }

    /// Liest einen Bildstrom vom Server, bis er abbricht. Ein Rahmen, der
    /// keiner ist, faellt weg; eine unmoegliche Laenge beendet den Strom.
    pub(super) async fn read_video(&self, stream: &mut quinn::RecvStream) {
        loop {
            let mut prefix = [0u8; VideoFrame::LENGTH_PREFIX];
            if stream.read_exact(&mut prefix).await.is_err() {
                return;
            }
            let Some(length) = VideoFrame::body_length(prefix) else {
                return;
            };
            let mut body = vec![0u8; length];
            if stream.read_exact(&mut body).await.is_err() {
                return;
            }
            self.deliver_video(&body);
        }
    }

    fn deliver_video(&self, body: &[u8]) {
        let Ok(frame) = VideoFrame::parse(body) else {
            return;
        };
        let sinks = self.shared.on_video.lock().clone();
        if sinks.is_empty() {
            return;
        }
        let received = ReceivedVideo {
            sender: frame.sender,
            sequence: frame.sequence,
            timestamp_ms: frame.timestamp_ms,
            keyframe: frame.keyframe,
            width: frame.width,
            height: frame.height,
            payload: frame.payload.to_vec(),
        };
        for sink in sinks {
            sink(received.clone());
        }
    }
}

/// Schiebt Bilder in den geordneten Stream und begleitende Tonrahmen als
/// einzelne Streams, bis der Sender faellt oder die Verbindung abbricht.
async fn pump(
    link: DataLink,
    mut queue: mpsc::Receiver<Vec<u8>>,
    mut sound_queue: mpsc::Receiver<Vec<u8>>,
    stop: CancellationToken,
) {
    let connection = link.connection.clone();
    let sound_conn = connection.clone();
    let written = async {
        let mut stream = connection.open_uni().await.ok()?;
        stream.set_priority(VIDEO_PRIORITY).ok()?;
        stream.write_all(&[VideoFrame::STREAM_START]).await.ok()?;
        while let Some(frame) = queue.recv().await {
            stream.write_all(&frame).await.ok()?;
        }
        Some(())
    };
    let sound_written = async {
        while let Some(frame) = sound_queue.recv().await {
            let Ok(mut stream) = sound_conn.open_uni().await else {
                return;
            };
            let _ = stream.set_priority(SOUND_PRIORITY);
            if stream.write_all(&frame).await.is_err() {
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
