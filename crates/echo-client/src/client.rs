//! Der Client ohne Oberflaeche (wie `ClientApp.cs` ohne Zeichnen): leert
//! die Ereignisse der Verbindung ([`Link`]), haelt Einstellungen, Favoriten
//! und Chat und setzt um, was der Nutzer will. Was die Oberflaeche zeigen
//! soll, aber nicht selbst haelt, liefert er als Daten: Meldungen
//! ([`Notice`]) und Rueckfragen ([`Prompt`]). So laesst sich alles ohne
//! Fenster pruefen; die GPUI-Ansichten in `ui` lesen nur und rufen Methoden.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use echo_core::{
    ChannelDraft, ChatArchive, ChatImage, ChatImageLoader, ChatImageState, ChatLine, ChatScope,
    Command, ConnectOptions, ConnectionState, CustomEmoji, DisconnectReason, EventKind, Failure,
    ServerSnapshot, SystemKind, custom_name,
};
use echo_protocol::{ApprovalDto, ApprovalState, CinemaCommand, CinemaStateDto, Role, StreamKind};
use echo_storage::{ClientDatabase, Favorite};
use rust_i18n::t;
use time::UtcOffset;

use crate::channels::{Zone, placement};
use crate::chat::{ChatModel, ConversationKind};
use crate::chat_videos::is_video;
use crate::cinema::{Cinema, NoCinema, VideoQuality};
use crate::clip::{ClipPlayer, NoClips};
use crate::dock::{BarInfo, Edge, MuteLevel, Person};
use crate::files::{FilesModel, Transfers};
use crate::link::{Action, ChatTarget, Link};
use crate::link_quality::{Level, Report};
use crate::profiles::ProfilesModel;
use crate::radio::{NoRadio, Radio, RadioChoice};
use crate::screen::{NoScreen, RenderImage, Screen, ScreenChoice};
use crate::server_picture::ServerPictureModel;
use crate::settings::Settings;
use crate::timeline::TimelineModel;
use crate::tree::{avatar_key, occupancy};
use crate::update::{Offer, UpdateModel, UpdateState, Updater, Version};
use crate::upload_batch::{BatchProgress, UploadBatch, UploadTarget};
use crate::voice::{AudioDevice, ChannelCues, Cue, Direction, Voice};
use crate::vpn::{NoVpn, Vpn};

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
    /// Der Server ist neuer und lehnt die eigene Version ab (echo-358).
    Update(Version),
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
    /// Die Zeile unter dem Namen des Servers; den Ping zeigt der
    /// Punkt in der App-Leiste (echo-368). Getrennt ist sie leer, weil dann gar kein Server-Block
    /// zu sehen ist.
    #[must_use]
    pub fn status(&self) -> String {
        match self.state {
            ConnectionState::Connecting => t!("client.connecting").into_owned(),
            ConnectionState::Connected => {
                t!("client.status_online", online = self.online).into_owned()
            }
            ConnectionState::Disconnected => String::new(),
        }
    }

    /// Die letzte Laufzeit zum Server in ganzen Millisekunden, nur verbunden.
    #[must_use]
    pub fn ping_ms(&self) -> Option<u128> {
        (self.state == ConnectionState::Connected)
            .then_some(self.round_trip)
            .flatten()
            .map(|rtt| rtt.as_millis().max(1))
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
    /// Woran das Profilbild haengt: der Fingerabdruck.
    pub key: String,
    pub name: String,
    pub mic_muted: bool,
    pub speaker_muted: bool,
    pub presence: Presence,
}

/// Art eines Streams im gemeinsamen Kino-/Streams-Reiter (echo-172, echo-218).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamSource {
    /// Eine Filmdatei, die alle im Kanal gemeinsam steuern.
    Movie,
    /// Ein geteilter Bildschirm oder ein Fenster.
    Screen,
    /// Reiner System- oder Programmton (Radio).
    Radio,
}

impl StreamSource {
    fn of(kind: StreamKind) -> Self {
        match kind {
            StreamKind::Kino => Self::Movie,
            StreamKind::Screen => Self::Screen,
            StreamKind::Radio => Self::Radio,
        }
    }
}

/// Zustand der Freigabeliste (echo-39) fuer Moderatoren.
#[derive(Debug, Default)]
struct ApprovalsState {
    pending: u32,
    entries: Option<Vec<ApprovalDto>>,
    loading: bool,
}

impl ApprovalsState {
    fn clear(&mut self) {
        self.pending = 0;
        self.entries = None;
        self.loading = false;
    }

    fn set_entries(&mut self, entries: Vec<ApprovalDto>) {
        let pending = entries
            .iter()
            .filter(|e| e.state == ApprovalState::Pending)
            .count();
        self.pending = u32::try_from(pending).unwrap_or(u32::MAX);
        self.entries = Some(entries);
        self.loading = false;
    }
}

/// Ein laufender Stream im eigenen Kanal (Film, Bildschirm oder Radio/Systemton).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoStream {
    pub id: u16,
    pub owner: String,
    /// Schluessel des Besitzers (Fingerabdruck oder Name im Demo-Modus).
    pub owner_key: String,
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
    /// Spielt Videos aus Chat und Timeline (echo-386).
    clips: Box<dyn ClipPlayer>,
    radio: Box<dyn Radio>,
    vpn: Box<dyn Vpn>,
    /// Fremde Radio-Streams, bei denen man gerade reinhoert (echo-133).
    listening_radios: BTreeSet<u16>,
    /// Welcher Radio-Stream aktuell in der Kino-Buehne geoeffnet ist.
    active_radio: Option<u16>,
    channel_cues: ChannelCues,
    store: Store,
    settings: Settings,
    favorites: Vec<Favorite>,
    chat: ChatModel,
    offset: UtcOffset,
    away: bool,
    was_connected: bool,
    /// Stufe des Pings beim letzten Nachsehen (echo-367).
    link_level: Option<Level>,
    notices: Vec<Notice>,
    prompts: Vec<Prompt>,
    /// Holt Chatbilder in den Cache; ohne ihn (in Tests) bleiben sie
    /// Platzhalter.
    images: Option<ChatImageLoader>,
    files: FilesModel,
    /// Chatbilder unterwegs; ihre Fehler stehen schon im Chat.
    image_sends: Transfers,
    /// Die Bilder je Nachricht oder Post, bis alle durch sind (echo-346).
    upload_batches: Vec<crate::upload_batch::UploadBatch>,
    emojis: Vec<CustomEmoji>,
    timeline: TimelineModel,
    profiles: ProfilesModel,
    server_picture: ServerPictureModel,
    emoji_revision: u64,
    files_shown: bool,
    transfers: Transfers,
    /// Downloads, die danach im Bildbetrachter aufgehen sollen.
    to_view: Vec<(u64, PathBuf)>,
    /// Fertig zum Oeffnen; die UI holt sie ab.
    opened: Vec<PathBuf>,
    /// Freigabeliste und Zaehler fuer Moderatoren (echo-39).
    approvals: ApprovalsState,
    update: UpdateModel,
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
            clips: Box::new(NoClips::default()),
            radio: Box::new(NoRadio),
            vpn: Box::new(NoVpn::default()),
            listening_radios: BTreeSet::new(),
            active_radio: None,
            channel_cues: ChannelCues::default(),
            store,
            settings: Settings::default(),
            favorites: Vec::new(),
            chat: ChatModel::default(),
            offset,
            away: false,
            was_connected: false,
            link_level: None,
            notices: Vec::new(),
            prompts: Vec::new(),
            images: None,
            files: FilesModel::default(),
            image_sends: Transfers::default(),
            upload_batches: Vec::new(),
            emojis: Vec::new(),
            timeline: TimelineModel::default(),
            profiles: ProfilesModel::default(),
            server_picture: ServerPictureModel::default(),
            emoji_revision: 0,
            files_shown: false,
            transfers: Transfers::default(),
            to_view: Vec::new(),
            opened: Vec::new(),
            approvals: ApprovalsState::default(),
            update: UpdateModel::default(),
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

    /// Mit einem Player fuer Videos aus Chat und Timeline.
    #[must_use]
    pub fn with_clips(mut self, clips: Box<dyn ClipPlayer>) -> Self {
        self.clips = clips;
        self
    }

    /// Mit dem privaten Netz (echo-392).
    #[must_use]
    pub fn with_vpn(mut self, vpn: Box<dyn Vpn>) -> Self {
        self.vpn = vpn;
        self
    }

    /// Mit Systemton-/Radio-Streaming.
    #[must_use]
    pub fn with_radio(mut self, radio: Box<dyn Radio>) -> Self {
        self.radio = radio;
        self
    }

    /// Fuer `--shot`: diese Posts statt der ueblichen Demo-Posts.
    #[must_use]
    pub fn with_posts(mut self, posts: Vec<echo_core::timeline::Post>) -> Self {
        self.timeline.clear();
        self.timeline.received(0, posts, false);
        self
    }

    /// Mit Update auf die Version des Servers (echo-358).
    #[must_use]
    pub fn with_updater(mut self, updater: Box<dyn Updater>) -> Self {
        self.update = UpdateModel::new(updater);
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
            .flat_map(|(_, l)| l.images.iter().map(|i| self.image_state(&l.archive, i)))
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
        client.profiles.add_avatars(crate::demo::avatars());
        let server = client.favorites.first().map(|f| f.address.clone());
        client
            .server_picture
            .received(&server.unwrap_or_default(), Some(crate::demo::crest()));
        client.settings.nickname = "Thrall".into();
        // Eine Aufnahme ist ein einzelnes Bild: sie zeigt den fertigen
        // Zustand, nicht den Spinner der Mindestladezeit.
        client.settings.min_loading_ms = 0;
        client
    }

    /// Fuer `--shot`: ein Privatchat ist offen.
    pub fn open_demo_chat(&mut self) {
        self.chat.load(crate::demo::private_chat());
        self.chat.open_private(&crate::demo::key("Jaina"), "Jaina");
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
                let source = StreamSource::of(s.kind);
                let owner = snapshot.client(s.owner).filter(|o| o.channel == channel)?;
                Some(VideoStream {
                    id: s.id,
                    owner: owner.name.clone(),
                    owner_key: voice_key(owner).to_owned(),
                    title: s.title.clone(),
                    source,
                    own: s.owner == own,
                })
            })
            .collect()
    }

    /// Bringt einen Stream auf die Buehne; es laeuft immer nur eine Buehne.
    /// Eigene Streams zeigen ihre lokale Vorschau (Film oder eigener Bildschirm);
    /// bei fremdem Radio startet das Reinhoeren automatisch.
    pub fn play_stream(&mut self, id: u16) {
        let Some(stream) = self.video_streams().into_iter().find(|s| s.id == id) else {
            return;
        };
        // Erst abmelden, dann anmelden: nie zwei Videostreams zugleich laden.
        match stream.source {
            StreamSource::Movie if stream.own => {
                self.active_radio = None;
                self.stop_watching();
            }
            StreamSource::Screen if stream.own => {
                self.active_radio = None;
                self.cinema.watch(None);
                self.screen.watch(None);
                self.screen.set_preview_own(true);
            }
            StreamSource::Movie => {
                self.active_radio = None;
                self.screen.set_preview_own(false);
                self.screen.watch(None);
                self.cinema.watch(Some(id));
            }
            StreamSource::Screen => {
                self.active_radio = None;
                self.screen.set_preview_own(false);
                self.cinema.watch(None);
                self.screen.watch(Some(id));
            }
            StreamSource::Radio => {
                self.screen.set_preview_own(false);
                self.screen.watch(None);
                self.cinema.watch(None);
                if !stream.own && !self.listening_radios.contains(&id) {
                    self.start_listening_radio(id, &stream.owner_key);
                }
                self.active_radio = Some(id);
            }
        }
    }

    pub fn stop_watching(&mut self) {
        self.screen.set_preview_own(false);
        self.screen.watch(None);
        self.cinema.watch(None);
        self.active_radio = None;
    }

    /// Welchem fremden Stream man gerade zuschaut.
    #[must_use]
    pub fn watched_stream(&self) -> Option<u16> {
        self.screen.watching().or_else(|| self.cinema.watching())
    }

    /// Das Bild auf der Buehne: der fremde Stream, die Vorschau des eigenen
    /// Bildschirms oder die Vorschau des eigenen Films.
    #[must_use]
    pub fn stage_picture(&self) -> Option<Arc<RenderImage>> {
        if self.screen.watching().is_some() || self.previewing_own_screen() {
            self.screen.picture()
        } else {
            self.cinema.picture()
        }
    }

    /// Aktuelle Diagnosewerte (Codec, Bitrate, FPS, Jitter, Loss) fuer den
    /// laufenden Videostream auf der Buehne.
    #[must_use]
    pub fn stage_stats(&self) -> Option<crate::stream_stats::StreamStats> {
        if self.screen.watching().is_some() || self.previewing_own_screen() {
            self.screen.stats()
        } else {
            self.cinema.stats()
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

    /// Steuert man den Film auf der Buehne? Den eigenen immer, einen fremden
    /// nur, wenn der Host die Steuerung freigibt (echo-383).
    #[must_use]
    pub fn may_control_cinema(&self) -> bool {
        self.cinema_state()
            .is_some_and(|state| state.shared_control || self.cinema.watching().is_none())
    }

    /// Gibt die Steuerung des eigenen Films fuer alle im Kanal frei.
    pub fn share_cinema_control(&mut self, on: bool) {
        self.cinema.share_control(on);
    }

    /// WatchTogether-Aktion (Play, Pause, Seek, Tonspur) fuer alle im Kanal;
    /// ohne Freigabe geschieht nichts.
    pub fn cinema_control(&mut self, command: CinemaCommand) {
        if !self.may_control_cinema() {
            return;
        }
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

    // --- Systemton / Radio im Kino-Reiter (echo-218, echo-220) ---------------

    #[must_use]
    pub fn radio_sources(&self) -> Vec<RadioChoice> {
        self.radio.sources()
    }

    pub fn start_radio(&mut self, choice: &RadioChoice) {
        if self.connected() {
            self.radio.start(&choice.label, choice.target);
        }
    }

    pub fn stop_radio(&mut self) {
        self.radio.stop();
        if let Some(active) = self.active_radio
            && self
                .video_streams()
                .iter()
                .any(|s| s.id == active && s.own && s.source == StreamSource::Radio)
        {
            self.active_radio = None;
        }
    }

    #[must_use]
    pub fn sharing_radio(&self) -> bool {
        self.radio.sharing()
    }

    #[must_use]
    pub fn active_radio(&self) -> Option<u16> {
        self.active_radio
    }

    #[must_use]
    pub fn is_listening_radio(&self, stream_id: u16) -> bool {
        self.listening_radios.contains(&stream_id)
    }

    /// Schaltet das Reinhoeren fuer einen fremden Radio-Stream an oder aus.
    pub fn toggle_radio_listen(&mut self, stream_id: u16) {
        if self.listening_radios.remove(&stream_id) {
            self.radio.unwatch(stream_id);
            self.voice.forget_music(stream_id);
            return;
        }
        let Some(stream) = self
            .video_streams()
            .into_iter()
            .find(|s| s.id == stream_id && s.source == StreamSource::Radio && !s.own)
        else {
            return;
        };
        self.start_listening_radio(stream_id, &stream.owner_key);
    }

    fn start_listening_radio(&mut self, stream_id: u16, owner_key: &str) {
        let previous: Vec<u16> = self.listening_radios.iter().copied().collect();
        self.listening_radios.clear();
        for old in previous {
            if old != stream_id {
                self.voice.forget_music(old);
            }
        }
        self.listening_radios.insert(stream_id);
        self.apply_radio_volume(stream_id, owner_key);
        self.radio.watch(stream_id);
    }

    /// Gesamtlautstaerke fuer fremden Systemton / Radio (0..1).
    #[must_use]
    pub fn radio_master_volume(&self) -> f32 {
        self.settings.music_volume.clamp(0.0, 1.0)
    }

    pub fn set_radio_master_volume(&mut self, volume: f32, save: bool) {
        self.settings.music_volume = volume.clamp(0.0, 1.0);
        if save {
            self.save_settings();
        }
        let streams = self.video_streams();
        for s in streams {
            if s.source == StreamSource::Radio && self.listening_radios.contains(&s.id) {
                self.apply_radio_volume(s.id, &s.owner_key);
            }
        }
    }

    /// Einzellautstaerke einer Radio-Quelle nach Besitzer-Schluessel (0..1).
    #[must_use]
    pub fn radio_source_volume(&self, owner_key: &str) -> f32 {
        self.settings
            .music_volumes
            .get(owner_key)
            .copied()
            .unwrap_or(1.0)
            .clamp(0.0, 1.0)
    }

    pub fn set_radio_source_volume(
        &mut self,
        stream_id: u16,
        owner_key: &str,
        volume: f32,
        save: bool,
    ) {
        let clamped = volume.clamp(0.0, 1.0);
        if (clamped - 1.0).abs() < 0.005 {
            self.settings.music_volumes.remove(owner_key);
        } else {
            self.settings
                .music_volumes
                .insert(owner_key.to_owned(), clamped);
        }
        if save {
            self.save_settings();
        }
        self.apply_radio_volume(stream_id, owner_key);
    }

    fn apply_radio_volume(&mut self, stream_id: u16, owner_key: &str) {
        let eff = self.radio_master_volume() * self.radio_source_volume(owner_key);
        self.voice.set_music_volume(stream_id, eff);
    }

    fn forget_vanished_radios(&mut self, snapshot: &ServerSnapshot) {
        let channel = snapshot.own_channel().map(|c| c.id);
        let exists = |id: u16| {
            snapshot.streams.iter().any(|s| {
                s.id == id
                    && s.kind == StreamKind::Radio
                    && snapshot
                        .client(s.owner)
                        .is_some_and(|o| Some(o.channel) == channel)
            })
        };
        let vanished: Vec<u16> = self
            .listening_radios
            .iter()
            .copied()
            .filter(|id| !exists(*id))
            .collect();
        for id in vanished {
            self.listening_radios.remove(&id);
            self.voice.forget_music(id);
        }
        if self.active_radio.is_some_and(|id| !exists(id)) {
            self.active_radio = None;
        }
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

    /// Wie gut der Ping gerade ist; `None` ohne Verbindung und vor der
    /// ersten Messung.
    #[must_use]
    pub fn link_level(&self) -> Option<Level> {
        self.link_level
    }

    /// Sieht nach dem Ping; `true`, wenn sich die Stufe geaendert hat.
    pub fn refresh_link_level(&mut self) -> bool {
        let level = self
            .link
            .round_trip()
            .filter(|_| self.connected())
            .map(|ping| Level::of(ping, self.link_level));
        std::mem::replace(&mut self.link_level, level) != level
    }

    /// Die letzte Minute der Verbindung; `None`, solange nichts gemessen ist.
    #[must_use]
    pub fn link_report(&self) -> Option<Report> {
        Report::new(&self.link.link_samples())
    }

    #[must_use]
    pub fn connected_for(&self) -> Option<Duration> {
        self.link.connected_for()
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
        while let Some(error) = self.clips.poll() {
            self.error(&t!("client.title_video"), &error);
        }
        while let Some(error) = self.radio.poll() {
            self.error(&t!("client.title_radio"), &error);
        }
        while let Some(error) = self.vpn.poll() {
            self.error(&t!("client.title_vpn"), &error);
        }
        while let Some(event) = self.link.next_event() {
            self.handle(event);
        }
        self.update.pump();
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
        self.refresh_link_level();
        let snapshot = self.link.snapshot();
        self.chat
            .set_current_channel(snapshot.own_channel().map_or(0, |c| c.id));
        self.forget_vanished_screen(&snapshot);
        self.forget_vanished_cinema(&snapshot);
        self.forget_vanished_radios(&snapshot);
        self.tick_files();
        self.profiles.release(Instant::now());
        self.server_picture.release(Instant::now());
        let _ = self.image_sends.sweep();
        self.upload_batches.retain(|b| !b.is_finished());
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
            EventKind::FilesChanged => self.files_changed(),
            EventKind::Posts {
                before,
                posts,
                more,
            } => self.timeline.received(before, posts, more),
            EventKind::PostChanged(post) => {
                let author = post.author_key.clone();
                self.timeline.changed(post);
                self.refresh_profile(&author);
            }
            EventKind::PostDeleted(id) => {
                self.timeline.deleted(id);
                if let Some(author) = self.profiles.showing_post(id) {
                    self.open_profile(&author);
                }
            }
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
            EventKind::Approvals(entries) => self.approvals.set_entries(entries),
            EventKind::ApprovalsChanged { pending } => {
                self.approvals.pending = pending;
                if self.approvals.entries.is_some() {
                    self.load_approvals();
                }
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
        self.clips.stop();
        self.radio.stop();
        self.vpn.stop();
        self.listening_radios.clear();
        self.active_radio = None;
        self.approvals.clear();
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

    fn on_connected(&mut self, server_name: &str) {
        self.voice.reset();
        self.screen.stop_sharing();
        self.screen.watch(None);
        self.cinema.stop_hosting();
        self.cinema.clear_remote();
        self.clips.stop();
        self.radio.stop();
        self.vpn.stop();
        self.listening_radios.clear();
        self.active_radio = None;
        self.approvals.clear();
        self.chat.clear();
        self.files.clear();
        self.timeline.clear();
        self.profiles.clear();
        self.server_picture.reset();
        self.chat.load(self.link.history());
        self.chat.system(
            SystemKind::Info,
            &t!("client.connected_to", server = server_name),
        );
        self.notices.push(Notice::timed(
            Intent::Success,
            &t!("client.title_connected"),
            server_name,
            INFO_NOTICE,
        ));
        self.away = false;
        self.sync_voice_volumes();
    }

    fn handle(&mut self, event: EventKind) {
        match event {
            EventKind::Connected { server_name } => self.on_connected(&server_name),
            EventKind::Disconnected { reason, was_error } => {
                self.offer_update(&reason);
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
            | EventKind::FilesChanged
            | EventKind::Approvals(_)
            | EventKind::ApprovalsChanged { .. }) => self.content_changed(later),
            profile @ (EventKind::Avatars(_)
            | EventKind::ProfileChanged { .. }
            | EventKind::Profile { .. }
            | EventKind::ProfileSaved(_)) => self.profile_changed(profile),
            picture @ (EventKind::ServerPicture(_) | EventKind::ServerPictureSaved(_)) => {
                self.server_picture_changed(picture);
            }
            EventKind::ClientJoined { .. } => {
                self.sync_voice_volumes();
                self.refresh_presence();
            }
            EventKind::ClientLeft { .. } => self.refresh_presence(),
            EventKind::ClientMoved { .. }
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

    /// Fragt nach dem Update, wenn ein neuerer Server die Version ablehnt.
    fn offer_update(&mut self, reason: &DisconnectReason) {
        let DisconnectReason::VersionMismatch { app_version, .. } = reason else {
            return;
        };
        if let Offer::Update(to) = crate::update::offer(crate::app_status::VERSION, app_version) {
            self.prompts.push(Prompt::Update(to));
        }
    }

    /// Laedt und installiert `to` im Hintergrund; ein laufendes Update
    /// wird nicht doppelt gestartet.
    pub fn start_update(&mut self, to: Version) {
        self.update.start(to);
    }

    #[must_use]
    pub fn update_state(&self) -> &UpdateState {
        self.update.state()
    }

    /// Wahr genau einmal, wenn die neue Version bereitsteht.
    pub fn take_restart_due(&mut self) -> bool {
        self.update.take_restart_due()
    }

    /// Startet die neue Version; wahr, wenn die UI sich beenden soll.
    pub fn restart_after_update(&mut self) -> bool {
        match self.update.restart() {
            Ok(()) => true,
            Err(error) => {
                self.error(&t!("update.title"), &error.to_string());
                false
            }
        }
    }

    /// Nach dem Neustart durch ein Update: mit der letzten Adresse verbinden,
    /// wenn sie ein Favorit ist.
    pub fn reconnect_last(&mut self) {
        let last = self
            .favorites
            .iter()
            .find(|f| f.address == self.settings.last_address)
            .cloned();
        if let Some(favorite) = last {
            self.connect(&favorite);
        }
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
        match db.server_pictures() {
            Ok(pictures) => self.server_picture.restore(pictures),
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
            self.move_to(client, channel);
        }
    }

    /// Verschiebt `client` nach `channel` (echo-341). Die eigene Person geht
    /// den normalen Beitrittsweg, damit ein Kanalpasswort abgefragt wird.
    pub fn move_to(&mut self, client: u16, channel: u64) {
        if client == self.link.snapshot().own_client_id {
            self.join(channel);
        } else {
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

    // --- Freigaben / Anklopfen (echo-39) -------------------------------------

    #[must_use]
    pub fn pending_approvals(&self) -> u32 {
        self.approvals.pending
    }

    #[must_use]
    pub fn approvals(&self) -> Option<&[ApprovalDto]> {
        self.approvals.entries.as_deref()
    }

    #[must_use]
    pub fn approvals_loading(&self) -> bool {
        self.approvals.loading
    }

    /// Fuer `--shot`: setzt eine erfundene Freigabeliste.
    #[must_use]
    pub fn with_approvals(mut self, entries: Vec<ApprovalDto>) -> Self {
        self.approvals.set_entries(entries);
        self
    }

    pub fn load_approvals(&mut self) {
        if self.connected() {
            self.approvals.loading = true;
            self.link.perform(Action::LoadApprovals);
        }
    }

    pub fn decide_approval(&mut self, fingerprint: &str, allow: bool) {
        if self.connected() {
            self.link.perform(Action::DecideApproval {
                fingerprint: fingerprint.to_owned(),
                allow,
            });
            self.load_approvals();
        }
    }

    // --- Lokale Lautstaerke & Stummschaltung pro Person (echo-128, echo-129) ---

    /// Persoenliche Lautstaerke eines Nutzers (0..2, Standard 1.0).
    #[must_use]
    pub fn person_volume(&self, client: &echo_core::ClientInfo) -> f32 {
        let key = voice_key(client);
        self.settings
            .voice_volumes
            .get(key)
            .copied()
            .unwrap_or(1.0)
            .clamp(0.0, 2.0)
    }

    /// Ist dieser Nutzer fuer mich lokal stummgeschaltet?
    #[must_use]
    pub fn is_client_muted_locally(&self, client: &echo_core::ClientInfo) -> bool {
        !client.is_self && self.settings.muted_voices.contains(voice_key(client))
    }

    /// Wendet eine Lautstaerkeaenderung sofort im Mixer an (waehrend des Ziehens).
    pub fn preview_person_volume(&mut self, client_id: u16, volume: f32) {
        let snapshot = self.link.snapshot();
        if let Some(c) = snapshot.client(client_id) {
            let eff = if self.is_client_muted_locally(c) {
                0.0
            } else {
                volume.clamp(0.0, 2.0)
            };
            self.voice.set_voice_volume(client_id, eff);
        }
    }

    /// Speichert die persoenliche Lautstaerke (0..2) fuer einen Nutzer.
    pub fn set_person_volume(&mut self, client_id: u16, volume: f32) {
        let snapshot = self.link.snapshot();
        let Some(c) = snapshot.client(client_id) else {
            return;
        };
        let key = voice_key(c).to_owned();
        let clamped = volume.clamp(0.0, 2.0);
        if (clamped - 1.0).abs() < 0.005 {
            self.settings.voice_volumes.remove(&key);
        } else {
            self.settings.voice_volumes.insert(key, clamped);
        }
        self.save_settings();
        self.apply_person_volume(c);
    }

    /// Schaltet einen Nutzer fuer mich allein stumm oder wieder hoerbar.
    pub fn toggle_person_mute(&mut self, client_id: u16) {
        let snapshot = self.link.snapshot();
        let Some(c) = snapshot.client(client_id) else {
            return;
        };
        let key = voice_key(c).to_owned();
        if !self.settings.muted_voices.remove(&key) {
            self.settings.muted_voices.insert(key);
        }
        self.save_settings();
        self.apply_person_volume(c);
    }

    fn apply_person_volume(&mut self, client: &echo_core::ClientInfo) {
        if client.is_self {
            return;
        }
        let eff = if self.is_client_muted_locally(client) {
            0.0
        } else {
            self.person_volume(client)
        };
        self.voice.set_voice_volume(client.id, eff);
    }

    fn sync_voice_volumes(&mut self) {
        let snapshot = self.link.snapshot();
        for c in &snapshot.clients {
            if !c.is_self {
                self.apply_person_volume(c);
            }
        }
    }

    /// Oeffnet das private Gespraech mit `client`.
    pub fn open_private(&mut self, client: u16) {
        let snapshot = self.link.snapshot();
        if let Some(c) = snapshot.client(client) {
            self.chat.open_private(&c.fingerprint, &c.name);
        }
    }

    /// Oeffnet das Gespraech auch mit jemandem, der gerade nicht da ist.
    pub fn message_person(&mut self, fingerprint: &str, name: &str) {
        self.chat.open_private(fingerprint, name);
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
        crate::chat::placeholder(conversation, self.connected())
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

    /// Ein neuer Post; Videos gehen vorher hoch (echo-386), Bilder danach.
    /// `channel` ist der Kanal als Tag (echo-295), 0 ohne.
    pub fn create_post(&mut self, text: String, channel: u64, media: Vec<PathBuf>) {
        if text.trim().is_empty() && media.is_empty() {
            return;
        }
        let media = self.media_transfers(UploadTarget::Post, media);
        self.link.perform(Action::CreatePost {
            text,
            channel,
            media,
        });
    }

    /// Ein Kommentar, auch nur mit Bildern oder Videos (echo-293).
    pub fn comment_post(&mut self, post: i64, text: String, media: Vec<PathBuf>) {
        if text.trim().is_empty() && media.is_empty() {
            return;
        }
        let media = self.media_transfers(UploadTarget::Comment(post), media);
        self.link.perform(Action::CommentPost { post, text, media });
    }

    /// Eine halb fertige Sendung fuer `--shot` (echo-346): 40 Bilder, elf
    /// angekommen, eins gescheitert, das dreizehnte laeuft.
    #[must_use]
    pub fn with_demo_upload(mut self) -> Self {
        const SENT: usize = 11;
        let images = (1..=40)
            .map(|i| PathBuf::from(format!("raid-{i:02}.png")))
            .collect();
        let sending = self.media_transfers(UploadTarget::Chat, images);
        for (i, (_, transfer)) in sending.iter().enumerate() {
            match i {
                _ if i < SENT => transfer.set_state(crate::files::TransferState::Done),
                SENT => transfer.set_state(crate::files::TransferState::Failed(String::new())),
                _ if i == SENT + 1 => transfer.set_state(crate::files::TransferState::Running),
                _ => {}
            }
        }
        self
    }

    /// Videos in Chat und Timeline fuer `--shot`; das letzte im Chat
    /// spielt.
    #[must_use]
    pub fn with_demo_videos(mut self) -> Self {
        for line in crate::demo::video_lines() {
            self.chat.add(line);
        }
        self.clips = Box::new(crate::clip::DemoClips::new(crate::cinema::demo_picture()));
        self.play_clip(crate::demo::playing_clip());
        self.with_posts(crate::demo::video_posts())
    }

    /// Was gerade hochgeht oder herunterkommt, fuer das Datei-Symbol.
    #[must_use]
    pub fn activity(&self) -> crate::app_status::Activity {
        crate::app_status::Activity {
            images: crate::upload_batch::combined_all(&self.upload_batches),
            files: self.transfers().len(),
            file_percent: self
                .transfers()
                .shown()
                .map_or(0, crate::files::Transfer::percent),
        }
    }

    /// Wie weit die Bilder fuer dieses Ziel sind; `None`, wenn dort nichts
    /// hochgeht (echo-346).
    #[must_use]
    pub fn upload_progress(&self, target: UploadTarget) -> Option<BatchProgress> {
        crate::upload_batch::combined(&self.upload_batches, target)
    }

    /// Bricht alles ab, was fuer dieses Ziel gerade hochgeht; die Nachricht
    /// oder der Post dazu entfaellt.
    pub fn cancel_uploads(&mut self, target: UploadTarget) {
        for batch in self.upload_batches.iter().filter(|b| b.target() == target) {
            batch.cancel();
        }
    }

    /// Je Datei ein sichtbarer Upload in der Liste der Uebertragungen; alle
    /// zusammen sind eine Sendung, deren Fortschritt die Eingabe zeigt.
    fn media_transfers(
        &mut self,
        target: UploadTarget,
        media: Vec<PathBuf>,
    ) -> Vec<(PathBuf, crate::files::Transfer)> {
        let sending: Vec<_> = media
            .into_iter()
            .map(|path| {
                let name = path
                    .file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                let transfer = self.image_sends.add(crate::files::Direction::Up, &name);
                (path, transfer)
            })
            .collect();
        if !sending.is_empty() {
            self.upload_batches.push(UploadBatch::new(
                target,
                sending.iter().map(|(_, t)| t.clone()).collect(),
            ));
        }
        sending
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

    /// Schickt Bilder und Videos als eine Nachricht ins offene Gespraech
    /// (echo-345); mehr als eine Nachricht tragen kann, wird auf mehrere
    /// verteilt.
    pub fn send_media(&mut self, paths: &[PathBuf]) {
        let Some(target) = self.chat_target() else {
            return;
        };
        for album in albums(paths) {
            let media = self.media_transfers(UploadTarget::Chat, album);
            self.link.perform(Action::SendMedia {
                target: target.clone(),
                media,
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
/// Teilt Dateien in Nachrichten auf, die der Server annimmt: hoechstens
/// `MAX_CHAT_IMAGES` Bilder und `MAX_VIDEOS` Videos je Nachricht.
fn albums(paths: &[PathBuf]) -> Vec<Vec<PathBuf>> {
    let mut albums: Vec<Vec<PathBuf>> = Vec::new();
    let (mut images, mut videos) = (0, 0);
    for path in paths {
        let count = if is_video(path) {
            &mut videos
        } else {
            &mut images
        };
        *count += 1;
        let full = images > echo_protocol::Wire::MAX_CHAT_IMAGES
            || videos > echo_protocol::Wire::MAX_VIDEOS;
        if full || albums.is_empty() {
            (images, videos) = if is_video(path) { (0, 1) } else { (1, 0) };
            albums.push(Vec::new());
        }
        if let Some(album) = albums.last_mut() {
            album.push(path.clone());
        }
    }
    albums
}

fn poke_text(text: &str) -> String {
    if text.is_empty() {
        t!("client.poke").into_owned()
    } else {
        t!("client.poke_text", text = text).into_owned()
    }
}

mod clip_area;
mod file_area;
mod profile_area;
mod server_picture_area;
mod vpn_area;

pub use vpn_area::{VpnObstacle, VpnPeer};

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

/// Schluessel fuer lokale Audio-Einstellungen eines Nutzers (Fingerabdruck,
/// oder Name im Demo-Modus ohne Fingerabdruck).
fn voice_key(client: &echo_core::ClientInfo) -> &str {
    if client.fingerprint.is_empty() {
        &client.name
    } else {
        &client.fingerprint
    }
}

/// Text ohne Leerraum aussen; `None`, wenn nichts bleibt.
fn optional_text(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}
