//! Bildschirm teilen ueber die Session (echo-264): ein eigener Stream mit
//! `VideoUplink`, ein Zuschauer bekommt die Bilder ueber `on_video`, gegen
//! den echten Server im Prozess.

#![allow(clippy::unwrap_used, clippy::panic)]

mod common;

use std::time::Duration;

use common::{TIMEOUT, TestClient, TestServer, settings, until};
use echo_core::{Queued, ReceivedVideo};
use echo_protocol::{StreamKind, VideoCodec};
use tokio::sync::mpsc;

/// So oft schickt der Sender ein Bild, bis beim Zuschauer eines ankommt:
/// der Server reicht erst ab dem naechsten Keyframe nach dem Zuschauen
/// weiter.
const FRAME_INTERVAL: Duration = Duration::from_millis(50);

#[tokio::test]
async fn a_viewer_sees_the_pictures_of_a_shared_screen() {
    let server = TestServer::start(settings());
    let alice = TestClient::connect(&server, "Alice").await;
    let bob = TestClient::connect(&server, "Bob").await;
    until(&alice.session, |s| s.clients.len() == 2).await;
    let alice_id = alice.session.snapshot().own_client_id;

    let (seen, mut pictures) = mpsc::unbounded_channel::<ReceivedVideo>();
    bob.session.on_video(move |video| {
        let _ = seen.send(video);
    });

    let uplink = alice
        .session
        .open_video_uplink(StreamKind::Screen, "Folien")
        .await
        .unwrap();
    assert!(uplink.is_open());
    until(&bob.session, |s| {
        s.stream_of(alice_id, StreamKind::Screen).is_some()
    })
    .await;
    bob.session
        .watch(StreamKind::Screen, uplink.stream_id())
        .await
        .unwrap();

    let picture = tokio::time::timeout(TIMEOUT, async {
        loop {
            assert_eq!(
                uplink.send(VideoCodec::H264, &[0, 0, 1, 0x65, 7], true, 64, 48),
                Queued::Sent
            );
            tokio::select! {
                Some(picture) = pictures.recv() => break picture,
                () = tokio::time::sleep(FRAME_INTERVAL) => {}
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(picture.sender, uplink.stream_id());
    assert!(picture.keyframe);
    assert_eq!(picture.codec, VideoCodec::H264);
    assert_eq!((picture.width, picture.height), (64, 48));
    assert_eq!(picture.payload.as_ref(), [0, 0, 1, 0x65, 7]);

    // Zweites GOP oeffnet einen neuen QUIC-Stream; nachfolgende Bilder kommen an.
    assert_eq!(
        uplink.send(VideoCodec::H264, &[0, 0, 1, 0x65, 9], true, 64, 48),
        Queued::Sent
    );
    assert_eq!(
        uplink.send(VideoCodec::H264, &[0, 0, 1, 0x41, 10], false, 64, 48),
        Queued::Sent
    );
    let next = tokio::time::timeout(TIMEOUT, async {
        loop {
            let p = pictures.recv().await.unwrap();
            if p.payload.as_ref() == [0, 0, 1, 0x41, 10] {
                break p;
            }
        }
    })
    .await
    .unwrap();
    assert!(!next.keyframe);

    // Begleitton ueber VideoUplink (QUIC-Datagramm) erreicht den Zuschauer.
    let (heard, mut sound) = mpsc::unbounded_channel();
    bob.session.on_voice(move |frame| {
        let _ = heard.send(frame);
    });
    assert_eq!(uplink.send_sound(40, &[1, 2, 3, 4]), Queued::Sent);
    let audio = tokio::time::timeout(TIMEOUT, sound.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(audio.sender, uplink.stream_id());
    assert_eq!(audio.opus, [1, 2, 3, 4]);

    // Faellt der Sender, endet der Stream auch beim Zuschauer.
    drop(uplink);
    until(&bob.session, |s| {
        s.stream_of(alice_id, StreamKind::Screen).is_none()
    })
    .await;
}
