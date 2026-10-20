//! Streams anmelden und zuschauen ueber die Session, gegen einen echten
//! Server im Prozess. Was der Server zu Streams sagt, haengt an seinem Stand;
//! die Session muss nur ehrlich weitergeben.

#![allow(clippy::unwrap_used, clippy::panic)]

mod common;

use common::{TestClient, TestServer, settings};
use echo_core::EventKind;
use echo_protocol::StreamKind;

#[tokio::test]
async fn streams_are_asked_for_watched_and_nudged() {
    let server = TestServer::start(settings());
    let alice = TestClient::connect(&server, "Alice").await;

    // Keinem zuschauen, wenn man niemandem zuschaut, fragt nicht nach.
    alice.session.watch(StreamKind::Screen, 0).await.unwrap();
    // Eine Ablehnung darf nicht als Anmeldung gemerkt werden.
    let first = alice.session.watch(StreamKind::Screen, 7).await;
    let again = alice.session.watch(StreamKind::Screen, 7).await;
    assert_eq!(first.is_ok(), again.is_ok());
    // In Reihenfolge: an, ab, an — alle drei kommen zurueck.
    let (a, b, c) = tokio::join!(
        alice.session.watch(StreamKind::Kino, 3),
        alice.session.watch(StreamKind::Kino, 0),
        alice.session.watch(StreamKind::Kino, 4),
    );
    assert!(b.is_ok());
    assert_eq!(a.is_ok(), c.is_ok());

    match alice
        .session
        .request_stream(StreamKind::Radio, "Musik")
        .await
    {
        Ok(ticket) => assert!(!ticket.token.is_empty() && ticket.stream_id != 0),
        Err(reason) => assert!(!reason.is_empty()),
    }
    // Fluechtig: ohne Antwort und ohne Folgen fuer die Verbindung. Die
    // Antwort danach kommt auf demselben Stream, also nach allem, was die
    // Bitte ausgeloest haette.
    alice.session.request_keyframe(1);
    alice.session.set_away(true, "kurz weg").await.unwrap();
    assert!(
        std::iter::from_fn(|| alice.session.next_event())
            .all(|e| !matches!(e.kind, EventKind::KeyframeRequested { .. }))
    );

    alice.session.disconnect().await;
    assert_eq!(
        alice
            .session
            .watch(StreamKind::Screen, 9)
            .await
            .unwrap_err(),
        "Nicht verbunden."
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
