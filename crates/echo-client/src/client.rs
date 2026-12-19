//! Der Client ohne Oberflaeche (wie `ClientApp.cs` ohne Zeichnen): leert
//! die Ereignisse der Verbindung ([`Link`]), haelt Einstellungen, Favoriten
//! und Chat und setzt um, was der Nutzer will. Was die Oberflaeche zeigen
//! soll, aber nicht selbst haelt, liefert er als Daten: Meldungen
//! ([`Notice`]) und Rueckfragen ([`Prompt`]). So laesst sich alles ohne
//! Fenster pruefen; die GPUI-Ansichten in `ui` lesen nur und rufen Methoden.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use echo_core::{
    ChannelDraft, ChatArchive, ChatImage, ChatImageLoader, ChatImageState, ChatLine, ChatScope,
    Command, ConnectOptions, ConnectionState, CustomEmoji, EventKind, Failure, ServerSnapshot,
    SystemKind, custom_name,
};
use echo_protocol::{CinemaCommand, CinemaStateDto, Role, StreamKind};
use echo_storage::{ClientDatabase, Favorite};
use rust_i18n::t;
use time::UtcOffset;

use crate::channels::{Zone, placement};
use crate::chat::{ChatModel, ConversationKind};
use crate::cinema::{Cinema, NoCinema, VideoQuality};
use crate::dock::{BarInfo, Edge, MuteLevel, Person};
use crate::files::{FilesModel, Transfers};
use crate::link::{Action, ChatTarget, Link};
use crate::screen::{DecodedPicture, NoScreen, Screen, ScreenChoice};
use crate::settings::Settings;
use crate::timeline::TimelineModel;
use crate::tree::{avatar_key, occupancy};
use crate::voice::{AudioDevice, ChannelCues, Cue, Direction, Voice};

/// Wie lange Meldungen stehen (wie im C#-Client).
const ERROR_NOTICE: Duration = Duration::from_secs(6);
const POKE_NOTICE: Duration = Duration::from_secs(8);
const LEAVE_NOTICE: Duration = Duration::from_secs(4);
const INFO_NOTICE: Duration = Duration::from_secs(4);
/// Darunter gilt das Mikrofon als still; die Anzeige muss nicht nachlaufen.
const SILENT_LEVEL: f32 = 0.001;
/// So fein zeigt die Pegelleiste; feinere Schwankungen zeichnen nicht neu.
const LEVEL_STEPS: f32 = 20.0;

/// Was Pegel und Sprechringe gerade zeigen. Gleich heisst: nichts neu
/// zeichnen.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SoundFrame {
    level: u8,
    transmitting: bool,
    talking: Vec<u16>,
}
/// Grenzen fuer den Anteil der Seitenleiste am Fenster.
pub const MIN_TREE_SHARE: f64 = 0.1;
pub const MAX_TREE_SHARE: f64 = 0.7;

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

/// Wie dringend eine Meldung ist; bestimmt Farbe und Symbol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Intent {
    Info,
    Success,
    Warning,
    Error,
}

/// Eine Meldung am Rand des Fensters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub intent: Intent,
    pub title: String,
    pub body: String,
    /// `None`: bleibt, bis der Nutzer sie schliesst.
    pub duration: Option<Duration>,
}

impl Notice {
    fn timed(intent: Intent, title: &str, body: &str, duration: Duration) -> Self {
        Self {
            intent,
            title: title.to_owned(),
            body: body.to_owned(),
            duration: Some(duration),
        }
    }
}

/// Ein Server zeigt einen anderen Schluessel als beim letzten Mal (echo-2).
#[derive(Debug, Clone, PartialEq)]
pub struct HostKeyPrompt {
    pub host: String,
    pub known: String,
    pub offered: String,
    pub options: ConnectOptions,
}

/// Eine Rueckfrage, die die Oberflaeche als Dialog zeigt.
#[derive(Debug, Clone, PartialEq)]
pub enum Prompt {
    HostKey(Box<HostKeyPrompt>),
    /// Der Kanal will ein Passwort.
    ChannelPassword {
        channel: u64,
        name: String,
    },
}

/// Was der Kopf der Seitenleiste zeigt.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerInfo {
    pub state: ConnectionState,
    pub name: String,
    pub online: usize,
    pub round_trip: Option<Duration>,
}

impl ServerInfo {
    /// Die Zeile unter dem Namen des Servers.
    #[must_use]
    pub fn status(&self) -> String {
        match self.state {
            ConnectionState::Connecting => t!("client.connecting").into_owned(),
            ConnectionState::Connected => match self.round_trip {
                Some(rtt) => {
                    let ms = rtt.as_millis().max(1);
                    t!("client.status_ping", online = self.online, ms = ms).into_owned()
                }
                None => t!("client.status_online", online = self.online).into_owned(),
            },
            ConnectionState::Disconnected => t!("client.disconnected").into_owned(),
        }
    }
}

/// Ob man da ist; "abwesend" geht nur verbunden.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presence {
    Offline,
    Online,
    Away,
}

/// Wer man selbst ist, fuer die Eigenleiste und die Aktionsknoepfe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Me {
    /// Woran die Farbe des Kreises haengt.
    pub key: String,
    pub name: String,
    pub mic_muted: bool,
    pub speaker_muted: bool,
    pub presence: Presence,
}

/// Woher das Bild eines Streams kommt (echo-172).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamSource {
    /// Eine Filmdatei, die alle im Kanal gemeinsam steuern.
    Movie,
    /// Ein geteilter Bildschirm oder ein Fenster.
    Screen,
}

impl StreamSource {
    /// `None` fuer reinen Ton.
    fn of(kind: StreamKind) -> Option<Self> {
        match kind {
            StreamKind::Kino => Some(Self::Movie),
            StreamKind::Screen => Some(Self::Screen),
            StreamKind::Radio => None,
        }
    }
}

/// Ein laufender Stream mit Bild im eigenen Kanal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoStream {
    pub id: u16,
    pub owner: String,
    pub title: String,
    pub source: StreamSource,
    pub own: bool,
}

/// Der Client mit allem, was er zwischen zwei Bildern behaelt.
pub struct Client {
    link: Box<dyn Link>,
    voice: Box<dyn Voice>,
    screen: Box<dyn Screen>,
    cinema: Box<dyn Cinema>,
    channel_cues: ChannelCues,
    store: Store,
    settings: Settings,
    favorites: Vec<Favorite>,
    chat: ChatModel,
    offset: UtcOffset,
    away: bool,
    was_connected: bool,
    notices: Vec<Notice>,
    prompts: Vec<Prompt>,
    /// Holt Chatbilder in den Cache; ohne ihn (in Tests) bleiben sie
    /// Platzhalter.
    images: Option<ChatImageLoader>,
    files: FilesModel,
    /// Chatbilder unterwegs; ihre Fehler stehen schon im Chat.
    image_sends: Transfers,
    emojis: Vec<CustomEmoji>,
    timeline: TimelineModel,
    emoji_revision: u64,
    files_shown: bool,
    transfers: Transfers,
    /// Downloads, die danach im Bildbetrachter aufgehen sollen.
    to_view: Vec<(u64, PathBuf)>,
    /// Fertig zum Oeffnen; die UI holt sie ab.
    opened: Vec<PathBuf>,
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Client")
            .field("state", &self.link.state())
            .finish_non_exhaustive()
    }
}

impl Client {
    #[must_use]
    pub fn new(
        link: Box<dyn Link>,
        voice: Box<dyn Voice>,
        store: Store,
        offset: UtcOffset,
    ) -> Self {
        let mut client = Self {
            link,
            voice,
            screen: Box::new(NoScreen::default()),
            cinema: Box::new(NoCinema::default()),
            channel_cues: ChannelCues::default(),
            store,
            settings: Settings::default(),
            favorites: Vec::new(),
            chat: ChatModel::default(),
            offset,
            away: false,
            was_connected: false,
            notices: Vec::new(),
            prompts: Vec::new(),
            images: None,
            files: FilesModel::default(),
            image_sends: Transfers::default(),
            emojis: Vec::new(),
            timeline: TimelineModel::default(),
            emoji_revision: 0,
            files_shown: false,
            transfers: Transfers::default(),
            to_view: Vec::new(),
            opened: Vec::new(),
        };
        client.load_store();
        client.voice.apply(&client.settings);
        client
    }

    /// Mit Bildschirm teilen und zuschauen; ohne gibt es beides nicht.
    #[must_use]
    pub fn with_screen(mut self, screen: Box<dyn Screen>) -> Self {
        self.screen = screen;
        self
    }

    /// Mit gemeinsamem Kino (Host und Zuschauer).
    #[must_use]
    pub fn with_cinema(mut self, cinema: Box<dyn Cinema>) -> Self {
        self.cinema = cinema;
        self
    }

    /// Fuer `--shot`: diese Posts statt der ueblichen Demo-Posts.
    #[must_use]
    pub fn with_posts(mut self, posts: Vec<echo_core::timeline::Post>) -> Self {
        self.timeline.clear();
        self.timeline.received(0, posts, false);
        self
    }

    #[must_use]
    pub fn with_images(mut self, images: ChatImageLoader) -> Self {
        self.images = Some(images);
        self
    }

    /// Die fertig geladenen Bilder des offenen Gespraechs, fuer `--shot`.
    #[must_use]
    pub fn ready_images(&self) -> Vec<PathBuf> {
        self.chat
            .visible()
            .filter_map(|(_, l)| l.image.as_ref().map(|i| self.image_state(&l.archive, i)))
            .filter_map(|s| match s {
                ChatImageState::Ready(p) => Some(p),
                _ => None,
            })
            .collect()
    }

    /// Wie es um ein Chatbild steht; stoesst das Laden an.
    #[must_use]
    pub fn image_state(&self, archive: &ChatArchive, image: &ChatImage) -> ChatImageState {
        self.images.as_ref().map_or_else(
            || ChatImageState::Failed(echo_core::ImageFailure::Unavailable),
            |l| l.request(archive, image),
        )
    }

    /// Fuer `--shot`: Favoriten und Name aus den Demodaten.
    #[must_use]
    pub fn demo(link: Box<dyn Link>, voice: Box<dyn Voice>) -> Self {
        let mut client = Self::new(link, voice, Store::memory(), UtcOffset::UTC);
        client.favorites = crate::demo::favorites();
        client.emojis = crate::demo::emojis();
        client.timeline.received(0, crate::demo::posts(), false);
        client.settings.nickname = "Thrall".into();
        // Eine Aufnahme ist ein einzelnes Bild: sie zeigt den fertigen
        // Zustand, nicht den Spinner der Mindestladezeit.
        client.settings.min_loading_ms = 0;
        client
    }

    // --- Lesen ----------------------------------------------------------------------

    #[must_use]
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    #[must_use]
    pub fn favorites(&self) -> &[Favorite] {
        &self.favorites
    }

    #[must_use]
    pub fn chat(&self) -> &ChatModel {
        &self.chat
    }

    #[must_use]
    pub fn offset(&self) -> UtcOffset {
        self.offset
    }

    #[must_use]
    pub fn snapshot(&self) -> Arc<ServerSnapshot> {
        self.link.snapshot()
    }

    #[must_use]
    pub fn state(&self) -> ConnectionState {
        self.link.state()
    }

    #[must_use]
    pub fn connected(&self) -> bool {
        self.link.state() == ConnectionState::Connected
    }

    #[must_use]
    pub fn voice(&self) -> &dyn Voice {
        self.voice.as_ref()
    }

    #[must_use]
    pub fn devices(&self, direction: Direction) -> Vec<AudioDevice> {
        self.voice.devices(direction)
    }

    // --- Bildschirm -------------------------------------------------------------------

    /// Bildschirme und Fenster zum Teilen.
    #[must_use]
    pub fn screen_sources(&self) -> Vec<ScreenChoice> {
        self.screen.sources()
    }

    pub fn share_screen(&mut self, choice: &ScreenChoice) {
        if self.connected() {
            self.cinema.watch(None);
            self.screen.watch(None);
            self.screen.share(&choice.source, choice.audio_target);
            self.screen.set_preview_own(self.screen.sharing());
        }
    }

    pub fn stop_sharing(&mut self) {
        self.screen.stop_sharing();
    }

    #[must_use]
    pub fn sharing(&self) -> bool {
        self.screen.sharing()
    }

    /// Ob gerade die lokale Vorschau des eigenen geteilten Bildschirms laeuft.
    #[must_use]
    pub fn previewing_own_screen(&self) -> bool {
        self.screen.sharing() && self.screen.previewing_own()
    }

    pub fn set_preview_own_screen(&mut self, on: bool) {
        self.screen.set_preview_own(on);
    }

    // --- Streams im Kanal -------------------------------------------------------------

    /// Alle Filme und geteilten Bildschirme im eigenen Kanal.
    #[must_use]
    pub fn video_streams(&self) -> Vec<VideoStream> {
        let snapshot = self.link.snapshot();
        let Some(channel) = snapshot.own_channel().map(|c| c.id) else {
            return Vec::new();
        };
        let own = snapshot.own_client_id;
        snapshot
            .streams
            .iter()
            .filter_map(|s| {
                let source = StreamSource::of(s.kind)?;
                let owner = snapshot.client(s.owner).filter(|o| o.channel == channel)?;
                Some(VideoStream {
                    id: s.id,
                    owner: owner.name.clone(),
                    title: s.title.clone(),
                    source,
                    own: s.owner == own,
                })
            })
            .collect()
    }

    /// Bringt einen Stream auf die Buehne; es laeuft immer nur einer. Eigene
    /// Streams zeigen ihre lokale Vorschau (Film oder eigener Bildschirm).
    pub fn play_stream(&mut self, id: u16) {
        let Some(stream) = self.video_streams().into_iter().find(|s| s.id == id) else {
            return;
        };
        // Erst abmelden, dann anmelden: nie zwei Streams zugleich laden.
        match stream.source {
            StreamSource::Movie if stream.own => self.stop_watching(),
            StreamSource::Screen if stream.own => {
                self.cinema.watch(None);
                self.screen.watch(None);
                self.screen.set_preview_own(true);
            }
            StreamSource::Movie => {
                self.screen.set_preview_own(false);
                self.screen.watch(None);
                self.cinema.watch(Some(id));
            }
            StreamSource::Screen => {
                self.screen.set_preview_own(false);
                self.cinema.watch(None);
                self.screen.watch(Some(id));
            }
        }
    }

    pub fn stop_watching(&mut self) {
        self.screen.set_preview_own(false);
        self.screen.watch(None);
        self.cinema.watch(None);
    }

    /// Welchem fremden Stream man gerade zuschaut.
    #[must_use]
    pub fn watched_stream(&self) -> Option<u16> {
        self.screen.watching().or_else(|| self.cinema.watching())
    }

    /// Das Bild auf der Buehne: der fremde Stream, die Vorschau des eigenen
    /// Bildschirms oder die Vorschau des eigenen Films.
    #[must_use]
    pub fn stage_picture(&self) -> Option<Arc<DecodedPicture>> {
        if self.screen.watching().is_some() || self.previewing_own_screen() {
            self.screen.picture()
        } else {
            self.cinema.picture()
        }
    }

    /// Endet der Stream oder verlaesst man den Kanal, endet das Zuschauen.
    fn forget_vanished_screen(&mut self, snapshot: &ServerSnapshot) {
        let Some(watched) = self.screen.watching() else {
            return;
        };
        let channel = snapshot.own_channel().map(|c| c.id);
        let still_there = snapshot.streams.iter().any(|s| {
            s.id == watched
                && snapshot
                    .client(s.owner)
                    .is_some_and(|o| Some(o.channel) == channel)
        });
        if !still_there {
            self.screen.watch(None);
        }
    }

    // --- Gemeinsames Kino -----------------------------------------------------------

    /// Oeffnet eine lokale MKV/MP4-Datei fuer das gemeinsame Kino im Kanal.
    pub fn open_cinema(&mut self, path: &Path) {
        if self.connected() {
            self.screen.set_preview_own(false);
            self.cinema.open_file(path);
        }
    }

    pub fn stop_cinema(&mut self) {
        self.cinema.stop_hosting();
    }

    #[must_use]
    pub fn hosting_cinema(&self) -> bool {
        self.cinema.hosting()
    }

    /// Zustand des Films auf der Buehne; `None`, wenn dort ein Bildschirm
    /// laeuft, denn der laesst sich nicht steuern.
    #[must_use]
    pub fn cinema_state(&self) -> Option<CinemaStateDto> {
        if self.screen.watching().is_some() || self.previewing_own_screen() {
            return None;
        }
        self.cinema.state()
    }

    /// Zustand irgendeines Films im Kanal, fuer die Uebersicht.
    #[must_use]
    pub fn cinema_state_of(&self, stream: u16) -> Option<CinemaStateDto> {
        self.cinema.state_of(stream)
    }

    /// WatchTogether-Aktion (Play, Pause, Seek, Tonspur) fuer alle im Kanal.
    pub fn cinema_control(&mut self, command: CinemaCommand) {
        let snapshot = self.link.snapshot();
        let actor = self.me(&snapshot).name;
        self.cinema.send_control(&actor, command);
    }

    #[must_use]
    pub fn cinema_quality(&self) -> VideoQuality {
        self.cinema.quality()
    }

    pub fn set_cinema_quality(&mut self, quality: VideoQuality) {
        self.cinema.set_quality(quality);
    }

    #[must_use]
    pub fn screen_quality(&self) -> VideoQuality {
        self.screen.quality()
    }

    pub fn set_screen_quality(&mut self, quality: VideoQuality) {
        self.screen.set_quality(quality);
    }

    #[must_use]
    pub fn screen_fps(&self) -> u32 {
        self.screen.fps()
    }

    pub fn set_screen_fps(&mut self, fps: u32) {
        self.screen.set_fps(fps);
    }

    #[must_use]
    pub fn screen_share_audio(&self) -> bool {
        self.screen.share_audio()
    }

    pub fn set_screen_share_audio(&mut self, on: bool) {
        self.screen.set_share_audio(on);
    }

    #[must_use]
    pub fn cinema_volume(&self) -> f32 {
        self.cinema.volume()
    }

    pub fn set_cinema_volume(&mut self, volume: f32) {
        self.cinema.set_volume(volume);
        self.screen
            .set_playback_volume(self.cinema.volume(), self.cinema.muted());
    }

    #[must_use]
    pub fn cinema_muted(&self) -> bool {
        self.cinema.muted()
    }

    pub fn set_cinema_muted(&mut self, muted: bool) {
        self.cinema.set_muted(muted);
        self.screen
            .set_playback_volume(self.cinema.volume(), self.cinema.muted());
    }

    fn forget_vanished_cinema(&mut self, snapshot: &ServerSnapshot) {
        let channel = snapshot.own_channel().map(|c| c.id);
        let exists_in_channel = |id: u16| {
            snapshot.streams.iter().any(|s| {
                s.id == id
                    && s.kind == StreamKind::Kino
                    && snapshot
                        .client(s.owner)
                        .is_some_and(|o| Some(o.channel) == channel)
            })
        };
        if self
            .cinema
            .watching()
            .is_some_and(|id| !exists_in_channel(id))
        {
            self.cinema.watch(None);
        }
        // Alle laufenden, nicht nur die im Kanal: beim Wechsel kann der
        // Zustand vor dem neuen Serverbaum da sein.
        let alive: Vec<u16> = snapshot
            .streams
            .iter()
            .filter(|s| s.kind == StreamKind::Kino)
            .map(|s| s.id)
            .collect();
        self.cinema.retain_states(&alive);
    }

    /// Spricht jemand oder ist das Mikrofon laut? Dann laufen Pegel und
    /// Sprechringe ohne Ereignis weiter, und die Oberflaeche zeichnet nach.
    #[must_use]
    pub fn sound_running(&self) -> bool {
        self.voice.input_level() > SILENT_LEVEL
            || self.voice.transmitting()
            || self.voice.anyone_talking()
    }

    /// Der sichtbare Stand von Pegel und Sprechringen.
    #[must_use]
    pub fn sound_frame(&self) -> SoundFrame {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // 0 bis 20.
        let level = (self.voice.input_level().clamp(0.0, 1.0) * LEVEL_STEPS).round() as u8;
        let talking = if self.voice.anyone_talking() {
            self.link
                .snapshot()
                .clients
                .iter()
                .filter(|c| self.voice.talking(c.id))
                .map(|c| c.id)
                .collect()
        } else {
            Vec::new()
        };
        SoundFrame {
            level,
            transmitting: self.voice.transmitting(),
            talking,
        }
    }

    /// Spricht `client` gerade? Bei einem selbst zaehlt das Senden.
    #[must_use]
    pub fn talking(&self, client: u16, snapshot: &ServerSnapshot) -> bool {
        if snapshot.me().is_some_and(|me| me.id == client) {
            self.voice.transmitting()
        } else {
            self.voice.talking(client)
        }
    }

    #[must_use]
    pub fn server_info(&self, snapshot: &ServerSnapshot) -> ServerInfo {
        ServerInfo {
            state: self.link.state(),
            name: snapshot.server_name.clone(),
            online: snapshot.clients.len(),
            round_trip: self.link.round_trip(),
        }
    }

    /// Aktueller Mikrofonpegel (0..1) und ob gerade gesendet wird, fuer den
    /// Schwellen-Pegel in den Einstellungen.
    #[must_use]
    pub fn voice_level(&self) -> (f32, bool) {
        (self.voice.input_level(), self.voice.transmitting())
    }

    #[must_use]
    pub fn me(&self, snapshot: &ServerSnapshot) -> Me {
        let me = snapshot.me();
        let name = me.map_or_else(|| self.settings.nickname.clone(), |c| c.name.clone());
        let key = me
            .map(avatar_key)
            .map_or_else(|| name.clone(), str::to_owned);
        Me {
            key,
            name,
            mic_muted: self.settings.mic_muted,
            speaker_muted: self.settings.speaker_muted,
            presence: match (self.connected(), self.away) {
                (false, _) => Presence::Offline,
                (true, false) => Presence::Online,
                (true, true) => Presence::Away,
            },
        }
    }

    /// Die Meldungen seit dem letzten Aufruf.
    pub fn take_notices(&mut self) -> Vec<Notice> {
        std::mem::take(&mut self.notices)
    }

    /// Die Rueckfragen seit dem letzten Aufruf.
    pub fn take_prompts(&mut self) -> Vec<Prompt> {
        std::mem::take(&mut self.prompts)
    }

    // --- Ereignisse -----------------------------------------------------------------

    /// Leert Ton und Verbindung und passt Chat und Toene an den Baum an.
    pub fn pump(&mut self) {
        while let Some(error) = self.voice.poll() {
            self.error(&t!("client.title_sound"), &error);
        }
        while let Some(error) = self.screen.poll() {
            self.error(&t!("client.title_screen"), &error);
        }
        while let Some(error) = self.cinema.poll() {
            self.error(&t!("client.title_cinema"), &error);
        }
        while let Some(event) = self.link.next_event() {
            self.handle(event);
        }
        // Eine geparkte Dateiliste wird frei, sobald ihre Mindestzeit um
        // ist; `transferring` haelt den Takt der UI so lange am Laufen.
        self.files.release(Instant::now());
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
        let snapshot = self.link.snapshot();
        self.chat
            .set_current_channel(snapshot.own_channel().map_or(0, |c| c.id));
        self.forget_vanished_screen(&snapshot);
        self.forget_vanished_cinema(&snapshot);
        self.tick_files();
        let _ = self.image_sends.sweep();
        if let Some(cue) = self.channel_cues.update(&snapshot)
            && self.settings.sounds.join_leave
        {
            self.voice.play(cue);
        }
    }

    /// Was nach dem Verbinden am Inhalt dazukommt: aeltere Nachrichten,
    /// Reaktionen, Emojis und der Dateibereich.
    fn content_changed(&mut self, event: EventKind) {
        match event {
            EventKind::Files(listing) => self.files.received(listing, Instant::now()),
            EventKind::FilesChanged { channel } => self.files_changed(channel),
            EventKind::Posts {
                before,
                posts,
                more,
            } => self.timeline.received(before, posts, more),
            EventKind::PostChanged(post) => self.timeline.changed(post),
            EventKind::PostDeleted(id) => self.timeline.deleted(id),
            EventKind::OlderHistory { archive, lines } => self.chat.add_older(archive, lines),
            EventKind::Reactions {
                archive,
                seq,
                reactions,
            } => {
                self.chat.set_reactions(&archive, seq, reactions);
            }
            EventKind::Emojis(emojis) => {
                self.emojis = emojis;
                self.emoji_revision += 1;
            }
            _ => {}
        }
    }

    fn disconnected(&mut self, reason: &str, was_error: bool) {
        self.voice.reset();
        self.screen.stop_sharing();
        self.screen.watch(None);
        self.cinema.stop_hosting();
        self.cinema.clear_remote();
        let kind = if was_error {
            SystemKind::Error
        } else {
            SystemKind::Leave
        };
        self.chat.system(kind, reason);
        self.notices.push(if was_error {
            Notice {
                duration: None,
                ..Notice::timed(
                    Intent::Error,
                    &t!("client.title_left"),
                    reason,
                    ERROR_NOTICE,
                )
            }
        } else {
            Notice::timed(Intent::Info, &t!("client.title_left"), reason, LEAVE_NOTICE)
        });
    }

    fn handle(&mut self, event: EventKind) {
        match event {
            EventKind::Connected { server_name } => {
                self.voice.reset();
                self.screen.stop_sharing();
                self.screen.watch(None);
                self.cinema.stop_hosting();
                self.cinema.clear_remote();
                self.chat.clear();
                self.files.clear();
                self.timeline.clear();
                self.chat.load(self.link.history());
                self.chat
                    .system(SystemKind::Info, &t!("client.connected_to", server = server_name));
                self.notices.push(Notice::timed(
                    Intent::Success,
                    &t!("client.title_connected"),
                    &server_name,
                    INFO_NOTICE,
                ));
                self.away = false;
            }
            EventKind::Disconnected { reason, was_error } => {
                self.disconnected(&crate::texts::disconnect_reason(&reason), was_error);
            }
            EventKind::HostKeyChanged {
                host,
                known,
                offered,
                options,
            } => {
                self.prompts.push(Prompt::HostKey(Box::new(HostKeyPrompt {
                    host,
                    known,
                    offered,
                    options: *options,
                })));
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
                let text = t!("client.moved", invoker = invoker, to = to).into_owned();
                self.chat.system(SystemKind::Info, &text);
            }
            EventKind::KeyframeRequested {
                stream_id,
                kind: StreamKind::Screen,
            } => self.screen.keyframe_requested(stream_id),
            EventKind::KeyframeRequested {
                stream_id,
                kind: StreamKind::Kino,
            } => self.cinema.keyframe_requested(stream_id),
            EventKind::CinemaState(state) => self.cinema.apply_remote_state(state),
            EventKind::CinemaControl {
                stream_id,
                by_name,
                command,
            } => self.cinema.apply_control(stream_id, by_name, command),
            later @ (EventKind::OlderHistory { .. }
            | EventKind::Reactions { .. }
            | EventKind::Emojis(_)
            | EventKind::Posts { .. }
            | EventKind::PostChanged(_)
            | EventKind::PostDeleted(_)
            | EventKind::Files(_)
            | EventKind::FilesChanged { .. }) => self.content_changed(later),
            EventKind::ClientMoved { .. }
            | EventKind::ClientJoined { .. }
            | EventKind::ClientLeft { .. }
                        | EventKind::BoardsChanged { .. }
            | EventKind::BoardOpened { .. }
            | EventKind::BoardEdited { .. }
            | EventKind::BoardPresence { .. }
            | EventKind::BoardPointer { .. }
            // Kino teilt dieser Client nicht.
            | EventKind::KeyframeRequested { .. } => {}
            EventKind::Poke { from, text, .. } => {
                let line = ChatLine {
                    from: from.clone(),
                    ..ChatLine::system(SystemKind::Poke, &poke_text(&text))
                };
                self.chat.add(line);
                self.notices.push(Notice::timed(
                    Intent::Warning,
                    &t!("client.poked_by", from = from),
                    &text,
                    POKE_NOTICE,
                ));
            }
            EventKind::Error(failure) => self.server_error(&failure),
            EventKind::Info(notice) => {
                self.chat
                    .system(SystemKind::Info, &crate::texts::notice(&notice));
            }
        }
    }

    fn chat_line(&mut self, line: ChatLine) {
        let private_elsewhere = line.archive.scope == ChatScope::Private
            && !line.own
            && *self.chat.active_kind() != ConversationKind::Private(line.archive.peer.clone());
        let (from, text) = (line.from.clone(), line.text.clone());
        let theirs = !line.own && line.kind.is_none();
        let added = self.chat.add(line);
        if added && theirs && self.settings.sounds.chat {
            self.voice.play(Cue::Message);
        }
        if added && private_elsewhere {
            self.notices.push(Notice::timed(
                Intent::Info,
                &t!("client.message_from", from = from),
                &text,
                ERROR_NOTICE,
            ));
        }
    }

    /// Ein Fehler der Session: in den Chat und als Meldung; scheiterte der
    /// Dateibereich, steht der Grund auch dort.
    fn server_error(&mut self, failure: &Failure) {
        if let Failure::Command {
            command: Command::Files,
            error,
        } = failure
        {
            self.files
                .failed(&crate::texts::request_error(error), Instant::now());
        }
        let message = crate::texts::failure(failure);
        self.chat.system(SystemKind::Error, &message);
        self.error(&t!("client.title_error"), &message);
    }

    pub(crate) fn error(&mut self, title: &str, body: &str) {
        self.notices
            .push(Notice::timed(Intent::Error, title, body, ERROR_NOTICE));
    }

    // --- Speichern ------------------------------------------------------------------

    fn load_store(&mut self) {
        let Some(db) = self.store.db.clone() else {
            return;
        };
        match Settings::load(&db) {
            Ok(s) => self.settings = s,
            Err(e) => self.error(&t!("client.title_settings"), &e.to_string()),
        }
        match db.favorites() {
            Ok(f) => self.favorites = f,
            Err(e) => self.error(&t!("client.title_favorites"), &e.to_string()),
        }
    }

    fn save_settings(&mut self) {
        let Some(db) = &self.store.db else {
            return;
        };
        if let Err(e) = self.settings.save(db) {
            self.error(&t!("client.title_settings"), &e.to_string());
        }
    }

    // --- Was der Nutzer will --------------------------------------------------------

    /// Adresse und Name, mit denen der Dialog "Verbinden" aufgeht.
    #[must_use]
    pub fn connect_defaults(&self) -> (String, String) {
        let nickname = if self.settings.nickname.is_empty() {
            std::env::var("USERNAME")
                .or_else(|_| std::env::var("USER"))
                .unwrap_or_default()
        } else {
            self.settings.nickname.clone()
        };
        (self.settings.last_address.clone(), nickname)
    }

    pub fn connect(&mut self, target: &Favorite) {
        self.settings.last_address.clone_from(&target.address);
        self.settings.nickname.clone_from(&target.nickname);
        self.save_settings();
        let options = ConnectOptions {
            server_password: target.server_password.clone(),
            ..ConnectOptions::new(&target.address, &target.nickname)
        };
        self.link.perform(Action::Connect(options));
    }

    pub fn disconnect(&mut self) {
        self.link.perform(Action::Disconnect);
    }

    pub fn trust_host_key(&mut self, prompt: HostKeyPrompt) {
        let HostKeyPrompt {
            host,
            offered,
            options,
            ..
        } = prompt;
        self.link.perform(Action::TrustHostKey {
            host,
            offered,
            options,
        });
    }

    pub fn save_favorite(&mut self, favorite: Favorite) {
        if let Some(db) = &self.store.db
            && let Err(e) = db.save_favorite(&favorite)
        {
            self.error(&t!("client.title_favorites"), &e.to_string());
            return;
        }
        self.favorites.retain(|f| f.address != favorite.address);
        let name = favorite.name.clone();
        self.favorites.push(favorite);
        self.notices.push(Notice::timed(
            Intent::Success,
            &t!("client.favorite_saved"),
            &name,
            INFO_NOTICE,
        ));
    }

    pub fn remove_favorite(&mut self, address: &str) {
        if let Some(db) = &self.store.db
            && let Err(e) = db.remove_favorite(address)
        {
            self.error(&t!("client.title_favorites"), &e.to_string());
            return;
        }
        self.favorites.retain(|f| f.address != address);
    }

    /// Betritt `channel`; mit Passwort fragt die Oberflaeche erst nach.
    pub fn join(&mut self, channel: u64) {
        let snapshot = self.link.snapshot();
        let Some(info) = snapshot.channel(channel) else {
            return;
        };
        if info.is_spacer() || snapshot.own_channel().is_some_and(|c| c.id == channel) {
            return;
        }
        if info.has_password {
            self.prompts.push(Prompt::ChannelPassword {
                channel,
                name: info.display_name().to_owned(),
            });
        } else {
            self.link.perform(Action::JoinChannel {
                channel,
                password: None,
            });
        }
    }

    pub fn join_with_password(&mut self, channel: u64, password: String) {
        if self.link.snapshot().channel(channel).is_some() {
            self.link.perform(Action::JoinChannel {
                channel,
                password: Some(password),
            });
        }
    }

    /// Legt einen Kanal an. Leerraum aussen faellt weg, ein leeres
    /// Thema oder Passwort heisst keins.
    pub fn create_channel(&mut self, draft: ChannelDraft) {
        let Some(name) = channel_name(&draft.name) else {
            self.error(
                &t!("client.title_create_channel"),
                &t!("client.missing_name"),
            );
            return;
        };
        self.link.perform(Action::CreateChannel(ChannelDraft {
            name,
            topic: draft.topic.as_deref().and_then(optional_text),
            password: draft.password.filter(|p| !p.is_empty()),
            max_clients: draft.max_clients.max(UNLIMITED),
            ..draft
        }));
    }

    /// Aendert einen Kanal.
    pub fn edit_channel(&mut self, edit: ChannelEdit) {
        if self.link.snapshot().channel(edit.channel).is_none() {
            return;
        }
        let Some(name) = channel_name(&edit.name) else {
            self.error(&t!("client.title_edit_channel"), &t!("client.missing_name"));
            return;
        };
        self.link.perform(Action::EditChannel {
            channel: edit.channel,
            name,
            topic: optional_text(&edit.topic),
            password: edit.password,
            needed_talk_power: edit.needed_talk_power.max(0),
            max_clients: edit.max_clients.max(UNLIMITED),
            is_deep: edit.is_deep,
        });
    }

    pub fn delete_channel(&mut self, channel: u64) {
        if self.link.snapshot().channel(channel).is_some() {
            self.link.perform(Action::DeleteChannel { channel });
        }
    }

    /// Ein gezogener Kanal faellt an `zone` von `target`.
    pub fn drop_channel(&mut self, dragged: u64, target: u64, zone: Zone) {
        let place = placement(&self.link.snapshot(), dragged, target, zone);
        self.move_channel(dragged, place);
    }

    fn move_channel(&mut self, channel: u64, place: Option<(u64, u64)>) {
        if let Some((parent, after)) = place {
            self.link.perform(Action::MoveChannel {
                channel,
                parent,
                after,
            });
        }
    }

    // --- Personen und Rechte (echo-277) --------------------------------------

    pub fn poke(&mut self, client: u16, text: &str) {
        self.link.perform(Action::Poke {
            client,
            text: text.trim().to_owned(),
        });
    }

    /// Holt `client` in den eigenen Kanal.
    pub fn fetch(&mut self, client: u16) {
        if let Some(channel) = self.link.snapshot().own_channel().map(|c| c.id) {
            self.link.perform(Action::MoveClient { client, channel });
        }
    }

    pub fn kick(&mut self, client: u16, from_server: bool, reason: &str) {
        self.link.perform(Action::Kick {
            client,
            from_server,
            reason: reason.trim().to_owned(),
        });
    }

    pub fn ban(&mut self, client: u16, reason: &str, duration_seconds: u32) {
        self.link.perform(Action::Ban {
            client,
            reason: reason.trim().to_owned(),
            duration_seconds,
        });
    }

    /// Rollen haengen am Fingerabdruck, nicht an der Verbindung.
    pub fn set_role(&mut self, client: u16, role: Role) {
        let snapshot = self.link.snapshot();
        if let Some(c) = snapshot.client(client) {
            self.link.perform(Action::SetRole {
                fingerprint: c.fingerprint.clone(),
                role,
            });
        }
    }

    /// Oeffnet das private Gespraech mit `client`.
    pub fn open_private(&mut self, client: u16) {
        let snapshot = self.link.snapshot();
        if let Some(c) = snapshot.client(client) {
            self.chat.open_private(&c.fingerprint, &c.name);
        }
    }

    pub fn activate_conversation(&mut self, index: usize) {
        self.chat.activate(index);
    }

    /// Schliesst ein privates Gespraech.
    pub fn close_conversation(&mut self, index: usize) {
        self.chat.close(index);
    }

    /// Was in der leeren Eingabe steht.
    #[must_use]
    pub fn chat_placeholder(&self) -> String {
        let conversation = &self.chat.conversations()[self.chat.active()];
        crate::chat::placeholder(conversation, self.connected(), self.image_sends.len())
    }

    /// Holt die Seite vor der aeltesten Nachricht des offenen Gespraechs.
    pub fn load_older(&mut self) {
        if !self.connected() {
            return;
        }
        if let Some((archive, before)) = self.chat.want_older() {
            self.link.perform(Action::LoadOlder { archive, before });
        }
    }

    // --- Timeline (echo-285) ---------------------------------------------------

    #[must_use]
    pub fn timeline(&self) -> &TimelineModel {
        &self.timeline
    }

    /// Holt die naechste Seite, wenn eine faellig ist: beim ersten Zeigen
    /// die neuesten, unten angekommen die aelteren.
    pub fn load_posts(&mut self) {
        if !self.connected() {
            return;
        }
        if let Some(before) = self.timeline.want_page() {
            self.link.perform(Action::LoadPosts { before });
        }
    }

    /// Ein neuer Post; Bilder gehen danach hoch und erscheinen am Post.
    /// `channel` ist der Kanal als Tag (echo-295), 0 ohne.
    pub fn create_post(&mut self, text: String, channel: u64, images: Vec<PathBuf>) {
        if text.trim().is_empty() && images.is_empty() {
            return;
        }
        let images = self.image_transfers(images);
        self.link.perform(Action::CreatePost {
            text,
            channel,
            images,
        });
    }

    /// Ein Kommentar, auch nur mit Bildern (echo-293).
    pub fn comment_post(&mut self, post: i64, text: String, images: Vec<PathBuf>) {
        if text.trim().is_empty() && images.is_empty() {
            return;
        }
        let images = self.image_transfers(images);
        self.link
            .perform(Action::CommentPost { post, text, images });
    }

    /// Je Bild ein sichtbarer Upload in der Liste der Uebertragungen.
    fn image_transfers(&mut self, images: Vec<PathBuf>) -> Vec<(PathBuf, crate::files::Transfer)> {
        images
            .into_iter()
            .map(|path| {
                let name = path
                    .file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                let transfer = self.image_sends.add(crate::files::Direction::Up, &name);
                (path, transfer)
            })
            .collect()
    }

    pub fn delete_post(&mut self, post: i64) {
        self.link.perform(Action::DeletePost(post));
    }

    pub fn delete_comment(&mut self, comment: i64) {
        self.link.perform(Action::DeleteComment(comment));
    }

    /// Reaktion auf einen Post (`comment` 0) oder einen Kommentar.
    pub fn react_post(&mut self, post: i64, comment: i64, emoji: String, on: bool) {
        self.link.perform(Action::ReactPost {
            post,
            comment,
            emoji,
            on,
        });
    }

    /// Die eigenen Emojis des Servers (echo-284).
    #[must_use]
    pub fn emojis(&self) -> &[CustomEmoji] {
        &self.emojis
    }

    /// Steigt mit jeder neuen Emoji-Liste.
    #[must_use]
    pub fn emoji_revision(&self) -> u64 {
        self.emoji_revision
    }

    /// Das Bild zu `:name:`; stoesst das Laden an. `None` fuer Unicode und
    /// unbekannte Namen.
    #[must_use]
    pub fn emoji_image(&self, emoji: &str) -> Option<ChatImageState> {
        let name = custom_name(emoji)?;
        let found = self.emojis.iter().find(|e| e.name == name)?;
        Some(self.image_state(&ChatArchive::server(), &found.image))
    }

    /// Legt Bilder als eigene Emojis an; der Name kommt aus dem Dateinamen
    /// (`party-parrot.gif` wird `:party_parrot:`).
    pub fn upload_emojis(&mut self, paths: Vec<PathBuf>) {
        for path in paths {
            let stem = path
                .file_stem()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
            let Some(name) = echo_protocol::Wire::emoji_name_from(&stem) else {
                self.error(
                    &t!("client.title_emojis"),
                    &t!("client.bad_emoji_name", stem = stem),
                );
                continue;
            };
            let transfer = self.image_sends.add(crate::files::Direction::Up, &name);
            self.link.perform(Action::UploadEmoji {
                name,
                path,
                transfer,
            });
        }
    }

    pub fn delete_emoji(&mut self, name: &str) {
        self.link.perform(Action::DeleteEmoji(name.to_owned()));
    }

    /// Setzt oder nimmt ein Emoji unter einer Nachricht (echo-283).
    pub fn react(&mut self, archive: ChatArchive, seq: i64, emoji: String, on: bool) {
        if self.connected() && seq > 0 {
            self.link.perform(Action::React {
                archive,
                seq,
                emoji,
                on,
            });
        }
    }

    /// Schickt `text` ins offene Gespraech.
    pub fn send(&mut self, text: String) {
        if let Some(target) = self.chat_target() {
            self.link.perform(Action::SendChat { target, text });
        }
    }

    /// Schickt Bilder ins offene Gespraech, eins nach dem anderen.
    pub fn send_images(&mut self, paths: Vec<PathBuf>) {
        let Some(target) = self.chat_target() else {
            return;
        };
        for path in paths {
            let name = path
                .file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
            let transfer = self.image_sends.add(crate::files::Direction::Up, &name);
            self.link.perform(Action::SendImage {
                target: target.clone(),
                path,
                transfer,
            });
        }
    }

    /// Wohin das offene Gespraech geht; privat nur, solange das Gegenueber
    /// online ist.
    fn chat_target(&mut self) -> Option<ChatTarget> {
        match self.chat.active_kind() {
            ConversationKind::Channel => Some(ChatTarget::Channel),
            ConversationKind::Private(peer) => {
                let snapshot = self.link.snapshot();
                let found = snapshot.clients.iter().find(|c| &c.fingerprint == peer);
                if found.is_none() {
                    self.chat
                        .system(SystemKind::Info, &t!("client.partner_offline"));
                }
                found.map(|c| ChatTarget::Client(c.id))
            }
        }
    }

    pub fn toggle_mic(&mut self) {
        self.settings.mic_muted = !self.settings.mic_muted;
        self.save_settings();
        self.voice.apply(&self.settings);
        if self.connected() {
            self.link
                .perform(Action::SetInputMuted(self.settings.mic_muted));
        }
    }

    pub fn toggle_speaker(&mut self) {
        self.settings.speaker_muted = !self.settings.speaker_muted;
        self.save_settings();
        self.voice.apply(&self.settings);
        if self.connected() {
            self.link
                .perform(Action::SetOutputMuted(self.settings.speaker_muted));
        }
    }

    pub fn toggle_away(&mut self) {
        if self.connected() {
            self.away = !self.away;
            self.link.perform(Action::SetAway {
                away: self.away,
                message: String::new(),
            });
        }
    }

    /// Die Stufe des Stummschalters der Leiste.
    #[must_use]
    pub fn mute_level(&self) -> MuteLevel {
        MuteLevel::of(
            self.settings.mic_muted,
            self.settings.speaker_muted,
            self.away,
        )
    }

    /// Der Stummschalter der Leiste: eine Stufe weiter. Abwesend geht nur
    /// verbunden; ohne Verbindung springt er von Mikro und Ton auf aus.
    pub fn cycle_mute(&mut self) {
        let mut next = self.mute_level().next();
        if next == MuteLevel::All && !self.connected() {
            next = MuteLevel::None;
        }
        let (mic, speaker, away) = next.flags();
        if mic != self.settings.mic_muted {
            self.toggle_mic();
        }
        if speaker != self.settings.speaker_muted {
            self.toggle_speaker();
        }
        if away != self.away {
            self.toggle_away();
        }
    }

    /// Was die Leiste am Bildschirmrand zeigt: der eigene Kanal und wer
    /// darin ist.
    #[must_use]
    pub fn bar_info(&self, snapshot: &ServerSnapshot) -> BarInfo {
        let mute = self.mute_level();
        let Some(channel) = snapshot
            .me()
            .and_then(|me| snapshot.channel(me.channel))
            .filter(|_| self.connected())
        else {
            return BarInfo::offline(mute);
        };
        // Dieselbe Reihenfolge wie im Baum.
        let people: Vec<Person> = echo_core::clients_in(&snapshot.clients, channel.id)
            .into_iter()
            .map(|c| Person {
                key: avatar_key(c).to_owned(),
                name: c.name.clone(),
                talking: self.talking(c.id, snapshot),
                muted: c.input_muted,
            })
            .collect();
        BarInfo {
            channel: channel.name.clone(),
            occupancy: occupancy(channel, people.len()),
            people,
            mute,
        }
    }

    /// Andocken an, aus oder woanders hin; gespeichert sofort.
    pub fn set_dock(&mut self, docked: bool, display: Option<String>, edge: Edge) {
        if self.settings.docked != docked
            || self.settings.dock_display != display
            || self.settings.dock_edge != edge
        {
            self.settings.docked = docked;
            self.settings.dock_display = display;
            self.settings.dock_edge = edge;
            self.save_settings();
        }
    }

    /// Die Seitenleiste wurde gezogen; gespeichert wird der Anteil.
    pub fn set_tree_share(&mut self, share: f64) {
        let share = share.clamp(MIN_TREE_SHARE, MAX_TREE_SHARE);
        if (self.settings.tree_share - share).abs() > f64::EPSILON {
            self.settings.tree_share = share;
            self.save_settings();
        }
    }

    /// Der Einstellungsdialog wirkt sofort: was im Entwurf steht, gilt fuer
    /// Ton und Aussehen; gespeichert wird erst mit [`Self::apply_settings`].
    pub fn preview_settings(&mut self, settings: &Settings) {
        if *settings != self.settings {
            self.settings = settings.clone();
            self.voice.apply(&self.settings);
        }
    }

    pub fn apply_settings(&mut self, settings: &Settings) {
        self.preview_settings(settings);
        self.save_settings();
    }
}

/// Wie das Anstupsen im Chat steht: "stupst dich an: „Text“".
fn poke_text(text: &str) -> String {
    if text.is_empty() {
        t!("client.poke").into_owned()
    } else {
        t!("client.poke_text", text = text).into_owned()
    }
}

mod file_area;

#[cfg(test)]
#[path = "client_tests.rs"]
mod tests;

/// Was der Kanaldialog beim Bearbeiten abschickt. `password` `None`
/// laesst das Passwort, `Some("")` entfernt es; `max_clients` -1 ist
/// unbegrenzt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelEdit {
    pub channel: u64,
    pub name: String,
    pub topic: String,
    pub password: Option<String>,
    pub needed_talk_power: i32,
    pub max_clients: i32,
    pub is_deep: bool,
}

/// Kein Limit fuer Plaetze im Kanal.
pub const UNLIMITED: i32 = -1;

/// Der Name ohne Leerraum aussen; `None`, wenn nichts bleibt.
fn channel_name(name: &str) -> Option<String> {
    optional_text(name)
}

/// Text ohne Leerraum aussen; `None`, wenn nichts bleibt.
fn optional_text(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}
