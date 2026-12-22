//! Dateien und Chatbilder ueber die Datenverbindung, gegen einen echten
//! Server im Prozess.

#![allow(clippy::unwrap_used, clippy::panic, clippy::too_many_lines)]

mod common;

use std::io::{Read, Seek, SeekFrom};
use std::time::Duration;

use common::{TestClient, TestServer, event, link_samples, settings, until};
use echo_core::{
    Attachments, AvatarChange, ChatArchive, ChatImageCache, ChatImageLoader, ChatImageState,
    EventKind, TransferError, TransferProgress,
};
use echo_protocol::{ChatScope, ProfilePart, VideoRefDto};

/// Der Kopf stimmt, der Rest ist egal: der Server dekodiert nie.
fn fake_gif(size: usize) -> Vec<u8> {
    let mut bytes: Vec<u8> = (0..size).map(|i| u8::try_from(i % 251).unwrap()).collect();
    bytes[..6].copy_from_slice(b"GIF89a");
    bytes
}

#[tokio::test(flavor = "multi_thread")]
async fn files_go_up_and_come_back_whole_or_from_any_offset() {
    let server = TestServer::start(settings());
    let alice = TestClient::connect(&server, "Alice").await;
    let bob = TestClient::connect(&server, "Bob").await;

    let content: Vec<u8> = (0..300_000u32).map(|i| (i % 253) as u8).collect();
    let source = alice.dir.path().join("daten.bin");
    std::fs::write(&source, &content).unwrap();
    let progress = TransferProgress::new();
    alice.session.upload("", &source, &progress).await.unwrap();
    assert_eq!((progress.done(), progress.total()), (300_000, 300_000));
    event(&bob.session, |k| match k {
        EventKind::FilesChanged => Some(()),
        _ => None,
    })
    .await;

    let listing = bob.session.list_files("").await.unwrap();
    let entry = listing
        .entries
        .iter()
        .find(|e| e.name == "daten.bin")
        .unwrap()
        .clone();
    assert_eq!(entry.size, 300_000);

    let target = bob.dir.path().join("geladen.bin");
    let progress = TransferProgress::new();
    bob.session
        .download(&entry.id, &target, &progress)
        .await
        .unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), content);
    assert_eq!(progress.done(), 300_000);
    assert!(!bob.dir.path().join("geladen.bin.part").exists());

    // Direkt lesen ab einer Stelle, und vorher auflegen ist kein Fehler.
    let mut tail = bob.session.open_file(&entry.id, 299_990).await.unwrap();
    assert_eq!(tail.len(), 10);
    let mut buffer = [0u8; 64];
    let mut read = Vec::new();
    loop {
        let n = tail.read(&mut buffer).await.unwrap();
        if n == 0 {
            break;
        }
        read.extend_from_slice(&buffer[..n]);
    }
    assert_eq!(read, &content[299_990..]);
    assert_eq!(tail.position(), 10);
    tail.close().await;
    let mut early = bob.session.open_file(&entry.id, 0).await.unwrap();
    assert!(early.read(&mut buffer).await.unwrap() > 0);
    drop(early);
    let error = bob.session.open_file(&entry.id, 300_001).await.unwrap_err();
    assert_eq!(
        error.to_string(),
        "refused: Diese Stelle gibt es in der Datei nicht."
    );

    // Blockierend mit Springen, wie ein Demuxer liest.
    let mut file = bob.session.remote_file(&entry.id, entry.size).unwrap();
    let expected = content.clone();
    tokio::task::spawn_blocking(move || {
        assert_eq!(file.len(), 300_000);
        let mut head = [0u8; 100];
        file.read_exact(&mut head).unwrap();
        assert_eq!(head, expected[..100]);
        // Kurz nach vorn: gelesen und verworfen.
        assert_eq!(file.seek(SeekFrom::Current(1000)).unwrap(), 1100);
        let mut chunk = [0u8; 10];
        file.read_exact(&mut chunk).unwrap();
        assert_eq!(chunk, expected[1100..1110]);
        // Weit weg und zurueck: neue Verbindung.
        assert_eq!(file.seek(SeekFrom::End(-5)).unwrap(), 299_995);
        let mut rest = Vec::new();
        file.read_to_end(&mut rest).unwrap();
        assert_eq!(rest, expected[299_995..]);
        assert_eq!(file.seek(SeekFrom::Start(7)).unwrap(), 7);
        file.read_exact(&mut chunk).unwrap();
        assert_eq!(chunk, expected[7..17]);
        assert!(file.seek(SeekFrom::Current(-100)).is_err());
        assert_eq!(file.seek(SeekFrom::Start(1_000_000)).unwrap(), 300_000);
        assert_eq!(file.read(&mut chunk).unwrap(), 0);
    })
    .await
    .unwrap();

    alice.session.disconnect().await;
    bob.session.disconnect().await;
    server.server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn transfers_fail_with_reasons() {
    let server = TestServer::start(settings());
    let alice = TestClient::connect(&server, "Alice").await;
    let progress = TransferProgress::new();

    let missing = alice.dir.path().join("fehlt.bin");
    assert!(matches!(
        alice.session.upload("", &missing, &progress).await,
        Err(TransferError::MissingFile)
    ));
    let error = alice
        .session
        .download("kein-eintrag", &alice.dir.path().join("x"), &progress)
        .await
        .unwrap_err();
    assert_eq!(
        error,
        TransferError::Request(echo_core::RequestError::Refused(Some(
            "Der Eintrag existiert nicht mehr.".into()
        )))
    );

    // Abbrechen mitten im Hochladen: nichts kommt an.
    let source = alice.dir.path().join("gross.bin");
    std::fs::write(&source, vec![7u8; 4 * 1024 * 1024]).unwrap();
    alice.session.set_upload_limit(256 * 1024);
    assert_eq!(alice.session.upload_limit(), 256 * 1024);
    let cancelled = TransferProgress::new();
    let (result, ()) = tokio::join!(alice.session.upload("", &source, &cancelled), async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(cancelled.done() < cancelled.total());
        cancelled.cancel();
    });
    assert!(
        matches!(result, Err(TransferError::Cancelled)),
        "{result:?}"
    );
    alice.session.set_upload_limit(0);

    alice.session.disconnect().await;
    assert!(matches!(
        alice.session.upload("", &source, &progress).await,
        Err(TransferError::Request(
            echo_core::RequestError::NotConnected
        ))
    ));
    assert!(matches!(
        alice.session.remote_file("x", 1),
        Err(TransferError::NotConnected)
    ));
    server.server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn chat_images_reach_the_others_and_load_on_demand() {
    let server = TestServer::start(settings());
    let alice = TestClient::connect(&server, "Alice").await;
    let bob = TestClient::connect(&server, "Bob").await;
    until(&alice.session, |s| s.clients.len() == 2).await;

    let gif = fake_gif(5000);
    let source = alice.dir.path().join("bild.gif");
    std::fs::write(&source, &gif).unwrap();
    // Zwei Bilder hochladen, dann eine Nachricht mit beiden (echo-345).
    let mut ids = Vec::new();
    for _ in 0..2 {
        let id = alice
            .session
            .send_image(
                ChatScope::Channel,
                0,
                &source,
                (32, 24),
                &TransferProgress::new(),
            )
            .await
            .unwrap();
        ids.push(id);
    }
    alice
        .session
        .send_channel_message(
            "Screens",
            &Attachments {
                images: ids.clone(),
                videos: Vec::new(),
            },
        )
        .await
        .unwrap();

    let line = event(&bob.session, |k| match k {
        EventKind::Chat(line) if !line.images.is_empty() => Some(line.clone()),
        _ => None,
    })
    .await;
    assert_eq!(line.text, "Screens");
    assert_eq!(
        line.images.iter().map(|i| i.id.clone()).collect::<Vec<_>>(),
        ids
    );
    let image = line.images[0].clone();
    assert_eq!((image.width, image.height, image.size), (32, 24, 5000));
    // Der Absender hat seine Kopie schon.
    assert!(ChatImageCache::new(alice.dir.path().join("images")).has(&image.id));

    let cache = ChatImageCache::new(bob.dir.path().join("images"));
    let loader = ChatImageLoader::for_session(
        &bob.session,
        cache.clone(),
        tokio::runtime::Handle::current(),
    );
    let (tx, mut changed) = tokio::sync::mpsc::unbounded_channel();
    loader.on_change(move || {
        let _ = tx.send(());
    });
    assert_eq!(
        loader.request(&line.archive, &image),
        ChatImageState::Loading
    );
    changed.recv().await.unwrap();
    let path = cache.path_of(&image.id).unwrap();
    assert_eq!(
        loader.request(&line.archive, &image),
        ChatImageState::Ready(path.clone())
    );
    assert_eq!(std::fs::read(path).unwrap(), gif);

    // Was kein Bild ist, geht gar nicht erst los.
    let text = alice.dir.path().join("brief.txt");
    std::fs::write(&text, "Hallo").unwrap();
    let progress = TransferProgress::new();
    assert!(matches!(
        alice
            .session
            .send_image(ChatScope::Channel, 0, &text, (1, 1), &progress)
            .await,
        Err(TransferError::NotAnImage)
    ));
    assert!(matches!(
        alice
            .session
            .send_image(
                ChatScope::Channel,
                0,
                &alice.dir.path().join("weg.gif"),
                (1, 1),
                &progress
            )
            .await,
        Err(TransferError::MissingImage)
    ));
    let error = bob
        .session
        .download_image(&ChatArchive::server(), "abcd", &bob.dir.path().join("y"))
        .await
        .unwrap_err();
    assert_ne!(error.to_string(), "");

    alice.session.disconnect().await;
    bob.session.disconnect().await;
    server.server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn admins_add_custom_emojis_that_everyone_sees() {
    let server = TestServer::start(settings());
    let alice = TestClient::connect(&server, "Alice").await;
    let bob = TestClient::connect(&server, "Bob").await;
    let emojis = |session| async move {
        event(session, |k| match k {
            EventKind::Emojis(list) => Some(list.clone()),
            _ => None,
        })
        .await
    };
    // Gleich nach dem Verbinden: noch keine.
    assert!(emojis(&bob.session).await.is_empty());

    let gif = alice.dir.path().join("party-parrot.gif");
    std::fs::write(&gif, fake_gif(4000)).unwrap();
    let progress = TransferProgress::default();
    alice
        .session
        .upload_emoji("party_parrot", &gif, (64, 64), &progress)
        .await
        .unwrap();
    let seen = emojis(&bob.session).await;
    assert_eq!(seen[0].name, "party_parrot");
    assert_eq!(seen[0].code(), ":party_parrot:");
    assert_eq!((seen[0].image.width, seen[0].image.height), (64, 64));

    // Mitglieder duerfen nicht, und Unsinn geht nicht.
    let refused = bob
        .session
        .upload_emoji("nope", &gif, (64, 64), &progress)
        .await;
    assert!(
        matches!(
            refused,
            Err(TransferError::Refused(_) | TransferError::Request(_))
        ),
        "{refused:?}"
    );
    let too_big = alice
        .session
        .upload_emoji("riesig", &gif, (2048, 64), &progress)
        .await;
    assert!(
        matches!(too_big, Err(TransferError::Request(_))),
        "{too_big:?}"
    );
    assert!(bob.session.delete_emoji("party_parrot").await.is_err());

    alice.session.delete_emoji("party_parrot").await.unwrap();
    assert!(emojis(&bob.session).await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn profiles_are_saved_seen_and_cleared() {
    let server = TestServer::start(settings());
    let alice = TestClient::connect(&server, "Alice").await;
    let bob = TestClient::connect(&server, "Bob").await;
    let own = bob.session.snapshot().me().unwrap().fingerprint.clone();
    let saved = |session| async move {
        event(session, |k| match k {
            EventKind::ProfileSaved(result) => Some(result.clone()),
            _ => None,
        })
        .await
    };
    let changed = |session| async move {
        event(session, |k| match k {
            EventKind::ProfileChanged { avatar, .. } => Some(avatar.clone()),
            _ => None,
        })
        .await
    };
    let loaded = |session| async move {
        event(session, |k| match k {
            EventKind::Profile { profile, .. } => Some(profile.clone()),
            _ => None,
        })
        .await
    };

    let gif = bob.dir.path().join("ich.gif");
    std::fs::write(&gif, fake_gif(2000)).unwrap();
    let picture = AvatarChange::Set {
        path: gif,
        side: 256,
    };
    let color = Some([31, 122, 128]);
    bob.session
        .save_profile(color, "Heiler".into(), picture)
        .await;
    assert_eq!(saved(&bob.session).await, Ok(()));
    // Erst Farbe und Text, dann das Bild.
    assert_eq!(changed(&alice.session).await, None);
    let image = changed(&alice.session).await.unwrap();
    assert_eq!((image.width, image.size), (256, 2000));

    alice.session.load_profile(own.clone()).await;
    let profile = loaded(&alice.session).await.unwrap();
    assert_eq!(
        (profile.name.as_str(), profile.bio.as_str()),
        ("Bob", "Heiler")
    );
    assert_eq!((profile.color, profile.avatar), (color, Some(image)));
    assert!(profile.joined.is_some() && profile.online_since.is_some());

    alice
        .session
        .clear_profile(&own, ProfilePart::Avatar)
        .await
        .unwrap();
    assert_eq!(changed(&alice.session).await, None);
    alice.session.load_profile("SHA256:fremd".into()).await;
    assert_eq!(loaded(&alice.session).await, None);

    let too_long = "x".repeat(500);
    bob.session
        .save_profile(None, too_long, AvatarChange::Remove)
        .await;
    assert!(matches!(
        saved(&bob.session).await,
        Err(TransferError::Request(_))
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_server_picture_is_set_and_removed_by_an_admin() {
    let server = TestServer::start(settings());
    let alice = TestClient::connect(&server, "Alice").await;
    let bob = TestClient::connect(&server, "Bob").await;
    let saved = |session| async move {
        event(session, |k| match k {
            EventKind::ServerPictureSaved(result) => Some(result.clone()),
            _ => None,
        })
        .await
    };
    let shown = |session| async move {
        event(session, |k| match k {
            EventKind::ServerPicture(image) => Some(image.clone()),
            _ => None,
        })
        .await
    };
    assert_eq!(shown(&bob.session).await, None);

    let gif = alice.dir.path().join("wappen.gif");
    std::fs::write(&gif, fake_gif(2000)).unwrap();
    let picture = AvatarChange::Set {
        path: gif,
        side: 256,
    };
    alice.session.save_server_picture(picture.clone()).await;
    assert_eq!(saved(&alice.session).await, Ok(()));
    let image = shown(&bob.session).await.unwrap();
    assert_eq!((image.width, image.size), (256, 2000));

    bob.session.save_server_picture(picture).await;
    assert!(matches!(
        saved(&bob.session).await,
        Err(TransferError::Request(_))
    ));
    alice
        .session
        .save_server_picture(AvatarChange::Remove)
        .await;
    assert_eq!(saved(&alice.session).await, Ok(()));
    assert_eq!(shown(&bob.session).await, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn posts_carry_images_comments_and_reactions_to_everyone() {
    let server = TestServer::start(settings());
    let alice = TestClient::connect(&server, "Alice").await;
    let bob = TestClient::connect(&server, "Bob").await;
    // Wartet auf den Post im erwarteten Zustand; aeltere Staende stehen
    // noch in der Warteschlange.
    let changed = |session, done: fn(&echo_core::timeline::Post) -> bool| async move {
        event(session, |k| match k {
            EventKind::PostChanged(post) if done(post) => Some(post.clone()),
            _ => None,
        })
        .await
    };

    let id = alice
        .session
        .create_post("Raid heute Abend", 0, Vec::new())
        .await
        .unwrap();
    assert_eq!(
        changed(&bob.session, |_| true).await.text,
        "Raid heute Abend"
    );

    // Ein Kanal als Tag (echo-295): der Name kommt vom Server mit, ein
    // unbekannter Kanal wird kein Tag.
    let lobby = alice.session.snapshot().own_channel().unwrap().clone();
    alice
        .session
        .create_post("Getaggt", lobby.id, Vec::new())
        .await
        .unwrap();
    let tagged = changed(&bob.session, |p| p.text == "Getaggt").await;
    assert_eq!(
        (tagged.channel, tagged.channel_name),
        (lobby.id, lobby.name)
    );
    alice
        .session
        .create_post("Ins Leere", 9999, Vec::new())
        .await
        .unwrap();
    let untagged = changed(&bob.session, |p| p.text == "Ins Leere").await;
    assert_eq!((untagged.channel, untagged.channel_name.as_str()), (0, ""));

    // Ein geloeschter Kanal laesst den Tag als Text stehen (echo-295).
    alice
        .session
        .create_channel(echo_core::ChannelDraft {
            name: "Raid".into(),
            parent: 0,
            permanent: true,
            is_deep: false,
            password: None,
            max_clients: -1,
            topic: None,
        })
        .await
        .unwrap();
    until(&alice.session, |s| {
        s.channels.iter().any(|c| c.name == "Raid")
    })
    .await;
    let raid = alice
        .session
        .snapshot()
        .channels
        .iter()
        .find(|c| c.name == "Raid")
        .unwrap()
        .id;
    alice
        .session
        .create_post("Im Raid", raid, Vec::new())
        .await
        .unwrap();
    changed(&bob.session, |p| p.text == "Im Raid").await;
    alice.session.delete_channel(raid).await.unwrap();
    until(&bob.session, |s| s.channel(raid).is_none()).await;
    bob.session.load_posts(0).await.unwrap();
    let kept = event(&bob.session, |k| match k {
        EventKind::Posts { posts, .. } => posts.iter().find(|p| p.text == "Im Raid").cloned(),
        _ => None,
    })
    .await;
    assert_eq!((kept.channel, kept.channel_name.as_str()), (raid, "Raid"));

    let gif = alice.dir.path().join("plan.gif");
    std::fs::write(&gif, fake_gif(4000)).unwrap();
    let progress = TransferProgress::default();
    alice
        .session
        .upload_post_image((id, 0), &gif, (64, 64), &progress)
        .await
        .unwrap();
    assert_eq!(
        changed(&bob.session, |p| !p.images.is_empty())
            .await
            .images
            .len(),
        1
    );
    // Bilder nur an eigene Posts.
    let foreign = bob
        .session
        .upload_post_image((id, 0), &gif, (64, 64), &progress)
        .await;
    assert!(
        matches!(
            foreign,
            Err(TransferError::Refused(_) | TransferError::Request(_))
        ),
        "{foreign:?}"
    );

    let comment = bob
        .session
        .comment_post(id, "Bin dabei", Vec::new())
        .await
        .unwrap();
    let post = changed(&alice.session, |p| !p.comments.is_empty()).await;
    assert_eq!(post.comments[0].text, "Bin dabei");
    assert_eq!(post.comments[0].id, comment);
    // Bilder auch im Kommentar (echo-293), aber nur im eigenen.
    let bob_gif = bob.dir.path().join("ja.gif");
    std::fs::write(&bob_gif, fake_gif(4000)).unwrap();
    bob.session
        .upload_post_image((id, comment), &bob_gif, (64, 64), &progress)
        .await
        .unwrap();
    let post = changed(&alice.session, |p| {
        p.comments.first().is_some_and(|c| !c.images.is_empty())
    })
    .await;
    assert_eq!(post.comments[0].images.len(), 1);
    let foreign = alice
        .session
        .upload_post_image((id, comment), &gif, (64, 64), &progress)
        .await;
    assert!(
        matches!(
            foreign,
            Err(TransferError::Refused(_) | TransferError::Request(_))
        ),
        "{foreign:?}"
    );
    bob.session
        .react_post(id, comment, "👍", true)
        .await
        .unwrap();
    let post = changed(&alice.session, |p| {
        p.comments.first().is_some_and(|c| !c.reactions.is_empty())
    })
    .await;
    assert_eq!(post.comments[0].reactions[0].emoji, "👍");
    bob.session
        .react_post(id, comment, "👍", false)
        .await
        .unwrap();
    let post = changed(&alice.session, |p| {
        p.comments.first().is_some_and(|c| c.reactions.is_empty())
    })
    .await;
    assert!(post.comments[0].reactions.is_empty());
    alice.session.react_post(id, 0, "🎉", true).await.unwrap();
    let post = changed(&bob.session, |p| !p.reactions.is_empty()).await;
    assert!(!post.reactions[0].mine && post.reactions[0].emoji == "🎉");

    alice.session.load_posts(0).await.unwrap();
    let page = event(&alice.session, |k| match k {
        EventKind::Posts { posts, more, .. } => Some((posts.clone(), *more)),
        _ => None,
    })
    .await;
    assert_eq!(page.0.len(), 4, "mit den drei getaggten");
    assert!(page.0[3].own && page.0[3].id == id && !page.1);

    // Fremdes loeschen darf ein Mitglied nicht.
    assert!(bob.session.delete_post(id).await.is_err());
    bob.session.delete_comment(comment).await.unwrap();
    alice.session.delete_post(id).await.unwrap();
    let gone = event(&bob.session, |k| match k {
        EventKind::PostDeleted(post) => Some(*post),
        _ => None,
    })
    .await;
    assert_eq!(gone, id);
}

/// Eine Uebertragung laeuft ueber eine eigene Verbindung und ist meist
/// schneller vorbei, als gemessen wird; gezaehlt wird sie trotzdem.
#[tokio::test(flavor = "multi_thread")]
async fn transfers_count_towards_the_traffic_of_the_link() {
    const SIZE: usize = 300_000;
    let server = TestServer::start(settings());
    let alice = TestClient::connect(&server, "Alice").await;
    let before = link_samples(&alice.session, 1).await[0];
    let source = alice.dir.path().join("daten.bin");
    std::fs::write(&source, vec![7u8; SIZE]).unwrap();
    alice
        .session
        .upload("", &source, &TransferProgress::new())
        .await
        .unwrap();
    let samples = link_samples(&alice.session, 3).await;
    let after = samples[samples.len() - 1];
    assert!(
        after.sent_bytes - before.sent_bytes >= SIZE as u64,
        "{before:?} {after:?}"
    );
}

/// Ein Video fuer Chat und Timeline (echo-386): die Datei liegt im Ordner
/// der Videos, die Nachricht verweist darauf, und wer sie sieht, liest sie
/// von dort. Nach dem Loeschen bleibt der Verweis.
#[tokio::test(flavor = "multi_thread")]
async fn videos_live_in_the_file_area_and_are_linked() {
    let server = TestServer::start(settings());
    let alice = TestClient::connect(&server, "Alice").await;
    let bob = TestClient::connect(&server, "Bob").await;
    until(&alice.session, |s| s.clients.len() == 2).await;

    let content = vec![7u8; 5000];
    let source = alice.dir.path().join("clip.mp4");
    std::fs::write(&source, &content).unwrap();
    let still = alice.dir.path().join("standbild.jpg");
    std::fs::write(&still, fake_gif(300)).unwrap();

    let progress = TransferProgress::new();
    let first = alice
        .session
        .upload_video(&source, &progress)
        .await
        .unwrap();
    let second = alice
        .session
        .upload_video(&source, &progress)
        .await
        .unwrap();
    let poster = alice
        .session
        .upload_video_poster(&still, (3840, 2160))
        .await
        .unwrap();
    let listing = bob.session.list_files("Videos").await.unwrap();
    let mut names: Vec<_> = listing.entries.iter().map(|e| e.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["clip (2).mp4", "clip.mp4"]);

    let reference = |file_id: &str, poster: &str| VideoRefDto {
        file_id: file_id.into(),
        width: 1920,
        height: 1080,
        duration_ms: 4200,
        poster: poster.into(),
    };
    let videos = vec![
        reference(&second, &poster),
        reference("gibtesnicht", ""),
        reference(&first, "auchnicht"),
    ];
    alice
        .session
        .send_channel_message(
            "",
            &Attachments {
                images: Vec::new(),
                videos: videos.clone(),
            },
        )
        .await
        .unwrap();
    let line = event(&bob.session, |k| match k {
        EventKind::Chat(line) if !line.videos.is_empty() => Some(line.clone()),
        _ => None,
    })
    .await;
    // Unbekanntes faellt heraus, Name und Groesse kommen vom Server.
    assert_eq!(line.videos.len(), 2);
    let shown = &line.videos[0];
    assert_eq!((shown.name.as_str(), shown.size), ("clip (2).mp4", 5000));
    assert_eq!((shown.width, shown.duration_ms), (1920, 4200));
    assert_eq!(shown.poster.as_ref().unwrap().id, poster);
    assert_eq!(line.videos[1].poster, None);

    let mut file = bob.session.remote_file(&shown.file_id, shown.size).unwrap();
    let read = tokio::task::spawn_blocking(move || {
        let mut all = Vec::new();
        file.read_to_end(&mut all).map(|_| all)
    });
    assert_eq!(read.await.unwrap().unwrap(), content);

    let post = alice
        .session
        .create_post("", 0, vec![reference(&first, "")])
        .await
        .unwrap();
    alice
        .session
        .comment_post(post, "", vec![reference(&second, &poster)])
        .await
        .unwrap();
    alice.session.delete_file(&first).await.unwrap();
    bob.session.load_posts(0).await.unwrap();
    let posts = event(&bob.session, |k| match k {
        EventKind::Posts { posts, .. } => Some(posts.clone()),
        _ => None,
    })
    .await;
    assert_eq!(posts[0].videos[0].file_id, first);
    assert_eq!(posts[0].comments[0].videos[0].file_id, second);
    assert!(bob.session.open_file(&first, 0).await.is_err());
}
