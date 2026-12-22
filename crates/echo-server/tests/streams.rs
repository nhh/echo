//! Radio, Kino und Bildschirm mit echten QUIC-Clients: anmelden, zuschauen,
//! Bilder und Ton, Keyframes, Rechte und das Ende eines Streams.

// Szenarien lesen sich am besten am Stueck.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines
)]

mod common;

use std::net::SocketAddr;
use std::time::Duration;

use common::{Login, TIMEOUT, TestClient, TestServer, connect, media_connection, settings};
use echo_protocol::{FrameKind, Message, Role, StreamDto, StreamKind, VideoFrame, VoiceFrame};
use echo_server::ServerSettings;

/// So lange darf nichts ankommen, wo nichts ankommen soll.
const QUIET: Duration = Duration::from_millis(300);

/// Laenger als die Pause zwischen zwei Bitten um ein Keyframe.
const AFTER_KEYFRAME_PAUSE: Duration = Duration::from_millis(600);

/// Die Medienverbindung eines Streams aus Sicht seines Besitzers.
struct Media {
    _endpoint: quinn::Endpoint,
    connection: quinn::Connection,
    _send: quinn::SendStream,
    _recv: quinn::RecvStream,
    video: Option<quinn::SendStream>,
}

impl Media {
    async fn send_picture(&mut self, sequence: u32, keyframe: bool) {
        if self.video.is_none() {
            let mut video = self.connection.open_uni().await.unwrap();
            video.write_all(&[VideoFrame::STREAM_START]).await.unwrap();
            self.video = Some(video);
        }
        let packed = VideoFrame {
            sender: 0,
            sequence,
            timestamp_ms: sequence * 33,
            keyframe,
            codec: echo_protocol::VideoCodec::H264,
            width: 64,
            height: 36,
            payload: b"h264",
        }
        .pack_for_stream();
        self.video
            .as_mut()
            .unwrap()
            .write_all(&packed)
            .await
            .unwrap();
    }

    /// Ein Tonpaket als eigener Stream, wie der Client es schickt.
    async fn send_sound(&self, sequence: u16) {
        let mut packet = self.connection.open_uni().await.unwrap();
        packet.write_all(&music(0, sequence)).await.unwrap();
        packet.finish().unwrap();
    }
}

fn music(sender: u16, sequence: u16) -> Vec<u8> {
    VoiceFrame {
        kind: FrameKind::Music,
        sender,
        sequence,
        timestamp_ms: 0,
        opus: b"musik",
    }
    .to_bytes()
}

fn ticket(message: Message) -> (String, u16) {
    match message {
        Message::StreamTicket { token, stream_id } => (token, stream_id),
        other => panic!("StreamTicket erwartet: {other:?}"),
    }
}

/// Meldet einen Stream an und verbindet seine Medienverbindung.
async fn start_stream(
    owner: &mut TestClient,
    address: SocketAddr,
    kind: StreamKind,
) -> (u16, Media) {
    let request = Message::RequestStream {
        kind,
        title: "  Film  ".into(),
    };
    let (token, stream_id) = ticket(owner.request(request).await);
    let (endpoint, connection, send, recv, opened) = media_connection(address, &token).await;
    opened.unwrap();
    let media = Media {
        _endpoint: endpoint,
        connection,
        _send: send,
        _recv: recv,
        video: None,
    };
    (stream_id, media)
}

async fn started(client: &mut TestClient) -> StreamDto {
    match client
        .event(|m| matches!(m, Message::StreamStarted { .. }))
        .await
    {
        Message::StreamStarted { stream } => stream,
        _ => unreachable!(),
    }
}

async fn ended(client: &mut TestClient) -> u16 {
    match client
        .event(|m| matches!(m, Message::StreamEnded { .. }))
        .await
    {
        Message::StreamEnded { stream_id } => stream_id,
        _ => unreachable!(),
    }
}

fn is_keyframe_request(message: &Message) -> bool {
    matches!(message, Message::KeyframeRequest { .. })
}

/// Wartet auf eine Bitte um ein Keyframe; `None`, wenn keine kommt.
async fn keyframe_request(owner: &mut TestClient, within: Duration) -> Option<u16> {
    match tokio::time::timeout(within, owner.event(is_keyframe_request)).await {
        Ok(Message::KeyframeRequest { stream_id }) => Some(stream_id),
        _ => None,
    }
}

/// Der Videostream an einen Zuschauer; er beginnt mit seiner Kennung.
async fn video_of(viewer: &TestClient) -> quinn::RecvStream {
    let mut video = tokio::time::timeout(TIMEOUT, viewer.connection.accept_uni())
        .await
        .expect("kein Videostream")
        .unwrap();
    let mut first = [0u8; 1];
    video.read_exact(&mut first).await.unwrap();
    assert_eq!(first[0], VideoFrame::STREAM_START);
    video
}

/// Das naechste Bild: Absender, Nummer, Keyframe.
async fn picture(video: &mut quinn::RecvStream, within: Duration) -> Option<(u16, u32, bool)> {
    tokio::time::timeout(within, async {
        let mut prefix = [0u8; VideoFrame::LENGTH_PREFIX];
        video.read_exact(&mut prefix).await.ok()?;
        let mut body = vec![0; VideoFrame::body_length(prefix)?];
        video.read_exact(&mut body).await.ok()?;
        let frame = VideoFrame::parse(&body).ok()?;
        Some((frame.sender, frame.sequence, frame.keyframe))
    })
    .await
    .ok()
    .flatten()
}

/// Absender und Nummer des naechsten Tonrahmens.
async fn sound(client: &TestClient, within: Duration) -> Option<(u16, u16)> {
    let bytes = client.voice(within).await?;
    let frame = VoiceFrame::parse(&bytes).unwrap();
    assert_eq!(frame.kind, FrameKind::Music);
    Some((frame.sender, frame.sequence))
}

#[tokio::test]
async fn viewers_get_the_pictures_only_while_they_watch() {
    let server = TestServer::start(settings());
    let mut alice = connect(&server, Login::named("Alice")).await.unwrap();
    let mut bob = connect(&server, Login::named("Bob")).await.unwrap();

    let (id, mut media) = start_stream(&mut alice, server.address(), StreamKind::Screen).await;
    let expected = StreamDto {
        id,
        owner: alice.id,
        kind: StreamKind::Screen,
        title: "Film".into(),
    };
    assert_eq!(started(&mut alice).await, expected);
    assert_eq!(started(&mut bob).await, expected);
    assert_ne!(id, alice.id);
    assert_ne!(id, bob.id);

    // Wer einsteigt, braucht ein ganzes Bild.
    bob.ask(Message::WatchStream { stream_id: id })
        .await
        .unwrap();
    assert_eq!(keyframe_request(&mut alice, TIMEOUT).await, Some(id));

    media.send_picture(1, true).await;
    let mut video = video_of(&bob).await;
    assert_eq!(picture(&mut video, TIMEOUT).await, Some((id, 1, true)));
    media.send_picture(2, false).await;
    assert_eq!(picture(&mut video, TIMEOUT).await, Some((id, 2, false)));
    // Alice schaut nicht zu und bekommt nichts.
    assert!(
        tokio::time::timeout(QUIET, alice.connection.accept_uni())
            .await
            .is_err()
    );

    bob.ask(Message::UnwatchStream { stream_id: id })
        .await
        .unwrap();
    media.send_picture(3, true).await;
    assert_eq!(picture(&mut video, QUIET).await, None);

    // Wieder dabei: dasselbe geordnete Stueck traegt die Bilder weiter.
    bob.ask(Message::WatchStream { stream_id: id })
        .await
        .unwrap();
    media.send_picture(4, true).await;
    assert_eq!(picture(&mut video, TIMEOUT).await, Some((id, 4, true)));

    assert_eq!(
        bob.ask(Message::WatchStream { stream_id: 999 }).await,
        Err("Diesen Stream gibt es nicht.".into())
    );
    // Abmelden bei einem Stream, den es nicht gibt, ist kein Fehler.
    bob.ask(Message::UnwatchStream { stream_id: 999 })
        .await
        .unwrap();
}

#[tokio::test]
async fn keyframe_requests_reach_the_sender_at_most_twice_a_second() {
    let server = TestServer::start(settings());
    let mut alice = connect(&server, Login::named("Alice")).await.unwrap();
    let mut bob = connect(&server, Login::named("Bob")).await.unwrap();
    let (id, _media) = start_stream(&mut alice, server.address(), StreamKind::Kino).await;

    bob.ask(Message::WatchStream { stream_id: id })
        .await
        .unwrap();
    assert_eq!(keyframe_request(&mut alice, TIMEOUT).await, Some(id));
    // Ein Keyframe reicht fuer alle, die gleichzeitig fragen.
    bob.ask(Message::KeyframeRequest { stream_id: id })
        .await
        .unwrap();
    assert_eq!(keyframe_request(&mut alice, QUIET).await, None);

    tokio::time::sleep(AFTER_KEYFRAME_PAUSE).await;
    bob.ask(Message::KeyframeRequest { stream_id: id })
        .await
        .unwrap();
    assert_eq!(keyframe_request(&mut alice, TIMEOUT).await, Some(id));

    // Radio hat keine Bilder: weder Zuhoeren noch Fragen holt ein Keyframe.
    let (radio, _radio_media) = start_stream(&mut alice, server.address(), StreamKind::Radio).await;
    tokio::time::sleep(AFTER_KEYFRAME_PAUSE).await;
    bob.ask(Message::WatchStream { stream_id: radio })
        .await
        .unwrap();
    bob.ask(Message::KeyframeRequest { stream_id: radio })
        .await
        .unwrap();
    assert_eq!(keyframe_request(&mut alice, QUIET).await, None);

    // Wer nicht im Kanal des Streams ist, fragt vergebens.
    alice
        .ask(Message::CreateChannel {
            name: "Nebenan".into(),
            parent: 0,
            permanent: true,
            is_deep: false,
            password: None,
            max_clients: -1,
            topic: None,
        })
        .await
        .unwrap();
    bob.ask(Message::JoinChannel {
        channel_id: 2,
        password: None,
    })
    .await
    .unwrap();
    bob.ask(Message::KeyframeRequest { stream_id: id })
        .await
        .unwrap();
    assert_eq!(keyframe_request(&mut alice, QUIET).await, None);
}

#[tokio::test]
async fn radio_reaches_listeners_over_both_ways_but_not_its_owner() {
    let server = TestServer::start(settings());
    let mut alice = connect(&server, Login::named("Alice")).await.unwrap();
    let mut bob = connect(&server, Login::named("Bob")).await.unwrap();
    let (id, media) = start_stream(&mut alice, server.address(), StreamKind::Radio).await;
    started(&mut bob).await;

    // Niemand hoert, bevor er reinhoert; der Besitzer hoert seinen Ton
    // lokal und bekommt ihn nie zurueck (echo-343).
    media.send_sound(1).await;
    assert_eq!(sound(&bob, QUIET).await, None);
    assert_eq!(sound(&alice, QUIET).await, None);

    bob.ask(Message::WatchStream { stream_id: id })
        .await
        .unwrap();
    media.send_sound(2).await;
    assert_eq!(sound(&bob, TIMEOUT).await, Some((id, 2)));
    alice
        .ask(Message::WatchStream { stream_id: id })
        .await
        .unwrap();

    // Als Datagramm ueber die Steuerverbindung, mit der Kennung des Streams.
    alice.connection.send_datagram(music(id, 3).into()).unwrap();
    assert_eq!(sound(&bob, TIMEOUT).await, Some((id, 3)));
    assert_eq!(
        sound(&alice, QUIET).await,
        None,
        "auch als Zuhoerer kein Rueckweg"
    );

    // Fremde Streams und erfundene Kennungen kommen nicht durch.
    bob.connection.send_datagram(music(id, 4).into()).unwrap();
    alice
        .connection
        .send_datagram(music(999, 5).into())
        .unwrap();
    assert_eq!(sound(&bob, QUIET).await, None);
    assert_eq!(sound(&alice, QUIET).await, None);

    // Stummgeschaltete Ausgabe bekommt keine Musik.
    bob.tell(Message::SetState {
        input_muted: None,
        output_muted: Some(true),
        away: None,
        away_message: None,
        nickname: None,
    })
    .await;
    bob.event(|m| matches!(m, Message::ClientChanged { client } if client.output_muted))
        .await;
    media.send_sound(6).await;
    assert_eq!(sound(&bob, QUIET).await, None);

    // Nach dem Ende kommt auch ueber Datagramme nichts mehr.
    media.connection.close(0u32.into(), b"");
    assert_eq!(ended(&mut alice).await, id);
    alice.connection.send_datagram(music(id, 7).into()).unwrap();
    assert_eq!(sound(&alice, QUIET).await, None);
}

#[tokio::test]
async fn film_and_screen_sound_go_to_viewers() {
    let server = TestServer::start(settings());
    let mut alice = connect(&server, Login::named("Alice")).await.unwrap();
    let mut bob = connect(&server, Login::named("Bob")).await.unwrap();
    let (kino, kino_media) = start_stream(&mut alice, server.address(), StreamKind::Kino).await;
    let (screen, screen_media) =
        start_stream(&mut alice, server.address(), StreamKind::Screen).await;

    bob.ask(Message::WatchStream { stream_id: kino })
        .await
        .unwrap();
    kino_media.send_sound(1).await;
    assert_eq!(sound(&bob, TIMEOUT).await, Some((kino, 1)));
    // Beim Kino hoert der Besitzer nicht ueber den Server mit.
    assert_eq!(sound(&alice, QUIET).await, None);

    bob.ask(Message::WatchStream { stream_id: screen })
        .await
        .unwrap();
    screen_media.send_sound(2).await;
    assert_eq!(sound(&bob, TIMEOUT).await, Some((screen, 2)));
    // Auch beim geteilten Bildschirm/Spiel hoert der Besitzer sich nicht selbst zurueck.
    assert_eq!(sound(&alice, QUIET).await, None);
}

#[tokio::test]
async fn a_stream_ends_with_its_connection_its_successor_or_its_owner() {
    let server = TestServer::start(settings());
    let mut alice = connect(&server, Login::named("Alice")).await.unwrap();
    let mut bob = connect(&server, Login::named("Bob")).await.unwrap();

    // Die Medienverbindung legt auf.
    let (first, media) = start_stream(&mut alice, server.address(), StreamKind::Kino).await;
    assert_eq!(started(&mut bob).await.id, first);
    media.connection.close(0u32.into(), b"");
    assert_eq!(ended(&mut bob).await, first);

    // Ein neuer Stream derselben Art ersetzt den alten, und der Server legt
    // dessen Medienverbindung auf; eine andere Art laeuft weiter.
    let (second, old) = start_stream(&mut alice, server.address(), StreamKind::Kino).await;
    let (radio, _radio_media) = start_stream(&mut alice, server.address(), StreamKind::Radio).await;
    assert_eq!(started(&mut bob).await.id, second);
    assert_eq!(started(&mut bob).await.id, radio);
    let request = Message::RequestStream {
        kind: StreamKind::Kino,
        title: "Zweiter Film".into(),
    };
    let (token, third) = ticket(alice.request(request).await);
    assert_eq!(ended(&mut bob).await, second);
    tokio::time::timeout(TIMEOUT, old.connection.closed())
        .await
        .expect("alte Medienverbindung blieb offen");
    let (_endpoint, _connection, _send, _recv, opened) =
        media_connection(server.address(), &token).await;
    opened.unwrap();
    assert_eq!(started(&mut bob).await.id, third);

    // Wer spaeter kommt, sieht die laufenden Streams im Welcome.
    let carol = connect(&server, Login::named("Carol")).await.unwrap();
    let Message::Welcome { streams, .. } = &carol.welcome else {
        unreachable!()
    };
    // Nach Kennung geordnet.
    let running: Vec<_> = streams.iter().map(|s| (s.id, s.kind)).collect();
    let mut wanted = vec![(radio, StreamKind::Radio), (third, StreamKind::Kino)];
    wanted.sort_unstable_by_key(|(id, _)| *id);
    assert_eq!(running, wanted);

    // Der Besitzer geht: seine Streams enden, dann geht er selbst.
    alice.connection.close(0u32.into(), b"");
    let mut gone = vec![ended(&mut bob).await, ended(&mut bob).await];
    gone.sort_unstable();
    let mut expected = vec![radio, third];
    expected.sort_unstable();
    assert_eq!(gone, expected);
    bob.event(|m| matches!(m, Message::ClientLeft { .. })).await;
}

#[tokio::test]
async fn a_viewer_who_leaves_stops_watching() {
    let server = TestServer::start(settings());
    let mut alice = connect(&server, Login::named("Alice")).await.unwrap();
    let mut bob = connect(&server, Login::named("Bob")).await.unwrap();
    let mut carol = connect(&server, Login::named("Carol")).await.unwrap();
    let (id, mut media) = start_stream(&mut alice, server.address(), StreamKind::Screen).await;

    bob.ask(Message::WatchStream { stream_id: id })
        .await
        .unwrap();
    carol
        .ask(Message::WatchStream { stream_id: id })
        .await
        .unwrap();
    bob.connection.close(0u32.into(), b"");
    alice
        .event(|m| matches!(m, Message::ClientLeft { .. }))
        .await;

    media.send_picture(1, true).await;
    let mut video = video_of(&carol).await;
    assert_eq!(picture(&mut video, TIMEOUT).await, Some((id, 1, true)));
}

#[tokio::test]
async fn streams_follow_their_owner_from_channel_to_channel() {
    let server = TestServer::start(settings());
    let mut alice = connect(&server, Login::named("Alice")).await.unwrap();
    let mut bob = connect(&server, Login::named("Bob")).await.unwrap();
    alice
        .ask(Message::CreateChannel {
            name: "Kino".into(),
            parent: 0,
            permanent: true,
            is_deep: false,
            password: None,
            max_clients: -1,
            topic: None,
        })
        .await
        .unwrap();
    let (id, mut media) = start_stream(&mut alice, server.address(), StreamKind::Kino).await;

    let join = |channel_id| Message::JoinChannel {
        channel_id,
        password: None,
    };
    alice.ask(join(2)).await.unwrap();
    assert_eq!(
        bob.ask(Message::WatchStream { stream_id: id }).await,
        Err("Der Stream läuft in einem anderen Kanal.".into())
    );
    bob.ask(join(2)).await.unwrap();
    bob.ask(Message::WatchStream { stream_id: id })
        .await
        .unwrap();
    media.send_picture(1, true).await;
    let mut video = video_of(&bob).await;
    assert_eq!(picture(&mut video, TIMEOUT).await, Some((id, 1, true)));

    // Der Kanal verschwindet; beide landen in der Lobby, und das Bild laeuft
    // ohne neue Anmeldung weiter.
    alice
        .ask(Message::DeleteChannel { channel_id: 2 })
        .await
        .unwrap();
    bob.event(|m| matches!(m, Message::ChannelRemoved { channel_id: 2 }))
        .await;
    media.send_picture(2, true).await;
    assert_eq!(picture(&mut video, TIMEOUT).await, Some((id, 2, true)));

    // Wer den Kanal wechselt, bleibt eingetragen, bekommt aber nichts mehr.
    alice
        .ask(Message::CreateChannel {
            name: "Ruhe".into(),
            parent: 0,
            permanent: true,
            is_deep: false,
            password: None,
            max_clients: -1,
            topic: None,
        })
        .await
        .unwrap();
    let Message::ChannelAdded { channel } = bob
        .event(|m| matches!(m, Message::ChannelAdded { channel } if channel.name == "Ruhe"))
        .await
    else {
        unreachable!()
    };
    bob.ask(join(channel.id)).await.unwrap();
    media.send_picture(3, true).await;
    assert_eq!(picture(&mut video, QUIET).await, None);
}

#[tokio::test]
async fn guests_may_not_stream_and_tickets_count_once() {
    let server = TestServer::start(ServerSettings {
        default_role: Role::Guest,
        ..settings()
    });
    let mut alice = connect(&server, Login::named("Alice")).await.unwrap();
    let mut guest = connect(&server, Login::named("Gast")).await.unwrap();
    assert_eq!(guest.role(), Role::Guest);
    assert_eq!(
        guest
            .ask(Message::RequestStream {
                kind: StreamKind::Radio,
                title: "Musik".into(),
            })
            .await,
        Err("Keine Berechtigung.".into())
    );

    let (_, _, _, _, refused) = media_connection(server.address(), "falsch").await;
    assert_eq!(refused, Err("Die Eintrittskarte ist abgelaufen.".into()));

    let request = Message::RequestStream {
        kind: StreamKind::Screen,
        title: "Bildschirm".into(),
    };
    let (token, _) = ticket(alice.request(request).await);
    let (_endpoint, _connection, _send, _recv, opened) =
        media_connection(server.address(), &token).await;
    opened.unwrap();
    let (_, _, _, _, again) = media_connection(server.address(), &token).await;
    assert_eq!(again, Err("Die Eintrittskarte ist abgelaufen.".into()));

    // Ein Gast darf zuschauen.
    let id = started(&mut guest).await.id;
    guest
        .ask(Message::WatchStream { stream_id: id })
        .await
        .unwrap();
}

#[tokio::test]
async fn cinema_watch_together_state_and_controls_work_across_channel() {
    use echo_protocol::{AudioTrackDto, CinemaCommand, CinemaStateDto};

    let server = TestServer::start(settings());
    let mut host = connect(&server, Login::named("Host")).await.unwrap();
    let mut viewer = connect(&server, Login::named("Arthas")).await.unwrap();
    let (id, _media) = start_stream(&mut host, server.address(), StreamKind::Kino).await;
    started(&mut viewer).await;

    let mut state = CinemaStateDto {
        stream_id: id,
        title: "Dune".into(),
        duration_ms: 9_000_000,
        position_ms: 12_000,
        paused: false,
        audio_tracks: vec![AudioTrackDto {
            id: 2,
            label: "Deutsch · AC-3 5.1".into(),
        }],
        active_audio: Some(2),
        last_action: None,
        shared_control: false,
    };

    // Nur der Besitzer darf den Zustand setzen.
    assert!(
        viewer
            .ask(Message::CinemaState {
                state: state.clone(),
            })
            .await
            .is_err()
    );

    host.ask(Message::CinemaState {
        state: state.clone(),
    })
    .await
    .unwrap();

    // Zuschauer im Kanal erhaelt den Zustand.
    let received = viewer
        .event(|m| matches!(m, Message::CinemaState { .. }))
        .await;
    assert_eq!(
        received,
        Message::CinemaState {
            state: state.clone()
        }
    );

    // Ohne Freigabe steuert nur der Host (echo-383).
    assert_eq!(
        viewer
            .ask(Message::CinemaControl {
                stream_id: id,
                command: CinemaCommand::Pause,
            })
            .await,
        Err("Diesen Film steuert nur, wer ihn zeigt.".into())
    );
    state.shared_control = true;
    host.ask(Message::CinemaState {
        state: state.clone(),
    })
    .await
    .unwrap();

    // Danach jeder im Kanal; der Host erhaelt den Namen des Ausloesers.
    viewer
        .ask(Message::CinemaControl {
            stream_id: id,
            command: CinemaCommand::Pause,
        })
        .await
        .unwrap();
    let control = host
        .event(|m| matches!(m, Message::CinemaControlEvent { .. }))
        .await;
    assert_eq!(
        control,
        Message::CinemaControlEvent {
            stream_id: id,
            by_name: "Arthas".into(),
            command: CinemaCommand::Pause,
        }
    );

    // Ein Spaetkommer im Kanal bekommt beim Betreten den gespeicherten Zustand.
    let mut late = connect(&server, Login::named("Jaina")).await.unwrap();
    let late_state = late
        .event(|m| matches!(m, Message::CinemaState { .. }))
        .await;
    assert_eq!(late_state, Message::CinemaState { state });
}
