//! Das Bild des Servers (echo-379) mit echten QUIC-Clients: wer es setzen
//! darf, wer davon erfaehrt und dass es einen Neustart uebersteht.

#![allow(clippy::unwrap_used, clippy::panic)]

mod common;

use common::{
    Login, TestClient, TestServer, connect, connect_to, download, settings, token, upload,
};
use echo_protocol::{ArchiveRef, ChatImageDto, ChatScope, Message, Wire};
use tempfile::TempDir;

/// Der Anfang eines PNG; mehr prueft der Server nicht.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
];

fn picture_request(size: u64, edge: u32) -> Message {
    Message::RequestServerPictureUpload {
        size,
        width: edge,
        height: edge,
    }
}

fn image_request(id: &str) -> Message {
    Message::RequestImageDownload {
        archive: ArchiveRef {
            scope: ChatScope::Server,
            channel: 0,
            peer: String::new(),
        },
        image_id: id.into(),
    }
}

async fn picture(client: &mut TestClient) -> Option<ChatImageDto> {
    match client
        .event(|m| matches!(m, Message::ServerPicture { .. }))
        .await
    {
        Message::ServerPicture { image } => image,
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn an_admin_sets_and_removes_the_picture_for_everyone() {
    let server = TestServer::start(settings());
    let mut owner = connect(&server, Login::named("Owner")).await.unwrap();
    let mut bob = connect(&server, Login::named("Bob")).await.unwrap();
    assert_eq!(picture(&mut bob).await, None);

    let ticket = owner.request(picture_request(PNG.len() as u64, 64)).await;
    upload(server.address(), &token(ticket), PNG).await.unwrap();
    let image = picture(&mut bob).await.unwrap();
    let ticket = bob.request(image_request(&image.id)).await;
    assert_eq!(
        download(server.address(), &token(ticket)).await.unwrap(),
        PNG
    );
    let again = owner.ask(picture_request(10, 64)).await;
    assert!(again.unwrap_err().contains("Warte"));

    owner.ask(Message::RemoveServerPicture).await.unwrap();
    assert_eq!(picture(&mut bob).await, None);
    assert!(bob.ask(image_request(&image.id)).await.is_err());
}

#[tokio::test]
async fn members_and_oversized_pictures_are_refused() {
    let server = TestServer::start(settings());
    let mut owner = connect(&server, Login::named("Owner")).await.unwrap();
    let mut bob = connect(&server, Login::named("Bob")).await.unwrap();

    assert!(bob.ask(picture_request(10, 64)).await.is_err());
    assert!(bob.ask(Message::RemoveServerPicture).await.is_err());
    let too_big = picture_request(Wire::MAX_AVATAR_BYTES + 1, 64);
    assert!(owner.ask(too_big).await.unwrap_err().contains("4 MB"));
    let too_wide = picture_request(10, Wire::MAX_AVATAR_SIDE + 1);
    assert!(owner.ask(too_wide).await.unwrap_err().contains("1024"));
}

#[tokio::test]
async fn the_picture_survives_a_restart() {
    let dir = TempDir::new().unwrap();
    {
        let server = TestServer::start_in(dir.path(), Some(settings()));
        let host = server.host_fingerprint().to_owned();
        let address = server.local_addr().unwrap();
        let mut owner = connect_to(address, &host, Login::named("Owner"))
            .await
            .unwrap();
        assert_eq!(picture(&mut owner).await, None);
        let ticket = owner.request(picture_request(PNG.len() as u64, 64)).await;
        upload(address, &token(ticket), PNG).await.unwrap();
        assert!(picture(&mut owner).await.is_some());
        server.stop().await;
    }
    let server = TestServer::start_in(dir.path(), None);
    let host = server.host_fingerprint().to_owned();
    let mut bob = connect_to(server.local_addr().unwrap(), &host, Login::named("Bob"))
        .await
        .unwrap();
    assert_eq!(picture(&mut bob).await.unwrap().size, PNG.len() as u64);
}
