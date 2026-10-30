//! Die Oberflaeche des Clients ohne Fenster (wie `ClientApp.cs`): links die
//! Seitenleiste mit Server, Baum und einem selbst, rechts die Begruessung
//! oder Kanal und Chat, darueber Dialoge, Menue und Meldungen. Je Frame
//! leert sie die Ereignisse der Verbindung ([`Link`]), zeichnet aus dem
//! Schnappschuss und schickt, was der Nutzer will, als [`Action`] zurueck.
//! Den Rahmen (winit, GPU) besitzt `host`, `--shot` zeichnet ohne ihn.

mod chat;
mod chat_view;
mod chrome;
mod dialogs;
mod main_area;
mod server_tree;
mod settings_dialog;
mod sidebar;

use std::sync::Arc;
use std::time::Duration;

use echo_core::{ChatLine, ConnectOptions, ConnectionState, EventKind, ServerSnapshot, SystemKind};
use echo_storage::{ClientDatabase, Favorite};
use echo_ui::Ui;
use echo_ui::input::FrameOutput;
use echo_ui::layout::{split_bottom, split_left, split_top};
use echo_ui::tokens::{self as tok, Theme};
use echo_ui::widgets::{
    Intent, MenuItem, MenuState, SplitterState, Tab, Toast, ToastStack, menu, splitter, tab_strip,
    tooltip,
};
use kurbo::{Rect, Size};
use time::UtcOffset;

use self::chat::{ChatModel, ConversationKind};
use self::chat_view::ChatView;
use self::dialogs::{ChannelPassword, ConnectForm, Decision, HostKeyPrompt, PasswordAnswer};
use self::server_tree::TreeState;
use self::settings_dialog::{Meter, SettingsAnswer, SettingsDialog};
use self::sidebar::{Me, Presence, SELF_BAR_H, SelfAction, ServerInfo};
use crate::link::{Action, ChatTarget, Link};
use crate::settings::Settings;
use crate::voice::{ChannelCues, Cue, Direction, Voice};

/// Schmaler wird die Seitenleiste nicht: darunter passen Kopf und
/// Eigenleiste nicht mehr.
const MIN_SIDEBAR: f64 = 240.0;
const MIN_TREE_SHARE: f64 = 0.1;
const MAX_TREE_SHARE: f64 = 0.7;
const TAB_STRIP_H: f64 = 44.0;
/// Wie lange Meldungen stehen (wie im C#-Client).
const ERROR_TOAST: Duration = Duration::from_secs(6);
const POKE_TOAST: Duration = Duration::from_secs(8);
const LEAVE_TOAST: Duration = Duration::from_secs(4);
/// So oft laufen Pegel und Sprechringe nach, solange Ton da ist.
const METER_REFRESH: f64 = 0.05;
/// Darunter gilt das Mikrofon als still; die Anzeige braucht keinen Frame.
const SILENT_LEVEL: f32 = 0.001;

/// Was gerade ueber allem liegt; immer hoechstens ein Dialog.
#[derive(Debug, Default)]
enum Overlay {
    #[default]
    None,
    Connect(Box<ConnectForm>),
    HostKey(Box<HostKeyPrompt>),
    Password(Box<ChannelPassword>),
    Settings(Box<SettingsDialog>),
}

/// Was der Client zwischen Starts behaelt: Einstellungen und Favoriten.
/// Ohne Datei (`--shot`) bleibt alles im Speicher.
#[derive(Debug, Default)]
pub struct Store {
    db: Option<Arc<ClientDatabase>>,
}

impl Store {
    #[must_use]
    pub fn new(db: Arc<ClientDatabase>) -> Self {
        Self { db: Some(db) }
    }

    /// Nichts wird gespeichert.
    #[must_use]
    pub fn memory() -> Self {
        Self::default()
    }
}

/// Der Teiler zwischen Seitenleiste und rechtem Bereich.
#[derive(Debug, Default)]
struct Divider {
    state: Option<SplitterState>,
    /// Gezogen und noch nicht gespeichert; gespeichert wird beim Loslassen.
    unsaved: bool,
}

/// Wie der Client gerade aussieht, fuer `--shot` und Tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scene {
    /// So, wie die Verbindung gerade ist.
    Live,
    /// Der Dialog "Mit Server verbinden" ist offen.
    Connect,
    /// Ein Server zeigt einen anderen Schluessel (echo-2).
    HostKey,
    /// Die Einstellungen sind offen.
    Settings,
}

/// Die Oberflaeche mit allem, was sie ueber Frames behaelt.
pub struct ClientApp {
    pub ui: Ui,
    link: Box<dyn Link>,
    voice: Box<dyn Voice>,
    channel_cues: ChannelCues,
    store: Store,
    settings: Settings,
    favorites: Vec<Favorite>,
    chat: ChatModel,
    chat_view: ChatView,
    tree: TreeState,
    toasts: ToastStack,
    overlay: Overlay,
    menu: Option<MenuState>,
    split: Divider,
    offset: UtcOffset,
    away: bool,
    was_connected: bool,
    /// Ob das System dunkel will; gilt, wenn die Einstellung "Wie Windows" ist.
    system_dark: bool,
}

impl std::fmt::Debug for ClientApp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClientApp")
            .field("state", &self.link.state())
            .finish_non_exhaustive()
    }
}

impl ClientApp {
    #[must_use]
    pub fn new(
        link: Box<dyn Link>,
        voice: Box<dyn Voice>,
        store: Store,
        system_dark: bool,
        offset: UtcOffset,
    ) -> Self {
        let ui = Ui::new();
        let mut app = Self {
            ui,
            link,
            voice,
            channel_cues: ChannelCues::default(),
            store,
            settings: Settings::default(),
            favorites: Vec::new(),
            chat: ChatModel::default(),
            chat_view: ChatView::default(),
            tree: TreeState::default(),
            toasts: ToastStack::new(),
            overlay: Overlay::None,
            menu: None,
            split: Divider::default(),
            offset,
            away: false,
            was_connected: false,
            system_dark,
        };
        app.load_store();
        app.voice.apply(&app.settings);
        app
    }

    /// Fuer `--shot`: Favoriten und Name aus den Demodaten, die gewuenschte
    /// Szene offen.
    #[must_use]
    pub fn demo(link: Box<dyn Link>, voice: Box<dyn Voice>, dark: bool, scene: Scene) -> Self {
        let mut app = Self::new(link, voice, Store::memory(), dark, UtcOffset::UTC);
        app.favorites = crate::demo::favorites();
        app.settings.nickname = "Thrall".into();
        match scene {
            Scene::Live => {}
            Scene::Connect => app.open_connect(),
            Scene::Settings => app.open_settings(),
            Scene::HostKey => {
                app.overlay = Overlay::HostKey(Box::new(HostKeyPrompt {
                    host: "voice.azeroth.example:9988".into(),
                    known: "SHA256:4c1f9a…d27e".into(),
                    offered: "SHA256:b80e33…91fa".into(),
                    options: ConnectOptions::new("voice.azeroth.example", "Thrall"),
                }));
            }
        }
        app
    }

    /// Das System hat auf hell oder dunkel gewechselt (der Host meldet es).
    pub fn set_system_dark(&mut self, dark: bool) {
        self.system_dark = dark;
    }

    fn load_store(&mut self) {
        let Some(db) = self.store.db.clone() else {
            return;
        };
        match Settings::load(&db) {
            Ok(s) => self.settings = s,
            Err(e) => self.error_toast("Einstellungen", &e.to_string()),
        }
        match db.favorites() {
            Ok(f) => self.favorites = f,
            Err(e) => self.error_toast("Favoriten", &e.to_string()),
        }
    }

    fn save_settings(&mut self) {
        let Some(db) = &self.store.db else {
            return;
        };
        if let Err(e) = self.settings.save(db) {
            self.error_toast("Einstellungen", &e.to_string());
        }
    }

    fn error_toast(&mut self, title: &str, body: &str) {
        let toast = timed(Toast::new(Intent::Error, title, body), ERROR_TOAST);
        self.toasts.push(toast);
    }

    fn connected(&self) -> bool {
        self.link.state() == ConnectionState::Connected
    }

    /// Ein Frame der logischen Groesse `size` zur Zeit `now`; die Eingabe
    /// steht schon in `self.ui.input`.
    pub fn frame(&mut self, size: Size, now: Duration) -> FrameOutput {
        self.drain_events();
        let snapshot = self.link.snapshot();
        self.chat
            .set_current_channel(snapshot.own_channel().map_or(0, |c| c.id));
        if let Some(cue) = self.channel_cues.update(&snapshot)
            && self.settings.sounds.join_leave
        {
            self.voice.play(cue);
        }
        // Folgt der Einstellung sofort, auch dem Entwurf im Dialog.
        self.ui.theme = Theme::pick(self.settings.appearance.is_dark(self.system_dark));
        self.ui.begin_frame(size, now);
        self.keep_meters_running();
        let full = self.ui.bounds();
        self.columns(full, &snapshot);
        self.overlays(&snapshot);
        self.toasts.show(&mut self.ui);
        tooltip::draw(&mut self.ui);
        self.ui.end_frame()
    }

    /// Pegel und Sprechringe aendern sich ohne Ereignis; solange Ton da
    /// ist, zeichnet die Oberflaeche in kurzem Takt nach.
    fn keep_meters_running(&mut self) {
        let sound = self.voice.input_level() > SILENT_LEVEL
            || self.voice.transmitting()
            || self.voice.anyone_talking();
        if sound {
            let at = self.ui.now() + METER_REFRESH;
            self.ui.wake_at(at);
        }
    }

    // --- Ereignisse ------------------------------------------------------------------

    fn drain_events(&mut self) {
        while let Some(error) = self.voice.poll() {
            self.error_toast("Ton", &error);
        }
        while let Some(event) = self.link.next_event() {
            self.ui.request_frame();
            self.handle(event);
        }
        let connected = self.connected();
        if connected && !self.was_connected {
            // Stumm aus den Einstellungen dem Server melden.
            if self.settings.mic_muted {
                self.link.perform(Action::SetInputMuted(true));
            }
            if self.settings.speaker_muted {
                self.link.perform(Action::SetOutputMuted(true));
            }
        }
        self.was_connected = connected;
    }

    fn handle(&mut self, event: EventKind) {
        match event {
            EventKind::Connected { server_name } => {
                self.voice.reset();
                self.chat.clear();
                self.chat.load(self.link.history());
                self.chat
                    .system(SystemKind::Info, &format!("Verbunden mit {server_name}."));
                self.toasts
                    .push(Toast::new(Intent::Success, "Verbunden", &server_name));
                self.away = false;
            }
            EventKind::Disconnected { reason, was_error } => {
                self.voice.reset();
                let kind = if was_error {
                    SystemKind::Error
                } else {
                    SystemKind::Leave
                };
                self.chat.system(kind, &reason);
                let toast = if was_error {
                    Toast::new(Intent::Error, "Getrennt", &reason).sticky()
                } else {
                    timed(Toast::new(Intent::Info, "Getrennt", &reason), LEAVE_TOAST)
                };
                self.toasts.push(toast);
            }
            EventKind::HostKeyChanged {
                host,
                known,
                offered,
                options,
            } => {
                self.overlay = Overlay::HostKey(Box::new(HostKeyPrompt {
                    host,
                    known,
                    offered,
                    options: *options,
                }));
            }
            EventKind::Chat(line) => self.chat_line(line),
            EventKind::ClientMoved {
                to,
                invoker: Some(invoker),
                is_self: true,
                ..
            } => {
                // Kanalwechsel sieht man im Baum; im Chat steht nur, wenn
                // einen jemand verschoben hat (echo-24).
                let text = format!("{invoker} hat dich nach „{to}“ verschoben.");
                self.chat.system(SystemKind::Info, &text);
            }
            EventKind::OlderHistory { .. }
            | EventKind::ClientMoved { .. }
            | EventKind::ClientJoined { .. }
            | EventKind::ClientLeft { .. }
            | EventKind::ApprovalsChanged { .. }
            | EventKind::FilesChanged { .. }
            | EventKind::BoardsChanged { .. }
            | EventKind::BoardOpened { .. }
            | EventKind::BoardEdited { .. }
            | EventKind::BoardPresence { .. }
            | EventKind::BoardPointer { .. }
            | EventKind::KeyframeRequested { .. } => {}
            EventKind::Poke { from, text, .. } => {
                let line = ChatLine {
                    from: from.clone(),
                    ..ChatLine::system(SystemKind::Poke, &poke_text(&text))
                };
                self.chat.add(line);
                let toast = timed(
                    Toast::new(Intent::Warning, &format!("{from} stupst dich an"), &text),
                    POKE_TOAST,
                );
                self.toasts.push(toast);
            }
            EventKind::Error(message) => {
                self.chat.system(SystemKind::Error, &message);
                self.error_toast("Fehler", &message);
            }
            EventKind::Info(message) => self.chat.system(SystemKind::Info, &message),
        }
    }

    fn chat_line(&mut self, line: ChatLine) {
        let private_elsewhere = line.archive.scope == echo_core::ChatScope::Private
            && !line.own
            && *self.chat.active_kind() != ConversationKind::Private(line.archive.peer.clone());
        let (from, text) = (line.from.clone(), line.text.clone());
        let theirs = !line.own && line.kind.is_none();
        let added = self.chat.add(line);
        if added && theirs && self.settings.sounds.chat {
            self.voice.play(Cue::Message);
        }
        if added && private_elsewhere {
            let toast = timed(
                Toast::new(Intent::Info, &format!("Nachricht von {from}"), &text),
                ERROR_TOAST,
            );
            self.toasts.push(toast);
        }
    }

    // --- Layout ----------------------------------------------------------------------

    /// Seitenleiste | Teiler | rechter Bereich. Die Breite folgt dem
    /// gespeicherten Anteil, auch wenn das Fenster seine Groesse aendert;
    /// gespeichert wird beim Loslassen.
    fn columns(&mut self, full: Rect, snapshot: &ServerSnapshot) {
        let max = (full.width() * MAX_TREE_SHARE).max(MIN_SIDEBAR);
        let wanted = full.width() * self.settings.tree_share;
        let mut st = self
            .split
            .state
            .unwrap_or_else(|| SplitterState::new(wanted, MIN_SIDEBAR, max));
        if !self.split.unsaved {
            st.pos = wanted;
        }
        st.min = MIN_SIDEBAR;
        st.max = max;
        st.clamp();
        let (side, main) = split_left(full, st.pos);
        self.sidebar(side, snapshot);
        self.main_area(main, snapshot);
        if splitter(&mut self.ui, full.y0, full.y1, &mut st, "split") && full.width() > 0.0 {
            self.settings.tree_share =
                (st.pos / full.width()).clamp(MIN_TREE_SHARE, MAX_TREE_SHARE);
            self.split.unsaved = true;
        }
        self.split.state = Some(st);
        if self.split.unsaved && !self.ui.input.left_down {
            self.split.unsaved = false;
            self.save_settings();
        }
    }

    fn sidebar(&mut self, r: Rect, snapshot: &ServerSnapshot) {
        let t = self.ui.theme;
        self.ui.fill(r, t.neutral_bg3, 0.0);
        let (head, rest) = split_top(r, sidebar::HEADER_H);
        let (bar, tree) = split_bottom(rest, SELF_BAR_H);
        let info = ServerInfo {
            state: self.link.state(),
            name: snapshot.server_name.clone(),
            online: snapshot.clients.len(),
            round_trip: self.link.round_trip(),
        };
        // Bei offenem Menue gehoert Enter dem Menue, nicht dem noch
        // fokussierten Knopf "…"; ein Klick darauf schliesst es ohnehin.
        if let Some(at) = sidebar::server_header(&mut self.ui, head, &info)
            && self.menu.is_none()
        {
            self.menu = Some(MenuState::open_at(at));
        }
        let own = snapshot.me().map(|c| c.id);
        let voice = &self.voice;
        let talking = move |id: u16| {
            let speaks = if Some(id) == own {
                voice.transmitting()
            } else {
                voice.talking(id)
            };
            if speaks { 1.0 } else { 0.0 }
        };
        let inner = Rect::new(
            tree.x0 + tok::S,
            tree.y0 + tok::S,
            tree.x1 - tok::S,
            tree.y1,
        );
        let res = server_tree::show(&mut self.ui, inner, &mut self.tree, snapshot, &talking);
        if let Some(channel) = res.join {
            self.join(channel, snapshot);
        }
        if let Some(id) = res.open_chat
            && let Some(client) = snapshot.client(id)
        {
            self.chat.open_private(&client.fingerprint, &client.name);
        }
        let me = self.me(snapshot);
        let res = sidebar::self_bar(&mut self.ui, bar, &me);
        self.apply_self_bar(res);
    }

    fn me(&self, snapshot: &ServerSnapshot) -> Me {
        let me = snapshot.me();
        let name = me.map_or_else(|| self.settings.nickname.clone(), |c| c.name.clone());
        let key = me
            .map(server_tree::avatar_key)
            .map_or_else(|| name.clone(), str::to_owned);
        let connected = self.connected();
        Me {
            key,
            name,
            mode: self.settings.transmit_mode.label(),
            level: f64::from(self.voice.input_level()),
            transmitting: self.voice.transmitting(),
            mic_muted: self.settings.mic_muted,
            speaker_muted: self.settings.speaker_muted,
            presence: match (connected, self.away) {
                (false, _) => Presence::Offline,
                (true, false) => Presence::Online,
                (true, true) => Presence::Away,
            },
        }
    }

    fn apply_self_bar(&mut self, action: Option<SelfAction>) {
        let connected = self.connected();
        match action {
            None => {}
            Some(SelfAction::ToggleMic) => {
                self.settings.mic_muted = !self.settings.mic_muted;
                self.save_settings();
                self.voice.apply(&self.settings);
                if connected {
                    self.link
                        .perform(Action::SetInputMuted(self.settings.mic_muted));
                }
            }
            Some(SelfAction::ToggleSpeaker) => {
                self.settings.speaker_muted = !self.settings.speaker_muted;
                self.save_settings();
                self.voice.apply(&self.settings);
                if connected {
                    self.link
                        .perform(Action::SetOutputMuted(self.settings.speaker_muted));
                }
            }
            Some(SelfAction::ToggleAway) => {
                if connected {
                    self.away = !self.away;
                    self.link.perform(Action::SetAway {
                        away: self.away,
                        message: String::new(),
                    });
                }
            }
            Some(SelfAction::OpenSettings) => self.open_settings(),
        }
    }

    fn join(&mut self, channel: u64, snapshot: &ServerSnapshot) {
        let Some(info) = snapshot.channel(channel) else {
            return;
        };
        if info.is_spacer() || snapshot.own_channel().is_some_and(|c| c.id == channel) {
            return;
        }
        if info.has_password {
            self.overlay =
                Overlay::Password(Box::new(ChannelPassword::new(channel, info.display_name())));
        } else {
            self.link.perform(Action::JoinChannel {
                channel,
                password: None,
            });
        }
    }

    fn main_area(&mut self, r: Rect, snapshot: &ServerSnapshot) {
        if !self.connected() {
            let res = main_area::welcome(&mut self.ui, r, &self.favorites);
            if let Some(target) = res.connect {
                self.connect(&target);
            }
            if res.open_connect {
                self.open_connect();
            }
            return;
        }
        let (header, rest) = split_top(r, main_area::CHANNEL_HEADER_H);
        main_area::channel_header(&mut self.ui, header, snapshot);
        let (bar, content) = split_bottom(rest, SELF_BAR_H);
        let bar = self.feature_bar(bar);
        let body = Rect::new(
            content.x0 + tok::XXL,
            content.y0 + tok::S,
            content.x1 - tok::XXL,
            content.y1 - tok::M,
        );
        let (strip, chat) = split_top(body, TAB_STRIP_H);
        let tabs = [Tab {
            badge: self.chat.unread_elsewhere(),
            ..Tab::new("Chat")
        }];
        let _ = tab_strip(&mut self.ui, strip, &tabs, 0);
        let chat = Rect::new(chat.x0, chat.y0 + tok::M, chat.x1, chat.y1);
        let res = self
            .chat_view
            .show(&mut self.ui, chat, bar, &mut self.chat, true, self.offset);
        if let Some(text) = res.send {
            self.send(text, snapshot);
        }
    }

    /// Die Leiste unter dem Reiter, auf einer Linie mit der Eigenleiste
    /// (echo-127); liefert die Flaeche fuer ihren Inhalt.
    fn feature_bar(&mut self, r: Rect) -> Rect {
        let t = self.ui.theme;
        self.ui.fill(r, t.neutral_bg5, 0.0);
        self.ui
            .fill(Rect::new(r.x0, r.y0, r.x1, r.y0 + 1.0), t.stroke2, 0.0);
        Rect::new(r.x0 + tok::XXL, r.y0 + 1.0, r.x1 - tok::XXL, r.y1)
    }

    fn send(&mut self, text: String, snapshot: &ServerSnapshot) {
        let target = match self.chat.active_kind() {
            ConversationKind::Channel => ChatTarget::Channel,
            ConversationKind::Server => ChatTarget::Server,
            ConversationKind::Private(peer) => {
                let Some(c) = snapshot.clients.iter().find(|c| &c.fingerprint == peer) else {
                    self.chat.system(
                        SystemKind::Info,
                        "Der Gesprächspartner ist nicht mehr online.",
                    );
                    return;
                };
                ChatTarget::Client(c.id)
            }
        };
        self.link.perform(Action::SendChat { target, text });
    }

    // --- Verbinden -------------------------------------------------------------------

    fn open_connect(&mut self) {
        let nickname = if self.settings.nickname.is_empty() {
            std::env::var("USERNAME")
                .or_else(|_| std::env::var("USER"))
                .unwrap_or_default()
        } else {
            self.settings.nickname.clone()
        };
        self.overlay = Overlay::Connect(Box::new(ConnectForm::new(
            &self.settings.last_address,
            &nickname,
        )));
    }

    fn connect(&mut self, target: &Favorite) {
        self.settings.last_address.clone_from(&target.address);
        self.settings.nickname.clone_from(&target.nickname);
        self.save_settings();
        let options = ConnectOptions {
            server_password: target.server_password.clone(),
            ..ConnectOptions::new(&target.address, &target.nickname)
        };
        self.link.perform(Action::Connect(options));
    }

    fn save_favorite(&mut self, favorite: Favorite) {
        if let Some(db) = &self.store.db
            && let Err(e) = db.save_favorite(&favorite)
        {
            self.error_toast("Favoriten", &e.to_string());
            return;
        }
        self.favorites.retain(|f| f.address != favorite.address);
        let name = favorite.name.clone();
        self.favorites.push(favorite);
        self.toasts
            .push(Toast::new(Intent::Success, "Favorit gespeichert", &name));
    }

    fn remove_favorite(&mut self, address: &str) {
        if let Some(db) = &self.store.db
            && let Err(e) = db.remove_favorite(address)
        {
            self.error_toast("Favoriten", &e.to_string());
            return;
        }
        self.favorites.retain(|f| f.address != address);
    }

    // --- Einstellungen ----------------------------------------------------------------

    fn open_settings(&mut self) {
        let inputs = self.voice.devices(Direction::Capture);
        let outputs = self.voice.devices(Direction::Render);
        self.overlay = Overlay::Settings(Box::new(SettingsDialog::new(
            &self.settings,
            inputs,
            outputs,
        )));
    }

    /// Der Dialog wirkt sofort: was im Entwurf steht, gilt fuer Ton und
    /// Aussehen, gespeichert wird erst mit "Übernehmen".
    fn settings_dialog(&mut self, mut dialog: Box<SettingsDialog>) {
        let level = Meter {
            level: self.voice.input_level(),
            transmitting: self.voice.transmitting(),
        };
        match dialog.show(&mut self.ui, level) {
            SettingsAnswer::Open => {
                self.preview(&dialog.draft);
                self.overlay = Overlay::Settings(dialog);
            }
            SettingsAnswer::Cancel(original) => self.preview(&original),
            SettingsAnswer::Apply(settings) => {
                self.preview(&settings);
                self.save_settings();
            }
        }
    }

    fn preview(&mut self, settings: &Settings) {
        if *settings != self.settings {
            self.settings = settings.clone();
            self.voice.apply(&self.settings);
            self.ui.request_frame();
        }
    }

    // --- Ueber allem -----------------------------------------------------------------

    fn overlays(&mut self, snapshot: &ServerSnapshot) {
        self.server_menu();
        match std::mem::take(&mut self.overlay) {
            Overlay::None => {}
            Overlay::Connect(mut form) => {
                let res = form.show(&mut self.ui, &self.favorites);
                if let Some(f) = res.save {
                    self.save_favorite(f);
                }
                if let Some(address) = res.remove {
                    self.remove_favorite(&address);
                }
                if let Some(target) = res.connect {
                    self.connect(&target);
                } else if !res.close {
                    self.overlay = Overlay::Connect(form);
                }
            }
            Overlay::HostKey(prompt) => match prompt.show(&mut self.ui) {
                Decision::Open => self.overlay = Overlay::HostKey(prompt),
                Decision::Cancel => {}
                Decision::Accept => {
                    let HostKeyPrompt {
                        host,
                        offered,
                        options,
                        ..
                    } = *prompt;
                    self.link.perform(Action::TrustHostKey {
                        host,
                        offered,
                        options,
                    });
                }
            },
            Overlay::Settings(dialog) => self.settings_dialog(dialog),
            Overlay::Password(mut prompt) => match prompt.show(&mut self.ui) {
                PasswordAnswer::Open => self.overlay = Overlay::Password(prompt),
                PasswordAnswer::Cancel => {}
                PasswordAnswer::Join(password) => {
                    if snapshot.channel(prompt.channel).is_some() {
                        self.link.perform(Action::JoinChannel {
                            channel: prompt.channel,
                            password: Some(password),
                        });
                    }
                }
            },
        }
    }

    /// Das Menue "…" im Kopf der Seitenleiste.
    fn server_menu(&mut self) {
        let Some(mut st) = self.menu.take() else {
            return;
        };
        let connected = self.link.state() != ConnectionState::Disconnected;
        let items = [
            MenuItem::new("Verbinden …"),
            MenuItem::new("Einstellungen …"),
            MenuItem::Action {
                label: "Trennen",
                icon: None,
                shortcut: None,
                disabled: !connected,
                danger: false,
            },
        ];
        let res = menu::show(&mut self.ui, &mut st, &items, "servermenu");
        match res.chosen {
            Some(0) => self.open_connect(),
            Some(1) => self.open_settings(),
            Some(2) => self.link.perform(Action::Disconnect),
            _ => {}
        }
        if !res.closed && res.chosen.is_none() {
            self.menu = Some(st);
        }
    }
}

/// Eine Meldung, die nach `duration` von selbst geht.
fn timed(mut toast: Toast, duration: Duration) -> Toast {
    toast.duration = Some(duration);
    toast
}

/// Wie das Anstupsen im Chat steht: "stupst dich an: „Text“".
fn poke_text(text: &str) -> String {
    if text.is_empty() {
        "stupst dich an".to_owned()
    } else {
        format!("stupst dich an: „{text}“")
    }
}

#[cfg(test)]
mod tests;
