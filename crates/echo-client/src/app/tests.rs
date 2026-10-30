//! Ganze Frames mit einer aufzeichnenden Verbindung: was ein Klick oder ein
//! Ereignis des Servers ausloest. Die Punkte gelten fuer 1280 x 800 und
//! stehen so auch auf den Aufnahmen aus `--shot`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use echo_core::{ChatLine, ChatScope};
use echo_ui::input::{Key, Mods};
use kurbo::Point;

use super::*;
use crate::demo;

const SIZE: Size = Size::new(1280.0, 800.0);
const FRAME: Duration = Duration::from_millis(16);

const FIRST_CARD: Point = Point::new(794.0, 376.0);
const CHAT_INPUT: Point = Point::new(700.0, 764.0);
const MIC_BUTTON: Point = Point::new(211.0, 764.0);
const ACCEPT_KEY: Point = Point::new(775.0, 538.0);
const NAXXRAMAS: Point = Point::new(150.0, 366.0);
const SERVER_MENU: Point = Point::new(279.0, 32.0);

/// Was die App an die Verbindung schickt, und ihr Zustand von aussen.
#[derive(Default)]
struct Recorder {
    connected: Cell<bool>,
    actions: RefCell<Vec<Action>>,
    events: RefCell<Vec<EventKind>>,
}

struct FakeLink(Rc<Recorder>);

impl Link for FakeLink {
    fn state(&self) -> ConnectionState {
        if self.0.connected.get() {
            ConnectionState::Connected
        } else {
            ConnectionState::Disconnected
        }
    }

    fn snapshot(&self) -> Arc<ServerSnapshot> {
        Arc::new(if self.0.connected.get() {
            demo::snapshot()
        } else {
            ServerSnapshot::default()
        })
    }

    fn round_trip(&self) -> Option<Duration> {
        None
    }

    fn next_event(&mut self) -> Option<EventKind> {
        let mut events = self.0.events.borrow_mut();
        (!events.is_empty()).then(|| events.remove(0))
    }

    fn history(&self) -> Vec<ChatLine> {
        demo::history()
    }

    fn perform(&mut self, action: Action) {
        self.0.actions.borrow_mut().push(action);
    }
}

struct Harness {
    app: ClientApp,
    link: Rc<Recorder>,
    now: Duration,
}

impl Harness {
    fn new(connected: bool, store: Store) -> Self {
        let link = Rc::new(Recorder::default());
        link.connected.set(connected);
        let app = ClientApp::new(
            Box::new(FakeLink(Rc::clone(&link))),
            store,
            Theme::LIGHT,
            UtcOffset::UTC,
        );
        let mut h = Self {
            app,
            link,
            now: Duration::ZERO,
        };
        h.frame();
        h
    }

    fn frame(&mut self) -> FrameOutput {
        self.now += FRAME;
        self.app.frame(SIZE, self.now)
    }

    fn click(&mut self, at: Point) {
        self.app.ui.input.move_mouse(at);
        self.frame();
        self.app.ui.input.press_left();
        self.frame();
        self.app.ui.input.release_left();
        self.frame();
    }

    fn double_click(&mut self, at: Point) {
        self.click(at);
        self.app.ui.input.press_left();
        self.app.ui.input.double_clicked = true;
        self.frame();
        self.app.ui.input.release_left();
        self.frame();
    }

    fn event(&mut self, event: EventKind) {
        self.link.events.borrow_mut().push(event);
        self.frame();
    }

    fn actions(&self) -> Vec<Action> {
        self.link.actions.borrow().clone()
    }
}

fn database() -> (tempfile::TempDir, Arc<ClientDatabase>) {
    let dir = tempfile::tempdir().unwrap();
    let db = ClientDatabase::open(&dir.path().join("client.sqlite")).unwrap();
    (dir, Arc::new(db))
}

fn texts(h: &Harness) -> Vec<String> {
    h.app.chat.visible().map(|(_, l)| l.text.clone()).collect()
}

#[test]
fn a_favorite_card_connects_and_remembers_the_address() {
    let (_dir, db) = database();
    for f in demo::favorites() {
        db.save_favorite(&f).unwrap();
    }
    let mut h = Harness::new(false, Store::new(Arc::clone(&db)));
    h.click(FIRST_CARD);
    let first = &demo::favorites()[0];
    let Some(Action::Connect(options)) = h.actions().pop() else {
        panic!("keine Verbindung: {:?}", h.actions());
    };
    assert_eq!(options.address, first.address);
    assert_eq!(options.nickname, first.nickname);
    let saved = Settings::load(&db).unwrap();
    assert_eq!(saved.last_address, first.address);
}

#[test]
fn enter_in_the_chat_sends_to_the_channel() {
    let mut h = Harness::new(true, Store::memory());
    h.click(CHAT_INPUT);
    h.app.ui.input.push_text("Pull in 10");
    h.frame();
    h.app.ui.input.push_key(Key::Enter, Mods::NONE);
    h.frame();
    assert_eq!(
        h.actions(),
        [Action::SendChat {
            target: ChatTarget::Channel,
            text: "Pull in 10".into()
        }]
    );
}

#[test]
fn the_microphone_button_mutes_and_is_saved() {
    let (_dir, db) = database();
    let mut h = Harness::new(true, Store::new(Arc::clone(&db)));
    h.click(MIC_BUTTON);
    assert_eq!(h.actions(), [Action::SetInputMuted(true)]);
    assert!(Settings::load(&db).unwrap().mic_muted);

    // Beim naechsten Start meldet der Client die Stummschaltung selbst.
    let mut again = Harness::new(false, Store::new(db));
    again.link.connected.set(true);
    again.frame();
    assert_eq!(again.actions(), [Action::SetInputMuted(true)]);
}

#[test]
fn a_changed_host_key_asks_and_trusts_on_accept() {
    let mut h = Harness::new(false, Store::memory());
    let options = ConnectOptions::new("voice.example", "Thrall");
    h.event(EventKind::HostKeyChanged {
        host: "voice.example:9988".into(),
        known: "SHA256:alt".into(),
        offered: "SHA256:neu".into(),
        options: Box::new(options.clone()),
    });
    assert!(matches!(h.app.overlay, Overlay::HostKey(_)));
    h.click(ACCEPT_KEY);
    assert_eq!(
        h.actions(),
        [Action::TrustHostKey {
            host: "voice.example:9988".into(),
            offered: "SHA256:neu".into(),
            options,
        }]
    );
    assert!(matches!(h.app.overlay, Overlay::None));
}

#[test]
fn double_click_on_a_channel_joins_it() {
    let mut h = Harness::new(true, Store::memory());
    h.double_click(NAXXRAMAS);
    assert_eq!(
        h.actions(),
        [Action::JoinChannel {
            channel: 6,
            password: None
        }]
    );
}

#[test]
fn the_server_menu_disconnects() {
    let mut h = Harness::new(true, Store::memory());
    h.click(SERVER_MENU);
    assert!(h.app.menu.is_some());
    // Der erste Pfeil waehlt "Verbinden …", der zweite "Trennen".
    for _ in 0..2 {
        h.app.ui.input.push_key(Key::Down, Mods::NONE);
        h.frame();
    }
    h.app.ui.input.push_key(Key::Enter, Mods::NONE);
    h.frame();
    assert_eq!(h.actions(), [Action::Disconnect]);
}

#[test]
fn server_events_become_chat_lines_and_toasts() {
    let mut h = Harness::new(true, Store::memory());
    h.event(EventKind::Connected {
        server_name: "Azeroth Voice".into(),
    });
    assert!(h.app.chat.visible().count() > 1);
    let before = h.app.toasts.items().len();

    h.event(EventKind::Poke {
        from: "Jaina".into(),
        from_id: 2,
        text: "Raid!".into(),
    });
    h.event(EventKind::Error("Senden: zu lang".into()));
    h.event(EventKind::Info("Willkommen".into()));
    let toasts = h.app.toasts.items();
    assert_eq!(toasts.len(), before + 2);
    assert_eq!(toasts[before].title, "Jaina stupst dich an");
    assert_eq!(toasts[before + 1].intent, Intent::Error);
    let texts: Vec<_> = texts(&h);
    assert!(texts.contains(&"stupst dich an: „Raid!“".to_owned()));
    assert!(texts.contains(&"Senden: zu lang".to_owned()));
    assert!(texts.contains(&"Willkommen".to_owned()));

    h.event(EventKind::Disconnected {
        reason: "Server beendet".into(),
        was_error: true,
    });
    let last = h.app.toasts.items().last().unwrap();
    assert_eq!(last.duration, None, "Fehler beim Trennen bleiben stehen");
}

#[test]
fn a_private_message_elsewhere_shows_a_toast() {
    let mut h = Harness::new(true, Store::memory());
    let before = h.app.toasts.items().len();
    let line = ChatLine {
        from: "Sylvanas".into(),
        text: "Psst".into(),
        own: false,
        seq: 99,
        archive: echo_core::ChatArchive {
            scope: ChatScope::Private,
            channel: 0,
            peer: "fp-sylvanas".into(),
        },
        ..demo::history()[0].clone()
    };
    h.event(EventKind::Chat(line));
    assert_eq!(h.app.toasts.items().len(), before + 1);
    assert!(h.app.chat.unread_elsewhere() > 0);
}

#[test]
fn being_moved_is_written_into_the_chat() {
    let mut h = Harness::new(true, Store::memory());
    h.event(EventKind::ClientMoved {
        client_id: 1,
        name: "Thrall".into(),
        from: "Raids".into(),
        to: "AFK".into(),
        invoker: Some("Arthas".into()),
        is_self: true,
    });
    let texts: Vec<_> = texts(&h);
    assert!(texts.contains(&"Arthas hat dich nach „AFK“ verschoben.".to_owned()));
}

#[test]
fn poke_text_quotes_the_message() {
    assert_eq!(poke_text(""), "stupst dich an");
    assert_eq!(poke_text("hey"), "stupst dich an: „hey“");
}
