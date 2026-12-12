//! Bilder eines eigenen Streams hinaus und fremder Streams herein
//! (echo-264). Hinaus geht eine eigene QUIC-Verbindung je Stream, die sich
//! mit `StreamHello` anmeldet und die Bilder in einem einzigen geordneten
//! Stream schiebt, der mit [`VideoFrame::STREAM_START`] beginnt; so bremst
//! ein grosses Keyframe weder Sprache noch Chat. Herein kommen die Bilder
//! auf der Steuerverbindung in demselben Format.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Instant;

use echo_protocol::{Message, StreamKind, VideoFrame};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::Session;
use super::data_connection::{DataLink, TransferError};

/// So viele Bilder warten hoechstens auf die Leitung. Ist sie voller,
/// faellt das Bild weg, und der Sender schickt als Naechstes ein Keyframe.
const UPLINK_QUEUE: usize = 8;

/// Hinter Sprache und Chat, wie beim Server (echo-179).
const VIDEO_PRIORITY: i32 = -1;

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
    sequence: AtomicU32,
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
        let frame = VideoFrame {
            sender: self.stream_id,
            sequence: self.sequence.fetch_add(1, Ordering::Relaxed),
            timestamp_ms: u32::try_from(self.started.elapsed().as_millis()).unwrap_or(u32::MAX),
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
            .map_err(TransferError::Refused)?;
        let hello = Message::StreamHello {
            token: ticket.token,
        };
        let link =
            DataLink::open_with(&target, hello, "Der Server nahm den Stream nicht an.").await?;
        let (frames, queue) = mpsc::channel(UPLINK_QUEUE);
        let stop = CancellationToken::new();
        tokio::spawn(pump(link, queue, stop.clone()));
        Ok(VideoUplink {
            stream_id: ticket.stream_id,
            frames,
            sequence: AtomicU32::new(0),
            started: Instant::now(),
            stop,
        })
    }

    /// Wohin fremde Bilder gehen; laeuft auf dem Netzwerk-Thread und soll
    /// nur einreihen.
    pub fn on_video(&self, sink: impl Fn(ReceivedVideo) + Send + Sync + 'static) {
        *self.shared.on_video.lock() = Some(Arc::new(sink));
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
        let sink = self.shared.on_video.lock().clone();
        if let Some(sink) = sink {
            sink(ReceivedVideo {
                sender: frame.sender,
                sequence: frame.sequence,
                timestamp_ms: frame.timestamp_ms,
                keyframe: frame.keyframe,
                width: frame.width,
                height: frame.height,
                payload: frame.payload.to_vec(),
            });
        }
    }
}

/// Schiebt die Bilder in den geordneten Stream, bis der Sender faellt oder
/// die Verbindung abbricht; dann legt sie auf.
async fn pump(link: DataLink, mut queue: mpsc::Receiver<Vec<u8>>, stop: CancellationToken) {
    let connection = link.connection.clone();
    let written = async {
        let mut stream = connection.open_uni().await.ok()?;
        stream.set_priority(VIDEO_PRIORITY).ok()?;
        stream.write_all(&[VideoFrame::STREAM_START]).await.ok()?;
        while let Some(frame) = queue.recv().await {
            stream.write_all(&frame).await.ok()?;
        }
        Some(())
    };
    tokio::select! {
        () = stop.cancelled() => {}
        _ = written => {}
    }
    // Schliesst die Warteschlange, damit `is_open` das Ende sieht.
    queue.close();
    connection.close(0u32.into(), b"");
    drop(link);
}
