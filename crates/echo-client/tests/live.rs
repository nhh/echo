//! Die echte Verbindung (`LiveLink`) gegen einen Server im Prozess ueber
//! QUIC auf localhost: was die Oberflaeche will, kommt beim anderen an.

#![allow(clippy::unwrap_used, clippy::panic)]

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use echo_client::link::{Action, ChatTarget, Link, LiveLink};
use echo_client::paths::ClientPaths;
use echo_client::start;
use echo_client::voice::Silent;
use echo_core::{ConnectOptions, ConnectionState, EventKind, ServerSnapshot};
use echo_server::{EchoServer, ServerOptions, ServerPaths, ServerSettings};
use tempfile::TempDir;
use tokio::runtime::Runtime;

const TIMEOUT: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(5);

struct Setup {
    runtime: Runtime,
    server: EchoServer,
    _dir: TempDir,
}

impl Setup {
    fn new() -> Self {
        let runtime = Runtime::new().unwrap();
        let dir = TempDir::new().unwrap();
        let paths = ServerPaths::new(Some(dir.path().to_owned())).unwrap();
        let options = ServerOptions {
            bind: Some(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))),
            idle_timeout: Duration::from_secs(5),
        };
        let settings = ServerSettings {
            name: "Test".into(),
            ..ServerSettings::default()
        };
        let server = {
            let _enter = runtime.enter();
            EchoServer::start(&paths, Some(settings), &options, Arc::new(|_| {})).unwrap()
        };
        Self {
            runtime,
            server,
            _dir: dir,
        }
    }

    fn address(&self) -> String {
        self.server.local_addr().unwrap().to_string()
    }

    /// Ein Client wie beim Start der Exe, mit eigenem Datenordner.
    fn client(&self) -> (start::Started, TempDir) {
        let dir = TempDir::new().unwrap();
        let paths = ClientPaths::in_folder(dir.path());
        let started =
            start::open(&paths, self.runtime.handle().clone(), |_| Box::new(Silent)).unwrap();
        (started, dir)
    }

    fn link(&self, started: &start::Started) -> LiveLink {
        LiveLink::new(started.session.clone(), self.runtime.handle().clone())
    }
}

/// Wartet auf das erste Ereignis, das `pick` annimmt; alles davor verfaellt.
fn event<T>(link: &mut LiveLink, mut pick: impl FnMut(&EventKind) -> Option<T>) -> T {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        while let Some(event) = link.next_event() {
            if let Some(found) = pick(&event) {
                return found;
            }
        }
        assert!(Instant::now() < deadline, "Ereignis kam nicht");
        std::thread::sleep(POLL);
    }
}

fn until(link: &LiveLink, ready: impl Fn(&ServerSnapshot) -> bool) {
    let deadline = Instant::now() + TIMEOUT;
    while !ready(&link.snapshot()) {
        assert!(Instant::now() < deadline, "Zustand kam nicht");
        std::thread::sleep(POLL);
    }
}

fn connect(link: &mut LiveLink, address: &str, nickname: &str) {
    link.perform(Action::Connect(ConnectOptions::new(address, nickname)));
    event(link, |k| {
        matches!(k, EventKind::Connected { .. }).then_some(())
    });
    assert_eq!(link.state(), ConnectionState::Connected);
}

#[test]
fn chat_mute_away_and_disconnect_reach_the_other_client() {
    let setup = Setup::new();
    let (alice_app, _a) = setup.client();
    let (bob_app, _b) = setup.client();
    let mut alice = setup.link(&alice_app);
    let mut bob = setup.link(&bob_app);
    connect(&mut alice, &setup.address(), "Alice");
    connect(&mut bob, &setup.address(), "Bob");

    alice.perform(Action::SendChat {
        target: ChatTarget::Channel,
        text: "Hallo Bob".into(),
    });
    let line = event(&mut bob, |k| match k {
        EventKind::Chat(l) if l.text == "Hallo Bob" => Some(l.clone()),
        _ => None,
    });
    assert_eq!(line.from, "Alice");
    assert!(!line.own);

    let alice_id = until_present(&bob, "Alice");
    bob.perform(Action::SendChat {
        target: ChatTarget::Client(alice_id),
        text: "Psst".into(),
    });
    event(&mut alice, |k| match k {
        EventKind::Chat(l) if l.text == "Psst" => Some(()),
        _ => None,
    });

    alice.perform(Action::SetInputMuted(true));
    alice.perform(Action::SetOutputMuted(true));
    alice.perform(Action::SetAway {
        away: true,
        message: "Essen".into(),
    });
    until(&bob, |s| {
        s.clients.iter().any(|c| {
            c.name == "Alice"
                && c.input_muted
                && c.output_muted
                && c.away_message.as_deref() == Some("Essen")
        })
    });

    alice.perform(Action::Disconnect);
    event(&mut alice, |k| {
        matches!(k, EventKind::Disconnected { .. }).then_some(())
    });
    until(&bob, |s| s.clients.iter().all(|c| c.name != "Alice"));
}

#[test]
fn joining_a_missing_channel_reports_an_error() {
    let setup = Setup::new();
    let (app, _dir) = setup.client();
    let mut link = setup.link(&app);
    connect(&mut link, &setup.address(), "Alice");
    link.perform(Action::JoinChannel {
        channel: 9999,
        password: None,
    });
    event(&mut link, |k| {
        matches!(k, EventKind::Error(_)).then_some(())
    });
}

#[test]
fn trusting_a_key_connects() {
    let setup = Setup::new();
    let (app, _dir) = setup.client();
    let mut link = setup.link(&app);
    let address = setup.address();
    link.perform(Action::TrustHostKey {
        host: address.clone(),
        offered: setup.server.host_fingerprint().to_owned(),
        options: ConnectOptions::new(&address, "Alice"),
    });
    event(&mut link, |k| {
        matches!(k, EventKind::Connected { .. }).then_some(())
    });
}

#[test]
fn the_client_pumps_a_live_session() {
    // Die Erwartungen sind die deutschen Texte.
    echo_client::locale::set("de");
    let setup = Setup::new();
    let (mut started, _dir) = setup.client();
    started.client.pump();
    assert!(!started.client.connected());
    assert_eq!(
        started
            .client
            .server_info(&started.client.snapshot())
            .status(),
        ""
    );
}

fn until_present(link: &LiveLink, name: &str) -> u16 {
    until(link, |s| s.clients.iter().any(|c| c.name == name));
    link.snapshot()
        .clients
        .iter()
        .find(|c| c.name == name)
        .map(|c| c.id)
        .unwrap()
}

/// Bildschirm teilen von Anfang bis Ende (echo-264): Alice kodiert Bilder
/// mit dem echten Encoder und schickt sie ueber den Server; Bob schaut mit
/// `LiveScreen` zu und bekommt das dekodierte Bild in voller Groesse.
#[test]
fn a_shared_screen_arrives_decoded_at_the_viewer() {
    use echo_client::screen::{LiveScreen, Screen};
    use echo_client::voice::WakeCell;
    use echo_media::video::{I420, VideoEncoder, VideoSize};
    use echo_protocol::StreamKind;

    let setup = Setup::new();
    let (alice_start, _a) = setup.client();
    let (bob_start, _b) = setup.client();
    let mut alice = setup.link(&alice_start);
    let mut bob = setup.link(&bob_start);
    connect(&mut alice, &setup.address(), "Alice");
    connect(&mut bob, &setup.address(), "Bob");
    until_present(&bob, "Alice");

    let mut screen = LiveScreen::new(
        bob_start.session.clone(),
        setup.runtime.handle().clone(),
        Arc::new(echo_client::cinema::NoCinemaAudio),
        echo_client::cinema::CinemaPictureClock::new(),
        WakeCell::new(),
    );
    let uplink = setup
        .runtime
        .block_on(
            alice_start
                .session
                .open_video_uplink(StreamKind::Screen, "Bildschirm"),
        )
        .unwrap();
    until(&bob, |s| {
        s.streams.iter().any(|st| st.id == uplink.stream_id())
    });
    screen.watch(Some(uplink.stream_id()));

    let size = VideoSize {
        width: 64,
        height: 48,
    };
    let mut coder = VideoEncoder::new(size, 30).unwrap();
    let picture = I420::black(64, 48);
    let deadline = Instant::now() + TIMEOUT;
    let shown = loop {
        // Der Server reicht ab dem ersten Keyframe nach dem Zuschauen weiter.
        coder.request_keyframe();
        let packet = coder.encode(&picture).unwrap();
        uplink.send(
            echo_protocol::VideoCodec::H264,
            &packet.data,
            packet.keyframe,
            64,
            48,
        );
        if let Some(shown) = screen.picture() {
            break shown;
        }
        assert!(Instant::now() < deadline, "kein Bild beim Zuschauer");
        std::thread::sleep(Duration::from_millis(50));
    };
    let size = shown.size(0);
    assert_eq!((size.width.0, size.height.0), (64, 48));
    assert_eq!(screen.poll(), None);
    drop(uplink);
}

/// Der eigene Bildschirm mit echter Aufnahme, Encoder und Medienverbindung
/// bis zum Bild beim Zuschauer. Ohne Bildschirm (CI ohne Anzeige, Linux)
/// wird uebersprungen.
#[test]
fn the_own_screen_is_captured_encoded_and_seen() {
    use echo_client::screen::{LiveScreen, Screen, ScreenSource};
    use echo_client::voice::WakeCell;

    let setup = Setup::new();
    let (alice_start, _a) = setup.client();
    let (bob_start, _b) = setup.client();
    let mut alice = setup.link(&alice_start);
    let mut bob = setup.link(&bob_start);
    connect(&mut alice, &setup.address(), "Alice");
    connect(&mut bob, &setup.address(), "Bob");
    until_present(&bob, "Alice");

    let handle = setup.runtime.handle().clone();
    let audio: Arc<dyn echo_client::cinema::CinemaAudioOut> =
        Arc::new(echo_client::cinema::NoCinemaAudio);
    let mut sender = LiveScreen::new(
        alice_start.session.clone(),
        handle.clone(),
        Arc::clone(&audio),
        echo_client::cinema::CinemaPictureClock::new(),
        WakeCell::new(),
    );
    let mut viewer = LiveScreen::new(
        bob_start.session.clone(),
        handle,
        audio,
        echo_client::cinema::CinemaPictureClock::new(),
        WakeCell::new(),
    );
    sender.share(&ScreenSource::Primary, None);
    if let Some(error) = sender.poll() {
        eprintln!("kein Bildschirm, uebersprungen: {error}");
        return;
    }
    assert!(sender.sharing());
    until(&bob, |s| {
        s.streams
            .iter()
            .any(|st| st.kind == echo_protocol::StreamKind::Screen)
    });
    let stream = bob.snapshot().streams[0].id;
    viewer.watch(Some(stream));
    let deadline = Instant::now() + TIMEOUT * 3;
    let shown = loop {
        if let Some(shown) = viewer.picture() {
            break shown;
        }
        assert_eq!(sender.poll(), None);
        assert!(Instant::now() < deadline, "kein Bild beim Zuschauer");
        std::thread::sleep(Duration::from_millis(50));
    };
    let size = shown.size(0);
    assert!(size.width.0 >= 2 && size.height.0 >= 2);
    assert!(
        size.width.0 <= 1920 && size.height.0 <= 1080,
        "auf 1080p verkleinert"
    );
    sender.stop_sharing();
    assert!(!sender.sharing());
}

/// Wartet, bis eine Uebertragung fertig ist, und gibt ihren Zustand.
fn settled(transfer: &echo_client::files::Transfer) -> echo_client::files::TransferState {
    use echo_client::files::TransferState;
    let deadline = Instant::now() + TIMEOUT;
    loop {
        let state = transfer.state();
        if matches!(state, TransferState::Done | TransferState::Failed(_)) {
            return state;
        }
        assert!(Instant::now() < deadline, "Uebertragung haengt");
        std::thread::sleep(POLL);
    }
}

#[test]
fn files_go_up_list_and_come_back_down() {
    use echo_client::files::{Direction, TransferState, Transfers};
    let setup = Setup::new();
    let (started, dir) = setup.client();
    let mut link = setup.link(&started);
    connect(&mut link, &setup.address(), "Alice");

    let source = dir.path().join("notiz.txt");
    std::fs::write(&source, "Raid um acht").unwrap();
    let mut transfers = Transfers::default();
    let up = transfers.add(Direction::Up, "notiz.txt");
    link.perform(Action::Upload {
        folder: String::new(),
        path: source,
        transfer: up.clone(),
    });
    assert_eq!(settled(&up), TransferState::Done);

    link.perform(Action::LoadFiles {
        folder: String::new(),
    });
    let listing = event(&mut link, |k| match k {
        EventKind::Files(listing) if !listing.entries.is_empty() => Some(listing.clone()),
        _ => None,
    });
    assert_eq!(listing.entries[0].name, "notiz.txt");

    let target = dir.path().join("zurueck.txt");
    let down = transfers.add(Direction::Down, "notiz.txt");
    link.perform(Action::Download {
        file_id: listing.entries[0].id.clone(),
        target: target.clone(),
        transfer: down.clone(),
    });
    assert_eq!(settled(&down), TransferState::Done);
    assert_eq!(std::fs::read_to_string(target).unwrap(), "Raid um acht");

    let missing = transfers.add(Direction::Up, "weg.txt");
    link.perform(Action::Upload {
        folder: String::new(),
        path: dir.path().join("weg.txt"),
        transfer: missing.clone(),
    });
    assert!(matches!(settled(&missing), TransferState::Failed(_)));
}

#[test]
fn chat_images_arrive_as_one_message_and_a_refused_one_reports_its_file() {
    // Die Erwartungen sind die deutschen Texte.
    echo_client::locale::set("de");
    let setup = Setup::new();
    let (started, dir) = setup.client();
    let mut link = setup.link(&started);
    connect(&mut link, &setup.address(), "Alice");
    let text = dir.path().join("kein-bild.png");
    std::fs::write(&text, "nur Text").unwrap();
    let mut images = Vec::new();
    for name in ["a.png", "b.png"] {
        let path = dir.path().join(name);
        image::RgbaImage::from_pixel(3, 2, image::Rgba([200, 80, 40, 255]))
            .save(&path)
            .unwrap();
        images.push(path);
    }
    let mut transfers = echo_client::files::Transfers::default();
    let mut sending = |path: std::path::PathBuf| {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        (
            path,
            transfers.add(echo_client::files::Direction::Up, &name),
        )
    };
    let album = vec![
        sending(images[0].clone()),
        sending(text),
        sending(images[1].clone()),
    ];
    let handles: Vec<_> = album.iter().map(|(_, t)| t.clone()).collect();
    link.perform(Action::SendMedia {
        target: ChatTarget::Channel,
        media: album,
    });
    let error = event(&mut link, |k| match k {
        EventKind::Error(e) => Some(echo_client::texts::failure(e)),
        _ => None,
    });
    assert!(
        error.starts_with("„kein-bild.png“: Das ist kein Bild"),
        "{error}"
    );
    // Eine Nachricht mit den beiden echten Bildern, in ihrer Reihenfolge.
    let album = event(&mut link, |k| match k {
        EventKind::Chat(chat) if !chat.images.is_empty() => Some(chat.clone()),
        _ => None,
    });
    assert_eq!(album.images.len(), 2);
    assert_eq!((album.images[0].width, album.images[0].height), (3, 2));
    let states: Vec<_> = handles.iter().map(settled).collect();
    assert!(matches!(
        states.as_slice(),
        [
            echo_client::files::TransferState::Done,
            echo_client::files::TransferState::Failed(_),
            echo_client::files::TransferState::Done
        ]
    ));
}

#[test]
fn a_folder_goes_up_with_its_subfolders() {
    use echo_client::files::{Direction, TransferState, Transfers, plan_upload};
    let setup = Setup::new();
    let (started, dir) = setup.client();
    let mut link = setup.link(&started);
    connect(&mut link, &setup.address(), "Alice");
    let root = dir.path().join("Raid");
    std::fs::create_dir_all(root.join("Logs")).unwrap();
    std::fs::write(root.join("Logs/a.txt"), "a").unwrap();
    std::fs::write(root.join("b.txt"), "b").unwrap();

    let mut transfers = Transfers::default();
    let mut upload = |link: &mut LiveLink| {
        let plan = plan_upload("", &root).unwrap();
        let files: Vec<_> = plan
            .files
            .into_iter()
            .map(|(folder, path)| (folder, path, transfers.add(Direction::Up, "x")))
            .collect();
        let handles: Vec<_> = files.iter().map(|(_, _, t)| t.clone()).collect();
        link.perform(Action::UploadTree {
            folders: plan.folders,
            files,
        });
        handles
    };
    for t in upload(&mut link) {
        assert_eq!(settled(&t), TransferState::Done);
    }
    let logs = setup
        .runtime
        .block_on(started.session.list_files("Raid/Logs"))
        .unwrap();
    assert_eq!(logs.entries[0].name, "a.txt");
    // Ein zweites Mal: die Ordner gibt es schon; die Dateien scheitern am
    // vergebenen Namen, und nichts haengt.
    for t in upload(&mut link) {
        assert!(matches!(settled(&t), TransferState::Failed(_)));
    }
}

fn film(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../echo-media/tests/fixtures/video")
        .join(name)
}

/// Der ganze Weg eines Videos (echo-386): Alice schickt es in den Kanal, es
/// liegt im Dateibereich, und Bob spielt es von dort ab, bis die Datei weg
/// ist.
#[test]
fn a_video_is_sent_linked_and_played_from_the_file_area() {
    use echo_client::cinema::{CinemaPictureClock, NoCinemaAudio};
    use echo_client::clip::{Clip, ClipPlayer as _, LiveClips};
    use echo_client::files::{Direction, TransferState, Transfers};
    echo_client::locale::set("de");
    let setup = Setup::new();
    let (alice, _a) = setup.client();
    let (bob, _b) = setup.client();
    let (mut from, mut to) = (setup.link(&alice), setup.link(&bob));
    connect(&mut from, &setup.address(), "Alice");
    connect(&mut to, &setup.address(), "Bob");
    let mut transfers = Transfers::default();
    let up = transfers.add(Direction::Up, "quer.mp4");
    from.perform(Action::SendMedia {
        target: ChatTarget::Channel,
        media: vec![(film("quer.mp4"), up.clone())],
    });
    let line = event(&mut to, |k| match k {
        EventKind::Chat(chat) if !chat.videos.is_empty() => Some(chat.clone()),
        _ => None,
    });
    assert_eq!(settled(&up), TransferState::Done);
    let video = line.videos[0].clone();
    assert_eq!(video.name, "quer.mp4");
    assert!(video.poster.is_some() && video.duration_ms > 0);

    let mut player = LiveClips::new(
        bob.session.clone(),
        Arc::new(NoCinemaAudio),
        CinemaPictureClock::new(),
        echo_client::voice::WakeCell::new(),
    );
    let clip = Clip {
        place: "chat".into(),
        video: video.clone(),
    };
    player.open(clip.clone(), Duration::ZERO);
    let deadline = Instant::now() + TIMEOUT;
    while !player.state().is_some_and(|s| s.ended) {
        assert!(Instant::now() < deadline, "{:?}", player.state());
        assert_eq!(player.poll(), None);
        std::thread::sleep(POLL);
    }
    assert!(player.picture().is_some());

    from.perform(Action::DeleteFile(video.file_id));
    event(&mut to, |k| {
        matches!(k, EventKind::FilesChanged).then_some(())
    });
    player.open(clip, Duration::ZERO);
    let error = loop {
        if let Some(error) = player.poll() {
            break error;
        }
        assert!(Instant::now() < deadline + TIMEOUT, "kein Fehler");
        std::thread::sleep(POLL);
    };
    assert!(!error.is_empty() && player.clip().is_none());
}

/// Was echo nicht abspielen kann, geht gar nicht erst hoch, und ein Post
/// ohne Text entsteht dann nicht.
#[test]
fn an_unplayable_video_is_refused_and_leaves_no_post() {
    use echo_client::files::{Direction, TransferState, Transfers};
    echo_client::locale::set("de");
    let setup = Setup::new();
    let (started, dir) = setup.client();
    let mut link = setup.link(&started);
    connect(&mut link, &setup.address(), "Alice");
    let broken = dir.path().join("kaputt.webm");
    std::fs::write(&broken, "kein Video").unwrap();
    let mut transfers = Transfers::default();
    let mut post = |link: &mut LiveLink, path: &std::path::Path, text: &str| {
        let transfer = transfers.add(Direction::Up, "video");
        link.perform(Action::CreatePost {
            text: text.into(),
            channel: 0,
            media: vec![(path.to_owned(), transfer.clone())],
        });
        settled(&transfer)
    };
    let refused = post(&mut link, &broken, "");
    assert!(
        matches!(&refused, TransferState::Failed(e) if e.contains("H.264")),
        "{refused:?}"
    );
    let sent = post(&mut link, &film("hochkant.mp4"), "Vom Telefon");
    assert_eq!(sent, TransferState::Done);
    link.perform(Action::LoadPosts { before: 0 });
    let posts = event(&mut link, |k| match k {
        EventKind::Posts { posts, .. } => Some(posts.clone()),
        _ => None,
    });
    assert_eq!(posts.len(), 1, "{posts:?}");
    let video = &posts[0].videos[0];
    assert!(video.height > video.width, "hochkant bleibt hochkant");
}
