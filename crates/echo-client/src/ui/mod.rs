//! Die Oberflaeche auf gpui-kit (echo-260): links die Seitenleiste mit
//! Server, Baum und einem selbst, rechts die Begruessung oder Kanal und
//! Chat, darueber Dialoge und Meldungen. [`ClientView`] besitzt den
//! [`Client`]; was der Client meldet, zeigt sie, was der Nutzer tut, ruft
//! sie dort auf. Gezeichnet wird nur, wenn die Session oder der Ton weckt.

mod animation;
mod approvals_dialog;
mod backdrop;
mod channel_dialog;
mod chart;
mod chat;
mod cinema;
mod cinema_window;
mod clip;
mod connection;
mod dialogs;
mod dock_dialog;
mod docking;
mod drag;
mod edge;
mod emoji_dialog;
mod emoji_picker;
mod files;
mod gallery;
mod image_cache;
mod image_grid;
mod layout;
pub(crate) mod palette;
mod people_dialog;
mod person_card;
mod person_menu;
mod picture_choice;
pub(crate) mod portraits;
mod posts;
mod profile_card;
mod profile_dialog;
mod radio_dialog;
mod reactions;
mod server_picture;
mod timeline;
mod viewer;
mod vpn;

pub use edge::EdgeBar;
mod screen;
mod settings;
pub mod setup;
mod sidebar;
mod tree;
mod typography;
mod update_dialog;
mod upload_progress;
mod user_avatar;
mod welcome;

use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::notification::{Notification, NotificationType};
use gpui_kit::component::progress::ProgressCircle;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, Theme, ThemeMode, TitleBar, WindowExt as _, h_flex,
    h_resizable, resizable_panel, v_flex, window_border,
};
use gpui_kit::{
    App, AppContext as _, AsyncWindowContext, Context, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, Styled as _, Subscription, WeakEntity, Window,
    WindowAppearance, deferred, div, prelude::FluentBuilder as _, px,
};
use rust_i18n::t;
use tokio::sync::Notify;

use self::chat::ChatPane;
use crate::client::{Client, Intent, Notice, Prompt, SoundFrame};
use crate::tree::TreeState;
use crate::voice::Direction;

/// So oft laufen Pegel und Sprechringe nach, solange Ton da ist.
/// Die Breite eines Dialogs im aktuellen Fenster (`dock::dialog_width`).
fn dialog_w(want: f32, window: &Window) -> gpui_kit::Pixels {
    px(crate::dock::dialog_width(
        want,
        f32::from(window.viewport_size().width),
    ))
}

const METER_REFRESH: Duration = Duration::from_millis(50);
/// Schmaler wird die Seitenleiste nicht: darunter passen Kopf und
/// Eigenleiste nicht mehr.
const MIN_SIDEBAR: f32 = 240.0;
const MAX_SIDEBAR: f32 = 640.0;

/// Wie der Client gerade aussieht; fuer `--shot` und den Start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scene {
    /// Das laufende Video mit seiner Leiste, gross oder im Chat.
    Video { large: bool },
    /// So, wie die Verbindung gerade ist.
    Live,
    /// Der Dialog "Mit Server verbinden" ist offen.
    Connect,
    /// Die Einstellungen sind offen.
    Settings,
    /// Der Dialog mit den Zahlen der Verbindung.
    Connection,
    /// Der Dialog zum privaten Netz.
    Vpn,
    /// Im schmalen Fenster ist der Chat-Reiter gewaehlt.
    NarrowChat,
    /// Ein Privatchat mit der Karte des Gegenuebers.
    Private,
    /// Dieselbe Karte als Dialog.
    Person,
    /// Der Dialog "Dein Profil" ist offen.
    OwnProfile,
    /// Der Dialog "Serverbild" ist offen.
    ServerPicture,
    /// Der Dialog zum Andocken ist offen.
    Dock,
    /// "Kanal bearbeiten" fuer den eigenen Kanal ist offen.
    Channel,
    /// "Bannen" fuer die erste andere Person ist offen.
    Ban,
    /// Der Dateibereich ist gewaehlt (im schmalen Fenster mit dem
    /// Chat-Reiter).
    Files,
    /// Das Kino zeigt einen geteilten Bildschirm.
    Screen,
    /// Das gemeinsame Kino mit laufendem Film.
    Cinema,
    /// Das gemeinsame Kino im Leerzustand.
    CinemaEmpty,
    /// Die Bilder des Chats gross.
    Viewer,
    /// Der Emoji-Picker an der letzten Textnachricht.
    React,
    /// Der Dialog der eigenen Emojis.
    Emojis,
    /// Die Timeline des Servers.
    Timeline,
    /// Der Thread eines Posts im Drawer.
    Thread,
}

/// Was unter dem Kanalkopf steht.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Feature {
    /// Die Timeline des Servers (echo-285), oben und beim Verbinden offen.
    #[default]
    Timeline,
    Chat,
    Files,
    /// Alle Streams mit Bild im Kanal: Filme und Bildschirme (echo-172).
    Cinema,
}

/// Die Apps in der Leiste, von oben nach unten.
const APPS: [(Feature, IconName, &str); 4] = [
    (Feature::Timeline, IconName::LayoutDashboard, "app-timeline"),
    (Feature::Chat, IconName::MessageSquare, "app-chat"),
    (Feature::Files, IconName::Folder, "app-files"),
    (Feature::Cinema, IconName::Clapperboard, "app-cinema"),
];

/// So heisst die App im Tooltip der Leiste.
fn feature_label(feature: Feature) -> Cow<'static, str> {
    match feature {
        Feature::Timeline => t!("ui_mod.timeline"),
        Feature::Chat => t!("ui_mod.chat"),
        Feature::Files => t!("ui_mod.files"),
        Feature::Cinema => t!("ui_mod.cinema"),
    }
}
/// Der seitliche Rand fuer den Inhalt einer App.
fn app_inset(narrow: bool) -> gpui_kit::Pixels {
    layout::app_inset(narrow)
}

/// Das Fenster des Clients.
pub struct ClientView {
    client: Client,
    tree: TreeState,
    chat: Entity<ChatPane>,
    cinema_ui: cinema::CinemaUi,
    /// Der Player fuer Videos in Chat und Timeline.
    clip_pane: Entity<clip::ClipPane>,
    narrow_tab: sidebar::NarrowTab,
    feature: Feature,
    /// Zuletzt gezeichnete Pegel und Sprechringe.
    sound: SoundFrame,
    /// Bilder gross, ueber allem.
    viewer: Option<Entity<viewer::ImageViewer>>,
    timeline_ui: timeline::TimelineUi,
    /// Gibt Bilder frei, die lange niemand zeichnet (echo-306).
    image_cache: gpui_kit::Entity<image_cache::FrameImageCache>,
    /// Der getoente Hintergrund des Inhalts (echo-366).
    backdrop: Entity<backdrop::Backdrop>,
    docking: docking::Docking,
    /// Wessen Karte neben dem Privatchat schon geholt ist.
    partner_card: Option<String>,
    subscriptions: Vec<Subscription>,
}

impl std::fmt::Debug for ClientView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClientView")
            .field("client", &self.client)
            .finish_non_exhaustive()
    }
}

impl ClientView {
    pub fn new(client: Client, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let chat = cx.new(|cx| ChatPane::new(window, cx));
        let sent = cx.subscribe_in(
            &chat,
            window,
            |this, _, event: &chat::ChatEvent, window, cx| {
                if let chat::ChatEvent::View { images, index } = event {
                    this.open_viewer(images.clone(), *index, window, cx);
                } else {
                    this.on_chat(event);
                }
                cx.notify();
            },
        );
        let appearance = cx.observe_window_appearance(window, |this, window, cx| {
            this.apply_theme(window, cx);
        });
        let activation = cx.observe_window_activation(window, |this, window, cx| {
            this.on_activation(window.is_window_active(), cx);
        });
        let closing = cx.entity().downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            closing.update(cx, ClientView::should_close).unwrap_or(true)
        });
        person_card::install(cx.entity().downgrade(), cx);
        let docking = docking::Docking::new(client.settings().docked, docking::native(window));
        // Die Leiste erst, wenn das Hauptfenster steht.
        cx.defer_in(window, |this, _, cx| this.sync_dock(cx));
        let cinema_ui = cinema::CinemaUi::new(client.cinema_volume(), window, cx);
        let clip_pane = clip::install(cx.entity().downgrade(), cx);
        let mut view = Self {
            client,
            tree: TreeState::default(),
            chat,
            cinema_ui,
            clip_pane,
            narrow_tab: sidebar::NarrowTab::default(),
            feature: Feature::default(),
            sound: SoundFrame::default(),
            viewer: None,
            timeline_ui: timeline::TimelineUi::new(window, cx),
            image_cache: image_cache::FrameImageCache::new(cx),
            backdrop: cx.new(|_| backdrop::Backdrop::default()),
            docking,
            partner_card: None,
            subscriptions: vec![sent, appearance, activation],
        };
        palette::install(cx);
        view.apply_theme(window, cx);
        view
    }

    /// Weckt die Ansicht, wenn die Session etwas meldet, und laesst Pegel
    /// nachlaufen, solange Ton da ist. Endet mit dem Fenster.
    pub fn watch(&self, wake: Arc<Notify>, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            loop {
                wake.notified().await;
                if pump(&this, cx).is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(METER_REFRESH).await;
                let running = this.update_in(cx, |this, window, cx| {
                    this.dock_tick(cx);
                    // Der Punkt in der App-Leiste wechselt die Farbe.
                    if this.client.refresh_link_level() {
                        cx.notify();
                    }
                    // Fortschritt und fertige Uebertragungen kommen nicht als
                    // Ereignis der Session.
                    if this.client.transferring() {
                        this.pump(window, cx);
                    } else if this.client.sound_running() || this.sound != SoundFrame::default() {
                        // Nur zeichnen, was sich sichtbar aendert.
                        let frame = this.client.sound_frame();
                        if frame != this.sound {
                            this.sound = frame;
                            cx.notify();
                        }
                    }
                });
                if running.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Leert die Session und zeigt, was dabei herauskam.
    pub fn pump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.client.pump();
        if !self.client.connected() {
            self.partner_card = None;
        }
        // Die neue Version liegt bereit (echo-358): sie startet, diese endet.
        if self.client.take_restart_due() && self.client.restart_after_update() {
            cx.quit();
            return;
        }
        portraits::install(
            self.client.profiles().avatars(),
            self.client.image_loader(),
            cx,
        );
        self.show_notices(window, cx);
        for prompt in self.client.take_prompts() {
            dialogs::open_prompt(prompt, cx.entity(), window, cx);
        }
        self.notify_popout(cx);
        cx.notify();
    }

    /// Oeffnet, was `scene` verlangt (fuer `--shot`).
    pub fn open_scene(&mut self, scene: Scene, window: &mut Window, cx: &mut Context<Self>) {
        // Die Aufnahmen vor der Timeline zeigen den Chat.
        self.feature = if matches!(scene, Scene::Timeline | Scene::Thread) {
            Feature::Timeline
        } else {
            Feature::Chat
        };
        match scene {
            Scene::Thread => {
                self.narrow_tab = sidebar::NarrowTab::App;
                let first = self.client.timeline().posts().first().map(|p| p.id);
                if let Some(post) = first {
                    Self::open_thread(post, window, cx);
                }
            }
            Scene::Live => {}
            Scene::Connect => self.open_connect(window, cx),
            Scene::Settings => self.open_settings(window, cx),
            Scene::Connection => connection::open(cx.entity().downgrade(), window, cx),
            Scene::Vpn => vpn::open(cx.entity().downgrade(), window, cx),
            Scene::Timeline | Scene::NarrowChat => self.narrow_tab = sidebar::NarrowTab::App,
            Scene::Viewer => {
                self.narrow_tab = sidebar::NarrowTab::App;
                let images = self.client.ready_images();
                self.open_viewer(images, 1, window, cx);
            }
            Scene::Video { large } => {
                self.narrow_tab = sidebar::NarrowTab::App;
                let pane = self.clip_pane.clone();
                window.defer(cx, move |window, cx| {
                    pane.update(cx, |p, cx| {
                        if large {
                            p.set_large(true, window, cx);
                        } else {
                            p.show_controls(window, cx);
                        }
                    });
                });
            }
            Scene::Emojis => emoji_dialog::open(&cx.entity(), window, cx),
            Scene::React => {
                self.narrow_tab = sidebar::NarrowTab::App;
                let last = self
                    .client
                    .chat()
                    .visible()
                    .filter(|(_, l)| l.images.is_empty() && l.seq > 0)
                    .last()
                    .map(|(_, l)| (l.archive.clone(), l.seq));
                if let Some(key) = last {
                    self.chat.update(cx, |pane, cx| pane.pick(key, window, cx));
                }
            }
            Scene::Files => {
                self.narrow_tab = sidebar::NarrowTab::App;
                self.show_feature(Feature::Files, cx);
            }
            Scene::Screen | Scene::Cinema | Scene::CinemaEmpty => {
                self.narrow_tab = sidebar::NarrowTab::App;
                self.show_feature(Feature::Cinema, cx);
            }
            Scene::Dock => self.open_dock(window, cx),
            Scene::Private => self.open_demo_chat(),
            Scene::Person => {
                self.open_demo_chat();
                let owner = cx.entity();
                if let Some((key, name)) = self.private_partner() {
                    window.defer(cx, move |window, cx| {
                        person_card::open(&owner, (&key, &name), window, cx);
                    });
                }
            }
            Scene::OwnProfile => {
                // Der Dialog liest die Ansicht; die ist hier noch in Arbeit.
                let owner = cx.entity();
                window.defer(cx, move |window, cx| {
                    profile_dialog::open(&owner, window, cx);
                });
            }
            Scene::ServerPicture => {
                let owner = cx.entity();
                window.defer(cx, move |window, cx| {
                    server_picture::open(&owner, window, cx);
                });
            }
            Scene::Ban => {
                let snapshot = self.client.snapshot();
                if let Some(c) = snapshot
                    .clients
                    .iter()
                    .find(|c| c.id != snapshot.own_client_id)
                {
                    people_dialog::open_ban(cx.entity(), c.id, c.name.clone(), window, cx);
                }
            }
            Scene::Channel => {
                let snapshot = self.client.snapshot();
                if let Some(channel) = snapshot.own_channel().cloned() {
                    let may_deep = crate::channels::rights(&snapshot, &channel).set_deep;
                    channel_dialog::open_edit(cx.entity(), &channel, may_deep, window, cx);
                }
            }
        }
    }

    /// Oeffnet einen Privatchat (fuer `--shot`).
    fn open_demo_chat(&mut self) {
        self.narrow_tab = sidebar::NarrowTab::App;
        self.client.open_demo_chat();
        self.load_partner();
    }

    /// Zeigt einen Dialog fuer eine Rueckfrage (fuer `--shot`).
    pub fn open_prompt(&mut self, prompt: Prompt, window: &mut Window, cx: &mut Context<Self>) {
        dialogs::open_prompt(prompt, cx.entity(), window, cx);
    }

    fn show_notices(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for notice in self.client.take_notices() {
            window.push_notification(notification(&notice), cx);
        }
    }

    /// Der Hintergrund in der Akzentfarbe; hell und im Kino bleibt alles
    /// neutral.
    fn tinted_backdrop(&self, cx: &mut Context<Self>) -> Option<Entity<backdrop::Backdrop>> {
        let accent = self.client.settings().accent;
        self.backdrop.update(cx, |b, cx| b.set_accent(accent, cx));
        let shown = cx.theme().is_dark() && self.feature != Feature::Cinema;
        (accent.is_some() && shown).then(|| self.backdrop.clone())
    }

    /// Hell oder dunkel nach Einstellung und System.
    fn apply_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let system_dark = matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        let mode = if self.client.settings().appearance.is_dark(system_dark) {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        };
        // Auch bei gleichem Modus: erst `change` laedt das dunkelgraue
        // Theme, das `palette::install` hinterlegt hat.
        Theme::change(mode, Some(window), cx);
    }

    fn on_chat(&mut self, event: &chat::ChatEvent) {
        match event {
            chat::ChatEvent::Send(text) => self.client.send(text.clone()),
            chat::ChatEvent::Activate(index) => self.client.activate_conversation(*index),
            chat::ChatEvent::Close(index) => self.client.close_conversation(*index),
            chat::ChatEvent::SendMedia(paths) => self.client.send_media(paths),
            chat::ChatEvent::CancelUploads => self
                .client
                .cancel_uploads(crate::upload_batch::UploadTarget::Chat),
            chat::ChatEvent::LoadOlder => self.client.load_older(),
            chat::ChatEvent::React {
                archive,
                seq,
                emoji,
                on,
            } => self.client.react(archive.clone(), *seq, emoji.clone(), *on),
            // Braucht das Fenster; `new` faengt es vorher ab.
            chat::ChatEvent::View { .. } => {}
        }
    }

    /// Bilder gross ueber dem ganzen Fenster.
    pub(super) fn open_viewer(
        &mut self,
        images: Vec<PathBuf>,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if images.is_empty() {
            return;
        }
        let viewer = cx.new(|cx| viewer::ImageViewer::new(images, index, window, cx));
        let closed = cx.subscribe(&viewer, |this, _, _: &viewer::Closed, cx| {
            this.viewer = None;
            cx.notify();
        });
        self.subscriptions.push(closed);
        self.viewer = Some(viewer);
    }

    pub(crate) fn client(&self) -> &Client {
        &self.client
    }

    pub(crate) fn client_mut(&mut self) -> &mut Client {
        &mut self.client
    }

    fn open_connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let defaults = self.client.connect_defaults();
        dialogs::open_connect(cx.entity(), defaults, window, cx);
    }

    fn open_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let monitors = self.docking.monitors().to_vec();
        // Hier, nicht im Dialog: die Ansicht ist gerade in Arbeit, ein
        // zweites `update` auf sie bricht GPUI ab.
        self.docking.state.configuring(true);
        dock_dialog::open(cx.entity(), monitors, window, cx);
    }

    fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let start = settings::Start {
            settings: self.client.settings().clone(),
            inputs: self.client.devices(Direction::Capture),
            outputs: self.client.devices(Direction::Render),
        };
        settings::open(cx.entity(), start, window, cx);
    }

    fn show_feature(&mut self, feature: Feature, cx: &mut Context<Self>) {
        self.feature = feature;
        self.narrow_tab = sidebar::NarrowTab::App;
        match feature {
            Feature::Timeline | Feature::Chat | Feature::Cinema => {
                self.client.hide_files();
            }
            Feature::Files => self.client.show_files(),
        }
        self.client.pump();
        cx.notify();
    }

    /// Bringt einen Stream auf die Buehne des Kinos.
    pub(super) fn open_stream(&mut self, stream: u16, window: &mut Window, cx: &mut Context<Self>) {
        self.client.play_stream(stream);
        self.cinema_ui.show_overview(false, window, cx);
        self.show_feature(Feature::Cinema, cx);
        self.after_change(window, cx);
    }

    /// Ein Symbol-Knopf der App-Leiste (breit oder schmal), optional mit
    /// gruenem Live-Punkt.
    fn nav_button(
        item: NavItem,
        narrow: bool,
        on_click: impl Fn(&mut Self, &gpui_kit::ClickEvent, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let (button_size, icon_size) = if narrow {
            (layout::APP_BUTTON_NARROW, layout::APP_ICON_NARROW)
        } else {
            (layout::APP_BUTTON, layout::APP_ICON)
        };
        let button = Button::new(item.id)
            .icon(Icon::new(item.icon).size(px(icon_size)))
            .w(px(button_size))
            .h(px(button_size))
            .when(item.selected, ButtonVariants::primary)
            .when(!item.selected, ButtonVariants::ghost)
            .tooltip(item.tooltip)
            .on_click(cx.listener(on_click));
        div()
            .relative()
            .child(button)
            .when(item.live, |slot| {
                slot.child(
                    div()
                        .absolute()
                        .top_0p5()
                        .right_0p5()
                        .size(px(layout::LIVE_DOT))
                        .rounded_full()
                        .bg(cx.theme().success)
                        .border_1()
                        .border_color(if narrow {
                            cx.theme().sidebar
                        } else {
                            cx.theme().tab_bar
                        }),
                )
            })
            .when_some(item.progress, |slot, percent| {
                slot.child(
                    ProgressCircle::new("nav-progress")
                        .value(percent)
                        .color(cx.theme().success)
                        .absolute()
                        .bottom_0()
                        .right_0()
                        .size(px(layout::NAV_RING)),
                )
            })
            .into_any_element()
    }

    /// Die Apps als senkrechte Leiste ganz links aussen (Desktop).
    fn app_rail(&self, has_live_stream: bool, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let mut bar = v_flex()
            .h_full()
            .w(px(layout::APP_BAR_W))
            .pt(px(layout::APP_BAR_TOP_PAD))
            .pb(px(layout::APP_BAR_BOTTOM_PAD))
            .border_r_1()
            .flex_none()
            .items_center()
            .gap_1p5()
            .border_color(cx.theme().sidebar_border)
            .bg(cx.theme().tab_bar);
        for (feature, icon, id) in APPS {
            bar = bar.child(Self::nav_button(
                NavItem {
                    id,
                    icon,
                    tooltip: self.nav_tooltip(feature),
                    selected: self.feature == feature,
                    live: feature == Feature::Cinema && has_live_stream,
                    progress: self.nav_progress(feature),
                },
                false,
                move |this, _, _, cx| this.show_feature(feature, cx),
                cx,
            ));
        }
        bar.child(div().flex_1())
            .children(vpn::button(self, layout::APP_BUTTON, layout::APP_ICON, cx))
            .child(connection::dot_button(self, layout::APP_BUTTON, cx))
            .into_any_element()
    }

    /// Ring am Datei-Symbol, solange etwas hoch- oder heruntergeht.
    fn nav_progress(&self, feature: Feature) -> Option<f32> {
        (feature == Feature::Files)
            .then(|| self.client.activity().percent())
            .flatten()
    }

    /// Der Name einer App, bei den Dateien samt laufenden Uebertragungen.
    fn nav_tooltip(&self, feature: Feature) -> Cow<'static, str> {
        let name = feature_label(feature);
        let activity = (feature == Feature::Files)
            .then(|| self.client.activity().label())
            .flatten();
        match activity {
            Some(activity) => format!("{name} · {activity}").into(),
            None => name,
        }
    }

    /// Eine einzige waagerechte Icon-Leiste im schmalen Fenster: Kanaele
    /// zusammen mit allen Apps (Timeline, Chat, Dateien, Kino).
    fn narrow_nav_bar(
        &self,
        has_live_stream: bool,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let mut bar = h_flex()
            .w_full()
            .h(px(layout::APP_BAR_NARROW_H))
            .px_3()
            .border_b_1()
            .flex_none()
            .items_center()
            .gap_1p5()
            .border_color(cx.theme().sidebar_border)
            .bg(cx.theme().sidebar)
            .child(Self::nav_button(
                NavItem {
                    id: "nav-channels",
                    icon: IconName::Hash,
                    tooltip: t!("ui_sidebar.channels"),
                    selected: self.narrow_tab == sidebar::NarrowTab::Channels,
                    live: false,
                    progress: None,
                },
                true,
                |this, _, _, cx| {
                    this.narrow_tab = sidebar::NarrowTab::Channels;
                    cx.notify();
                },
                cx,
            ));
        for (feature, icon, id) in APPS {
            bar = bar.child(Self::nav_button(
                NavItem {
                    id,
                    icon,
                    tooltip: self.nav_tooltip(feature),
                    selected: self.narrow_tab == sidebar::NarrowTab::App && self.feature == feature,
                    live: feature == Feature::Cinema && has_live_stream,
                    progress: self.nav_progress(feature),
                },
                true,
                move |this, _, _, cx| this.show_feature(feature, cx),
                cx,
            ));
        }
        bar.child(div().flex_1())
            .children(vpn::button(
                self,
                layout::APP_BUTTON_NARROW,
                layout::APP_ICON_NARROW,
                cx,
            ))
            .child(connection::dot_button(self, layout::APP_BUTTON_NARROW, cx))
            .into_any_element()
    }

    /// Nach einer Aenderung, die Meldungen oder das Aussehen betrifft.
    fn after_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_theme(window, cx);
        self.pump(window, cx);
    }
}

struct NavItem {
    id: &'static str,
    icon: IconName,
    tooltip: Cow<'static, str>,
    selected: bool,
    live: bool,
    /// Fortschritt laufender Uebertragungen, 0 bis 100.
    progress: Option<f32>,
}

fn pump(this: &WeakEntity<ClientView>, cx: &mut AsyncWindowContext) -> anyhow::Result<()> {
    this.update_in(cx, ClientView::pump)
}

fn notification(notice: &Notice) -> Notification {
    let kind = match notice.intent {
        Intent::Info => NotificationType::Info,
        Intent::Success => NotificationType::Success,
        Intent::Warning => NotificationType::Warning,
        Intent::Error => NotificationType::Error,
    };
    Notification::new()
        .title(notice.title.clone())
        .message(notice.body.clone())
        .with_type(kind)
        .autohide(notice.duration.is_some())
}

impl Render for ClientView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.image_cache
            .update(cx, |cache, cx| cache.sweep(window, cx));
        let clip = self.prepare_clip(window, cx);
        let layout = self.layout(window, cx);
        let streams = self.client.video_streams();
        let cinema_fullscreen = cinema::render_fullscreen(self, &streams, window, cx);
        let content = div()
            .image_cache(self.image_cache.clone())
            .flex_1()
            .min_h_0()
            .w_full()
            .relative()
            .child(layout)
            .when_some(cinema_fullscreen, |root, overlay| {
                root.child(deferred(overlay).with_priority(9))
            })
            .when_some(clip, |root, clip| {
                root.child(deferred(clip).with_priority(10))
            })
            .when_some(self.viewer.clone(), |root, viewer| {
                // Ueber Root-Sheets, damit Bilder aus dem Thread-Drawer
                // nicht hinter dem Drawer aufgehen.
                root.child(deferred(viewer).with_priority(10))
            });
        // Eigene Fensterleiste statt der nativen (echo-356): Ziehen, Knoepfe
        // und Linux-Rahmen kommen aus gpui-kit, echo setzt nur die Farben.
        window_border().child(v_flex().size_full().child(title_bar(cx)).child(content))
    }
}

/// Die Fensterleiste ueber allem: flach in der Farbe der App-Leiste, damit
/// sie mit ihr eine Flaeche bildet, links der Name.
pub(super) fn title_bar(cx: &App) -> TitleBar {
    TitleBar::new()
        .bg(cx.theme().title_bar)
        .border_color(cx.theme().title_bar_border)
        .child(
            div()
                .text_xs()
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .text_color(cx.theme().muted_foreground)
                .child("echo"),
        )
}

impl ClientView {
    /// Kanalkopf und Inhalt der gewaehlten App. Breit steht der Kopf in der
    /// Top-Navigation, schmal ueber dem Inhalt (echo-348).
    fn connected_main(
        &mut self,
        snapshot: &echo_core::ServerSnapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (gpui_kit::AnyElement, gpui_kit::AnyElement) {
        self.chat
            .update(cx, |pane, cx| pane.sync(&self.client, window, cx));
        self.timeline_ui.sync_emojis(&self.client, cx);
        let narrow = crate::dock::is_narrow(f32::from(window.viewport_size().width));
        let streams = self.client.video_streams();
        let stream_btn = (self.feature != Feature::Cinema)
            .then(|| cinema::header_button(&streams, self.client.watched_stream(), narrow, cx))
            .flatten();
        let pending = self.client.pending_approvals();
        let approval_btn =
            (pending > 0 && crate::people::may_manage_approvals(snapshot)).then(|| {
                let owner = cx.entity();
                let label = if narrow {
                    pending.to_string()
                } else {
                    t!("ui_approvals.header_badge", count = pending).into_owned()
                };
                Button::new("header-approvals")
                    .warning()
                    .small()
                    .icon(IconName::Bell)
                    .label(label)
                    .tooltip(t!("ui_approvals.title"))
                    .on_click(move |_, window, cx| approvals_dialog::open(&owner, window, cx))
                    .into_any_element()
            });
        // Die erste Seite holt, wer die Timeline sieht; `want_page`
        // verhindert, dass sie doppelt unterwegs ist.
        let timeline = self.client.timeline();
        if self.feature == Feature::Timeline
            && (!timeline.loaded() || self.timeline_ui.wants_older(timeline))
        {
            self.client.load_posts();
        }
        let body = match self.feature {
            Feature::Timeline => timeline::render(self, window, cx),
            Feature::Chat => self.chat.clone().into_any_element(),
            Feature::Files => files::render(self, narrow, cx),
            Feature::Cinema => cinema::render(self, &streams, narrow, window, cx),
        };
        for path in self.client.take_opened() {
            cx.open_with_system(&path);
        }
        let actions =
            (self.feature == Feature::Files).then(|| files::header_actions(self, narrow, cx));
        self.load_partner();
        let (header, body) = if let Some((key, name)) = self.private_partner() {
            self.private_page((&key, &name), approval_btn, window, cx)
        } else {
            let buttons = match (approval_btn, stream_btn) {
                (Some(a), Some(s)) => Some(h_flex().gap_2().child(a).child(s).into_any_element()),
                (a, s) => a.or(s),
            };
            let header = welcome::channel_header(snapshot, buttons, actions, narrow, cx);
            (header.into_any_element(), body)
        };
        // Die Apps fuellen ihren Platz mit `flex_1`; das greift nur in einer
        // Flex-Spalte.
        let body = v_flex()
            .size_full()
            .min_h_0()
            .min_w_0()
            .relative()
            .bg(palette::content(cx))
            .children(self.tinted_backdrop(cx))
            .child(body)
            .into_any_element();
        (header, body)
    }

    /// Der Inhalt mit dem Kanalkopf darueber, breit die rechte Haelfte der
    /// Top-Navigation.
    fn under_channel_header(
        header: Option<gpui_kit::AnyElement>,
        body: gpui_kit::AnyElement,
        cx: &Context<Self>,
    ) -> gpui_kit::AnyElement {
        v_flex()
            .size_full()
            .min_w_0()
            .children(header.map(|header| {
                div()
                    .border_b_1()
                    .border_color(cx.theme().sidebar_border)
                    .bg(cx.theme().sidebar)
                    .child(header)
            }))
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }

    /// Eine Seite ueber die ganze Breite.
    fn page(page: gpui_kit::AnyElement, cx: &Context<Self>) -> gpui_kit::AnyElement {
        div()
            .id("client")
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(page)
            .into_any_element()
    }

    /// Die gemerkte Breite des Baums fuer dieses Fenster.
    fn saved_tree_width(&self, window_width: gpui_kit::Pixels) -> gpui_kit::Pixels {
        let share = self.client.settings().tree_share;
        #[allow(clippy::cast_possible_truncation)] // Anteil 0.1 bis 0.7.
        px((f32::from(window_width) * share as f32).clamp(MIN_SIDEBAR, MAX_SIDEBAR))
    }

    /// Alles ausser der Bildansicht, die darueber liegt.
    fn layout(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let snapshot = self.client.snapshot();
        let connected = self.client.connected();
        let has_live_stream = !self.client.video_streams().is_empty()
            || self.client.hosting_cinema()
            || self.client.sharing()
            || self.client.sharing_radio();
        // Leer ausser beim Verbinden; den Server-Block gibt es dann noch nicht.
        let status = self.client.server_info(&snapshot).status();
        let (channel_header, main) = if connected {
            let (header, body) = self.connected_main(&snapshot, window, cx);
            (Some(header), body)
        } else {
            (
                None,
                welcome::render(&self.client, status, cx).into_any_element(),
            )
        };
        let width = window.viewport_size().width;
        let narrow = crate::dock::is_narrow(f32::from(width));
        // Ohne Verbindung gibt es keinen Baum und keinen Server: nur die
        // Startseite mit den Favoriten (echo-348).
        if !connected {
            return Self::page(main, cx);
        }
        if narrow {
            let tabs = self.narrow_nav_bar(has_live_stream, cx);
            let content = v_flex()
                .size_full()
                .min_h_0()
                .children(channel_header.map(|header| {
                    div()
                        .border_b_1()
                        .border_color(cx.theme().sidebar_border)
                        .child(header)
                }))
                .child(div().flex_1().min_h_0().child(main))
                .into_any_element();
            let narrow = Some(sidebar::NarrowMain { tabs, content });
            let page = sidebar::render(self, &snapshot, narrow, window, cx);
            return Self::page(page, cx);
        }
        let side = self.saved_tree_width(width);
        // Die Top-Navigation sind die Koepfe beider Spalten des Splitters
        // (echo-348): links der Server ueber dem Baum, rechts der Kanal ueber
        // dem Inhalt. So teilen sie sich die Kante, auch beim Ziehen.
        let main = Self::under_channel_header(channel_header, main, cx);
        let sidebar = sidebar::render(self, &snapshot, None, window, cx);
        let apps = connected.then(|| self.app_rail(has_live_stream, cx));
        let view = cx.entity().downgrade();
        h_flex()
            .id("client")
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .children(apps)
            .child(
                v_flex().flex_1().min_w_0().h_full().child(
                    div().flex_1().min_h_0().w_full().child(
                        h_resizable("split")
                            .with_handle_appearance(layout::split_handle())
                            .on_resize(move |state, window, cx| {
                                let total = f32::from(window.viewport_size().width);
                                let Some(first) = state.read(cx).sizes().first().copied() else {
                                    return;
                                };
                                if total > 0.0 {
                                    let share = f64::from(f32::from(first) / total);
                                    // Das Fenster kann schon zu sein; dann gibt es nichts zu merken.
                                    let _ = view.update(cx, |this, _| {
                                        this.client.set_tree_share(share);
                                    });
                                }
                            })
                            .child(
                                resizable_panel()
                                    .size(side)
                                    .size_range(px(MIN_SIDEBAR)..px(MAX_SIDEBAR))
                                    .child(sidebar),
                            )
                            .child(resizable_panel().child(div().size_full().child(main))),
                    ),
                ),
            )
            .into_any_element()
    }
}
