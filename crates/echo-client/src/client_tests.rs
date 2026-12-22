//! Der Client mit einer aufzeichnenden Verbindung und einem Ton zum
//! Mitschreiben: was eine Handlung oder ein Ereignis des Servers ausloest.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use echo_core::{ChatLine, ChatScope, LinkSample};

use super::*;
use crate::demo;
use crate::voice::{AudioDevice, Cue, Direction};

/// Was die App an die Verbindung schickt, und ihr Zustand von aussen.
#[derive(Default)]
struct Recorder {
    round_trip: Cell<Option<Duration>>,
    connected: Cell<bool>,
    /// Statt des Demo-Baums, wenn gesetzt.
    snapshot: RefCell<Option<ServerSnapshot>>,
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
        if let Some(s) = self.0.snapshot.borrow().clone() {
            return Arc::new(s);
        }
        Arc::new(if self.0.connected.get() {
            demo::snapshot()
        } else {
            ServerSnapshot::default()
        })
    }

    fn round_trip(&self) -> Option<Duration> {
        self.0.round_trip.get()
    }

    fn link_samples(&self) -> Vec<LinkSample> {
        Vec::new()
    }

    fn connected_for(&self) -> Option<Duration> {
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
    client: Client,
    link: Rc<Recorder>,
    voice: Rc<VoiceLog>,
}

impl Harness {
    fn new(connected: bool, store: Store) -> Self {
        let link = Rc::new(Recorder::default());
        link.connected.set(connected);
        let voice = Rc::new(VoiceLog::default());
        let mut client = Client::new(
            Box::new(FakeLink(Rc::clone(&link))),
            Box::new(FakeVoice(Rc::clone(&voice))),
            store,
            UtcOffset::UTC,
        );
        // Dateilisten sollen sofort zaehlen; die Mindestladezeit pruefen
        // die Tests von `MinDelay` und `FilesModel`.
        client.settings.min_loading_ms = 0;
        let mut h = Self {
            client,
            link,
            voice,
        };
        h.client.pump();
        h
    }

    fn event(&mut self, event: EventKind) {
        self.link.events.borrow_mut().push(event);
        self.client.pump();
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
    h.client
        .chat()
        .visible()
        .map(|(_, l)| l.text.clone())
        .collect()
}

#[test]
fn a_favorite_card_connects_and_remembers_the_address() {
    let (_dir, db) = database();
    for f in demo::favorites() {
        db.save_favorite(&f).unwrap();
    }
    let mut h = Harness::new(false, Store::new(Arc::clone(&db)));
    let first = &demo::favorites()[0];
    assert_eq!(h.client.favorites(), demo::favorites());
    h.client.connect(first);
    let Some(Action::Connect(options)) = h.actions().pop() else {
        panic!("keine Verbindung: {:?}", h.actions());
    };
    assert_eq!(options.address, first.address);
    assert_eq!(options.nickname, first.nickname);
    let saved = Settings::load(&db).unwrap();
    assert_eq!(saved.last_address, first.address);
}

#[test]
fn sending_goes_to_the_open_conversation() {
    crate::locale::german_for_tests();
    let mut h = Harness::new(true, Store::memory());
    h.client.send("Pull in 10".into());
    h.client.open_private(5);
    h.client.send("Psst".into());
    assert_eq!(
        h.actions(),
        [
            Action::SendChat {
                target: ChatTarget::Channel,
                text: "Pull in 10".into()
            },
            Action::SendChat {
                target: ChatTarget::Client(5),
                text: "Psst".into()
            },
        ]
    );
    h.link.connected.set(false);
    h.client.send("Weg".into());
    assert_eq!(h.actions().len(), 2, "niemand mehr da");
    let texts = texts(&h);
    assert!(texts.contains(&"Der Gesprächspartner ist nicht mehr online.".to_owned()));
}

#[test]
fn muting_the_microphone_is_sent_and_saved() {
    let (_dir, db) = database();
    let mut h = Harness::new(true, Store::new(Arc::clone(&db)));
    h.client.toggle_mic();
    assert_eq!(h.actions(), [Action::SetInputMuted(true)]);
    assert!(Settings::load(&db).unwrap().mic_muted);

    // Beim naechsten Start meldet der Client die Stummschaltung selbst.
    let mut again = Harness::new(false, Store::new(db));
    again.link.connected.set(true);
    again.client.pump();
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
    let prompts = h.client.take_prompts();
    let [Prompt::HostKey(prompt)] = prompts.as_slice() else {
        panic!("keine Rueckfrage: {prompts:?}");
    };
    h.client.trust_host_key((**prompt).clone());
    assert_eq!(
        h.actions(),
        [Action::TrustHostKey {
            host: "voice.example:9988".into(),
            offered: "SHA256:neu".into(),
            options,
        }]
    );
    assert!(h.client.take_prompts().is_empty());
}

#[test]
fn joining_asks_for_a_password_only_where_needed() {
    let mut h = Harness::new(true, Store::memory());
    h.client.join(6);
    let own = h.client.snapshot().own_channel().unwrap().id;
    h.client.join(own);
    h.client.join(999);
    assert_eq!(
        h.actions(),
        [Action::JoinChannel {
            channel: 6,
            password: None
        }]
    );
    let mut snapshot = demo::snapshot();
    let locked = snapshot.channels.iter().find(|c| c.id == 6).unwrap().id;
    for c in &mut snapshot.channels {
        c.has_password = c.id == locked;
    }
    *h.link.snapshot.borrow_mut() = Some(snapshot);
    h.client.join(locked);
    let prompts = h.client.take_prompts();
    assert!(
        matches!(prompts.as_slice(), [Prompt::ChannelPassword { channel, .. }] if *channel == locked)
    );
    h.client.join_with_password(locked, "geheim".into());
    assert_eq!(
        h.actions().last(),
        Some(&Action::JoinChannel {
            channel: locked,
            password: Some("geheim".into())
        })
    );
}

#[test]
fn disconnect_and_away() {
    let mut h = Harness::new(true, Store::memory());
    h.client.toggle_away();
    assert_eq!(h.client.me(&h.client.snapshot()).presence, Presence::Away);
    h.client.disconnect();
    assert_eq!(
        h.actions(),
        [
            Action::SetAway {
                away: true,
                message: String::new()
            },
            Action::Disconnect
        ]
    );
    h.link.connected.set(false);
    h.client.toggle_away();
    assert_eq!(h.actions().len(), 2, "abwesend nur verbunden");
    assert_eq!(
        h.client.me(&h.client.snapshot()).presence,
        Presence::Offline
    );
}

#[test]
fn server_events_become_chat_lines_and_toasts() {
    crate::locale::german_for_tests();
    let mut h = Harness::new(true, Store::memory());
    h.event(EventKind::Connected {
        server_name: "Azeroth Voice".into(),
    });
    assert!(h.client.chat().visible().count() > 1);
    let before = h.client.take_notices().len();
    assert_eq!(before, 1, "Verbunden");

    h.event(EventKind::Poke {
        from: "Jaina".into(),
        from_id: 2,
        text: "Raid!".into(),
    });
    h.event(EventKind::Error(echo_core::Failure::Command {
        command: echo_core::Command::SendMessage,
        error: echo_core::RequestError::TooLarge,
    }));
    h.event(EventKind::Info(echo_core::Notice::Connecting {
        host: "azeroth".into(),
        port: 1,
    }));
    let toasts = h.client.take_notices();
    assert_eq!(toasts.len(), 2);
    assert_eq!(toasts[0].title, "Jaina stupst dich an");
    assert_eq!(toasts[1].intent, Intent::Error);
    let texts: Vec<_> = texts(&h);
    assert!(texts.contains(&"stupst dich an: „Raid!“".to_owned()));
    assert!(texts.contains(&"Nachricht senden: Nachricht zu groß.".to_owned()));
    assert!(texts.contains(&"Verbinde mit azeroth:1 …".to_owned()));

    h.event(EventKind::Disconnected {
        reason: echo_core::DisconnectReason::HungUp,
        was_error: true,
    });
    let last = h.client.take_notices().pop().unwrap();
    assert_eq!(last.duration, None, "Fehler beim Trennen bleiben stehen");
}

#[test]
fn a_private_message_elsewhere_shows_a_toast() {
    let mut h = Harness::new(true, Store::memory());
    h.client.take_notices();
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
    assert_eq!(h.client.take_notices().len(), 1);
    assert!(h.client.chat().conversations().iter().any(|c| c.unread > 0));
}

#[test]
fn being_moved_is_written_into_the_chat() {
    crate::locale::german_for_tests();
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
    crate::locale::german_for_tests();
    assert_eq!(poke_text(""), "stupst dich an");
    assert_eq!(poke_text("hey"), "stupst dich an: „hey“");
}

#[test]
fn the_voice_gets_settings_and_mute_toggles() {
    let mut h = Harness::new(true, Store::memory());
    assert_eq!(h.voice.applied.borrow().len(), 1, "beim Start");
    h.client.toggle_mic();
    h.client.toggle_speaker();
    let applied = h.voice.applied.borrow();
    assert!(applied.last().unwrap().mic_muted);
    assert!(applied.last().unwrap().speaker_muted);
    assert_eq!(
        h.actions(),
        [Action::SetInputMuted(true), Action::SetOutputMuted(true)]
    );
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

    let mut quiet_settings = h.client.settings().clone();
    quiet_settings.sounds.chat = false;
    h.client.preview_settings(&quiet_settings);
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
    crate::locale::german_for_tests();
    let mut h = Harness::new(true, Store::memory());
    h.event(EventKind::Connected {
        server_name: "Azeroth Voice".into(),
    });
    h.event(EventKind::Disconnected {
        reason: echo_core::DisconnectReason::Closed,
        was_error: false,
    });
    assert_eq!(h.voice.resets.get(), 2);
    h.voice
        .errors
        .borrow_mut()
        .push("Aufnahme: Kein Aufnahmegerät gefunden.".into());
    h.client.pump();
    let last = h.client.take_notices().pop().unwrap();
    assert_eq!(last.title, "Ton");
    assert_eq!(last.intent, Intent::Error);
}

#[test]
fn a_live_microphone_keeps_the_meter_running() {
    let h = Harness::new(true, Store::memory());
    assert!(!h.client.sound_running());
    h.voice.level.set(0.7);
    assert!(h.client.sound_running());
    let snapshot = h.client.snapshot();
    let me = snapshot.me().unwrap().id;
    assert!(h.client.talking(me, &snapshot), "man selbst sendet");
    assert!(h.client.talking(2, &snapshot));
    assert!(!h.client.talking(3, &snapshot));
}

#[test]
fn settings_preview_live_and_save_only_on_apply() {
    let (_dir, db) = database();
    let mut h = Harness::new(true, Store::new(Arc::clone(&db)));
    let original = h.client.settings().clone();
    let mut draft = original.clone();
    draft.transmit_mode = crate::settings::Transmit::Continuous;
    h.client.preview_settings(&draft);
    let last = h.voice.applied.borrow().last().cloned().unwrap();
    assert_eq!(last.transmit_mode, crate::settings::Transmit::Continuous);
    assert_eq!(
        Settings::load(&db).unwrap(),
        Settings::default(),
        "noch nicht gespeichert"
    );
    h.client.preview_settings(&original);
    assert_eq!(*h.client.settings(), original);

    draft.sounds.chat = false;
    h.client.apply_settings(&draft);
    assert!(!Settings::load(&db).unwrap().sounds.chat);
}

#[test]
fn the_tree_share_is_clamped_and_saved() {
    let (_dir, db) = database();
    let mut h = Harness::new(false, Store::new(Arc::clone(&db)));
    h.client.set_tree_share(0.95);
    assert!((Settings::load(&db).unwrap().tree_share - MAX_TREE_SHARE).abs() < f64::EPSILON);
}

#[test]
fn favorites_are_saved_and_removed() {
    crate::locale::german_for_tests();
    let (_dir, db) = database();
    let mut h = Harness::new(false, Store::new(Arc::clone(&db)));
    let f = demo::favorites()[0].clone();
    h.client.save_favorite(f.clone());
    assert_eq!(db.favorites().unwrap(), std::slice::from_ref(&f));
    assert_eq!(h.client.take_notices()[0].title, "Favorit gespeichert");
    h.client.remove_favorite(&f.address);
    assert!(db.favorites().unwrap().is_empty());
    assert!(h.client.favorites().is_empty());
}

#[test]
fn the_link_level_follows_the_ping_and_reports_changes_once() {
    let mut h = Harness::new(true, Store::memory());
    assert!(!h.client.refresh_link_level());
    assert_eq!(h.client.link_level(), None, "noch nichts gemessen");
    h.link.round_trip.set(Some(Duration::from_millis(90)));
    assert!(h.client.refresh_link_level());
    assert_eq!(h.client.link_level(), Some(Level::Medium));
    assert!(!h.client.refresh_link_level());
    h.link.round_trip.set(Some(Duration::from_millis(75)));
    assert!(!h.client.refresh_link_level(), "knapp darunter bleibt gelb");
    h.link.connected.set(false);
    assert!(h.client.refresh_link_level());
    assert_eq!(h.client.link_level(), None);
}

#[test]
fn status_line_and_connect_defaults() {
    crate::locale::german_for_tests();
    let mut info = ServerInfo {
        state: ConnectionState::Connected,
        name: "Azeroth".into(),
        online: 3,
        round_trip: Some(Duration::from_micros(200)),
    };
    assert_eq!(info.status(), "Verbunden · 3 online");
    assert_eq!(
        info.ping_ms(),
        Some(1),
        "unter einer Millisekunde zaehlt als 1"
    );
    info.round_trip = None;
    assert_eq!(info.ping_ms(), None);
    info.state = ConnectionState::Connecting;
    info.round_trip = Some(Duration::from_millis(30));
    assert_eq!(info.status(), "Verbinde …");
    assert_eq!(info.ping_ms(), None, "ohne Verbindung kein Ping");
    info.state = ConnectionState::Disconnected;
    assert_eq!(info.status(), "");

    let h = Harness::new(false, Store::memory());
    let (address, _) = h.client.connect_defaults();
    assert_eq!(address, "");
    let demo = Client::demo(
        Box::new(crate::demo::DemoLink::connected()),
        Box::new(crate::voice::Silent),
    );
    assert_eq!(demo.connect_defaults().1, "Thrall");
}

/// Was der Client vom Bildschirm will.
struct ScreenLog {
    shared: RefCell<Vec<crate::screen::ScreenSource>>,
    sharing: Cell<bool>,
    previewing_own: Cell<bool>,
    quality: Cell<echo_media::video::VideoQuality>,
    fps: Cell<u32>,
    share_audio: Cell<bool>,
    keyframes: RefCell<Vec<u16>>,
    watching: Cell<Option<u16>>,
    errors: RefCell<Vec<String>>,
}

impl Default for ScreenLog {
    fn default() -> Self {
        Self {
            shared: RefCell::new(Vec::new()),
            sharing: Cell::new(false),
            previewing_own: Cell::new(false),
            quality: Cell::new(echo_media::video::VideoQuality::default()),
            fps: Cell::new(echo_media::video::STANDARD_FPS),
            share_audio: Cell::new(true),
            keyframes: RefCell::new(Vec::new()),
            watching: Cell::new(None),
            errors: RefCell::new(Vec::new()),
        }
    }
}

struct FakeScreen(Rc<ScreenLog>);

impl Screen for FakeScreen {
    fn sources(&self) -> Vec<ScreenChoice> {
        vec![ScreenChoice {
            label: "Bildschirm 1".into(),
            source: crate::screen::ScreenSource::Primary,
            audio_target: Some(crate::screen::LoopbackTarget::SystemWithoutEcho),
        }]
    }

    fn share(
        &mut self,
        source: &crate::screen::ScreenSource,
        _audio_target: Option<crate::screen::LoopbackTarget>,
    ) {
        self.0.shared.borrow_mut().push(source.clone());
        self.0.sharing.set(true);
    }

    fn stop_sharing(&mut self) {
        self.0.sharing.set(false);
        self.0.previewing_own.set(false);
    }

    fn sharing(&self) -> bool {
        self.0.sharing.get()
    }

    fn keyframe_requested(&mut self, stream_id: u16) {
        self.0.keyframes.borrow_mut().push(stream_id);
    }

    fn quality(&self) -> echo_media::video::VideoQuality {
        self.0.quality.get()
    }

    fn set_quality(&mut self, quality: echo_media::video::VideoQuality) {
        self.0.quality.set(quality);
    }

    fn fps(&self) -> u32 {
        self.0.fps.get()
    }

    fn set_fps(&mut self, fps: u32) {
        self.0.fps.set(fps);
    }

    fn share_audio(&self) -> bool {
        self.0.share_audio.get()
    }

    fn set_share_audio(&mut self, on: bool) {
        self.0.share_audio.set(on);
    }

    fn watch(&mut self, stream: Option<u16>) {
        self.0.watching.set(stream);
    }

    fn watching(&self) -> Option<u16> {
        self.0.watching.get()
    }

    fn set_preview_own(&mut self, on: bool) {
        self.0.previewing_own.set(on && self.0.sharing.get());
    }

    fn previewing_own(&self) -> bool {
        self.0.previewing_own.get() && self.0.sharing.get()
    }

    fn picture(&self) -> Option<Arc<crate::screen::RenderImage>> {
        self.previewing_own().then(|| {
            crate::screen::into_render_image(crate::screen::DecodedPicture {
                width: 2,
                height: 2,
                bgra: vec![0; 16],
            })
            .unwrap()
        })
    }

    fn poll(&mut self) -> Option<String> {
        self.0.errors.borrow_mut().pop()
    }
}

fn with_screen(connected: bool) -> (Harness, Rc<ScreenLog>) {
    let mut h = Harness::new(connected, Store::memory());
    let log = Rc::new(ScreenLog::default());
    let client = std::mem::replace(
        &mut h.client,
        Client::new(
            Box::new(FakeLink(Rc::clone(&h.link))),
            Box::new(crate::voice::Silent),
            Store::memory(),
            UtcOffset::UTC,
        ),
    );
    h.client = client
        .with_screen(Box::new(FakeScreen(Rc::clone(&log))))
        .with_cinema(Box::new(crate::cinema::DemoCinema::empty()));
    (h, log)
}

#[test]
fn a_foreign_movie_obeys_only_when_its_host_shares_the_control() {
    let mut h = Harness::new(true, Store::memory());
    h.client.cinema = Box::new(crate::cinema::DemoCinema::playing(9));
    let paused = |c: &Client| c.cinema_state().unwrap().paused;
    assert!(!h.client.may_control_cinema());
    h.client.cinema_control(CinemaCommand::Pause);
    assert!(!paused(&h.client), "gesperrt");
    h.client.share_cinema_control(true);
    h.client.cinema_control(CinemaCommand::Pause);
    assert!(paused(&h.client), "freigegeben");

    // Den eigenen Film steuert man immer.
    h.client.cinema = Box::new(crate::cinema::DemoCinema::hosted(9));
    h.client.share_cinema_control(false);
    h.client.cinema_control(CinemaCommand::Pause);
    assert!(paused(&h.client));
}

#[test]
fn the_streams_in_the_own_channel_are_listed_with_their_owner() {
    let (h, _) = with_screen(true);
    let streams = h.client.video_streams();
    assert!(streams.iter().any(|s| s.id == demo::DEMO_SCREEN
        && s.owner == "Sylvanas"
        && s.source == StreamSource::Screen
        && !s.own));
    assert!(
        streams
            .iter()
            .any(|s| s.owner == "Jaina" && s.source == StreamSource::Radio && !s.own)
    );
}

#[test]
fn sharing_needs_a_connection_and_stops_on_disconnect() {
    let (mut h, log) = with_screen(false);
    let choice = h.client.screen_sources().remove(0);
    h.client.share_screen(&choice);
    assert!(log.shared.borrow().is_empty(), "ohne Verbindung nicht");
    h.link.connected.set(true);
    h.client.share_screen(&choice);
    assert!(h.client.sharing());
    h.event(EventKind::Disconnected {
        reason: echo_core::DisconnectReason::Closed,
        was_error: false,
    });
    assert!(!h.client.sharing());
    h.client.stop_sharing();
}

#[test]
fn own_screen_stream_can_be_previewed_on_stage() {
    let (mut h, log) = with_screen(true);
    let choice = h.client.screen_sources().remove(0);
    h.client.share_screen(&choice);
    assert!(h.client.sharing());
    assert!(h.client.previewing_own_screen());
    assert_eq!(
        h.client.screen_quality(),
        echo_media::video::VideoQuality::P1080
    );
    h.client
        .set_screen_quality(echo_media::video::VideoQuality::Source);
    assert_eq!(
        h.client.screen_quality(),
        echo_media::video::VideoQuality::Source
    );
    assert_eq!(h.client.screen_fps(), echo_media::video::STANDARD_FPS);
    h.client.set_screen_fps(60);
    assert_eq!(h.client.screen_fps(), 60);
    assert!(h.client.screen_share_audio());
    h.client.set_screen_share_audio(false);
    assert!(!h.client.screen_share_audio());
    assert!(h.client.stage_picture().is_some());
    assert!(h.client.cinema_state().is_none());

    // Uebersicht schaltet die Vorschau aus, Teilen laeuft weiter.
    h.client.set_preview_own_screen(false);
    assert!(h.client.sharing());
    assert!(!h.client.previewing_own_screen());
    assert!(h.client.stage_picture().is_none());

    // Eigenen Bildschirm-Stream im Snapshot ankuendigen und wieder oeffnen.
    let own_stream_id = 77;
    let mut snapshot = demo::snapshot();
    snapshot.streams.push(echo_core::StreamInfo {
        id: own_stream_id,
        owner: snapshot.own_client_id,
        kind: echo_protocol::StreamKind::Screen,
        title: "Bildschirm".into(),
    });
    *h.link.snapshot.borrow_mut() = Some(snapshot);

    h.client.play_stream(demo::DEMO_SCREEN);
    assert_eq!(h.client.watched_stream(), Some(demo::DEMO_SCREEN));
    assert!(!h.client.previewing_own_screen());

    h.client.play_stream(own_stream_id);
    assert_eq!(h.client.watched_stream(), None);
    assert_eq!(log.watching.get(), None);
    assert!(h.client.previewing_own_screen());
    assert!(h.client.stage_picture().is_some());

    // Beenden raeumt auch die Vorschau auf.
    h.client.stop_sharing();
    assert!(!h.client.sharing());
    assert!(!h.client.previewing_own_screen());
}

#[test]
fn keyframe_requests_for_screens_reach_the_encoder() {
    let (mut h, log) = with_screen(true);
    h.event(EventKind::KeyframeRequested {
        stream_id: 30,
        kind: StreamKind::Screen,
    });
    h.event(EventKind::KeyframeRequested {
        stream_id: 31,
        kind: StreamKind::Kino,
    });
    assert_eq!(*log.keyframes.borrow(), [30]);
}

#[test]
fn watching_ends_when_the_stream_is_gone() {
    let (mut h, log) = with_screen(true);
    h.client.play_stream(demo::DEMO_SCREEN);
    h.client.pump();
    assert_eq!(h.client.watched_stream(), Some(demo::DEMO_SCREEN));
    assert!(h.client.stage_picture().is_none());
    let mut snapshot = demo::snapshot();
    snapshot.streams.retain(|s| s.id != demo::DEMO_SCREEN);
    *h.link.snapshot.borrow_mut() = Some(snapshot);
    h.client.pump();
    assert_eq!(log.watching.get(), None);
}

/// Sylvanas teilt ihren Bildschirm, zwei andere zeigen Filme.
fn with_films() -> (Harness, Rc<ScreenLog>) {
    let film = |id, owner| echo_core::StreamInfo {
        id,
        owner,
        kind: StreamKind::Kino,
        title: format!("Film {id}"),
    };
    let (h, log) = with_screen(true);
    let mut snapshot = demo::snapshot();
    snapshot.streams.extend([film(41, 4), film(42, 2)]);
    *h.link.snapshot.borrow_mut() = Some(snapshot);
    (h, log)
}

#[test]
fn films_and_screens_share_one_list_and_one_stage() {
    let (mut h, log) = with_films();
    let ids: Vec<u16> = h.client.video_streams().iter().map(|s| s.id).collect();
    assert_eq!(ids, [20, demo::DEMO_SCREEN, 41, 42]);

    h.client.play_stream(41);
    assert_eq!(h.client.watched_stream(), Some(41));
    h.client.play_stream(demo::DEMO_SCREEN);
    assert_eq!(h.client.watched_stream(), Some(demo::DEMO_SCREEN));
    assert!(h.client.cinema_state().is_none());
    h.client.play_stream(42);
    assert_eq!(log.watching.get(), None, "der Bildschirm ist abgemeldet");
    assert_eq!(h.client.watched_stream(), Some(42));
    h.client.play_stream(999);
    assert_eq!(h.client.watched_stream(), Some(42), "unbekannt: nichts");
    h.client.stop_watching();
    assert_eq!(h.client.watched_stream(), None);
}

#[test]
fn a_film_that_ended_leaves_the_stage_and_the_others_stay() {
    let (mut h, _) = with_films();
    h.client.play_stream(41);
    if let Some(snapshot) = h.link.snapshot.borrow_mut().as_mut() {
        snapshot.streams.retain(|s| s.id != 41);
    }
    h.client.pump();
    assert_eq!(h.client.watched_stream(), None);
    assert!(h.client.video_streams().iter().any(|s| s.id == 42));
}

#[test]
fn screen_errors_become_notices() {
    let (mut h, log) = with_screen(true);
    log.errors.borrow_mut().push("Kaputt".into());
    h.client.pump();
    let notices = h.client.take_notices();
    assert!(
        notices.iter().any(|n| n.body.contains("Kaputt")),
        "{notices:?}"
    );
}

#[test]
fn the_edge_bar_shows_the_own_channel_and_cycles_mute() {
    let mut h = Harness::new(true, Store::memory());
    let info = h.client.bar_info(&demo::snapshot());
    assert_eq!(info.channel, "Eiskronenzitadelle 25");
    assert_eq!(info.occupancy, "4/25");
    let names: Vec<_> = info.people.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["Arthas", "Jaina", "Sylvanas", "Thrall"]);
    assert!(info.people.iter().any(|p| p.muted));
    assert_eq!(info.mute, crate::dock::MuteLevel::None);
    for _ in 0..3 {
        h.client.cycle_mute();
    }
    assert_eq!(h.client.mute_level(), crate::dock::MuteLevel::All);
    h.client.cycle_mute();
    assert_eq!(h.client.mute_level(), crate::dock::MuteLevel::None);
    assert!(
        h.actions()
            .iter()
            .any(|a| matches!(a, Action::SetAway { away: true, .. }))
    );
}

#[test]
fn offline_the_edge_bar_is_empty_and_skips_away() {
    let mut h = Harness::new(false, Store::memory());
    let info = h.client.bar_info(&demo::snapshot());
    assert!(info.people.is_empty());
    h.client.cycle_mute();
    h.client.cycle_mute();
    h.client.cycle_mute();
    assert_eq!(h.client.mute_level(), crate::dock::MuteLevel::None);
}

#[test]
fn docking_is_saved() {
    let (_dir, db) = database();
    let mut h = Harness::new(false, Store::new(Arc::clone(&db)));
    h.client
        .set_dock(true, Some("D2".into()), crate::dock::Edge::Left);
    h.client
        .set_dock(true, Some("D2".into()), crate::dock::Edge::Left);
    let saved = crate::settings::Settings::load(&db).unwrap();
    assert!(saved.docked);
    assert_eq!(saved.dock_edge, crate::dock::Edge::Left);
}

fn draft(name: &str, permanent: bool) -> ChannelDraft {
    ChannelDraft {
        name: name.into(),
        parent: 7,
        permanent,
        is_deep: false,
        password: Some(String::new()),
        max_clients: -5,
        topic: Some("  Thema ".into()),
    }
}

#[test]
fn channels_are_created_edited_moved_and_deleted() {
    crate::locale::german_for_tests();
    let mut h = Harness::new(true, Store::memory());
    h.client.create_channel(draft("  Raidplanung ", false));
    h.client.create_channel(draft("   ", true));
    assert_eq!(
        h.actions(),
        [Action::CreateChannel(ChannelDraft {
            name: "Raidplanung".into(),
            parent: 7,
            permanent: false,
            is_deep: false,
            password: None,
            max_clients: -1,
            topic: Some("Thema".into()),
        })]
    );
    assert!(
        h.client
            .take_notices()
            .iter()
            .any(|n| n.body.contains("Namen")),
        "leerer Name wird abgewiesen"
    );

    let snapshot = demo::snapshot();
    let channel = snapshot.channels[1].clone();
    let edit = |channel: u64, name: &str| ChannelEdit {
        channel,
        name: name.into(),
        topic: "  ".into(),
        password: Some(String::new()),
        needed_talk_power: -3,
        max_clients: 25,
        is_deep: true,
    };
    h.client.edit_channel(edit(channel.id, "Neu"));
    h.client.edit_channel(edit(channel.id, " "));
    h.client.edit_channel(edit(999_999, "Weg"));
    h.client.delete_channel(channel.id);
    h.client.delete_channel(999_999);
    assert_eq!(
        h.actions()[1..],
        [
            Action::EditChannel {
                channel: channel.id,
                name: "Neu".into(),
                topic: None,
                password: Some(String::new()),
                needed_talk_power: 0,
                max_clients: 25,
                is_deep: true,
            },
            Action::DeleteChannel {
                channel: channel.id
            },
        ]
    );

    // Auf sich selbst: nichts; hinter den zweiten gezogen: verschoben.
    let first = echo_core::children_of(&snapshot.channels, 0)[0].id;
    let second = echo_core::children_of(&snapshot.channels, 0)[1].id;
    h.client
        .drop_channel(first, first, crate::channels::Zone::Into);
    h.client
        .drop_channel(first, second, crate::channels::Zone::After);
    assert_eq!(
        h.actions()[3..],
        [Action::MoveChannel {
            channel: first,
            parent: 0,
            after: second,
        }]
    );
    let child = snapshot.channels.iter().find(|c| c.parent != 0).unwrap();
    h.client
        .drop_channel(child.id, first, crate::channels::Zone::After);
    assert!(matches!(
        h.actions().last(),
        Some(Action::MoveChannel { channel, parent: 0, .. }) if *channel == child.id
    ));
}

#[test]
fn others_are_moved_and_the_own_person_joins_instead() {
    let mut h = Harness::new(true, Store::memory());
    let snapshot = demo::snapshot();
    let own = snapshot.own_channel().unwrap().id;
    let target = snapshot
        .channels
        .iter()
        .find(|c| c.id != own && !c.is_spacer() && !c.has_password)
        .unwrap()
        .id;
    let other = snapshot.clients.iter().find(|c| !c.is_self).unwrap().id;
    h.client.move_to(other, target);
    h.client.move_to(snapshot.own_client_id, target);
    assert_eq!(
        h.actions(),
        [
            Action::MoveClient {
                client: other,
                channel: target
            },
            Action::JoinChannel {
                channel: target,
                password: None
            },
        ]
    );
}

#[test]
fn people_are_poked_fetched_promoted_kicked_and_banned() {
    let mut h = Harness::new(true, Store::memory());
    let snapshot = demo::snapshot();
    let own = snapshot.own_channel().unwrap().id;
    let other = snapshot
        .clients
        .iter()
        .find(|c| c.channel != own)
        .unwrap()
        .clone();
    h.client.poke(other.id, "  Raid!  ");
    h.client.fetch(other.id);
    h.client.set_role(other.id, echo_protocol::Role::Admin);
    h.client.set_role(60_000, echo_protocol::Role::Admin);
    h.client.kick(other.id, true, " weg ");
    h.client.ban(other.id, "", 3600);
    assert_eq!(
        h.actions(),
        [
            Action::Poke {
                client: other.id,
                text: "Raid!".into()
            },
            Action::MoveClient {
                client: other.id,
                channel: own
            },
            Action::SetRole {
                fingerprint: other.fingerprint.clone(),
                role: echo_protocol::Role::Admin
            },
            Action::Kick {
                client: other.id,
                from_server: true,
                reason: "weg".into()
            },
            Action::Ban {
                client: other.id,
                reason: String::new(),
                duration_seconds: 3600
            },
        ]
    );
}

#[test]
fn images_go_to_the_open_conversation_as_one_message() {
    crate::locale::german_for_tests();
    let mut h = Harness::new(true, Store::memory());
    h.client.open_private(5);
    h.client.send_media(&["a.png".into(), "b.gif".into()]);
    let albums: Vec<_> = h
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            Action::SendMedia { target, media } => Some((target, media)),
            _ => None,
        })
        .collect();
    assert_eq!(albums.len(), 1, "eine Nachricht fuer alle Bilder");
    let (target, sent) = &albums[0];
    assert_eq!(*target, ChatTarget::Client(5));
    let paths: Vec<_> = sent.iter().map(|(p, _)| p.clone()).collect();
    assert_eq!(paths, [PathBuf::from("a.png"), PathBuf::from("b.gif")]);
    sent[0].1.set_state(crate::files::TransferState::Done);
    sent[1]
        .1
        .set_state(crate::files::TransferState::Failed("x".into()));
    h.client.pump();
    let peer = h.client.snapshot().client(5).unwrap().name.clone();
    assert_eq!(h.client.chat_placeholder(), format!("Nachricht an {peer}"));
}

#[test]
fn image_uploads_report_progress_per_target_until_all_are_through() {
    use crate::upload_batch::UploadTarget;
    let mut h = Harness::new(true, Store::memory());
    h.client.send_media(&["a.png".into(), "b.png".into()]);
    h.client
        .comment_post(7, String::new(), vec!["c.png".into()]);
    let mut sent = Vec::new();
    for action in h.actions() {
        match action {
            Action::SendMedia { media, .. } | Action::CommentPost { media, .. } => {
                sent.extend(media.into_iter().map(|(_, t)| t));
            }
            _ => {}
        }
    }
    let chat = h.client.upload_progress(UploadTarget::Chat).unwrap();
    assert_eq!((chat.sent, chat.total), (0, 2));
    assert_eq!(
        h.client
            .upload_progress(UploadTarget::Comment(7))
            .unwrap()
            .total,
        1
    );
    assert_eq!(h.client.upload_progress(UploadTarget::Post), None);

    sent[0].set_state(crate::files::TransferState::Done);
    h.client.pump();
    assert_eq!(
        h.client.upload_progress(UploadTarget::Chat).unwrap().sent,
        1,
        "fertige zaehlen weiter mit"
    );
    sent[1].set_state(crate::files::TransferState::Failed("x".into()));
    sent[2].set_state(crate::files::TransferState::Done);
    h.client.pump();
    assert_eq!(h.client.upload_progress(UploadTarget::Chat), None);
    assert_eq!(h.client.upload_progress(UploadTarget::Comment(7)), None);
}

#[test]
fn more_images_than_one_message_carries_become_several_messages() {
    let mut h = Harness::new(true, Store::memory());
    let max = echo_protocol::Wire::MAX_CHAT_IMAGES;
    let paths: Vec<PathBuf> = (0..=max).map(|i| format!("{i}.png").into()).collect();
    h.client.send_media(&paths);
    let sizes: Vec<usize> = h
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            Action::SendMedia { media, .. } => Some(media.len()),
            _ => None,
        })
        .collect();
    assert_eq!(sizes, [max, 1]);
}

#[test]
fn videos_have_their_own_limit_per_message() {
    let mut h = Harness::new(true, Store::memory());
    let max = echo_protocol::Wire::MAX_VIDEOS;
    let mut paths: Vec<PathBuf> = (0..=max).map(|i| format!("{i}.mp4").into()).collect();
    paths.push("bild.png".into());
    h.client.send_media(&paths);
    let sizes: Vec<usize> = h
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            Action::SendMedia { media, .. } => Some(media.len()),
            _ => None,
        })
        .collect();
    assert_eq!(sizes, [max, 2]);
}

#[test]
fn cancelling_stops_every_upload_of_the_target() {
    use crate::upload_batch::UploadTarget;
    let mut h = Harness::new(true, Store::memory());
    h.client.create_post("Film".into(), 0, vec!["a.mp4".into()]);
    h.client.send_media(&["b.mp4".into()]);
    h.client.cancel_uploads(UploadTarget::Post);
    let cancelled: Vec<bool> = h
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            Action::CreatePost { media, .. } | Action::SendMedia { media, .. } => {
                Some(media[0].1.progress.is_cancelled())
            }
            _ => None,
        })
        .collect();
    assert_eq!(cancelled, [true, false]);
}

#[test]
fn one_clip_plays_until_it_is_stopped_or_the_connection_ends() {
    use crate::clip::{Clip, ClipCommand, DemoClips};
    let mut h = Harness::new(true, Store::memory());
    h.client.clips = Box::new(DemoClips::default());
    let clip = |place: &str| Clip {
        place: place.into(),
        video: crate::demo::video(),
    };
    h.client.play_clip(clip("a"));
    h.client.play_clip(clip("b"));
    h.client.control_clip(ClipCommand::Toggle);
    let (playing, state) = h.client.clip().unwrap();
    assert_eq!(playing.place, "b");
    assert!(state.paused);
    h.client.disconnected("weg", false);
    assert!(h.client.clip().is_none());
}

#[test]
fn older_pages_are_asked_once_and_sorted_in() {
    let mut h = Harness::new(true, Store::memory());
    h.client.open_private(5);
    h.client.load_older();
    h.client.load_older();
    let asked = h.actions();
    assert_eq!(asked.len(), 1, "{asked:?}");
    let Action::LoadOlder { archive, .. } = asked[0].clone() else {
        panic!("{asked:?}");
    };
    h.link.events.borrow_mut().push(EventKind::OlderHistory {
        archive,
        lines: Vec::new(),
    });
    h.client.pump();
    assert!(!h.client.chat().has_older());
    h.client.load_older();
    assert_eq!(h.actions().len(), 1, "nichts Aelteres mehr");
}

#[test]
fn private_conversations_close_and_name_the_input() {
    crate::locale::german_for_tests();
    let mut h = Harness::new(true, Store::memory());
    assert_eq!(h.client.chat_placeholder(), "Nachricht an den Kanal");
    h.client.open_private(5);
    let peer = h.client.snapshot().client(5).unwrap().name.clone();
    assert_eq!(h.client.chat_placeholder(), format!("Nachricht an {peer}"));
    let open = h.client.chat().active();
    h.client.close_conversation(open);
    assert_eq!(h.client.chat_placeholder(), "Nachricht an den Kanal");
    let shown = h.client.image_state(
        &echo_core::ChatArchive::server(),
        &echo_core::ChatImage {
            id: "ab".into(),
            width: 1,
            height: 1,
            size: 1,
        },
    );
    assert_eq!(
        shown,
        echo_core::ChatImageState::Failed(echo_core::ImageFailure::Unavailable)
    );
}

fn file_actions(h: &Harness) -> Vec<Action> {
    h.actions()
        .into_iter()
        .filter(|a| {
            matches!(
                a,
                Action::LoadFiles { .. }
                    | Action::CreateFolder { .. }
                    | Action::RenameFile { .. }
                    | Action::DeleteFile(_)
                    | Action::MoveFile { .. }
                    | Action::Upload { .. }
                    | Action::UploadTree { .. }
                    | Action::Download { .. }
            )
        })
        .collect()
}

#[test]
fn the_file_area_stays_the_same_in_every_channel_and_reloads_on_change() {
    let mut h = Harness::new(true, Store::memory());
    assert!(file_actions(&h).is_empty(), "zu ist nichts zu laden");
    h.client.show_files();
    assert_eq!(
        file_actions(&h),
        [Action::LoadFiles {
            folder: String::new()
        }]
    );
    h.event(EventKind::Files(demo::files("")));
    assert_eq!(h.client.files().entries().len(), 7);
    let mut elsewhere = demo::snapshot();
    let me = elsewhere.own_client_id;
    let other = elsewhere
        .channels
        .iter()
        .map(|c| c.id)
        .find(|id| Some(*id) != elsewhere.own_channel().map(|c| c.id));
    for client in elsewhere.clients.iter_mut().filter(|c| c.id == me) {
        client.channel = other.unwrap();
    }
    *h.link.snapshot.borrow_mut() = Some(elsewhere);
    h.client.pump();
    assert_eq!(h.client.files().entries().len(), 7);
    assert_eq!(file_actions(&h).len(), 1, "der Kanalwechsel laedt nichts");
    h.event(EventKind::FilesChanged);
    assert_eq!(file_actions(&h).len(), 2);
    h.event(EventKind::Error(echo_core::Failure::Command {
        command: echo_core::Command::Files,
        error: echo_core::RequestError::Refused(Some("Kein Zugriff.".into())),
    }));
    assert_eq!(h.client.files().error(), Some("Kein Zugriff."));
    h.client.hide_files();
    h.event(EventKind::FilesChanged);
    assert_eq!(file_actions(&h).len(), 2, "zu laedt nicht neu");
}

#[test]
fn folders_open_and_entries_move_rename_and_go() {
    let mut h = Harness::new(true, Store::memory());
    h.client.show_files();
    h.event(EventKind::Files(demo::files("")));
    let logs = h.client.files().entries()[0].clone();
    h.client.click_file(2, false, false);
    h.client.click_file(3, true, false);
    let picked: Vec<String> = h
        .client
        .files()
        .selection()
        .into_iter()
        .map(|e| e.id)
        .collect();
    assert_eq!(picked, ["f3", "f4"]);
    h.client.move_files(&picked, "Logs");
    h.client.move_files(std::slice::from_ref(&logs.id), "Logs");
    h.client.create_folder("  Neu ");
    h.client.create_folder("   ");
    h.client.rename_file("f3", "Phase 2.pdf");
    h.client.rename_file("f3", "");
    h.client.delete_files(&["f7".into()]);
    h.client.open_file(&logs);
    let actions = file_actions(&h);
    assert_eq!(
        actions[1..],
        [
            Action::MoveFile {
                file_id: "f3".into(),
                folder: "Logs".into()
            },
            Action::MoveFile {
                file_id: "f4".into(),
                folder: "Logs".into()
            },
            Action::CreateFolder {
                folder: String::new(),
                name: "Neu".into()
            },
            Action::RenameFile {
                file_id: "f3".into(),
                name: "Phase 2.pdf".into()
            },
            Action::DeleteFile("f7".into()),
            Action::LoadFiles {
                folder: "Logs".into()
            },
        ],
        "ein Ordner nie in sich selbst"
    );
}

#[test]
fn transfers_queue_and_failures_become_notices() {
    crate::locale::german_for_tests();
    let mut h = Harness::new(true, Store::memory());
    h.client.show_files();
    h.event(EventKind::Files(demo::files("")));
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.txt");
    std::fs::write(&file, "x").unwrap();
    let folder = dir.path().join("Ordner");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("b.txt"), "y").unwrap();
    h.client.upload(vec![file, folder]);
    let entries = h.client.files().entries().to_vec();
    h.client.download(&entries[..3]);
    let actions = file_actions(&h);
    let uploads = actions
        .iter()
        .filter(|a| matches!(a, Action::Upload { .. }))
        .count();
    let downloads: Vec<_> = actions
        .iter()
        .filter_map(|a| match a {
            Action::Download { transfer, .. } => Some(transfer.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(uploads, 1);
    let tree = actions.iter().find_map(|a| match a {
        Action::UploadTree { folders, files, .. } => Some((folders.len(), files.len())),
        _ => None,
    });
    assert_eq!(tree, Some((1, 1)), "der Ordner mit seiner Datei");
    assert_eq!(downloads.len(), 1, "nur die Datei, keine Ordner");
    downloads[0].set_state(crate::files::TransferState::Failed("voll".into()));
    h.client.pump();
    assert!(
        h.client
            .notices
            .iter()
            .any(|n| n.body.starts_with("Herunterladen von Lichkönig"))
    );
    while let Some(shown) = h.client.transfers().shown().map(|t| t.id) {
        h.client.cancel_transfer(shown);
    }
    assert!(h.client.transfers().is_empty());
}

#[test]
fn images_from_the_file_area_open_when_loaded() {
    let mut h = Harness::new(true, Store::memory());
    h.client.show_files();
    h.event(EventKind::Files(demo::files("")));
    let picture = h.client.files().entries()[3].clone();
    h.client.open_file(&picture);
    let Some(Action::Download {
        transfer, target, ..
    }) = file_actions(&h).pop()
    else {
        panic!("kein Download");
    };
    assert!(h.client.take_opened().is_empty());
    transfer.set_state(crate::files::TransferState::Done);
    h.client.pump();
    assert_eq!(h.client.take_opened(), [target]);
}

#[test]
fn the_sound_frame_ignores_changes_too_small_to_see() {
    let h = Harness::new(true, Store::memory());
    let quiet = h.client.sound_frame();
    assert_eq!(quiet, SoundFrame::default());
    h.voice.level.set(0.301);
    let a = h.client.sound_frame();
    h.voice.level.set(0.304);
    assert_eq!(h.client.sound_frame(), a, "unter einer Stufe");
    h.voice.level.set(0.6);
    assert_ne!(h.client.sound_frame(), a, "Stufe und Senden");
}

#[test]
fn per_user_volume_and_local_mute_persist_in_settings() {
    let mut h = Harness::new(true, Store::memory());
    let snap = h.client.snapshot();
    let jaina = snap.clients.iter().find(|c| c.name == "Jaina").unwrap();

    assert!((h.client.person_volume(jaina) - 1.0).abs() < f32::EPSILON);
    assert!(!h.client.is_client_muted_locally(jaina));

    h.client.preview_person_volume(jaina.id, 1.5);
    h.client.set_person_volume(jaina.id, 1.5);
    assert!((h.client.person_volume(jaina) - 1.5).abs() < 0.01);

    h.client.toggle_person_mute(jaina.id);
    assert!(h.client.is_client_muted_locally(jaina));
    // Lautstaerke bleibt beim Stummschalten erhalten.
    assert!((h.client.person_volume(jaina) - 1.5).abs() < 0.01);

    h.client.toggle_person_mute(jaina.id);
    assert!(!h.client.is_client_muted_locally(jaina));

    // 100 % raeumt den Eintrag wieder auf.
    h.client.set_person_volume(jaina.id, 1.0);
    assert!(h.client.settings().voice_volumes.is_empty());
}

#[test]
fn radio_streams_live_in_cinema_with_listen_and_volumes() {
    let mut h = Harness::new(true, Store::memory());
    let radio = h
        .client
        .video_streams()
        .into_iter()
        .find(|s| s.source == StreamSource::Radio)
        .expect("Demo-Radio von Jaina");
    assert!(!h.client.is_listening_radio(radio.id));

    // Oeffnen in der Kino-Buehne startet Reinhoeren automatisch.
    h.client.play_stream(radio.id);
    assert_eq!(h.client.active_radio(), Some(radio.id));
    assert!(h.client.is_listening_radio(radio.id));

    // Einzellautstaerke und Gesamtlautstaerke lassen sich regeln.
    h.client
        .set_radio_source_volume(radio.id, &radio.owner_key, 0.5, true);
    h.client.set_radio_master_volume(0.8, true);
    assert!((h.client.radio_source_volume(&radio.owner_key) - 0.5).abs() < 0.01);
    assert!((h.client.radio_master_volume() - 0.8).abs() < 0.01);

    // Buehne verlassen laesst das Reinhoeren weiterlaufen.
    h.client.stop_watching();
    assert_eq!(h.client.active_radio(), None);
    assert!(h.client.is_listening_radio(radio.id));

    // Erst Toggle beendet das Reinhoeren.
    h.client.toggle_radio_listen(radio.id);
    assert!(!h.client.is_listening_radio(radio.id));
}

#[test]
fn approvals_events_and_decisions_flow_through_client() {
    let mut h = Harness::new(true, Store::memory());
    assert_eq!(h.client.pending_approvals(), 0);

    h.event(EventKind::ApprovalsChanged { pending: 2 });
    assert_eq!(h.client.pending_approvals(), 2);

    h.client.load_approvals();
    assert!(h.client.approvals_loading());
    assert!(h.link.actions.borrow().contains(&Action::LoadApprovals));

    h.event(EventKind::Approvals(vec![echo_protocol::ApprovalDto {
        fingerprint: "SHA256:gast".into(),
        name: "Gast".into(),
        requested: 1_760_000_000_000,
        state: echo_protocol::ApprovalState::Pending,
    }]));
    assert!(!h.client.approvals_loading());
    assert_eq!(h.client.pending_approvals(), 1);
    assert_eq!(h.client.approvals().unwrap().len(), 1);

    h.client.decide_approval("SHA256:gast", true);
    assert!(h.link.actions.borrow().contains(&Action::DecideApproval {
        fingerprint: "SHA256:gast".into(),
        allow: true,
    }));
}

#[test]
fn profiles_load_refresh_and_save() {
    let mut h = Harness::new(true, Store::memory());
    let who = "SHA256:demo-jaina";
    let profile = || crate::demo::profile(who).map(Box::new);
    let loads = |h: &Harness| {
        h.actions()
            .iter()
            .filter(|a| matches!(a, Action::LoadProfile(w) if w == who))
            .count()
    };
    // Ohne offene Karte interessiert eine Aenderung nur das Bild.
    h.event(EventKind::ProfileChanged {
        fingerprint: who.into(),
        avatar: None,
    });
    assert_eq!(loads(&h), 0);

    h.client.open_profile(who);
    h.client.open_profile(who);
    assert_eq!(loads(&h), 1);
    h.event(EventKind::Profile {
        fingerprint: who.into(),
        profile: profile(),
    });
    assert!(h.client.profiles().is_known(who));
    h.event(EventKind::ProfileChanged {
        fingerprint: who.into(),
        avatar: None,
    });
    assert_eq!(loads(&h), 2);

    h.client
        .save_profile(None, "Hallo".into(), echo_core::AvatarChange::Keep);
    assert!(h.client.profiles().is_saving());
    h.event(EventKind::ProfileSaved(Err(
        echo_core::TransferError::NotConnected,
    )));
    assert!(matches!(h.client.take_profile_saved(), Some(Err(_))));
    h.client
        .clear_profile(who.into(), echo_protocol::ProfilePart::Bio);
    assert!(matches!(
        h.actions().last(),
        Some(Action::ClearProfile { .. })
    ));
}

#[test]
fn the_server_picture_is_remembered_for_the_start_page() {
    let (_dir, db) = database();
    let mut h = Harness::new(true, Store::new(Arc::clone(&db)));
    h.client.connect(&demo::favorites()[0]);
    h.event(EventKind::ServerPicture(Some(demo::crest())));
    assert!(h.client.has_server_picture());
    let address = echo_storage::address_key(&demo::favorites()[0].address);
    let known = db.server_pictures().unwrap();
    assert_eq!(known, [(address, demo::crest().id)]);

    let change = echo_core::AvatarChange::Remove;
    h.client.save_server_picture(change.clone());
    assert!(matches!(
        h.actions().last(),
        Some(Action::SaveServerPicture(c)) if *c == change
    ));
    h.event(EventKind::ServerPictureSaved(Err(
        echo_core::TransferError::NotConnected,
    )));
    assert!(matches!(h.client.take_server_picture_saved(), Some(Err(_))));
    h.event(EventKind::ServerPicture(None));
    assert!(!h.client.has_server_picture());
    assert!(db.server_pictures().unwrap().is_empty());
}

/// "Nachricht" auf der Profilkarte geht auch bei jemandem, der weg ist.
#[test]
fn a_person_who_left_can_be_opened_and_has_a_card() {
    crate::locale::german_for_tests();
    let mut client = Client::demo(
        Box::new(crate::demo::DemoLink::connected()),
        Box::new(crate::voice::Silent),
    );
    client.pump();
    let gone = crate::demo::key("Kaelthas");
    client.message_person(&gone, "Kaelthas");
    assert_eq!(
        client.chat().active_kind(),
        &ConversationKind::Private(gone.clone())
    );
    client.open_profile(&gone);
    client.pump();
    let card = client.card_info(&gone, "");
    assert_eq!(card.name, "Kaelthas");
    assert!(card.client.is_none() && card.place.is_none() && !card.loading);
    // Schreiben geht erst wieder, wenn die Person da ist; das sagt der Chat.
    client.send("Hallo?".into());
    let last = client.chat().visible().last().map(|(_, l)| l.text.clone());
    assert_eq!(last, Some(t!("client.partner_offline").into_owned()));
}
