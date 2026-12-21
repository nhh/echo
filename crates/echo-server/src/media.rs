//! Die Wege der Streams (echo-16, echo-49, echo-62).
//!
//! Herein: je Stream eine eigene Medienverbindung, die statt `Open` ein
//! `StreamHello` schickt. Ton kommt darauf als ein unidirektionaler Stream je
//! Paket wie die Sprache; Bilder kommen in einem einzigen geordneten Stream,
//! der mit [`VideoFrame::STREAM_START`] beginnt. Radio und Filmton koennen
//! auch als Datagramm ueber die Steuerverbindung kommen (echo-146, echo-147).
//!
//! Hinaus: Ton wie Sprache, Bilder ueber einen geordneten Stream je
//! Zuschauer, gefuellt aus seiner Warteschlange.
//!
//! Weitergereicht wird ohne die Sperre von `ServerState`, und immer unter der
//! Kennung des Streams, nicht unter der des Nutzers: so regelt jeder Zuhoerer
//! ihn fuer sich, ohne den Sprecher mitzudrehen.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use bytes::{Bytes, BytesMut};
use echo_protocol::{FrameKind, VideoFrame, VoiceFrame, Wire};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::client::Client;
use crate::state::ServerState;
use crate::streams::{Delivery, MediaStream, SharedFrame};

/// Groesster Tonrahmen auf der Leitung.
const MAX_SOUND_PACKET: usize = Wire::MAX_VOICE_FRAME_BYTES + VoiceFrame::HEADER_SIZE;

/// Die eigenen Tonstreams einer Steuerverbindung, die schon als Datagramm
/// kamen; erspart die Sperre je Rahmen (echo-146).
pub(crate) type SoundStreams = HashMap<u16, Arc<MediaStream>>;

/// Liest die Medienverbindung, bis sie zugeht, der Stream endet oder der
/// Server stoppt; danach ist der Stream zu Ende.
pub(crate) async fn run(
    connection: &quinn::Connection,
    state: &Arc<ServerState>,
    stream: &Arc<MediaStream>,
    closing: &CancellationToken,
) {
    tokio::select! {
        () = closing.cancelled() => {}
        () = stream.closing().cancelled() => {}
        () = receive_packets(connection, state, stream) => {}
        () = receive_datagrams(connection, state, stream) => {}
    }
    state.end_stream(stream);
}

async fn receive_datagrams(
    connection: &quinn::Connection,
    state: &ServerState,
    stream: &MediaStream,
) {
    while let Ok(datagram) = connection.read_datagram().await {
        if datagram.len() > MAX_SOUND_PACKET {
            continue;
        }
        if let Some(frame) = stamp_sound(datagram, stream.id) {
            state.forward_sound(stream, &frame);
        }
    }
}

async fn receive_packets(
    connection: &quinn::Connection,
    state: &Arc<ServerState>,
    stream: &Arc<MediaStream>,
) {
    while let Ok(packet) = connection.accept_uni().await {
        let state = Arc::clone(state);
        let stream = Arc::clone(stream);
        tokio::spawn(async move {
            // Ein abgebrochenes Paket ist ein verlorenes Paket, mehr nicht.
            let _ = read_packet(packet, &state, &stream).await;
        });
    }
}

async fn read_packet(
    mut packet: quinn::RecvStream,
    state: &ServerState,
    stream: &MediaStream,
) -> Result<(), quinn::ReadExactError> {
    let mut first = [0u8; 1];
    packet.read_exact(&mut first).await?;
    if first[0] == VideoFrame::STREAM_START {
        return read_video(&mut packet, state, stream).await;
    }
    // Hier kommt nur noch Ton; zu lange Pakete fallen mit dem Fehler weg.
    let Ok(rest) = packet.read_to_end(MAX_SOUND_PACKET - 1).await else {
        return Ok(());
    };
    let mut bytes = Vec::with_capacity(1 + rest.len());
    bytes.push(first[0]);
    bytes.extend_from_slice(&rest);
    if let Some(frame) = stamp_sound(bytes.into(), stream.id) {
        state.forward_sound(stream, &frame);
    }
    Ok(())
}

/// Nur Musik (Radio, Filmton), mit der Kennung des Streams als Absender.
fn stamp_sound(packet: Bytes, stream_id: u16) -> Option<Bytes> {
    let kind = VoiceFrame::parse(&packet).ok()?.kind;
    if kind != FrameKind::Music {
        return None;
    }
    stamp_audio_sender(packet, stream_id)
}

/// Traegt den Absender moeglichst direkt im vorhandenen Puffer ein; nur wenn
/// `Bytes` geteilt ist, entsteht eine Kopie.
pub(crate) fn stamp_audio_sender(packet: Bytes, sender_id: u16) -> Option<Bytes> {
    let mut owned = match packet.try_into_mut() {
        Ok(owned) => owned,
        Err(shared) => BytesMut::from(shared.as_ref()),
    };
    VoiceFrame::stamp_sender(&mut owned, sender_id).ok()?;
    Some(owned.freeze())
}

/// Anfangsgroesse des wiederverwendeten Lese-Puffers fuer eingehende Bilder.
const VIDEO_READ_CAPACITY: usize = 64 * 1024;

/// Bilder bis zum Ende des Streams. Eine unmoegliche Laenge heisst, dass der
/// Stream nicht mehr zu lesen ist; ein Bild, das keines ist, faellt weg.
async fn read_video(
    packet: &mut quinn::RecvStream,
    state: &ServerState,
    stream: &MediaStream,
) -> Result<(), quinn::ReadExactError> {
    let mut scratch = BytesMut::with_capacity(VIDEO_READ_CAPACITY);
    loop {
        let mut prefix = [0u8; VideoFrame::LENGTH_PREFIX];
        packet.read_exact(&mut prefix).await?;
        let Some(length) = VideoFrame::body_length(prefix) else {
            return Ok(());
        };
        // Gelesen wird direkt in den wiederverwendeten Puffer und per `split`
        // kopierfrei an alle Zuschauer weitergereicht.
        let total = VideoFrame::LENGTH_PREFIX + length;
        scratch.clear();
        scratch.resize(total, 0);
        scratch[..VideoFrame::LENGTH_PREFIX].copy_from_slice(&prefix);
        packet
            .read_exact(&mut scratch[VideoFrame::LENGTH_PREFIX..])
            .await?;
        let wire = scratch.split();
        if let Some((sequence, frame)) = seal(wire, stream.id) {
            if !stream.accept_video_frame(sequence, frame.keyframe) {
                let _ = packet.stop(0u32.into());
                return Ok(());
            }
            state.forward_video(stream, &frame);
        }
    }
}

/// Prueft das gelesene Bild und traegt den Absender ein; `None`, wenn es
/// kein Videobild ist.
fn seal(mut wire: BytesMut, stream_id: u16) -> Option<(u32, SharedFrame)> {
    let body = &mut wire[VideoFrame::LENGTH_PREFIX..];
    let parsed = VideoFrame::parse(body).ok()?;
    let (sequence, keyframe) = (parsed.sequence, parsed.keyframe);
    VideoFrame::stamp_sender(body, stream_id).ok()?;
    Some((
        sequence,
        SharedFrame {
            wire: wire.freeze(),
            sender: stream_id,
            keyframe,
            received_at: Instant::now(),
        },
    ))
}

/// Radio oder Filmton als Datagramm der Steuerverbindung (echo-146,
/// echo-147): der Absender ist die Kennung des Streams, und der muss diesem
/// Client gehoeren. Weiter geht es wie ueber die Medienverbindung.
pub(crate) fn forward_sound_datagram(
    state: &ServerState,
    owner: &Client,
    known: &mut SoundStreams,
    stream_id: u16,
    packet: &Bytes,
) {
    let cached = known
        .get(&stream_id)
        .filter(|s| !s.is_ended())
        .map(Arc::clone);
    let stream = if let Some(stream) = cached {
        stream
    } else {
        known.remove(&stream_id);
        let Some(found) = state.sound_stream_of(owner, stream_id) else {
            return;
        };
        known.insert(stream_id, Arc::clone(&found));
        found
    };
    state.forward_sound(&stream, packet);
}

/// Schreibt die Bilder an einen Zuschauer der Reihe nach, jedes mit einem
/// einzigen Write (echo-80). Endet nicht von selbst; die Verbindung beendet
/// es mit ihrem Ende.
pub(crate) async fn video_loop(
    connection: &quinn::Connection,
    state: &ServerState,
    client: &Client,
    mut queue: mpsc::Receiver<SharedFrame>,
) {
    let mut video = None;
    while let Some(frame) = queue.recv().await {
        match client.video_delivery(&frame) {
            Delivery::Send => match write_video(connection, video.take(), &frame).await {
                Ok(open) => video = Some(open),
                Err(_) if client.skip_video(frame.sender) => {
                    state.request_keyframe(None, frame.sender);
                }
                Err(_) => {}
            },
            Delivery::DropAndAskForKeyframe => {
                // Gestauten QUIC-Stream sofort abbrechen, damit alte Frames
                // nicht das Erholungs-Keyframe blockieren.
                if let Some(mut stalled) = video.take() {
                    let _ = stalled.reset(0u32.into());
                }
                state.request_keyframe(None, frame.sender);
            }
            Delivery::Drop => {
                if let Some(mut stalled) = video.take() {
                    let _ = stalled.reset(0u32.into());
                }
            }
        }
    }
    // Die Warteschlange schliesst erst mit dem Client; bis dahin haengt
    // hier nichts die Verbindung ab.
    std::future::pending::<()>().await;
}

/// Oeffnet den Stream beim ersten Bild. Bricht er ab, geht es mit einem
/// neuen weiter; der Zuschauer faengt am naechsten Keyframe wieder an.
async fn write_video(
    connection: &quinn::Connection,
    video: Option<quinn::SendStream>,
    frame: &SharedFrame,
) -> Result<quinn::SendStream, VideoWriteError> {
    let mut video = if let Some(video) = video {
        video
    } else {
        let mut fresh = connection.open_uni().await?;
        fresh.set_priority(VIDEO_PRIORITY)?;
        fresh.write_all(&[VideoFrame::STREAM_START]).await?;
        fresh
    };
    // `write_all` kopierte das Bild fuer jeden Zuschauer in den Sendepuffer;
    // so teilen sich alle denselben, bis der letzte ihn bestaetigt hat.
    video.write_chunk(frame.wire.clone()).await?;
    Ok(video)
}

/// Bilder hinter allem anderen: sonst verhungert der Pong an einer duennen
/// Leitung (echo-179).
const VIDEO_PRIORITY: i32 = -1;

#[derive(Debug, thiserror::Error)]
enum VideoWriteError {
    #[error("{0}")]
    Connection(#[from] quinn::ConnectionError),
    #[error("{0}")]
    Write(#[from] quinn::WriteError),
    #[error("{0}")]
    Closed(#[from] quinn::ClosedStream),
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sound(kind: FrameKind) -> Bytes {
        VoiceFrame {
            kind,
            sender: 0,
            sequence: 1,
            timestamp_ms: 2,
            opus: b"opus",
        }
        .to_bytes()
        .into()
    }

    #[test]
    fn only_music_passes_with_the_stream_as_sender() {
        let stamped = stamp_sound(sound(FrameKind::Music), 9).unwrap();
        assert_eq!(VoiceFrame::parse(&stamped).unwrap().sender, 9);
        assert!(stamp_sound(sound(FrameKind::Voice), 9).is_none());
        assert!(stamp_sound(Bytes::from_static(&[2, 0]), 9).is_none());
    }

    #[test]
    fn stamping_unique_packet_reuses_its_buffer() {
        let packet = sound(FrameKind::Voice);
        let ptr = packet.as_ptr();
        let stamped = stamp_audio_sender(packet, 42).unwrap();
        assert_eq!(stamped.as_ptr(), ptr);
        let parsed = VoiceFrame::parse(&stamped).unwrap();
        assert_eq!((parsed.sender, parsed.opus), (42, &b"opus"[..]));
    }

    #[test]
    fn stamping_shared_packet_copies_without_mutating_sibling() {
        let packet = sound(FrameKind::Voice);
        let sibling = packet.clone();
        let stamped = stamp_audio_sender(packet, 42).unwrap();
        assert_eq!(VoiceFrame::parse(&stamped).unwrap().sender, 42);
        assert_eq!(VoiceFrame::parse(&sibling).unwrap().sender, 0);
    }

    #[test]
    fn stamping_short_packet_returns_none() {
        assert!(stamp_audio_sender(Bytes::from_static(&[1, 0]), 42).is_none());
    }

    #[test]
    fn pictures_are_sealed_with_the_stream_as_sender() {
        let packed = VideoFrame {
            sender: 0,
            sequence: 1,
            timestamp_ms: 2,
            keyframe: true,
            codec: echo_protocol::VideoCodec::H264,
            width: 4,
            height: 4,
            payload: b"h264",
        }
        .pack_for_stream();
        let (seq, frame) = seal(BytesMut::from(&packed[..]), 9).unwrap();
        assert_eq!(seq, 1);
        assert!(frame.keyframe);
        assert_eq!(frame.sender, 9);
        assert_eq!(frame.wire.len(), packed.len());
        let body = VideoFrame::parse(&frame.wire[VideoFrame::LENGTH_PREFIX..]).unwrap();
        assert_eq!((body.sender, body.payload), (9, &b"h264"[..]));

        let mut foreign = packed.clone();
        foreign[VideoFrame::LENGTH_PREFIX] = 2;
        assert!(seal(BytesMut::from(&foreign[..]), 9).is_none());
    }
}
