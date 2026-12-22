//! `--shot`: die Oberflaeche mit dem erfundenen Server aus `demo` in ein
//! PNG (wie `UiHost.Shot`). Ein unsichtbares Fenster zeichnet ein Bild,
//! GPUI liest es ueber `Window::render_to_image` zurueck.

use rust_i18n::t;
use std::path::{Path, PathBuf};
use std::time::Duration;

use echo_core::ConnectOptions;
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{
    App, AppContext as _, AsyncApp, Bounds, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent,
    PlatformInput, Window, WindowBackgroundAppearance, WindowBounds, WindowOptions, point, px,
    size,
};

use crate::accent::Accent;
use crate::cinema::DemoCinema;
use crate::client::{Client, HostKeyPrompt, Prompt};
use crate::demo::{
    DEMO_CINEMA, DEMO_SCREEN, DemoLink, DemoScreen, DemoUpdater, DemoVoice, demo_update,
};
use crate::settings::Appearance;
use crate::ui::setup::{SETUP_WINDOW, SetupStep, SetupView};
use crate::ui::{ClientView, EdgeBar, Scene};
use crate::voice::{Silent, Voice};
use crate::vpn::{NoVpn, VpnState};

/// Standardgroesse wie im C#-Client.
pub const SIZE: (f32, f32) = (1280.0, 800.0);
/// So lange laufen Einblenden von Dialogen und Meldungen, bevor das Bild
/// entsteht.
const SETTLE: Duration = Duration::from_millis(600);
/// So gross ist das Panel am Bildschirmrand; `schmal` nimmt immer das.
const NARROW_SIZE: (f32, f32) = (crate::dock::PANEL_W, 800.0);

/// Ein Ziehen mit der Maus im Aufnahmefenster: synthetische Ereignisse an
/// das eigene, unsichtbare Fenster, keine Eingabe auf dem Desktop.
#[derive(Debug, Clone, Copy, PartialEq)]
struct DragPath {
    from: (f32, f32),
    to: (f32, f32),
}

/// Von der Zeile "Naxxramas 10" ins Leere unter dem Baum.
const CHANNEL_DRAG_WIDE: DragPath = DragPath {
    from: (100.0, 449.0),
    to: (180.0, 680.0),
};
const CHANNEL_DRAG_NARROW: DragPath = DragPath {
    from: (100.0, 473.0),
    to: (180.0, 680.0),
};
/// Von "Lichkönig Phase 2.pdf" ins Leere unter der Liste.
const FILE_DRAG_WIDE: DragPath = DragPath {
    from: (500.0, 216.0),
    to: (600.0, 560.0),
};
const FILE_DRAG_NARROW: DragPath = DragPath {
    from: (140.0, 382.0),
    to: (200.0, 600.0),
};

/// Auf der Spitze des Ping-Verlaufs, damit das Bild auch den Hinweis zeigt.
const PING_SPIKE_WIDE: (f32, f32) = (746.0, 330.0);
const PING_SPIKE_NARROW: (f32, f32) = (259.0, 390.0);
/// Auf einem Profilbild im Chat, damit dessen Karte aufgeht.
const CHAT_PICTURE_WIDE: (f32, f32) = (394.0, 252.0);
const CHAT_PICTURE_NARROW: (f32, f32) = (24.0, 549.0);
/// So lange braucht eine Karte unter dem Zeiger: Verzoegerung und Laden.
const HOVER_SETTLE: Duration = Duration::from_millis(1500);

/// Welcher Zustand aufgenommen wird; die Namen wie `--tab` im C#-Client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    /// Verbunden, der Chat des Raids offen.
    Chat,
    /// Nicht verbunden: die Begruessung mit den Favoriten.
    Disconnected,
    /// Der Dialog "Mit Server verbinden".
    Connect,
    /// Ein Server zeigt einen anderen Schluessel.
    HostKey,
    /// Die Einstellungen ueber dem Chat.
    Settings,
    /// Der Dialog mit den Zahlen und Verlaeufen der Verbindung.
    Connection,
    /// Der Dialog zum privaten Netz, eingeschaltet.
    Vpn,
    /// Man schaut dem Bildschirm von Sylvanas zu.
    Screen,
    /// Gemeinsames Kino mit laufendem Film und WatchTogether-Leiste.
    Cinema,
    /// Der eigene Film mit freigegebener Steuerung.
    CinemaHost,
    /// Alle Streams des Kanals als Karten.
    CinemaGallery,
    /// Gemeinsames Kino im Leerzustand.
    CinemaEmpty,
    /// Das schmale Fenster (wie das Panel am Rand) mit dem Chat-Reiter.
    NarrowChat,
    /// Die Leiste am rechten Bildschirmrand, Thrall und Jaina sprechen.
    EdgeBar,
    /// Der Dialog "Leiste am Bildschirmrand" mit den echten Bildschirmen.
    Dock,
    /// Ein Privatchat mit der grossen Karte daneben.
    Private,
    /// Dieselbe Karte als Dialog.
    Person,
    /// Die kleine Karte ueber einem Profilbild im Chat.
    PersonCard,
    /// Der Dialog "Dein Profil".
    OwnProfile,
    /// Der Dialog "Serverbild".
    ServerPicture,
    /// "Kanal bearbeiten" fuer den Raid-Kanal.
    Channel,
    /// "Bannen" fuer Arthas.
    Ban,
    /// Der Dateibereich des Servers.
    Files,
    /// Der Dateibereich, solange die Liste noch aussteht (Spinner).
    FilesLoading,
    /// Der Dateibereich mit einem leeren Ordner.
    FilesEmpty,
    /// Ein Bild der Galerie gross.
    Viewer,
    /// Der Emoji-Picker an einer Nachricht.
    React,
    /// Die eigenen Emojis des Servers.
    Emojis,
    /// Die Timeline mit Posts.
    Timeline,
    /// Ein Post mit allen Kommentaren im Drawer.
    Thread,
    /// Videos im Chat, eins spielt (echo-386).
    ChatVideo,
    /// Dasselbe Video ueber dem ganzen Fenster.
    LargeVideo,
    /// Videos an Post und Kommentar.
    PostVideo,
    /// Viele Posts mit grossen Fotos, fuer die Speichermessung (echo-306).
    PhotoTimeline,
    /// Naxxramas haengt beim Ziehen am Zeiger (echo-297).
    DragChannel,
    /// Eine Datei des Dateibereichs haengt beim Ziehen am Zeiger (echo-297).
    DragFiles,
    /// Hauptbaum mit Deep Channel und gestapelten Mitglieder-Avataren (+N).
    Deep,
    /// Geoeffnete Deep-Channel-Perspektive mit Root-Header und Unterkanaelen.
    DeepInside,
    /// Der Chat, waehrend 40 Bilder als eine Nachricht hochgehen (echo-346).
    Sending,
    /// Einrichtung beim ersten Start: Willkommen mit Installieren (echo-357).
    SetupWelcome,
    /// Einrichtung: Name und Identitaet.
    SetupYou,
    /// Einrichtung: Mikrofon und Lautsprecher.
    SetupAudio,
    /// Einrichtung: Verknuepfung und Autostart.
    SetupDone,
    /// Die gestartete Datei trifft auf eine installierte Version.
    SetupInstalled,
    /// Update auf die Version des Servers.
    SetupUpdating,
    /// `--uninstall`.
    SetupUninstall,
    /// Ein neuerer Server lehnt die Version ab: Angebot zum Update (echo-358).
    Update,
    /// Das Update laeuft.
    UpdateDownloading,
}

/// Lang genug, dass die Aufnahme sicher vor dem Ende der Mindestladezeit faellt.
const SHOT_LOADING_MS: u64 = 60_000;

impl View {
    pub const ALL: [View; 48] = [
        View::Chat,
        View::Disconnected,
        View::Connect,
        View::HostKey,
        View::Settings,
        View::Connection,
        View::Vpn,
        View::Screen,
        View::Cinema,
        View::CinemaHost,
        View::CinemaGallery,
        View::CinemaEmpty,
        View::NarrowChat,
        View::EdgeBar,
        View::Dock,
        View::Private,
        View::Person,
        View::PersonCard,
        View::OwnProfile,
        View::ServerPicture,
        View::Channel,
        View::Ban,
        View::Files,
        View::FilesLoading,
        View::FilesEmpty,
        View::Viewer,
        View::React,
        View::Emojis,
        View::Timeline,
        View::Thread,
        View::ChatVideo,
        View::LargeVideo,
        View::PostVideo,
        View::PhotoTimeline,
        View::DragChannel,
        View::DragFiles,
        View::Deep,
        View::DeepInside,
        View::Sending,
        View::SetupWelcome,
        View::SetupYou,
        View::SetupAudio,
        View::SetupDone,
        View::SetupInstalled,
        View::SetupUpdating,
        View::SetupUninstall,
        View::Update,
        View::UpdateDownloading,
    ];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            View::Chat => "chat",
            View::Disconnected => "getrennt",
            View::Connect => "verbinden",
            View::HostKey => "hostschluessel",
            View::Settings => "einstellungen",
            View::Connection => "verbindung",
            View::Vpn => "netz",
            View::Screen => "bildschirm",
            View::Cinema => "kino",
            View::CinemaHost => "kino-host",
            View::CinemaGallery => "kino-auswahl",
            View::CinemaEmpty => "kino-leer",
            View::NarrowChat => "schmal",
            View::EdgeBar => "leiste",
            View::Dock => "andocken",
            View::Private => "privat",
            View::Person => "person",
            View::PersonCard => "karte",
            View::OwnProfile => "profil",
            View::ServerPicture => "serverbild",
            View::Channel => "kanal",
            View::Ban => "bannen",
            View::Files => "dateien",
            View::FilesLoading => "dateien-laden",
            View::FilesEmpty => "dateien-leer",
            View::Viewer => "galerie",
            View::React => "reagieren",
            View::Emojis => "emojis",
            View::Timeline => "timeline",
            View::Thread => "thread",
            View::ChatVideo => "video",
            View::LargeVideo => "video-gross",
            View::PostVideo => "video-timeline",
            View::PhotoTimeline => "timeline-fotos",
            View::DragChannel => "ziehen-kanal",
            View::DragFiles => "ziehen-dateien",
            View::Deep => "deep",
            View::DeepInside => "deep-innen",
            View::Sending => "senden",
            View::SetupWelcome => "einrichten",
            View::SetupYou => "einrichten-du",
            View::SetupAudio => "einrichten-audio",
            View::SetupDone => "einrichten-fertig",
            View::SetupInstalled => "installiert",
            View::SetupUpdating => "aktualisieren",
            View::SetupUninstall => "entfernen",
            View::Update => "update",
            View::UpdateDownloading => "update-laden",
        }
    }

    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.name() == name)
    }

    /// Die Ansichten des Einrichtungsfensters; es hat keinen Client.
    fn setup_step(self) -> Option<SetupStep> {
        match self {
            View::SetupWelcome => Some(SetupStep::Welcome),
            View::SetupYou => Some(SetupStep::You),
            View::SetupAudio => Some(SetupStep::Audio),
            View::SetupDone => Some(SetupStep::Done),
            View::SetupInstalled => Some(SetupStep::Installed),
            View::SetupUpdating => Some(SetupStep::Updating),
            View::SetupUninstall => Some(SetupStep::Uninstall),
            _ => None,
        }
    }

    fn connected(self) -> bool {
        matches!(
            self,
            View::Chat
                | View::Settings
                | View::Connection
                | View::Vpn
                | View::Screen
                | View::Cinema
                | View::CinemaHost
                | View::CinemaGallery
                | View::CinemaEmpty
                | View::NarrowChat
                | View::EdgeBar
                | View::Private
                | View::Person
                | View::PersonCard
                | View::OwnProfile
                | View::ServerPicture
                | View::Channel
                | View::Ban
                | View::Files
                | View::FilesLoading
                | View::FilesEmpty
                | View::Viewer
                | View::React
                | View::Emojis
                | View::Timeline
                | View::Thread
                | View::ChatVideo
                | View::LargeVideo
                | View::PostVideo
                | View::PhotoTimeline
                | View::DragChannel
                | View::DragFiles
                | View::Deep
                | View::DeepInside
                | View::Sending
        )
    }

    fn scene(self) -> Scene {
        match self {
            View::Chat
            | View::Disconnected
            | View::HostKey
            | View::EdgeBar
            | View::DragChannel
            | View::Deep
            | View::DeepInside
            // Das Einrichtungsfenster hat keine Szene; nur der Vollstaendigkeit.
            | View::SetupWelcome
            | View::SetupYou
            | View::SetupAudio
            | View::SetupDone
            | View::SetupInstalled
            | View::SetupUpdating
            | View::SetupUninstall
            | View::Update
            | View::UpdateDownloading => Scene::Live,
            View::Screen => Scene::Screen,
            View::Cinema | View::CinemaHost | View::CinemaGallery => Scene::Cinema,
            View::CinemaEmpty => Scene::CinemaEmpty,
            View::Connect => Scene::Connect,
            View::Settings => Scene::Settings,
            View::Connection => Scene::Connection,
            View::Vpn => Scene::Vpn,
            View::Dock => Scene::Dock,
            View::OwnProfile => Scene::OwnProfile,
            View::ServerPicture => Scene::ServerPicture,
            View::Channel => Scene::Channel,
            View::Ban => Scene::Ban,
            View::Files | View::FilesLoading | View::FilesEmpty | View::DragFiles => Scene::Files,
            View::Viewer => Scene::Viewer,
            View::React => Scene::React,
            View::Emojis => Scene::Emojis,
            View::Timeline | View::PhotoTimeline | View::PostVideo => Scene::Timeline,
            View::ChatVideo => Scene::Video { large: false },
            View::LargeVideo => Scene::Video { large: true },
            View::Thread => Scene::Thread,
            View::NarrowChat | View::Sending | View::PersonCard => Scene::NarrowChat,
            View::Private => Scene::Private,
            View::Person => Scene::Person,
        }
    }

    fn client(self, dark: bool, accent: Option<Accent>) -> Client {
        let link = if self == View::FilesEmpty {
            DemoLink::connected().with_empty_folders()
        } else if matches!(self, View::Cinema | View::CinemaHost | View::CinemaGallery) {
            DemoLink::connected().with_cinema()
        } else if self == View::CinemaEmpty {
            DemoLink::connected().without_streams()
        } else if self == View::Deep {
            DemoLink::connected().with_deep_channels(false)
        } else if self == View::DeepInside {
            DemoLink::connected().with_deep_channels(true)
        } else if self.connected() {
            DemoLink::connected()
        } else {
            DemoLink::disconnected()
        };
        // Ohne Verbindung spricht niemand.
        let voice: Box<dyn Voice> = if self.connected() {
            Box::new(DemoVoice)
        } else {
            Box::new(Silent)
        };
        let mut client = Client::demo(Box::new(link), voice);
        if let Some(images) = crate::demo::images() {
            client = client.with_images(images);
        }
        if self == View::Vpn {
            client = client.with_vpn(Box::new(NoVpn {
                supported: true,
                state: VpnState::On,
            }));
        }
        if self == View::Sending {
            client = client.with_demo_upload();
        }
        if matches!(self, View::ChatVideo | View::LargeVideo | View::PostVideo) {
            client = client.with_demo_videos();
        }
        if self == View::UpdateDownloading {
            client = client.with_updater(Box::new(DemoUpdater::default()));
            client.start_update(demo_update());
            client.pump();
        }
        if self == View::PhotoTimeline {
            crate::demo::write_photos();
            client = client.with_posts(crate::demo::photo_posts());
        }
        let mut settings = client.settings().clone();
        settings.appearance = if dark {
            Appearance::Dark
        } else {
            Appearance::Light
        };
        settings.accent = accent;
        if self == View::FilesLoading {
            // Die Mindestladezeit laeuft waehrend der Aufnahme nicht ab, also
            // bleibt der Spinner stehen.
            settings.min_loading_ms = SHOT_LOADING_MS;
        }
        client.preview_settings(&settings);
        if self == View::Screen {
            client = client.with_screen(Box::new(DemoScreen::default()));
            client.play_stream(DEMO_SCREEN);
        }
        if self == View::Cinema {
            client = client.with_cinema(Box::new(DemoCinema::playing(DEMO_CINEMA)));
        } else if self == View::CinemaHost {
            client = client.with_cinema(Box::new(DemoCinema::hosted(DEMO_CINEMA)));
        } else if self == View::CinemaGallery {
            client = client.with_cinema(Box::new(DemoCinema::listed(DEMO_CINEMA)));
        } else if self == View::CinemaEmpty {
            client = client.with_cinema(Box::new(DemoCinema::empty()));
        }
        client
    }

    /// Wo ein Ziehen beginnt und wohin der Zeiger geht; die Zeilen liegen im
    /// schmalen Fenster tiefer, weil darueber die Reiter stehen.
    fn drag(self, narrow: bool) -> Option<DragPath> {
        match (self, narrow) {
            (View::DragChannel, false) => Some(CHANNEL_DRAG_WIDE),
            (View::DragChannel, true) => Some(CHANNEL_DRAG_NARROW),
            (View::DragFiles, false) => Some(FILE_DRAG_WIDE),
            (View::DragFiles, true) => Some(FILE_DRAG_NARROW),
            _ => None,
        }
    }

    /// Wo der Zeiger bei der Aufnahme steht.
    fn pointer(self, narrow: bool) -> Option<(f32, f32)> {
        match (self, narrow) {
            (View::Connection, true) => Some(PING_SPIKE_NARROW),
            (View::Connection, false) => Some(PING_SPIKE_WIDE),
            (View::PersonCard, true) => Some(CHAT_PICTURE_NARROW),
            (View::PersonCard, false) => Some(CHAT_PICTURE_WIDE),
            _ => None,
        }
    }

    fn prompt(self) -> Option<Prompt> {
        if matches!(self, View::Update | View::UpdateDownloading) {
            return Some(Prompt::Update(demo_update()));
        }
        (self == View::HostKey).then(|| {
            Prompt::HostKey(Box::new(HostKeyPrompt {
                host: "voice.azeroth.example:9988".into(),
                known: "SHA256:4c1f9a…d27e".into(),
                offered: "SHA256:b80e33…91fa".into(),
                options: ConnectOptions::new("voice.azeroth.example", "Thrall"),
            }))
        })
    }
}

/// Was aufgenommen wird.
#[derive(Debug, Clone, PartialEq)]
pub struct Shot {
    pub path: PathBuf,
    pub view: View,
    pub dark: bool,
    pub accent: Option<Accent>,
    /// Logische Groesse in Pixeln.
    pub size: (f32, f32),
}

#[derive(Debug, thiserror::Error)]
pub enum ShotError {
    #[error("{}", t!("shot.window", error = .0))]
    Window(String),
    #[error("{}", t!("shot.png", error = .0))]
    Png(#[from] png::EncodingError),
    #[error("{}", t!("shot.file", error = .0))]
    File(#[from] std::io::Error),
}

/// Startet GPUI, zeichnet `shot` und beendet die Anwendung wieder.
pub fn run(shot: Shot) -> Result<(), ShotError> {
    let result = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = std::rc::Rc::clone(&result);
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx: &mut App| {
            gpui_kit::init(cx);
            cx.spawn(async move |cx| {
                let done = capture(&shot, cx).await;
                *out.borrow_mut() = Some(done);
                // Ohne Fenster laeuft nichts mehr; die Anwendung endet.
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    result
        .borrow_mut()
        .take()
        .unwrap_or_else(|| Err(ShotError::Window(t!("shot.not_drawn").into_owned())))
}

async fn capture(shot: &Shot, cx: &mut AsyncApp) -> Result<(), ShotError> {
    let view = shot.view;
    if let Some(step) = view.setup_step() {
        return capture_setup(shot, step, cx).await;
    }
    let client = view.client(shot.dark, shot.accent);
    if view == View::EdgeBar {
        return capture_bar(shot, &client, cx).await;
    }
    let (width, height) = if view == View::NarrowChat {
        NARROW_SIZE
    } else {
        shot.size
    };
    let opened = cx.update(|cx| {
        let bounds = Bounds::centered(None, size(px(width), px(height)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            focus: false,
            ..WindowOptions::default()
        };
        gpui_kit::open_window(options, cx, move |window, cx| {
            cx.new(|cx| ClientView::new(client, window, cx))
        })
    });
    let (handle, entity) = opened.await.map_err(window_error)?;
    cx.update_window(handle, |_, window, cx| {
        entity.update(cx, |v, cx| {
            v.pump(window, cx);
            v.open_scene(view.scene(), window, cx);
            // Was die Szene beim Demo-Link anfragt (Dateien), kommt erst
            // mit dem naechsten Pumpen an.
            v.pump(window, cx);
            if let Some(prompt) = view.prompt() {
                v.open_prompt(prompt, window, cx);
            }
        });
    })
    .map_err(window_error)?;
    cx.background_executor().timer(SETTLE).await;
    if let Some(path) = view.drag(crate::dock::is_narrow(width)) {
        cx.update_window(handle, |_, window, cx| drag(window, path, cx))
            .map_err(window_error)?;
    }
    if let Some(at) = view.pointer(crate::dock::is_narrow(width)) {
        cx.update_window(handle, |_, window, cx| hover(window, at, cx))
            .map_err(window_error)?;
        cx.background_executor().timer(HOVER_SETTLE).await;
    }
    let image = cx
        .update_window(handle, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            window.render_to_image()
        })
        .map_err(window_error)?
        .map_err(window_error)?;
    write_png(&shot.path, image.width(), image.height(), image.as_raw())
}

/// Bewegt den Zeiger im unsichtbaren Fenster nach `to`.
fn hover(window: &mut Window, to: (f32, f32), cx: &mut App) {
    window.refresh();
    window.draw(cx).clear(cx);
    window.dispatch_event(
        PlatformInput::MouseMove(MouseMoveEvent {
            position: point(px(to.0), px(to.1)),
            pressed_button: None,
            modifiers: Modifiers::default(),
        }),
        cx,
    );
}

/// Zeichnet einmal, damit die Zeilen ihre Trefferflaechen haben, und zieht
/// dann ueber die Schwelle von GPUI hinaus. Das unsichtbare Fenster kennt
/// keinen echten Zeiger; die Vorschau steht daher ueber der Startzeile, was
/// fuer die Pruefung von Schrift und Farbe genuegt.
fn drag(window: &mut Window, path: DragPath, cx: &mut App) {
    window.refresh();
    window.draw(cx).clear(cx);
    let at = |(x, y): (f32, f32)| point(px(x), px(y));
    window.dispatch_event(
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position: at(path.from),
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        }),
        cx,
    );
    window.dispatch_event(
        PlatformInput::MouseMove(MouseMoveEvent {
            position: at(path.to),
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::default(),
        }),
        cx,
    );
}

/// Die Leiste in ihrer echten Groesse; der Platz der Namen bleibt
/// durchsichtig.
async fn capture_bar(shot: &Shot, client: &Client, cx: &mut AsyncApp) -> Result<(), ShotError> {
    let info = client.bar_info(&client.snapshot());
    let dark = shot.dark;
    let height = crate::dock::bar_height(info.people.len());
    let (avatars, loader) = (client.profiles().avatars(), client.image_loader());
    let opened = cx.update(|cx| {
        let mode = if dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        };
        crate::ui::palette::install(cx);
        crate::ui::portraits::install(avatars, loader, cx);
        Theme::change(mode, None, cx);
        let bounds = Bounds::centered(None, size(px(crate::dock::BAR_W), px(height)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            focus: false,
            titlebar: None,
            window_background: WindowBackgroundAppearance::Transparent,
            ..WindowOptions::default()
        };
        cx.open_window(options, move |_, cx| {
            cx.new(|_| EdgeBar::preview(info, crate::dock::Edge::Right))
        })
    });
    let handle = opened.await.map_err(window_error)?;
    cx.background_executor().timer(SETTLE).await;
    let image = cx
        .update_window(handle.into(), |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            window.render_to_image()
        })
        .map_err(window_error)?
        .map_err(window_error)?;
    write_png(&shot.path, image.width(), image.height(), image.as_raw())
}

/// Das Einrichtungsfenster in seiner festen Groesse; ein ausdrueckliches
/// `--size` (etwa 400x800) gewinnt.
async fn capture_setup(shot: &Shot, step: SetupStep, cx: &mut AsyncApp) -> Result<(), ShotError> {
    let (width, height) = if shot.size == SIZE {
        SETUP_WINDOW
    } else {
        shot.size
    };
    let dark = shot.dark;
    let opened = cx.update(|cx| {
        let bounds = Bounds::centered(None, size(px(width), px(height)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            focus: false,
            ..WindowOptions::default()
        };
        gpui_kit::open_window(options, cx, move |window, cx| {
            cx.new(|cx| SetupView::new(step, dark, window, cx))
        })
    });
    let (handle, _) = opened.await.map_err(window_error)?;
    cx.background_executor().timer(SETTLE).await;
    let image = cx
        .update_window(handle, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            window.render_to_image()
        })
        .map_err(window_error)?
        .map_err(window_error)?;
    write_png(&shot.path, image.width(), image.height(), image.as_raw())
}

fn window_error(e: impl std::fmt::Display) -> ShotError {
    ShotError::Window(e.to_string())
}

fn write_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<(), ShotError> {
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut encoder = png::Encoder::new(file, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header()?.write_image_data(rgba)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn views_have_names_and_scenes() {
        for v in View::ALL {
            assert_eq!(View::parse(v.name()), Some(v));
        }
        assert_eq!(View::parse("unbekannt"), None);
        assert_eq!(View::parse("kino"), Some(View::Cinema));
        assert_eq!(View::Settings.scene(), Scene::Settings);
        assert_eq!(View::Connect.scene(), Scene::Connect);
        assert_eq!(View::Screen.scene(), Scene::Screen);
        assert_eq!(View::Cinema.scene(), Scene::Cinema);
        assert!(View::HostKey.prompt().is_some());
        assert!(View::Chat.prompt().is_none());
        assert_eq!(View::DragFiles.scene(), Scene::Files);
        assert_eq!(View::DragChannel.drag(true), Some(CHANNEL_DRAG_NARROW));
        assert_eq!(View::DragFiles.drag(false), Some(FILE_DRAG_WIDE));
        assert!(View::Chat.drag(false).is_none());
        assert_eq!(View::Connection.scene(), Scene::Connection);
        assert_eq!(View::Connection.pointer(true), Some(PING_SPIKE_NARROW));
        assert!(View::Chat.pointer(false).is_none());
    }

    #[test]
    fn update_views_offer_the_demo_version() {
        assert!(matches!(View::Update.prompt(), Some(Prompt::Update(_))));
        let client = View::UpdateDownloading.client(false, None);
        assert!(matches!(
            client.update_state(),
            crate::update::UpdateState::Downloading { .. }
        ));
    }

    #[test]
    fn demo_clients_follow_the_view() {
        let chat = View::Chat.client(true, None);
        assert!(chat.connected());
        assert_eq!(chat.settings().appearance, Appearance::Dark);
        let away = View::Disconnected.client(false, None);
        assert!(!away.connected());
        assert_eq!(away.settings().appearance, Appearance::Light);
    }

    #[test]
    fn writes_a_png() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.png");
        write_png(&path, 2, 1, &[255, 0, 0, 255, 0, 255, 0, 255]).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[1..4], b"PNG");
    }
}
