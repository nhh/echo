//! Das Archiv eines Kanals: Chat mit lueckenlosen Nummern, Bilder, Dateien
//! und Tafeln, neu angelegt und in den Archiven des C#-Servers.

// Hilfsfunktionen ausserhalb von #[test] zaehlen fuer clippy nicht als Test.
#![allow(clippy::unwrap_used)]

use std::io::Read;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use echo_storage::{
    ArchivedBoard, ArchivedFile, ArchivedImage, ArchivedMessage, ChannelArchive, StorageError,
};
use tempfile::TempDir;

const ALICE: &str = "SHA256:alice";
const T0: i64 = 1_760_000_000_000;

fn archive() -> (TempDir, ChannelArchive) {
    let dir = TempDir::new().unwrap();
    let archive = ChannelArchive::open(&dir.path().join("1.sqlar")).unwrap();
    (dir, archive)
}

fn texts(messages: &[ArchivedMessage]) -> Vec<&str> {
    messages.iter().map(|m| m.text.as_str()).collect()
}

#[test]
fn chat_numbers_have_no_gaps_and_page_both_ways() {
    let (_dir, archive) = archive();
    assert_eq!(archive.last_seq().unwrap(), 0);
    for i in 1..=5 {
        let m = archive
            .append(T0 + i, ALICE, "Alice", &format!("n{i}"), &[], &[])
            .unwrap();
        assert_eq!(m.seq, i);
    }
    assert_eq!(archive.last_seq().unwrap(), 5);
    assert_eq!(texts(&archive.after(2, 2).unwrap()), ["n3", "n4"]);
    assert_eq!(texts(&archive.before(5, 2).unwrap()), ["n3", "n4"]);
    assert_eq!(texts(&archive.before(2, 10).unwrap()), ["n1"]);
    assert_eq!(
        archive.after(5, 10).unwrap(),
        [] as [echo_storage::ArchivedMessage; 0]
    );
}

#[test]
fn mirrors_store_server_messages_without_duplicates() {
    let (_dir, mirror) = archive();
    let message = |seq: i64, text: &str| ArchivedMessage {
        seq,
        time: T0,
        author: ALICE.into(),
        author_name: "Alice".into(),
        text: text.into(),
        images: Vec::new(),
        videos: Vec::new(),
    };
    mirror.store(&[message(7, "a"), message(8, "b")]).unwrap();
    mirror
        .store(&[message(8, "anders"), message(9, "c")])
        .unwrap();
    assert_eq!(texts(&mirror.after(0, 10).unwrap()), ["a", "b", "c"]);
}

#[test]
fn a_message_keeps_text_and_many_images_in_order_also_in_mirrors() {
    let (_dir, archive) = archive();
    let ids: Vec<String> = (0..40).map(|i| format!("bild{i:02}")).collect();
    let album = archive
        .append(T0, ALICE, "Alice", "Raidabend", &ids, &[])
        .unwrap();
    archive
        .append(T0, ALICE, "Alice", "danach", &[], &[])
        .unwrap();

    let read = archive.after(0, 10).unwrap();
    assert_eq!(read[0].images, ids);
    assert_eq!(read[0].text, "Raidabend");
    assert!(read[1].images.is_empty());
    assert_eq!(archive.before(i64::MAX, 10).unwrap(), read);

    // Der Spiegel des Clients uebernimmt die Nachricht samt allen Bildern,
    // ein zweites Mal aendert nichts.
    let (_mirror_dir, mirror) = self::archive();
    mirror.store(&read).unwrap();
    mirror.store(std::slice::from_ref(&album)).unwrap();
    assert_eq!(mirror.after(0, 10).unwrap(), read);

    assert!(
        archive
            .append(T0, ALICE, "Alice", "", &["a/b".into()], &[])
            .is_err()
    );
}

#[test]
fn images_appear_only_with_their_content() {
    let (_dir, archive) = archive();
    let image = ArchivedImage {
        id: "img1".into(),
        width: 2,
        height: 3,
        size: 4,
    };
    archive
        .put_image(&image, &mut [1u8, 2, 3, 4].as_slice())
        .unwrap();
    archive
        .append(T0, ALICE, "Alice", "", &["img1".into()], &[])
        .unwrap();

    assert_eq!(archive.image("img1").unwrap(), Some(image.clone()));
    let mut bytes = Vec::new();
    archive
        .open_image("img1")
        .unwrap()
        .unwrap()
        .read_to_end(&mut bytes)
        .unwrap();
    assert_eq!(bytes, [1, 2, 3, 4]);
    assert_eq!(archive.after(0, 1).unwrap()[0].images, ["img1"]);

    let remembered = ArchivedImage {
        id: "img2".into(),
        ..image
    };
    archive.remember_image(&remembered).unwrap();
    assert!(archive.image("img2").unwrap().is_some());
    assert!(archive.open_image("fehlt").unwrap().is_none());
    assert!(archive.image("a/b").is_err());
}

#[test]
fn files_keep_entry_and_content_apart() {
    let (dir, archive) = archive();
    let file = ArchivedFile {
        id: "f1".into(),
        folder: "/".into(),
        name: "x.bin".into(),
        is_folder: false,
        size: 3,
        uploaded_by: ALICE.into(),
        uploaded_by_name: "Alice".into(),
        uploaded_at: T0,
        content_channel: 1,
    };
    archive
        .put_file_content("f1", &mut b"abc".as_slice(), 3)
        .unwrap();
    archive.save_file(&file).unwrap();
    archive
        .save_file(&ArchivedFile {
            name: "y.bin".into(),
            ..file.clone()
        })
        .unwrap();

    let files = archive.files().unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].name, "y.bin");
    assert_eq!(archive.file_length("f1").unwrap(), Some(3));
    let mut content = String::new();
    archive
        .open_file("f1")
        .unwrap()
        .unwrap()
        .read_to_string(&mut content)
        .unwrap();
    assert_eq!(content, "abc");

    let source = dir.path().join("f2.part");
    std::fs::write(&source, b"hochgeladen").unwrap();
    archive
        .move_file_content("f2", &source, 11, |_| {}, &AtomicBool::new(false))
        .unwrap();
    assert_eq!(archive.file_length("f2").unwrap(), Some(11));

    archive.remove_file("f1").unwrap();
    assert_eq!(
        archive.files().unwrap(),
        [] as [echo_storage::ArchivedFile; 0]
    );
    assert!(archive.delete_file_content("f1").unwrap());
    assert_eq!(archive.file_length("f1").unwrap(), None);
    assert!(archive.open_file("f1").unwrap().is_none());
}

#[test]
fn boards_store_shapes_and_delete_with_them() {
    let (_dir, archive) = archive();
    let board = ArchivedBoard {
        id: "b1".into(),
        name: "Tafel".into(),
        created_by: ALICE.into(),
        created_at: T0,
    };
    archive.save_board(&board).unwrap();
    archive
        .change_board(
            "b1",
            &[
                ("s1".into(), Some("{}".into())),
                ("s2".into(), Some("{\"a\":1}".into())),
            ],
        )
        .unwrap();
    archive.change_board("b1", &[("s1".into(), None)]).unwrap();

    let shapes = archive.board_shapes("b1").unwrap();
    assert_eq!(shapes.len(), 1);
    assert_eq!(shapes[0].json, "{\"a\":1}");
    assert_eq!(archive.boards().unwrap(), [board]);
    assert!(
        archive
            .change_board("b1", &[("../x".into(), None)])
            .is_err()
    );

    archive.delete_board("b1").unwrap();
    assert_eq!(
        archive.boards().unwrap(),
        [] as [echo_storage::ArchivedBoard; 0]
    );
    assert_eq!(
        archive.board_shapes("b1").unwrap(),
        [] as [echo_storage::ArchivedShape; 0]
    );
}

#[test]
fn refuses_archives_from_a_newer_version() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("neu.sqlar");
    {
        let archive = ChannelArchive::open(&path).unwrap();
        archive
            .sqlar()
            .write(|c| c.execute("PRAGMA user_version=99", &[]))
            .unwrap();
        assert_eq!(archive.path(), path);
    }
    assert!(matches!(
        ChannelArchive::open(&path),
        Err(StorageError::NewerSchema { version: 99, .. })
    ));
}

#[test]
fn continues_the_chat_of_a_csharp_archive() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("1.sqlar");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/csharp/archives/channels/1.sqlar");
    std::fs::copy(fixture, &path).unwrap();

    let archive = ChannelArchive::open(&path).unwrap();
    assert_eq!(archive.last_seq().unwrap(), 51);
    let image = archive.image("img01").unwrap().unwrap();
    assert_eq!((image.width, image.height), (1, 1));
    assert_eq!(archive.files().unwrap().len(), 2);
    assert_eq!(archive.boards().unwrap()[0].name, "Tafel");
    assert_eq!(archive.board_shapes("board01").unwrap().len(), 2);

    let next = archive
        .append(T0, ALICE, "Rust", "weiter", &[], &[])
        .unwrap();
    assert_eq!(next.seq, 52);
    assert_eq!(texts(&archive.before(52, 1).unwrap()), ["Bild"]);
}

#[test]
fn emojis_are_listed_by_name_replaced_and_deleted() {
    let (_dir, archive) = archive();
    let emoji = |name: &str, image: &str| echo_storage::ArchivedEmoji {
        name: name.into(),
        image: image.into(),
        created_by: ALICE.into(),
        created_at: T0,
    };
    archive.save_emoji(&emoji("pog", "img1")).unwrap();
    archive.save_emoji(&emoji("kekw", "img2")).unwrap();
    archive.save_emoji(&emoji("pog", "img3")).unwrap();
    let names: Vec<_> = archive
        .emojis()
        .unwrap()
        .into_iter()
        .map(|e| (e.name, e.image))
        .collect();
    assert_eq!(
        names,
        [
            ("kekw".into(), "img2".into()),
            ("pog".into(), "img3".into())
        ]
    );
    archive.delete_emoji("kekw").unwrap();
    assert_eq!(archive.emojis().unwrap().len(), 1);
    assert!(archive.save_emoji(&emoji("x", "../boese")).is_err());
}

#[test]
fn reactions_come_and_go_per_person_and_emoji() {
    let (_dir, archive) = archive();
    let seq = archive
        .append(T0, ALICE, "Alice", "gg", &[], &[])
        .unwrap()
        .seq;
    let mine = |emoji: &str, author: &str| echo_storage::ArchivedReaction {
        seq,
        emoji: emoji.into(),
        author: author.into(),
        author_name: author.into(),
    };
    archive.react(&mine("👍", "a"), true, 1).unwrap();
    archive.react(&mine("👍", "a"), true, 2).unwrap();
    archive.react(&mine(":pog:", "b"), true, 3).unwrap();
    archive.react(&mine("👍", "b"), true, 4).unwrap();
    let all = archive.reactions(seq).unwrap();
    let pairs: Vec<_> = all
        .iter()
        .map(|r| (r.emoji.as_str(), r.author.as_str()))
        .collect();
    assert_eq!(pairs, [("👍", "a"), (":pog:", "b"), ("👍", "b")]);
    archive.react(&mine("👍", "a"), false, 5).unwrap();
    assert_eq!(archive.reactions(seq).unwrap().len(), 2);
    assert!(archive.reactions(seq + 1).unwrap().is_empty());
    archive.set_reactions(seq, &[mine("🎉", "c")]).unwrap();
    assert_eq!(archive.reactions(seq).unwrap(), [mine("🎉", "c")]);
}

#[test]
fn posts_keep_images_comments_and_reactions_apart_from_chat() {
    use echo_storage::{ArchivedReaction, Byline, ChannelTag};
    let (_dir, archive) = archive();
    let by = Byline {
        time: T0,
        author: ALICE,
        author_name: "Alice",
    };
    let tag = ChannelTag {
        id: 4,
        name: "Battlefield".into(),
    };
    let first = archive.create_post(by, "Erster", &tag, &[]).unwrap();
    let second = archive
        .create_post(by, "Zweiter", &ChannelTag::default(), &[])
        .unwrap();
    assert_eq!((first.id, second.id), (1, 2));
    assert_eq!(archive.last_seq().unwrap(), 0, "kein Chat");
    archive.add_post_image(second.id, "img1").unwrap();
    archive.add_post_image(second.id, "img2").unwrap();
    assert!(archive.add_post_image(second.id, "../x").is_err());

    let page = archive.posts_before(0, 10).unwrap();
    assert_eq!(page.iter().map(|p| p.id).collect::<Vec<_>>(), [2, 1]);
    assert_eq!(page[0].images, ["img1", "img2"]);
    assert_eq!(page[1].tag, tag, "der Tag behaelt den Namen des Kanals");
    assert_eq!(page[0].tag.id, 0);
    assert_eq!(archive.posts_before(2, 10).unwrap().len(), 1);

    let comment = archive.add_comment(second.id, by, "Schön", &[]).unwrap();
    assert_eq!(
        archive.comments(second.id).unwrap(),
        std::slice::from_ref(&comment)
    );
    assert_eq!(archive.comment(comment.id).unwrap(), Some(comment.clone()));
    archive.add_comment_image(comment.id, "gif1").unwrap();
    archive.add_comment_image(comment.id, "img3").unwrap();
    assert!(archive.add_comment_image(comment.id, "../x").is_err());
    let with_images = archive.comment(comment.id).unwrap().unwrap();
    assert_eq!(with_images.images, ["gif1", "img3"]);
    assert_eq!(
        archive.comments(second.id).unwrap()[0].images,
        ["gif1", "img3"]
    );
    let thumbs = |seq| ArchivedReaction {
        seq,
        emoji: "👍".into(),
        author: ALICE.into(),
        author_name: "Alice".into(),
    };
    archive
        .react_to_post(second.id, &thumbs(0), true, 1)
        .unwrap();
    archive
        .react_to_post(second.id, &thumbs(comment.id), true, 2)
        .unwrap();
    assert_eq!(archive.post_reactions(second.id, 0).unwrap().len(), 1);
    archive
        .react_to_post(second.id, &thumbs(0), false, 3)
        .unwrap();
    assert!(archive.post_reactions(second.id, 0).unwrap().is_empty());

    archive.delete_comment(comment.id).unwrap();
    assert!(
        archive
            .post_reactions(second.id, comment.id)
            .unwrap()
            .is_empty()
    );
    let later = archive.add_comment(second.id, by, "", &[]).unwrap();
    archive.add_comment_image(later.id, "img4").unwrap();
    // SQLite vergibt die geloeschte id neu; erbt `later` keine Bilder,
    // hat delete_comment sie wirklich entfernt.
    assert_eq!(archive.comment(later.id).unwrap().unwrap().images, ["img4"]);
    archive.delete_post(second.id).unwrap();
    assert_eq!(archive.post(second.id).unwrap(), None);
    assert_eq!(archive.comment(later.id).unwrap(), None);
    let third = archive
        .create_post(by, "drei", &echo_storage::ChannelTag::default(), &[])
        .unwrap();
    let reborn = archive.add_comment(third.id, by, "", &[]).unwrap();
    assert!(
        archive
            .comment(reborn.id)
            .unwrap()
            .unwrap()
            .images
            .is_empty()
    );
    assert!(archive.post(first.id).unwrap().is_some());
}

#[test]
fn posts_of_older_archives_get_an_empty_tag() {
    use echo_storage::{ChannelTag, SqlarArchive};
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("alt.sqlar");
    {
        let old = SqlarArchive::open(&path).unwrap();
        old.write(|c| {
            c.execute(
                "CREATE TABLE posts(id INTEGER PRIMARY KEY, time INTEGER NOT NULL,
                 author TEXT NOT NULL, author_name TEXT NOT NULL, text TEXT NOT NULL)",
                &[],
            )?;
            c.execute(
                "INSERT INTO posts VALUES(1, 0, 'SHA256:alice', 'Alice', 'Alt')",
                &[],
            )
        })
        .unwrap();
    }
    for _ in 0..2 {
        let archive = ChannelArchive::open(&path).unwrap();
        let posts = archive.posts_before(0, 10).unwrap();
        assert_eq!(posts.len(), 1);
        assert_eq!(posts[0].tag, ChannelTag::default());
    }
}

#[test]
fn reactions_of_a_page_come_in_one_query_grouped_by_message() {
    let (_dir, archive) = archive();
    let seqs: Vec<i64> = (0..4)
        .map(|_| {
            archive
                .append(T0, ALICE, "Alice", "gg", &[], &[])
                .unwrap()
                .seq
        })
        .collect();
    let by = |seq: i64, emoji: &str, author: &str| echo_storage::ArchivedReaction {
        seq,
        emoji: emoji.into(),
        author: author.into(),
        author_name: author.into(),
    };
    // Spaeter reagiert, aber auf die fruehere Nachricht.
    archive.react(&by(seqs[2], "👍", "b"), true, 1).unwrap();
    archive.react(&by(seqs[1], "🎉", "b"), true, 2).unwrap();
    archive.react(&by(seqs[1], "👍", "a"), true, 3).unwrap();
    // Ausserhalb der Seite.
    archive.react(&by(seqs[0], "👍", "a"), true, 4).unwrap();
    archive.react(&by(seqs[3], "👍", "a"), true, 5).unwrap();

    assert_eq!(
        archive.reactions_between(seqs[1], seqs[2]).unwrap(),
        [
            by(seqs[1], "🎉", "b"),
            by(seqs[1], "👍", "a"),
            by(seqs[2], "👍", "b"),
        ]
    );
}
