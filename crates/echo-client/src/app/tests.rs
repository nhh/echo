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
use crate::voice::{AudioDevice, Cue, Direction};

const SIZE: Size = Size::new(1280.0, 800.0);
const FRAME: Duration = Duration::from_millis(16);

const FIRST_CARD: Point = Point::new(794.0, 376.0);
const CHAT_INPUT: Point = Point::new(700.0, 764.0);
const MIC_BUTTON: Point = Point::new(177.0, 764.0);
const SETTINGS_BUTTON: Point = Point::new(279.0, 764.0);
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

/// Was die App am Ton tut, und was der Ton meldet.
#[derive(Default)]
struct VoiceLog {
    applied: RefCell<Vec<Settings>>,
    played: RefCell<Vec<Cue>>,
    resets: Cell<usize>,
    errors: RefCell<Vec<String>>,
    level: Cell<f32>,
}

struct FakeVoice(Rc<VoiceLog>);

impl Voice for FakeVoice {
    fn apply(&mut self, settings: &Settings) {
        self.0.applied.borrow_mut().push(settings.clone());
    }

    fn input_level(&self) -> f32 {
        self.0.level.get()
    }

    fn transmitting(&self) -> bool {
        self.0.level.get() > 0.5
    }

    fn talking(&self, client: u16) -> bool {
        client == 2
    }

    fn anyone_talking(&self) -> bool {
        false
    }

    fn play(&mut self, cue: Cue) {
        self.0.played.borrow_mut().push(cue);
    }

    fn reset(&mut self) {
        self.0.resets.set(self.0.resets.get() + 1);
    }

    fn devices(&self, direction: Direction) -> Vec<AudioDevice> {
        vec![AudioDevice {
            id: format!("{direction:?}"),
            name: format!("Gerät {direction:?}"),
            is_default: true,
        }]
    }

    fn poll(&mut self) -> Option<String> {
        self.0.errors.borrow_mut().pop()
    }
}

struct Harness {
    app: ClientApp,
    link: Rc<Recorder>,
    voice: Rc<VoiceLog>,
    now: Duration,
}

impl Harness {
    fn new(connected: bool, store: Store) -> Self {
        let link = Rc::new(Recorder::default());
        link.connected.set(connected);
        let voice = Rc::new(VoiceLog::default());
        let app = ClientApp::new(
            Box::new(FakeLink(Rc::clone(&link))),
            Box::new(FakeVoice(Rc::clone(&voice))),
            store,
            false,
            UtcOffset::UTC,
        );
        let mut h = Self {
            app,
            link,
            voice,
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
    // Pfeile: "Verbinden …", "Einstellungen …", "Trennen".
    for _ in 0..3 {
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

#[test]
fn the_voice_gets_settings_and_mute_toggles() {
    let mut h = Harness::new(true, Store::memory());
    assert_eq!(h.voice.applied.borrow().len(), 1, "beim Start");
    h.click(MIC_BUTTON);
    let applied = h.voice.applied.borrow();
    assert!(applied.last().unwrap().mic_muted);
}

#[test]
fn cues_for_joining_and_chat_from_others_only() {
    let mut h = Harness::new(true, Store::memory());
    assert_eq!(*h.voice.played.borrow(), [Cue::Join], "eigener Kanal");
    let theirs = ChatLine {
        text: "Hallo".into(),
        seq: 50,
        ..demo::history()[0].clone()
    };
    let mine = ChatLine {
        own: true,
        text: "Selbst".into(),
        seq: 51,
        ..theirs.clone()
    };
    h.event(EventKind::Chat(theirs));
    h.event(EventKind::Chat(mine));
    assert_eq!(*h.voice.played.borrow(), [Cue::Join, Cue::Message]);

    h.app.settings.sounds.chat = false;
    let quiet = ChatLine {
        text: "Leise".into(),
        seq: 52,
        ..demo::history()[0].clone()
    };
    h.event(EventKind::Chat(quiet));
    assert_eq!(h.voice.played.borrow().len(), 2);
}

#[test]
fn connection_changes_reset_the_voice_and_errors_become_toasts() {
    let mut h = Harness::new(true, Store::memory());
    h.event(EventKind::Connected {
        server_name: "Azeroth Voice".into(),
    });
    h.event(EventKind::Disconnected {
        reason: "weg".into(),
        was_error: false,
    });
    assert_eq!(h.voice.resets.get(), 2);
    h.voice
        .errors
        .borrow_mut()
        .push("Aufnahme: Kein Aufnahmegerät gefunden.".into());
    h.frame();
    let last = h.app.toasts.items().last().unwrap();
    assert_eq!(last.title, "Ton");
    assert_eq!(last.intent, Intent::Error);
}

#[test]
fn a_live_microphone_keeps_the_meter_running() {
    let mut h = Harness::new(true, Store::memory());
    let quiet = h.frame();
    h.voice.level.set(0.7);
    let loud = h.frame();
    let refresh = Duration::from_secs_f64(METER_REFRESH);
    assert!(quiet.wake_in.is_none_or(|w| w > refresh));
    assert!(loud.wake_in.is_some_and(|w| w <= refresh), "{loud:?}");
}

#[test]
fn settings_preview_live_and_cancel_restores() {
    let (_dir, db) = database();
    let mut h = Harness::new(true, Store::new(Arc::clone(&db)));
    h.click(SETTINGS_BUTTON);
    assert!(matches!(h.app.overlay, Overlay::Settings(_)));
    let Overlay::Settings(dialog) = &mut h.app.overlay else {
        unreachable!();
    };
    dialog.draft.appearance = crate::settings::Appearance::Dark;
    dialog.draft.transmit_mode = crate::settings::Transmit::Continuous;
    h.frame();
    h.frame();
    assert_eq!(
        h.app.ui.theme.neutral_bg1,
        Theme::DARK.neutral_bg1,
        "sofort dunkel"
    );
    let last = h.voice.applied.borrow().last().cloned().unwrap();
    assert_eq!(last.transmit_mode, crate::settings::Transmit::Continuous);
    assert_eq!(
        Settings::load(&db).unwrap(),
        Settings::default(),
        "noch nicht gespeichert"
    );

    h.app.ui.input.push_key(Key::Escape, Mods::NONE);
    h.frame();
    h.frame();
    assert!(matches!(h.app.overlay, Overlay::None));
    assert_eq!(h.app.settings, Settings::default());
    assert_eq!(h.app.ui.theme.neutral_bg1, Theme::LIGHT.neutral_bg1);
}

#[test]
fn applying_settings_saves_them() {
    let (_dir, db) = database();
    let mut h = Harness::new(false, Store::new(Arc::clone(&db)));
    h.app.open_settings();
    h.frame();
    let Overlay::Settings(dialog) = &mut h.app.overlay else {
        panic!("Dialog fehlt");
    };
    dialog.draft.sounds.chat = false;
    h.app.ui.input.push_key(Key::Enter, Mods::NONE);
    h.frame();
    assert!(matches!(h.app.overlay, Overlay::None));
    assert!(!Settings::load(&db).unwrap().sounds.chat);
}
