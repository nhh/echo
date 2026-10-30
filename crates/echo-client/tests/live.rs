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
use echo_ui::tokens::Theme;
use kurbo::Size;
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
        let started = start::open(&paths, self.runtime.handle().clone(), Theme::LIGHT, |_| {
            Box::new(Silent)
        })
        .unwrap();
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
fn the_app_draws_frames_on_a_live_session() {
    let setup = Setup::new();
    let (mut started, _dir) = setup.client();
    let _ = started
        .app
        .frame(Size::new(1280.0, 800.0), Duration::from_millis(16));
    assert!(!started.app.ui.draw.is_empty());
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
