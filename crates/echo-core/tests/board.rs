//! Die Tafel von der Session bis in die Typen der Oberflaeche, gegen einen
//! echten Server im Prozess.

#![allow(clippy::unwrap_used, clippy::panic)]

mod common;

use std::time::{Duration, Instant};

use common::{TIMEOUT, TestClient, TestServer, settings, until};
use echo_core::Session;
use echo_core::board::{BoardShape, LiveBoard, ShapeKind, Vec2};

/// Reicht Ereignisse an die Tafel, bis `ready` gilt.
async fn pump(session: &Session, board: &mut LiveBoard, ready: impl Fn(&LiveBoard) -> bool) {
    let deadline = Instant::now() + TIMEOUT;
    while !ready(board) {
        while let Some(event) = session.next_event() {
            board.apply(&event.kind, Instant::now());
        }
        assert!(Instant::now() < deadline, "Tafel kam nicht an");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// Schickt, was die Tafel gesammelt hat.
async fn flush(session: &Session, board: &mut LiveBoard) {
    for batch in board.flush(Instant::now(), true) {
        session.edit_board(board.board_id(), batch).await.unwrap();
    }
}

fn note(id: &str, x: f32) -> BoardShape {
    BoardShape {
        x,
        w: 100.0,
        h: 80.0,
        text: "Grüße an alle".into(),
        ..BoardShape::new(id, ShapeKind::Note)
    }
}

#[tokio::test]
async fn drawings_reach_everyone_and_late_viewers_see_the_whole_board() {
    let server = TestServer::start(settings());
    let alice = TestClient::connect(&server, "Alice").await;
    let bob = TestClient::connect(&server, "Bob").await;
    until(&alice.session, |s| s.clients.len() == 2).await;
    let channel = alice.session.snapshot().own_channel().unwrap().id;
    let alice_id = alice.session.snapshot().own_client_id;

    alice.session.create_board(channel, "Plan").await.unwrap();
    let id = alice.session.list_boards(channel).await.unwrap()[0]
        .id
        .clone();
    let mut mine = LiveBoard::new(&id);
    let mut theirs = LiveBoard::new(&id);
    alice.session.open_board(&id).await.unwrap();
    bob.session.open_board(&id).await.unwrap();
    pump(&alice.session, &mut mine, LiveBoard::is_loaded).await;
    pump(&bob.session, &mut theirs, LiveBoard::is_loaded).await;
    assert_eq!(theirs.name(), "Plan");

    alice.session.join_board(&id, true).await.unwrap();
    pump(&bob.session, &mut theirs, |b| b.is_participant(alice_id)).await;

    mine.edit(|doc| doc.change(vec![note("n1", 10.0), note("n2", 20.0)], &[]));
    flush(&alice.session, &mut mine).await;
    pump(&bob.session, &mut theirs, |b| b.document().len() == 2).await;
    assert_eq!(theirs.document().find("n1"), Some(&note("n1", 10.0)));

    // Zuruecknehmen loescht bei allen.
    mine.edit(echo_core::board::BoardDocument::undo);
    flush(&alice.session, &mut mine).await;
    pump(&bob.session, &mut theirs, |b| b.document().is_empty()).await;
    mine.edit(echo_core::board::BoardDocument::redo);
    flush(&alice.session, &mut mine).await;
    pump(&bob.session, &mut theirs, |b| b.document().len() == 2).await;
    pump(&alice.session, &mut mine, |b| b.document().len() == 2).await;

    alice.session.board_pointer(&id, 5.0, 6.0, true);
    pump(&bob.session, &mut theirs, |b| {
        !b.clone().pointers(0, Instant::now()).is_empty()
    })
    .await;
    let pointers = theirs.pointers(0, Instant::now());
    assert_eq!(pointers[0].0, alice_id);
    assert_eq!(pointers[0].1.at, Vec2::new(5.0, 6.0));

    // Wer spaeter oeffnet, bekommt alle Formen in Portionen.
    let carol = TestClient::connect(&server, "Carol").await;
    let mut late = LiveBoard::new(&id);
    carol.session.open_board(&id).await.unwrap();
    pump(&carol.session, &mut late, |b| {
        b.is_loaded() && b.document().len() == 2
    })
    .await;
    assert_eq!(late.document().find("n2"), Some(&note("n2", 20.0)));

    alice.session.close_board(&id);
    alice.session.disconnect().await;
    bob.session.disconnect().await;
    carol.session.disconnect().await;
    server.server.stop().await;
}
