//! Streams anmelden, zuschauen und um Keyframes bitten ueber die Session,
//! gegen den echten Streamserver im Prozess. Die Medienverbindung baut hier
//! der Test selbst auf (nur `StreamHello`, keine Rahmen); Bilder ueber
//! `VideoUplink` prueft `video.rs`.

#![allow(clippy::unwrap_used, clippy::panic)]

mod common;

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use common::{TIMEOUT, TestClient, TestServer, event, settings, until};
use echo_core::{EventKind, RequestError, Session, StreamTicket};
use echo_protocol::{Envelope, Message, StreamKind, Wire, read_message, write_message};

/// So oft fragt der Test nach einem Keyframe, bis eines ankommt; der Server
/// leitet hoechstens alle 500 ms eine Bitte weiter.
const KEYFRAME_RETRY: Duration = Duration::from_millis(100);

/// Eine Medienverbindung, die mit dem Ticket den Stream startet. Solange sie
/// offen ist, laeuft er.
struct Media {
    _endpoint: quinn::Endpoint,
    connection: quinn::Connection,
}

impl Media {
    async fn open(server: &TestServer, ticket: &StreamTicket) -> Self {
        let socket = std::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let mut endpoint = quinn::Endpoint::new(
            echo_quic::endpoint_config().unwrap(),
            None,
            socket,
            Arc::new(quinn::TokioRuntime),
        )
        .unwrap();
        endpoint.set_default_client_config(echo_quic::client_config(Wire::ALPN).unwrap());
        let address: SocketAddr = server.address().parse().unwrap();
        let connection = endpoint.connect(address, "echo").unwrap().await.unwrap();
        let (mut send, mut recv) = connection.open_bi().await.unwrap();
        let hello = Envelope {
            request_id: 1,
            message: Message::StreamHello {
                token: ticket.token.clone(),
            },
        };
        write_message(&mut send, &hello).await.unwrap();
        let answer = tokio::time::timeout(TIMEOUT, read_message(&mut recv))
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(
            matches!(answer.message, Message::Reply { ok: true, .. }),
            "Medienverbindung abgelehnt: {answer:?}"
        );
        Self {
            _endpoint: endpoint,
            connection,
        }
    }

    fn close(&self) {
        self.connection.close(0u32.into(), b"");
    }
}

async fn keyframe_request(session: &Session) -> (u16, StreamKind) {
    event(session, |kind| match kind {
        EventKind::KeyframeRequested { stream_id, kind } => Some((*stream_id, *kind)),
        _ => None,
    })
    .await
}

#[tokio::test]
async fn a_stream_starts_is_watched_nudged_and_ends() {
    let server = TestServer::start(settings());
    let alice = TestClient::connect(&server, "Alice").await;
    let bob = TestClient::connect(&server, "Bob").await;
    until(&alice.session, |s| s.clients.len() == 2).await;
    let alice_id = alice.session.snapshot().own_client_id;

    let ticket = alice
        .session
        .request_stream(StreamKind::Screen, " Folien ")
        .await
        .unwrap();
    assert!(!ticket.token.is_empty() && ticket.stream_id != 0);
    let media = Media::open(&server, &ticket).await;
    for session in [&alice.session, &bob.session] {
        until(session, |s| {
            s.stream_of(alice_id, StreamKind::Screen).is_some()
        })
        .await;
    }
    let shown = bob.session.snapshot();
    let stream = shown.stream_of(alice_id, StreamKind::Screen).unwrap();
    assert_eq!(
        (stream.id, stream.title.as_str()),
        (ticket.stream_id, "Folien")
    );

    // Wer einsteigt, braucht ein ganzes Bild: der Besitzer erfaehrt es.
    bob.session
        .watch(StreamKind::Screen, ticket.stream_id)
        .await
        .unwrap();
    assert_eq!(
        keyframe_request(&alice.session).await,
        (ticket.stream_id, StreamKind::Screen)
    );
    // Dasselbe nochmal ist kein Wechsel und geht nicht zum Server.
    bob.session
        .watch(StreamKind::Screen, ticket.stream_id)
        .await
        .unwrap();

    // Die Bitte des Zuschauers kommt beim Besitzer an, nicht bei ihm selbst.
    let asked = tokio::time::timeout(TIMEOUT, async {
        loop {
            bob.session.request_keyframe(ticket.stream_id);
            tokio::time::sleep(KEYFRAME_RETRY).await;
            if let Some(event) = std::iter::from_fn(|| alice.session.next_event())
                .find(|e| matches!(e.kind, EventKind::KeyframeRequested { .. }))
            {
                return event.kind;
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(
        asked,
        EventKind::KeyframeRequested {
            stream_id: ticket.stream_id,
            kind: StreamKind::Screen
        }
    );
    bob.session.set_away(true, "kurz weg").await.unwrap();
    assert!(
        std::iter::from_fn(|| bob.session.next_event())
            .all(|e| !matches!(e.kind, EventKind::KeyframeRequested { .. }))
    );

    refusals_are_forgotten_and_order_holds(&bob.session, ticket.stream_id).await;

    // Mit der Medienverbindung endet der Stream bei allen.
    media.close();
    for session in [&alice.session, &bob.session] {
        until(session, |s| s.streams.is_empty()).await;
    }

    alice.session.disconnect().await;
    bob.session.disconnect().await;
    server.server.stop().await;
}

/// Ablehnungen kommen mit dem Grund des Servers und werden nicht als
/// Zuschauen gemerkt; Wechsel kommen in der Reihenfolge der Aufrufe an.
async fn refusals_are_forgotten_and_order_holds(bob: &Session, stream_id: u16) {
    let missing = bob.watch(StreamKind::Screen, 999).await;
    assert_eq!(
        missing.unwrap_err(),
        RequestError::Refused(Some("Diesen Stream gibt es nicht.".into()))
    );
    // Nicht gemerkt: derselbe Aufruf fragt wieder.
    assert!(bob.watch(StreamKind::Screen, 999).await.is_err());
    let (wrong, off, on) = tokio::join!(
        bob.watch(StreamKind::Screen, 999),
        bob.watch(StreamKind::Screen, 0),
        bob.watch(StreamKind::Screen, stream_id),
    );
    assert!(wrong.is_err());
    assert_eq!((off, on), (Ok(()), Ok(())));
}

#[tokio::test]
async fn without_a_connection_nothing_is_asked() {
    let server = TestServer::start(settings());
    let alice = TestClient::connect(&server, "Alice").await;
    // Niemandem zuschauen, wenn man niemandem zuschaut, fragt nicht nach.
    alice.session.watch(StreamKind::Kino, 0).await.unwrap();

    alice.session.disconnect().await;
    assert_eq!(
        alice
            .session
            .watch(StreamKind::Screen, 9)
            .await
            .unwrap_err(),
        RequestError::NotConnected
    );
    assert!(
        alice
            .session
            .request_stream(StreamKind::Kino, "Film")
            .await
            .is_err()
    );
    server.server.stop().await;
}
