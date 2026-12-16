//! Die Oberflaeche auf gpui-kit (echo-260): links die Seitenleiste mit
//! Server, Baum und einem selbst, rechts die Begruessung oder Kanal und
//! Chat, darueber Dialoge und Meldungen. [`ClientView`] besitzt den
//! [`Client`]; was der Client meldet, zeigt sie, was der Nutzer tut, ruft
//! sie dort auf. Gezeichnet wird nur, wenn die Session oder der Ton weckt.

mod channel_dialog;
mod chat;
mod cinema;
mod dialogs;
mod dock_dialog;
mod docking;
mod drag;
mod edge;
mod emoji_dialog;
mod emoji_picker;
mod files;
mod image_cache;
mod layout;
pub(crate) mod palette;
mod people_dialog;
mod person_menu;
mod posts;
mod timeline;
mod viewer;

pub use edge::EdgeBar;
mod screen;
mod settings;
mod sidebar;
mod tree;
mod typography;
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
use gpui_kit::component::{
    ActiveTheme as _, Theme, ThemeMode, WindowExt as _, h_flex, h_resizable, resizable_panel,
    v_flex,
};
use gpui_kit::{
    AppContext as _, AsyncWindowContext, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, Subscription, WeakEntity, Window, WindowAppearance,
    deferred, div, prelude::FluentBuilder as _, px,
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
    /// So, wie die Verbindung gerade ist.
    Live,
    /// Der Dialog "Mit Server verbinden" ist offen.
    Connect,
    /// Die Einstellungen sind offen.
    Settings,
    /// Im schmalen Fenster ist der Chat-Reiter gewaehlt.
    NarrowChat,
    /// Der Dialog zum Andocken ist offen.
    Dock,
    /// "Kanal bearbeiten" fuer den eigenen Kanal ist offen.
    Channel,
    /// "Bannen" fuer die erste andere Person ist offen.
    Ban,
    /// Der Dateibereich ist gewaehlt (im schmalen Fenster mit dem
    /// Chat-Reiter).
    Files,
    /// Die Bildschirm-App ist offen.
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
    /// Geteilte Bildschirme im Kanal als eigene App statt angeklebt ueber dem Inhalt.
    Screen,
    /// Gemeinsames Kino (WatchTogether).
    Cinema,
}

/// Die Apps in der Leiste, von oben nach unten.
const APPS: [(Feature, IconName, &str); 5] = [
    (Feature::Timeline, IconName::LayoutDashboard, "app-timeline"),
    (Feature::Chat, IconName::MessageSquare, "app-chat"),
    (Feature::Files, IconName::Folder, "app-files"),
    (Feature::Screen, IconName::Monitor, "app-screen"),
    (Feature::Cinema, IconName::Clapperboard, "app-cinema"),
];

/// So heisst die App im Tooltip der Leiste.
fn feature_label(feature: Feature) -> Cow<'static, str> {
    match feature {
        Feature::Timeline => t!("ui_mod.timeline"),
        Feature::Chat => t!("ui_mod.chat"),
        Feature::Files => t!("ui_mod.files"),
        Feature::Screen => t!("ui_mod.screen"),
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
    stage: screen::StageImage,
    cinema_ui: cinema::CinemaUi,
    narrow_tab: sidebar::NarrowTab,
    feature: Feature,
    /// Zuletzt gezeichnete Pegel und Sprechringe.
    sound: SoundFrame,
    /// Bilder gross, ueber allem.
    viewer: Option<Entity<viewer::ImageViewer>>,
    timeline_ui: timeline::TimelineUi,
    /// Gibt Bilder frei, die lange niemand zeichnet (echo-306).
    image_cache: gpui_kit::Entity<image_cache::FrameImageCache>,
    docking: docking::Docking,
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
        let docking = docking::Docking::new(client.settings().docked, docking::native(window));
        // Die Leiste erst, wenn das Hauptfenster steht.
        cx.defer_in(window, |this, _, cx| this.sync_dock(cx));
        let cinema_ui = cinema::CinemaUi::new(client.cinema_volume(), cx);
        let mut view = Self {
            client,
            tree: TreeState::default(),
            chat,
            stage: screen::StageImage::default(),
            cinema_ui,
            narrow_tab: sidebar::NarrowTab::default(),
            feature: Feature::default(),
            sound: SoundFrame::default(),
            viewer: None,
            timeline_ui: timeline::TimelineUi::new(window, cx),
            image_cache: image_cache::FrameImageCache::new(cx),
            docking,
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
        self.show_notices(window, cx);
        for prompt in self.client.take_prompts() {
            dialogs::open_prompt(prompt, cx.entity(), window, cx);
        }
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
                self.narrow_tab = sidebar::NarrowTab::Chat;
                let first = self.client.timeline().posts().first().map(|p| p.id);
                if let Some(post) = first {
                    Self::open_thread(post, window, cx);
                }
            }
            Scene::Live => {}
            Scene::Connect => self.open_connect(window, cx),
            Scene::Settings => self.open_settings(window, cx),
            Scene::Timeline | Scene::NarrowChat => self.narrow_tab = sidebar::NarrowTab::Chat,
            Scene::Viewer => {
                self.narrow_tab = sidebar::NarrowTab::Chat;
                let images = self.client.ready_images();
                self.open_viewer(images, 1, window, cx);
            }
            Scene::Emojis => emoji_dialog::open(&cx.entity(), window, cx),
            Scene::React => {
                self.narrow_tab = sidebar::NarrowTab::Chat;
                let last = self
                    .client
                    .chat()
                    .visible()
                    .filter(|(_, l)| l.image.is_none() && l.seq > 0)
                    .last()
                    .map(|(_, l)| (l.archive.clone(), l.seq));
                if let Some(key) = last {
                    self.chat.update(cx, |pane, cx| pane.pick(key, window, cx));
                }
            }
            Scene::Files => {
                self.narrow_tab = sidebar::NarrowTab::Chat;
                self.show_feature(Feature::Files, cx);
            }
            Scene::Screen => {
                self.narrow_tab = sidebar::NarrowTab::Chat;
                self.show_feature(Feature::Screen, cx);
            }
            Scene::Cinema | Scene::CinemaEmpty => {
                self.narrow_tab = sidebar::NarrowTab::Chat;
                self.show_feature(Feature::Cinema, cx);
            }
            Scene::Dock => self.open_dock(window, cx),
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
                if let Some(channel) = self.client.snapshot().own_channel().cloned() {
                    channel_dialog::open_edit(cx.entity(), &channel, window, cx);
                }
            }
        }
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
            chat::ChatEvent::SendImages(paths) => self.client.send_images(paths.clone()),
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
        match feature {
            Feature::Timeline | Feature::Chat | Feature::Screen | Feature::Cinema => {
                self.client.hide_files();
            }
            Feature::Files => self.client.show_files(),
        }
        self.client.pump();
        cx.notify();
    }

    /// Schaut einem Bildschirm zu und wechselt direkt in die Bildschirm-App.
    pub(super) fn open_screen(&mut self, stream: u16, window: &mut Window, cx: &mut Context<Self>) {
        self.client.watch_screen(Some(stream));
        self.show_feature(Feature::Screen, cx);
        self.after_change(window, cx);
    }

    /// Schaut einem Kinofilm zu und wechselt direkt in die Kino-App.
    pub(super) fn open_cinema_stream(
        &mut self,
        stream: u16,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.client.hosting_cinema() {
            self.client.watch_cinema(Some(stream));
        }
        self.show_feature(Feature::Cinema, cx);
        self.after_change(window, cx);
    }

    /// Die Apps als Leiste: senkrecht zwischen Kanalbaum und Inhalt (wie
    /// die Serverliste bei Discord), im schmalen Fenster als Zeile oben.
    fn app_bar(
        &self,
        narrow: bool,
        has_live_screen: bool,
        has_live_cinema: bool,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let (button_size, icon_size) = if narrow {
            (layout::APP_BUTTON_NARROW, layout::APP_ICON_NARROW)
        } else {
            (layout::APP_BUTTON, layout::APP_ICON)
        };
        let bar = if narrow {
            h_flex()
                .w_full()
                .h(px(layout::APP_BAR_NARROW_H))
                .px(app_inset(true))
                .border_b_1()
        } else {
            v_flex()
                .h_full()
                .w(px(layout::APP_BAR_W))
                .pt(px(layout::APP_BAR_TOP_PAD))
                .pb_2()
                .border_r_1()
        };
        let mut bar = bar
            .flex_none()
            .items_center()
            .gap_1p5()
            .border_color(cx.theme().border)
            .bg(cx.theme().sidebar);
        for (feature, icon, id) in APPS {
            let selected = self.feature == feature;
            let live = (feature == Feature::Screen && has_live_screen)
                || (feature == Feature::Cinema && has_live_cinema);
            let button = Button::new(id)
                .icon(Icon::new(icon).size(px(icon_size)))
                .w(px(button_size))
                .h(px(button_size))
                .when(selected, ButtonVariants::primary)
                .when(!selected, ButtonVariants::ghost)
                .tooltip(feature_label(feature))
                .on_click(cx.listener(move |this, _, _, cx| this.show_feature(feature, cx)));
            bar = bar.child(div().relative().child(button).when(live, |slot| {
                slot.child(
                    div()
                        .absolute()
                        .top_0p5()
                        .right_0p5()
                        .size(px(layout::LIVE_DOT))
                        .rounded_full()
                        .bg(cx.theme().success)
                        .border_1()
                        .border_color(cx.theme().sidebar),
                )
            }));
        }
        bar.into_any_element()
    }

    /// Nach einer Aenderung, die Meldungen oder das Aussehen betrifft.
    fn after_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_theme(window, cx);
        self.pump(window, cx);
    }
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
        let layout = self.layout(window, cx);
        let cinema_streams = self.client.cinema_streams();
        let cinema_fullscreen = cinema::render_fullscreen(self, &cinema_streams, window, cx);
        div()
            .image_cache(self.image_cache.clone())
            .size_full()
            .relative()
            .child(layout)
            .when_some(cinema_fullscreen, |root, overlay| {
                root.child(deferred(overlay).with_priority(9))
            })
            .when_some(self.viewer.clone(), |root, viewer| {
                // Ueber Root-Sheets, damit Bilder aus dem Thread-Drawer
                // nicht hinter dem Drawer aufgehen.
                root.child(deferred(viewer).with_priority(10))
            })
    }
}

impl ClientView {
    fn header_stream_buttons(
        &self,
        streams: &[crate::client::ScreenStream],
        watched: Option<u16>,
        cinema_streams: &[crate::client::CinemaStream],
        watched_cinema: Option<u16>,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        let screen_btn = (self.feature != Feature::Screen)
            .then(|| screen::stream_buttons(streams, watched, narrow, cx))
            .flatten();
        let cinema_btn = (self.feature != Feature::Cinema)
            .then(|| cinema::header_button(cinema_streams, watched_cinema, narrow, cx))
            .flatten();
        match (screen_btn, cinema_btn) {
            (Some(a), Some(b)) => Some(h_flex().gap_2().child(a).child(b).into_any_element()),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }
    }

    fn connected_main(
        &mut self,
        snapshot: &echo_core::ServerSnapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        self.chat
            .update(cx, |pane, cx| pane.sync(&self.client, window, cx));
        let narrow = crate::dock::is_narrow(f32::from(window.viewport_size().width));
        let streams = self.client.screen_streams();
        let watched = self.client.watched_screen();
        let image = self.stage.update(self.client.screen_picture(), window);
        let has_live_screen = streams.iter().any(|s| !s.own) || self.client.sharing();
        let cinema_streams = self.client.cinema_streams();
        let watched_cinema = self.client.watched_cinema();
        let has_live_cinema = !cinema_streams.is_empty() || self.client.hosting_cinema();
        let buttons = self.header_stream_buttons(
            &streams,
            watched,
            &cinema_streams,
            watched_cinema,
            narrow,
            cx,
        );
        // Die erste Seite holt, wer die Timeline sieht; `want_page`
        // verhindert, dass sie doppelt unterwegs ist.
        if self.feature == Feature::Timeline && !self.client.timeline().loaded() {
            self.client.load_posts();
        }
        let body = match self.feature {
            Feature::Timeline => timeline::render(self, window, cx),
            Feature::Chat => self.chat.clone().into_any_element(),
            Feature::Files => files::render(self, narrow, cx),
            Feature::Screen => screen::render(&streams, watched, image, narrow, cx),
            Feature::Cinema => cinema::render(self, &cinema_streams, narrow, window, cx),
        };
        for path in self.client.take_opened() {
            cx.open_with_system(&path);
        }
        let apps = self.app_bar(narrow, has_live_screen, has_live_cinema, cx);
        let actions =
            (self.feature == Feature::Files).then(|| files::header_actions(self, narrow, cx));
        let header = welcome::channel_header(snapshot, buttons, actions, narrow, cx);
        let content = v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(header)
            .child(body);
        if narrow {
            v_flex()
                .size_full()
                .child(apps)
                .child(content)
                .into_any_element()
        } else {
            h_flex()
                .size_full()
                .child(apps)
                .items_start()
                .child(content.h_full())
                .into_any_element()
        }
    }

    /// Alles ausser der Bildansicht, die darueber liegt.
    fn layout(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let snapshot = self.client.snapshot();
        let main = if self.client.connected() {
            self.connected_main(&snapshot, window, cx)
        } else {
            welcome::render(self.client.favorites(), cx).into_any_element()
        };
        let width = window.viewport_size().width;
        if crate::dock::is_narrow(f32::from(width)) {
            return div()
                .id("client")
                .size_full()
                .bg(cx.theme().background)
                .text_color(cx.theme().foreground)
                .child(sidebar::render(self, &snapshot, Some(main), window, cx))
                .into_any_element();
        }
        let sidebar = sidebar::render(self, &snapshot, None, window, cx);
        let share = self.client.settings().tree_share;
        #[allow(clippy::cast_possible_truncation)] // Anteil 0.1 bis 0.7.
        let side = (f32::from(width) * share as f32).clamp(MIN_SIDEBAR, MAX_SIDEBAR);
        let view = cx.entity().downgrade();
        h_flex()
            .id("client")
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                h_resizable("split")
                    .on_resize(move |state, window, cx| {
                        let total = f32::from(window.viewport_size().width);
                        let Some(first) = state.read(cx).sizes().first().copied() else {
                            return;
                        };
                        if total > 0.0 {
                            let share = f64::from(f32::from(first) / total);
                            // Das Fenster kann schon zu sein; dann gibt es nichts zu merken.
                            let _ = view.update(cx, |this, _| this.client.set_tree_share(share));
                        }
                    })
                    .child(
                        resizable_panel()
                            .size(px(side))
                            .size_range(px(MIN_SIDEBAR)..px(MAX_SIDEBAR))
                            .child(sidebar),
                    )
                    .child(resizable_panel().child(div().size_full().child(main))),
            )
            .into_any_element()
    }
}
