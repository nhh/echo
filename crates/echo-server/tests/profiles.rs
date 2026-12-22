//! Profile (echo-372) mit echten QUIC-Clients: Bild, Farbe, Text, Rechte
//! und was andere davon mitbekommen.

#![allow(clippy::unwrap_used, clippy::panic)]

mod common;

use common::{
    Login, TestClient, TestServer, connect, connect_to, download, settings, token, upload,
};
use echo_protocol::{
    ArchiveRef, AvatarDto, ChatImageDto, ChatScope, Message, ProfileDto, ProfilePart, Role, Wire,
};
use tempfile::TempDir;

/// Der Anfang eines PNG; mehr prueft der Server nicht.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
];

fn avatar_request(size: u64, edge: u32) -> Message {
    Message::RequestAvatarUpload {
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

async fn set_avatar(server: &TestServer, client: &mut TestClient, bytes: &[u8]) {
    let ticket = client.request(avatar_request(bytes.len() as u64, 64)).await;
    upload(server.address(), &token(ticket), bytes)
        .await
        .unwrap();
}

async fn changed(client: &mut TestClient) -> (String, Option<ChatImageDto>) {
    match client
        .event(|m| matches!(m, Message::ProfileChanged { .. }))
        .await
    {
        Message::ProfileChanged {
            fingerprint,
            avatar,
        } => (fingerprint, avatar),
        other => panic!("{other:?}"),
    }
}

async fn profile(client: &mut TestClient, fingerprint: &str) -> ProfileDto {
    let request = Message::LoadProfile {
        fingerprint: fingerprint.into(),
    };
    match client.request(request).await {
        Message::Profile { profile } => profile,
        other => panic!("Profile erwartet: {other:?}"),
    }
}

fn fingerprint(client: &TestClient) -> String {
    client.identity.fingerprint().to_owned()
}

#[tokio::test]
async fn a_picture_reaches_everyone_and_those_who_come_later() {
    let server = TestServer::start(settings());
    let mut alice = connect(&server, Login::named("Alice")).await.unwrap();
    let mut bob = connect(&server, Login::named("Bob")).await.unwrap();

    set_avatar(&server, &mut alice, PNG).await;
    let (who, image) = changed(&mut bob).await;
    let image = image.unwrap();
    assert_eq!(who, fingerprint(&alice));
    assert_eq!((image.width, image.size), (64, PNG.len() as u64));

    let ticket = bob.request(image_request(&image.id)).await;
    assert_eq!(
        download(server.address(), &token(ticket)).await.unwrap(),
        PNG
    );

    let mut carol = connect(&server, Login::named("Carol")).await.unwrap();
    let Message::Avatars { avatars } = carol.event(|m| matches!(m, Message::Avatars { .. })).await
    else {
        unreachable!()
    };
    assert_eq!(
        avatars,
        [AvatarDto {
            fingerprint: fingerprint(&alice),
            image: image.clone()
        }]
    );

    // Weg ist weg, auch aus dem Archiv.
    let own = fingerprint(&alice);
    alice
        .ask(Message::RemoveProfilePart {
            fingerprint: own,
            part: ProfilePart::Avatar,
        })
        .await
        .unwrap();
    assert_eq!(changed(&mut bob).await.1, None);
    assert!(bob.ask(image_request(&image.id)).await.is_err());
}

#[tokio::test]
async fn pictures_have_limits() {
    let server = TestServer::start(settings());
    let mut alice = connect(&server, Login::named("Alice")).await.unwrap();

    assert!(alice.ask(avatar_request(0, 64)).await.is_err());
    let too_big = avatar_request(Wire::MAX_AVATAR_BYTES + 1, 64);
    assert!(alice.ask(too_big).await.unwrap_err().contains("4 MB"));
    let too_wide = avatar_request(10, Wire::MAX_AVATAR_SIDE + 1);
    assert!(alice.ask(too_wide).await.unwrap_err().contains("1024"));

    let text = b"kein Bild, nur Text";
    let ticket = alice.request(avatar_request(text.len() as u64, 64)).await;
    assert!(
        upload(server.address(), &token(ticket), text)
            .await
            .is_err()
    );

    set_avatar(&server, &mut alice, PNG).await;
    let again = alice.ask(avatar_request(10, 64)).await;
    assert!(again.unwrap_err().contains("Warte"));
}

#[tokio::test]
async fn color_text_and_posts_show_even_when_offline() {
    let server = TestServer::start(settings());
    let mut alice = connect(&server, Login::named("Alice")).await.unwrap();
    let mut bob = connect(&server, Login::named("Bob")).await.unwrap();
    let id = fingerprint(&bob);

    let set = |bio: String| Message::SetProfile {
        color: Some([31, 122, 128]),
        bio,
    };
    bob.ask(set("  Heiler.\u{7}\nImmer. ".into()))
        .await
        .unwrap();
    assert_eq!(changed(&mut alice).await, (id.clone(), None));
    let too_long = "ü".repeat(Wire::MAX_BIO_CHARS + 1);
    assert!(bob.ask(set(too_long)).await.is_err());
    for text in ["eins", "zwei", "drei"] {
        bob.request(Message::CreatePost {
            text: text.into(),
            channel: 0,
            videos: Vec::new(),
        })
        .await;
    }

    let online = profile(&mut alice, &id).await;
    assert_eq!(
        (online.name.as_str(), online.role, online.bio.as_str()),
        ("Bob", Role::Member, "Heiler.\nImmer.")
    );
    assert_eq!(online.color, Some([31, 122, 128]));
    let posts: Vec<_> = online.posts.iter().map(|p| p.text.as_str()).collect();
    assert_eq!(posts, ["drei", "zwei"]);
    let since = online.online_since.unwrap();
    assert!(online.joined_at.unwrap() >= since);

    bob.connection.close(0u32.into(), b"");
    alice
        .event(|m| matches!(m, Message::ClientLeft { .. }))
        .await;
    let offline = profile(&mut alice, &id).await;
    assert_eq!(offline.online_since, None);
    assert!(offline.last_seen >= since);
    assert_eq!(offline.bio, online.bio);

    let unknown = Message::LoadProfile {
        fingerprint: "SHA256:fremd".into(),
    };
    assert!(alice.ask(unknown).await.is_err());
}

#[tokio::test]
async fn only_moderators_clear_the_profile_of_others() {
    let server = TestServer::start(settings());
    let mut owner = connect(&server, Login::named("Owner")).await.unwrap();
    let mut bob = connect(&server, Login::named("Bob")).await.unwrap();
    let clear = |client: &TestClient, part| Message::RemoveProfilePart {
        fingerprint: fingerprint(client),
        part,
    };
    bob.ask(Message::SetProfile {
        color: None,
        bio: "Unfug".into(),
    })
    .await
    .unwrap();

    let attempt = clear(&owner, ProfilePart::Bio);
    assert!(bob.ask(attempt).await.is_err());
    let cleanup = clear(&bob, ProfilePart::Bio);
    owner.ask(cleanup).await.unwrap();
    let id = fingerprint(&bob);
    assert_eq!(profile(&mut owner, &id).await.bio, "");
}

/// Mitglieder von frueher bekommen als Beitritt ihre aelteste Nachricht.
#[tokio::test]
async fn members_from_before_keep_their_history() {
    let dir = TempDir::new().unwrap();
    let data = dir.path();
    let identity;
    {
        let server = TestServer::start_in(data, Some(settings()));
        let host = server.host_fingerprint().to_owned();
        let address = server.local_addr().unwrap();
        let mut alice = connect_to(address, &host, Login::named("Alice"))
            .await
            .unwrap();
        alice
            .ask(Message::SendChat {
                scope: ChatScope::Channel,
                target: 0,
                text: "Hallo".into(),
                images: Vec::new(),
                videos: Vec::new(),
            })
            .await
            .unwrap();
        identity = fingerprint(&alice);
        server.stop().await;
    }
    let path = echo_server::ServerPaths::new(Some(data.to_owned()))
        .unwrap()
        .server_archive();
    let archive = echo_storage::ChannelArchive::open(&path).unwrap();
    archive
        .sqlar()
        .write(|c| c.execute("DROP TABLE profiles", &[]))
        .unwrap();
    drop(archive);

    let server = TestServer::start_in(data, None);
    let host = server.host_fingerprint().to_owned();
    let mut bob = connect_to(server.local_addr().unwrap(), &host, Login::named("Bob"))
        .await
        .unwrap();
    let old = profile(&mut bob, &identity).await;
    assert!(old.joined_at.is_some());
}
