//! Der Kino-Tab: Uebersicht aller Streams im Kanal ([`super::gallery`]) oder
//! die Buehne mit einem davon (echo-172). Filme haben dazu die gemeinsame
//! Transportleiste (Abspielen, Pause, +/-10 s, Zeitleiste, Tonspurwahl),
//! Host-Qualitaet, eigene Lautstaerke, echtes OS-Vollbild und ein
//! rausloesbares eigenes Videofenster ([`super::cinema_window`]).

use std::sync::Arc;
use std::time::{Duration, Instant};

use echo_media::video::{FRAME_RATES, VideoQuality};
use echo_protocol::{CinemaActionDto, CinemaCommand, CinemaStateDto};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, KeyDownEvent, MouseButton, MouseMoveEvent, ObjectFit, ParentElement as _,
    PathPromptOptions, RenderImage, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, Subscription, Window, div, img, prelude::FluentBuilder as _, px, rgb,
};
use rust_i18n::t;

use super::ClientView;
use super::cinema_window::PopoutHandle;
use super::gallery;
use super::layout;
use super::radio_dialog;
use super::screen::StageImage;
use super::typography::Typography as _;
use crate::client::{Client, StreamSource, VideoStream};
use crate::stream_stats::{StreamStats, backend_label, codec_label, format_bitrate};

pub(super) const STAGE_BAR_H: f32 = 44.0;
/// So viele Zeichen des Titels passen auf den Knopf im Kanalkopf.
const HEADER_LABEL: usize = 26;
const HEADER_LABEL_NARROW: usize = 14;
pub(super) const STREAM_DOT: f32 = 7.0;
pub(super) const SEEK_SCALE: f32 = 1_000.0;
pub(super) const VOLUME_SLIDER_W: f32 = 88.0;
pub(super) const SEEK_STEP_MS: u64 = 10_000;
const CLOCK_W: f32 = 54.0;
/// Abstand des Stream-Info-Overlays zum Buehnenrand.
const STATS_INSET: f32 = 12.0;
const STATS_MIN_W: f32 = 220.0;
const STATS_BORDER: u32 = 0x00ff_ffff;
const STATS_BORDER_ALPHA: f32 = 0.14;
const STATS_BG: u32 = 0x000b_0d12;
const STATS_BG_ALPHA: f32 = 0.84;
const STATS_LABEL: u32 = 0x00a1_a1aa;
const STATS_VALUE: u32 = 0x00f4_f4f5;
const STATS_WARN: u32 = 0x00fb_bf24;
pub(super) const THEATER_BG: u32 = 0x000b_0c10;
/// Nach so langer Mausruhe blenden sich die Leisten im Vollbild aus.
pub(super) const CONTROLS_HIDE_DELAY: Duration = Duration::from_millis(2_500);
/// Deckkraft der schwebenden Leisten ueber dem Vollbildvideo.
pub(super) const CHROME_OVERLAY_OPACITY: f32 = 0.90;

/// Haelt den gewuenschten Vollbildzustand mit dem asynchronen
/// `window.toggle_fullscreen()` von GPUI im Gleichschritt.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct FullscreenSync {
    desired: bool,
    last_actual: bool,
    pending_toggles: u8,
}

impl FullscreenSync {
    pub(super) const fn new(actual: bool) -> Self {
        Self {
            desired: actual,
            last_actual: actual,
            pending_toggles: 0,
        }
    }

    pub(super) const fn is_fullscreen(self) -> bool {
        self.desired
    }

    /// Gleicht mit `window.is_fullscreen()` ab; meldet `true`, wenn das System
    /// das Vollbild von aussen geaendert hat (z. B. Fensterknopf oder WM).
    pub(super) fn sync(&mut self, actual: bool) -> bool {
        if actual == self.last_actual {
            return false;
        }
        self.last_actual = actual;
        if self.pending_toggles > 0 {
            self.pending_toggles -= 1;
            false
        } else {
            let changed = self.desired != actual;
            self.desired = actual;
            changed
        }
    }

    /// Schaltet das echte OS-Vollbild um, falls sich der Zielzustand aendert.
    pub(super) fn set(&mut self, on: bool, window: &Window) -> bool {
        if !self.apply_set(on) {
            return false;
        }
        window.toggle_fullscreen();
        true
    }

    const fn apply_set(&mut self, on: bool) -> bool {
        if self.desired == on {
            return false;
        }
        self.desired = on;
        self.pending_toggles = self.pending_toggles.saturating_add(1);
        true
    }
}

/// Blendet die Steuerung nach Mausruhe aus, ausser bei Pause oder solange
/// der Zeiger auf einer der Leisten liegt: im Vollbild immer, im Fenster
/// beim Film, dessen Leiste wie bei YouTube im Bild liegt (echo-352).
#[derive(Debug, Clone, Default)]
pub(super) struct ControlsHide {
    last_move: Option<Instant>,
    hovering: bool,
    hide_gen: u64,
}

impl ControlsHide {
    pub(super) fn visible(&self, auto_hide: bool, paused: bool, now: Instant) -> bool {
        !auto_hide
            || paused
            || self.hovering
            || self
                .last_move
                .is_some_and(|t| now.saturating_duration_since(t) < CONTROLS_HIDE_DELAY)
    }

    pub(super) fn note_move(&mut self, now: Instant) -> u64 {
        self.last_move = Some(now);
        self.hide_gen = self.hide_gen.wrapping_add(1);
        self.hide_gen
    }

    pub(super) fn set_hover(&mut self, on: bool) {
        self.hovering = on;
    }

    pub(super) const fn is_current(&self, generation: u64) -> bool {
        self.hide_gen == generation
    }

    pub(super) fn reset(&mut self) {
        self.last_move = None;
        self.hovering = false;
    }
}

/// Zustand des rausgeloesten Videofensters.
enum PopoutState {
    Closed,
    Opening,
    Open(PopoutHandle),
}

/// UI-Zustand des Kinos in `ClientView`: Bild-Atlas, Schieberegler,
/// Vollbild und optionales Pop-out-Fenster.
pub(super) struct CinemaUi {
    stage: StageImage,
    seek_slider: Entity<SliderState>,
    volume_slider: Entity<SliderState>,
    radio_source_slider: Entity<SliderState>,
    radio_master_slider: Entity<SliderState>,
    active_radio_target: Option<(u16, String)>,
    fullscreen: FullscreenSync,
    controls: ControlsHide,
    focus: FocusHandle,
    popout: PopoutState,
    /// Der Host sieht die Uebersicht, waehrend sein Film weiterlaeuft.
    overview: bool,
    /// Blendet das Debug-/Statistik-Overlay (Codec, Bitrate, FPS, Jitter, Loss) ein.
    show_stats: bool,
    syncing_sliders: bool,
    last_duration_ms: u64,
    last_seek_permille: f32,
    last_volume_pct: f32,
    last_radio_source_pct: f32,
    last_radio_master_pct: f32,
    _subscriptions: Vec<Subscription>,
}

impl CinemaUi {
    pub(super) fn new(
        initial_volume: f32,
        window: &mut Window,
        cx: &mut Context<ClientView>,
    ) -> Self {
        let initial_pct = (initial_volume * 100.0).round().clamp(0.0, 100.0);
        let seek_slider = cx.new(|_| {
            SliderState::new()
                .min(0.0)
                .max(SEEK_SCALE)
                .step(1.0)
                .default_value(0.0)
        });
        let volume_slider = cx.new(|_| {
            SliderState::new()
                .min(0.0)
                .max(100.0)
                .step(1.0)
                .default_value(initial_pct)
        });
        let radio_source_slider = cx.new(|_| {
            SliderState::new()
                .min(0.0)
                .max(100.0)
                .step(1.0)
                .default_value(100.0)
        });
        let radio_master_slider = cx.new(|_| {
            SliderState::new()
                .min(0.0)
                .max(100.0)
                .step(1.0)
                .default_value(60.0)
        });
        let seek_sub = subscribe_seek(&seek_slider, cx);
        let vol_sub = subscribe_volume(&volume_slider, cx);
        let radio_src_sub = subscribe_radio_source(&radio_source_slider, cx);
        let radio_master_sub = subscribe_radio_master(&radio_master_slider, cx);
        let bounds_sub = cx.observe_window_bounds(window, |this, window, cx| {
            if this.cinema_ui.fullscreen.sync(window.is_fullscreen()) {
                cx.notify();
            }
        });

        Self {
            stage: StageImage::default(),
            seek_slider,
            volume_slider,
            radio_source_slider,
            radio_master_slider,
            active_radio_target: None,
            fullscreen: FullscreenSync::new(window.is_fullscreen()),
            // Beim Start kurz sichtbar, damit man sieht, dass es sie gibt.
            controls: {
                let mut controls = ControlsHide::default();
                controls.note_move(Instant::now());
                controls
            },
            focus: cx.focus_handle(),
            popout: PopoutState::Closed,
            overview: false,
            show_stats: false,
            syncing_sliders: false,
            last_duration_ms: 0,
            last_seek_permille: 0.0,
            last_volume_pct: initial_pct,
            last_radio_source_pct: 100.0,
            last_radio_master_pct: 60.0,
            _subscriptions: vec![
                seek_sub,
                vol_sub,
                radio_src_sub,
                radio_master_sub,
                bounds_sub,
            ],
        }
    }

    pub(super) const fn is_fullscreen(&self) -> bool {
        self.fullscreen.is_fullscreen()
    }

    pub(super) const fn is_popped_out(&self) -> bool {
        matches!(self.popout, PopoutState::Open(_))
    }

    pub(super) const fn is_popout_opening(&self) -> bool {
        matches!(self.popout, PopoutState::Opening)
    }

    pub(super) fn set_popout_opening(&mut self) {
        self.popout = PopoutState::Opening;
    }

    pub(super) fn set_popout(&mut self, handle: PopoutHandle) {
        self.popout = PopoutState::Open(handle);
    }

    pub(super) fn clear_popout(&mut self) {
        self.popout = PopoutState::Closed;
    }

    pub(super) fn take_popout(&mut self) -> Option<PopoutHandle> {
        match std::mem::replace(&mut self.popout, PopoutState::Closed) {
            PopoutState::Open(handle) => Some(handle),
            PopoutState::Closed | PopoutState::Opening => None,
        }
    }

    pub(super) fn popout(&self) -> Option<&PopoutHandle> {
        match &self.popout {
            PopoutState::Open(handle) => Some(handle),
            PopoutState::Closed | PopoutState::Opening => None,
        }
    }

    pub(super) fn drop_stage_image(&mut self, window: &mut Window) {
        let _ = self.stage.update(None, window);
    }

    /// Schaltet das echte OS-Vollbild fuer das Hauptfenster um.
    pub(super) fn set_fullscreen(
        &mut self,
        on: bool,
        window: &mut Window,
        cx: &mut Context<ClientView>,
    ) {
        self.fullscreen.sync(window.is_fullscreen());
        if !self.fullscreen.set(on, window) {
            return;
        }
        if on {
            window.focus(&self.focus, cx);
            self.schedule_controls_hide(window, cx);
        } else {
            self.controls.reset();
        }
    }

    pub(super) fn toggle_fullscreen(&mut self, window: &mut Window, cx: &mut Context<ClientView>) {
        let next = !self.fullscreen.is_fullscreen();
        self.set_fullscreen(next, window, cx);
    }

    /// Zurueck zur Uebersicht, oder mit `false` auf die Buehne.
    pub(super) fn show_overview(
        &mut self,
        on: bool,
        window: &mut Window,
        cx: &mut Context<ClientView>,
    ) {
        self.overview = on;
        if on {
            self.set_fullscreen(false, window, cx);
        }
    }

    /// Merkt sich die Uebersicht, ohne dass das Hauptfenster uebergeben ist
    /// (z. B. aus dem Pop-out-Fenster heraus).
    pub(super) fn set_overview_flag(&mut self, on: bool) {
        self.overview = on;
    }

    pub(super) const fn is_overview(&self) -> bool {
        self.overview
    }

    fn schedule_controls_hide(&mut self, window: &mut Window, cx: &mut Context<ClientView>) {
        let generation = self.controls.note_move(Instant::now());
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(CONTROLS_HIDE_DELAY).await;
            let _ = this.update(cx, |v, cx| {
                if v.cinema_ui.controls.is_current(generation) {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Gleicht Zeitleiste und Lautstaerke-Schieber mit dem aktuellen Zustand ab.
    fn sync_sliders(
        &mut self,
        state: Option<&CinemaStateDto>,
        volume: f32,
        muted: bool,
        window: &mut Window,
        cx: &mut Context<ClientView>,
    ) {
        self.syncing_sliders = true;
        if let Some(state) = state {
            self.last_duration_ms = state.duration_ms;
            let permille = seek_permille(state);
            if (permille - self.last_seek_permille).abs() >= 1.0 {
                self.last_seek_permille = permille;
                self.seek_slider.update(cx, |s, cx| {
                    s.set_value(permille, window, cx);
                });
            }
        }
        let target_vol = if muted {
            0.0
        } else {
            (volume * 100.0).round().clamp(0.0, 100.0)
        };
        if (target_vol - self.last_volume_pct).abs() >= 1.0 {
            self.last_volume_pct = target_vol;
            self.volume_slider.update(cx, |s, cx| {
                s.set_value(target_vol, window, cx);
            });
        }
        self.syncing_sliders = false;
    }

    fn sync_radio_sliders(
        &mut self,
        stream_id: u16,
        owner_key: &str,
        source_vol: f32,
        master_vol: f32,
        window: &mut Window,
        cx: &mut Context<ClientView>,
    ) {
        self.active_radio_target = Some((stream_id, owner_key.to_owned()));
        self.syncing_sliders = true;
        let src_pct = (source_vol * 100.0).round().clamp(0.0, 100.0);
        if (src_pct - self.last_radio_source_pct).abs() >= 1.0 {
            self.last_radio_source_pct = src_pct;
            self.radio_source_slider.update(cx, |s, cx| {
                s.set_value(src_pct, window, cx);
            });
        }
        let master_pct = (master_vol * 100.0).round().clamp(0.0, 100.0);
        if (master_pct - self.last_radio_master_pct).abs() >= 1.0 {
            self.last_radio_master_pct = master_pct;
            self.radio_master_slider.update(cx, |s, cx| {
                s.set_value(master_pct, window, cx);
            });
        }
        self.syncing_sliders = false;
    }
}

fn subscribe_radio_source(
    slider: &Entity<SliderState>,
    cx: &mut Context<ClientView>,
) -> Subscription {
    cx.subscribe(slider, |this, _, event: &SliderEvent, cx| {
        let SliderEvent::Change(value) = event else {
            return;
        };
        if this.cinema_ui.syncing_sliders {
            return;
        }
        let pct = value.start().clamp(0.0, 100.0);
        this.cinema_ui.last_radio_source_pct = pct;
        if let Some((stream_id, owner_key)) = this.cinema_ui.active_radio_target.clone() {
            this.client
                .set_radio_source_volume(stream_id, &owner_key, pct / 100.0, true);
        }
        cx.notify();
    })
}

fn subscribe_radio_master(
    slider: &Entity<SliderState>,
    cx: &mut Context<ClientView>,
) -> Subscription {
    cx.subscribe(slider, |this, _, event: &SliderEvent, cx| {
        let SliderEvent::Change(value) = event else {
            return;
        };
        if this.cinema_ui.syncing_sliders {
            return;
        }
        let pct = value.start().clamp(0.0, 100.0);
        this.cinema_ui.last_radio_master_pct = pct;
        this.client.set_radio_master_volume(pct / 100.0, true);
        cx.notify();
    })
}

fn subscribe_seek(slider: &Entity<SliderState>, cx: &mut Context<ClientView>) -> Subscription {
    cx.subscribe(slider, |this, _, event: &SliderEvent, cx| {
        let SliderEvent::Change(value) = event else {
            return;
        };
        if this.cinema_ui.syncing_sliders {
            return;
        }
        let duration = this.cinema_ui.last_duration_ms;
        if duration == 0 {
            return;
        }
        let position_ms = permille_to_ms(value.start(), duration);
        this.cinema_ui.last_seek_permille = value.start();
        this.client
            .cinema_control(CinemaCommand::Seek { position_ms });
        this.notify_popout(cx);
        cx.notify();
    })
}

fn subscribe_volume(slider: &Entity<SliderState>, cx: &mut Context<ClientView>) -> Subscription {
    cx.subscribe(slider, |this, _, event: &SliderEvent, cx| {
        let SliderEvent::Change(value) = event else {
            return;
        };
        if this.cinema_ui.syncing_sliders {
            return;
        }
        let pct = value.start().clamp(0.0, 100.0);
        this.cinema_ui.last_volume_pct = pct;
        this.client.set_cinema_volume(pct / 100.0);
        this.notify_popout(cx);
        cx.notify();
    })
}

/// Schnellzugriff im Kanalkopf, solange eine andere App offen ist: ein
/// einzelner Stream startet direkt, bei mehreren geht die Uebersicht auf.
pub(super) fn header_button(
    streams: &[VideoStream],
    watched: Option<u16>,
    narrow: bool,
    cx: &mut Context<ClientView>,
) -> Option<AnyElement> {
    let remote: Vec<&VideoStream> = streams.iter().filter(|s| !s.own).collect();
    let button = Button::new("header-streams")
        .when(narrow, Sizable::small)
        // Im Dunkeln eine eigene Flaeche statt eines Rahmens (echo-365).
        .when(cx.theme().is_dark(), ButtonVariants::secondary);
    let button = match remote[..] {
        [] => return None,
        [stream] => {
            let id = stream.id;
            let title = gallery::stream_title(stream);
            let max = if narrow {
                HEADER_LABEL_NARROW
            } else {
                HEADER_LABEL
            };
            button
                .icon(gallery::source_icon(stream.source))
                .label(short_label(&title, max))
                .tooltip(t!(
                    "ui_cinema.watch_tooltip",
                    owner = stream.owner,
                    title = title
                ))
                .selected(watched == Some(id))
                .on_click(cx.listener(move |v, _, window, cx| v.open_stream(id, window, cx)))
        }
        _ => button
            .icon(IconName::Clapperboard)
            .label(t!("ui_cinema.stream_count", count = remote.len()))
            .tooltip(t!("ui_cinema.browse"))
            .selected(watched.is_some())
            .on_click(cx.listener(|v, _, _, cx| v.show_feature(super::Feature::Cinema, cx))),
    };
    Some(button.into_any_element())
}

/// Was auf der Buehne steht; `None` = Uebersicht bzw. kein aktiver Stream.
/// Mit `include_overview = true` bleiben eigene Streams fuer das
/// Pop-out-Fenster aktiv, auch wenn im Hauptfenster die Uebersicht offen ist.
pub(super) fn active_stage_role(
    view: &ClientView,
    streams: &[VideoStream],
    include_overview: bool,
) -> Option<StageRole> {
    if let Some(id) = view.client.watched_stream() {
        return Some(match streams.iter().find(|s| s.id == id) {
            Some(s) if s.source == StreamSource::Screen => StageRole::Screen,
            _ => StageRole::Viewer,
        });
    }
    if view.client.previewing_own_screen() && (include_overview || !view.cinema_ui.overview) {
        return Some(StageRole::OwnScreen);
    }
    (view.client.hosting_cinema() && (include_overview || !view.cinema_ui.overview))
        .then_some(StageRole::Host)
}

/// Findet die Metadaten des gerade aktiven Streams in der Liste.
pub(super) fn active_stream(
    streams: &[VideoStream],
    role: StageRole,
    watched: Option<u16>,
) -> Option<&VideoStream> {
    streams.iter().find(|s| match role {
        StageRole::Host => s.own && s.source == StreamSource::Movie,
        StageRole::OwnScreen => s.own && s.source == StreamSource::Screen,
        StageRole::Viewer | StageRole::Screen => Some(s.id) == watched,
    })
}

/// Der Kino-Tab im Inhaltsbereich.
pub(super) fn render(
    view: &mut ClientView,
    streams: &[VideoStream],
    narrow: bool,
    window: &mut Window,
    cx: &mut Context<ClientView>,
) -> AnyElement {
    if view.cinema_ui.is_fullscreen() {
        return div().size_full().bg(rgb(THEATER_BG)).into_any_element();
    }
    if let Some(radio_id) = view.client.active_radio()
        && let Some(stream) = streams
            .iter()
            .find(|s| s.id == radio_id && s.source == StreamSource::Radio)
    {
        return render_radio_stage(view, stream, narrow, window, cx);
    }
    render_stage(view, streams, narrow, false, window, cx)
        .unwrap_or_else(|| gallery::render(view, streams, narrow, cx))
}

/// Buehne fuer einen Radio-/Systemton-Stream direkt im Kino-Tab (echo-218).
fn render_radio_stage(
    view: &mut ClientView,
    stream: &VideoStream,
    narrow: bool,
    window: &mut Window,
    cx: &mut Context<ClientView>,
) -> AnyElement {
    let title = gallery::stream_title(stream);
    let listening = !stream.own && view.client.is_listening_radio(stream.id);
    let source_vol = view.client.radio_source_volume(&stream.owner_key);
    let master_vol = view.client.radio_master_volume();
    view.cinema_ui.sync_radio_sliders(
        stream.id,
        &stream.owner_key,
        source_vol,
        master_vol,
        window,
        cx,
    );
    let header = radio_stage_header(stream, &title, listening, cx);
    let controls = radio_stage_controls(view, stream.own, source_vol, master_vol, cx);
    let badge_text = if stream.own {
        t!("ui_cinema.own_stream")
    } else if listening {
        t!("ui_radio.listening_badge")
    } else {
        t!("ui_cinema.live")
    };
    let stage_card = v_flex()
        .flex_1()
        .min_h_0()
        .size_full()
        .items_center()
        .justify_center()
        .p(super::app_inset(narrow))
        .child(
            v_flex()
                .w_full()
                .max_w(px(480.0))
                .items_center()
                .gap_4()
                .p_6()
                .rounded_lg()
                .bg(cx.theme().secondary)
                .child(
                    div()
                        .size(px(72.0))
                        .rounded_full()
                        .bg(rgb(THEATER_BG))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            Icon::new(IconName::Music)
                                .size(px(32.0))
                                .text_color(cx.theme().primary),
                        ),
                )
                .child(
                    v_flex()
                        .items_center()
                        .gap_1()
                        .child(div().text_lg().strong().child(title))
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(div().meta(cx).child(stream.owner.clone()))
                                .child(
                                    h_flex()
                                        .px_2()
                                        .py_0p5()
                                        .rounded_full()
                                        .bg(cx.theme().background)
                                        .gap_1p5()
                                        .items_center()
                                        .child(
                                            div()
                                                .size(px(STREAM_DOT))
                                                .rounded_full()
                                                .bg(cx.theme().success),
                                        )
                                        .child(div().meta(cx).child(badge_text)),
                                ),
                        ),
                )
                .child(controls),
        );

    v_flex()
        .id("radio-stage")
        .flex_1()
        .min_h_0()
        .size_full()
        .bg(cx.theme().background)
        .child(header)
        .child(stage_card)
        .into_any_element()
}

fn radio_stage_header(
    stream: &VideoStream,
    title: &str,
    listening: bool,
    cx: &mut Context<ClientView>,
) -> AnyElement {
    let stream_id = stream.id;
    let header = h_flex()
        .w_full()
        .h(px(STAGE_BAR_H))
        .px_3()
        .gap_2()
        .items_center()
        .border_b_1()
        .border_color(cx.theme().sidebar_border)
        .bg(cx.theme().background)
        .child(
            div()
                .size(px(STREAM_DOT))
                .flex_none()
                .rounded_full()
                .bg(cx.theme().success),
        )
        .child(
            Icon::new(IconName::Music)
                .small()
                .text_color(cx.theme().muted_foreground),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_sm()
                .strong()
                .child(title.to_owned()),
        )
        .child(
            Button::new("radio-stage-overview")
                .ghost()
                .small()
                .icon(IconName::LayoutGrid)
                .tooltip(t!("ui_cinema.overview"))
                .on_click(cx.listener(|v, _, window, cx| {
                    v.client.stop_watching();
                    v.after_change(window, cx);
                })),
        );

    if stream.own {
        let picker_owner = cx.entity();
        header
            .child(
                Button::new("radio-stage-change")
                    .ghost()
                    .small()
                    .icon(IconName::Music)
                    .label(t!("ui_radio.change_program"))
                    .on_click(move |_, window, cx| {
                        radio_dialog::open(&picker_owner, window, cx);
                    }),
            )
            .child(
                Button::new("radio-stage-stop")
                    .danger()
                    .small()
                    .icon(IconName::Square)
                    .label(t!("ui_cinema.stop"))
                    .on_click(cx.listener(|v, _, window, cx| {
                        v.client.stop_radio();
                        v.after_change(window, cx);
                    })),
            )
            .into_any_element()
    } else {
        header
            .child(
                Button::new("radio-stage-listen")
                    .when(listening, ButtonVariants::ghost)
                    .when(!listening, ButtonVariants::primary)
                    .small()
                    .icon(if listening {
                        IconName::HeadphoneOff
                    } else {
                        IconName::Headphones
                    })
                    .label(if listening {
                        t!("ui_radio.stop_listening")
                    } else {
                        t!("ui_radio.listen")
                    })
                    .on_click(cx.listener(move |v, _, window, cx| {
                        v.client.toggle_radio_listen(stream_id);
                        v.after_change(window, cx);
                    })),
            )
            .into_any_element()
    }
}

fn radio_stage_controls(
    view: &ClientView,
    own: bool,
    source_vol: f32,
    master_vol: f32,
    cx: &Context<ClientView>,
) -> AnyElement {
    if own {
        return v_flex()
            .w_full()
            .max_w(px(360.0))
            .items_center()
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(t!("ui_radio.own_hint")),
            )
            .into_any_element();
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let source_pct = (source_vol * 100.0).round().clamp(0.0, 100.0) as u32;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let master_pct = (master_vol * 100.0).round().clamp(0.0, 100.0) as u32;
    v_flex()
        .w_full()
        .max_w(px(360.0))
        .gap_3()
        .child(
            v_flex()
                .gap_1()
                .child(
                    h_flex()
                        .justify_between()
                        .child(div().text_sm().child(t!("ui_radio.source_volume")))
                        .child(div().meta(cx).child(format!("{source_pct} %"))),
                )
                .child(Slider::new(&view.cinema_ui.radio_source_slider)),
        )
        .child(
            v_flex()
                .gap_1()
                .child(
                    h_flex()
                        .justify_between()
                        .child(div().text_sm().child(t!("ui_radio.master_volume")))
                        .child(div().meta(cx).child(format!("{master_pct} %"))),
                )
                .child(Slider::new(&view.cinema_ui.radio_master_slider)),
        )
        .child(div().meta(cx).child(t!("ui_radio.background_hint")))
        .into_any_element()
}

/// Echtes OS-Vollbild-Overlay ueber dem gesamten Hauptfenster.
pub(super) fn render_fullscreen(
    view: &mut ClientView,
    streams: &[VideoStream],
    window: &mut Window,
    cx: &mut Context<ClientView>,
) -> Option<AnyElement> {
    view.cinema_ui.fullscreen.sync(window.is_fullscreen());
    if !view.cinema_ui.is_fullscreen() {
        return None;
    }
    if view.cinema_ui.is_popped_out() {
        view.cinema_ui.set_fullscreen(false, window, cx);
        return None;
    }
    let Some(inner) = render_stage(view, streams, false, true, window, cx) else {
        view.cinema_ui.set_fullscreen(false, window, cx);
        return None;
    };
    Some(
        div()
            .id("cinema-fullscreen")
            .absolute()
            .inset_0()
            .size_full()
            .bg(rgb(THEATER_BG))
            .track_focus(&view.cinema_ui.focus)
            .on_key_down(cx.listener(on_cinema_key))
            .child(inner)
            .into_any_element(),
    )
}

/// Die Buehne mit dem laufenden Stream, `None` ohne einen.
fn render_stage(
    view: &mut ClientView,
    streams: &[VideoStream],
    narrow: bool,
    fullscreen: bool,
    window: &mut Window,
    cx: &mut Context<ClientView>,
) -> Option<AnyElement> {
    let role = active_stage_role(view, streams, false);
    let popped_out = view.cinema_ui.is_popped_out();
    let picture = (!popped_out)
        .then(|| role.and_then(|_| view.client.stage_picture()))
        .flatten();
    // Auch ohne Buehne oder im Pop-out: so faellt das letzte Bild aus dem Atlas.
    let image = view.cinema_ui.stage.update(picture, window);
    let role = role?;
    let state = view.client.cinema_state();
    let volume = view.client.cinema_volume();
    let muted = view.client.cinema_muted();
    let watched = view.client.watched_stream();
    let stream = active_stream(streams, role, watched);
    let stream_cfg = StreamSettings {
        quality: stage_quality(view, role),
        fps: view.client.screen_fps(),
        share_audio: view.client.screen_share_audio(),
    };
    if popped_out {
        return Some(popped_out_stage(
            stream,
            state.as_ref(),
            role,
            stream_cfg,
            narrow,
            cx,
        ));
    }
    view.cinema_ui
        .sync_sliders(state.as_ref(), volume, muted, window, cx);
    let paused = state.as_ref().is_some_and(|s| s.paused);
    let auto_hide = fullscreen || role.has_transport();
    let show_controls = view
        .cinema_ui
        .controls
        .visible(auto_hide, paused, Instant::now());
    let layout = if fullscreen {
        StageLayout::Fullscreen { show_controls }
    } else {
        StageLayout::Windowed {
            narrow,
            show_controls,
        }
    };
    let show_stats = view.cinema_ui.show_stats;
    let metrics = show_stats.then(|| view.client.stage_stats()).flatten();
    Some(stage(
        &StageProps {
            stream,
            state: state.as_ref(),
            image,
            role,
            stream_cfg,
            control: Control::new(role, state.as_ref()),
            volume,
            muted,
            layout,
            show_stats,
            stats: metrics,
            focus: view.cinema_ui.focus.clone(),
            seek_slider: &view.cinema_ui.seek_slider,
            volume_slider: &view.cinema_ui.volume_slider,
        },
        cx,
    ))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum StageRole {
    /// Der eigene Film.
    Host,
    /// Der Film eines anderen.
    Viewer,
    /// Ein fremder geteilter Bildschirm: ohne Ton und ohne Steuerung.
    Screen,
    /// Der eigene geteilte Bildschirm als lokale Vorschau.
    OwnScreen,
}

impl StageRole {
    /// Ob der Stream eine Transportleiste fuer Filme hat.
    pub(super) const fn has_transport(self) -> bool {
        matches!(self, Self::Host | Self::Viewer)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StageLayout {
    Windowed { narrow: bool, show_controls: bool },
    Fullscreen { show_controls: bool },
}

impl StageLayout {
    const fn is_fullscreen(self) -> bool {
        matches!(self, Self::Fullscreen { .. })
    }

    const fn is_narrow(self) -> bool {
        matches!(self, Self::Windowed { narrow: true, .. })
    }

    const fn show_controls(self) -> bool {
        match self {
            Self::Windowed { show_controls, .. } | Self::Fullscreen { show_controls } => {
                show_controls
            }
        }
    }
}

/// Aktuelle Sende-Einstellungen fuer Film-Host oder eigenen Bildschirm/Spiel.
#[derive(Debug, Clone, Copy)]
pub(super) struct StreamSettings {
    pub(super) quality: VideoQuality,
    pub(super) fps: u32,
    pub(super) share_audio: bool,
}

/// Laenger wird die Tonspur in der Leiste nicht ausgeschrieben; schmal
/// steht dort nur ihr Symbol.
const AUDIO_LABEL_CHARS: usize = 22;

/// Wer den Film auf der Buehne steuert (echo-383).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Control {
    /// Der eigene Film; `shared`, wenn alle mitsteuern duerfen.
    Host { shared: bool },
    /// Ein fremder Film, dessen Host die Steuerung freigibt.
    Shared,
    /// Ein fremder Film, den nur sein Host steuert.
    Locked,
}

impl Control {
    pub(super) fn new(role: StageRole, state: Option<&CinemaStateDto>) -> Self {
        let shared = state.is_some_and(|s| s.shared_control);
        match (role, shared) {
            (StageRole::Host, _) => Self::Host { shared },
            (_, true) => Self::Shared,
            (_, false) => Self::Locked,
        }
    }

    pub(super) const fn allowed(self) -> bool {
        !matches!(self, Self::Locked)
    }
}

struct StageProps<'a> {
    stream: Option<&'a VideoStream>,
    state: Option<&'a CinemaStateDto>,
    image: Option<Arc<RenderImage>>,
    role: StageRole,
    stream_cfg: StreamSettings,
    control: Control,
    volume: f32,
    muted: bool,
    layout: StageLayout,
    show_stats: bool,
    stats: Option<StreamStats>,
    focus: FocusHandle,
    seek_slider: &'a Entity<SliderState>,
    volume_slider: &'a Entity<SliderState>,
}

fn popped_out_stage(
    stream: Option<&VideoStream>,
    state: Option<&CinemaStateDto>,
    role: StageRole,
    stream_cfg: StreamSettings,
    narrow: bool,
    cx: &mut Context<ClientView>,
) -> AnyElement {
    let header = stage_bar_content(
        &StageBarInput {
            stream,
            state,
            role,
            stream_cfg,
            volume: None,
            fullscreen: false,
            narrow,
            show_window_actions: false,
            show_stats: None,
        },
        cx,
    );
    let card = v_flex()
        .flex_1()
        .min_h_0()
        .size_full()
        .items_center()
        .justify_center()
        .p(super::app_inset(narrow))
        .child(
            layout::empty_state(
                IconName::PictureInPicture2,
                t!("ui_cinema.popped_out_title"),
                t!("ui_cinema.popped_out_hint"),
                cx,
            )
            .rounded_lg()
            .bg(cx.theme().secondary)
            .child(
                h_flex()
                    .mt_2()
                    .gap_2()
                    .child(
                        Button::new("cinema-focus-popout")
                            .primary()
                            .icon(IconName::AppWindow)
                            .label(t!("ui_cinema.focus_window"))
                            .on_click(cx.listener(|v, _, _, cx| v.focus_popout(cx))),
                    )
                    .child(
                        Button::new("cinema-dock-back")
                            .icon(IconName::PictureInPicture)
                            .label(t!("ui_cinema.dock_back"))
                            .on_click(cx.listener(|v, _, _, cx| v.dock_back_cinema(cx))),
                    ),
            ),
        );
    v_flex()
        .id("cinema-stage-popped-out")
        .flex_1()
        .min_h_0()
        .size_full()
        .bg(cx.theme().background)
        .child(header)
        .child(card)
        .into_any_element()
}

/// Zustand des einblendbaren Diagnose-Overlays auf der Videobuehne.
#[derive(Clone, Copy)]
pub(super) enum StatsOverlay<'a> {
    Hidden,
    Waiting,
    Ready(&'a StreamStats),
}

impl<'a> StatsOverlay<'a> {
    pub(super) const fn new(visible: bool, stats: Option<&'a StreamStats>) -> Self {
        if !visible {
            Self::Hidden
        } else if let Some(stats) = stats {
            Self::Ready(stats)
        } else {
            Self::Waiting
        }
    }
}

fn stage(props: &StageProps<'_>, cx: &mut Context<ClientView>) -> AnyElement {
    let paused = props.state.is_some_and(|s| s.paused);
    let waiting = stage_waiting(props.role);
    let fullscreen = props.layout.is_fullscreen();
    let stats_overlay = StatsOverlay::new(props.show_stats, props.stats.as_ref());
    let shift_top_overlay = fullscreen && props.layout.show_controls();
    let canvas = stage_canvas(
        props.image.clone(),
        waiting,
        paused,
        fullscreen || props.layout.is_narrow(),
        stats_overlay,
        shift_top_overlay,
        cx,
    );
    if fullscreen {
        return fullscreen_stage(props, canvas, cx);
    }
    let bar = stage_bar(props, cx);
    let controls = (props.role == StageRole::Screen && props.layout.is_narrow())
        .then(|| screen_audio_bar(props, cx));
    let overlay = (props.role.has_transport() && props.layout.show_controls())
        .then(|| controls_overlay("cinema-overlay", transport_bar(props, cx), cx));
    v_flex()
        .id("cinema-stage")
        .flex_1()
        .min_h_0()
        .size_full()
        .bg(cx.theme().background)
        .track_focus(&props.focus)
        .on_key_down(cx.listener(on_cinema_key))
        .child(bar)
        .child(
            div()
                .flex_1()
                .min_h_0()
                // Schmal randlos, damit die Leiste im Bild Platz hat.
                .when(!props.layout.is_narrow(), |d| d.p(super::app_inset(false)))
                .child(
                    div()
                        .id("cinema-video")
                        .relative()
                        .size_full()
                        .when(!props.layout.is_narrow(), gpui_kit::Styled::rounded_lg)
                        .overflow_hidden()
                        .on_mouse_move(cx.listener(|v, _: &MouseMoveEvent, window, cx| {
                            v.cinema_ui.schedule_controls_hide(window, cx);
                            cx.notify();
                        }))
                        .child(canvas)
                        .children(overlay),
                ),
        )
        .children(controls)
        .into_any_element()
}

fn fullscreen_stage(
    props: &StageProps<'_>,
    canvas: AnyElement,
    cx: &mut Context<ClientView>,
) -> AnyElement {
    let show_controls = props.layout.show_controls();
    let top_bar = show_controls.then(|| {
        div()
            .id("cinema-fs-top")
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .on_hover(cx.listener(|v, hovered: &bool, _, cx| {
                v.cinema_ui.controls.set_hover(*hovered);
                cx.notify();
            }))
            .child(stage_bar(props, cx))
    });
    let bottom_bar = (show_controls && props.role.has_transport())
        .then(|| controls_overlay("cinema-fs-bottom", transport_bar(props, cx), cx));
    div()
        .id("cinema-stage-fullscreen")
        .relative()
        .size_full()
        .bg(rgb(THEATER_BG))
        .on_mouse_move(cx.listener(|v, _: &MouseMoveEvent, window, cx| {
            v.cinema_ui.schedule_controls_hide(window, cx);
            cx.notify();
        }))
        .child(div().absolute().inset_0().size_full().child(canvas))
        .children(top_bar)
        .children(bottom_bar)
        .into_any_element()
}

/// Eine Leiste unten im Bild; solange der Zeiger darauf liegt, bleibt sie
/// stehen.
fn controls_overlay(id: &'static str, bar: AnyElement, cx: &mut Context<ClientView>) -> AnyElement {
    div()
        .id(id)
        .absolute()
        .bottom_0()
        .left_0()
        .right_0()
        .on_hover(cx.listener(|v, hovered: &bool, _, cx| {
            v.cinema_ui.controls.set_hover(*hovered);
            cx.notify();
        }))
        .child(bar)
        .into_any_element()
}

struct StageBarInput<'a> {
    stream: Option<&'a VideoStream>,
    state: Option<&'a CinemaStateDto>,
    role: StageRole,
    stream_cfg: StreamSettings,
    volume: Option<(f32, bool, &'a Entity<SliderState>)>,
    fullscreen: bool,
    narrow: bool,
    show_window_actions: bool,
    show_stats: Option<bool>,
}

fn stage_bar(props: &StageProps<'_>, cx: &mut Context<ClientView>) -> AnyElement {
    let show_header_volume = props.role == StageRole::Screen && !props.layout.is_narrow();
    stage_bar_content(
        &StageBarInput {
            stream: props.stream,
            state: props.state,
            role: props.role,
            stream_cfg: props.stream_cfg,
            volume: show_header_volume.then_some((props.volume, props.muted, props.volume_slider)),
            fullscreen: props.layout.is_fullscreen(),
            narrow: props.layout.is_narrow(),
            show_window_actions: true,
            show_stats: Some(props.show_stats),
        },
        cx,
    )
}

fn stage_bar_content(input: &StageBarInput<'_>, cx: &mut Context<ClientView>) -> AnyElement {
    let StageBarInput {
        stream,
        state,
        role,
        stream_cfg,
        volume,
        fullscreen,
        narrow,
        show_window_actions,
        show_stats,
    } = *input;
    let paused = state.is_some_and(|s| s.paused);
    let title = stage_title(stream, state, role);
    let icon = stage_icon(stream, role);
    let dot_color = if paused {
        cx.theme().warning
    } else {
        cx.theme().success
    };
    let bar_bg = if fullscreen {
        cx.theme().background.opacity(CHROME_OVERLAY_OPACITY)
    } else {
        cx.theme().background
    };

    let mut bar = h_flex()
        .h(px(STAGE_BAR_H))
        .flex_none()
        .px(super::app_inset(narrow))
        .gap_2()
        .border_b_1()
        .border_color(cx.theme().sidebar_border)
        .bg(bar_bg)
        .child(
            div()
                .size(px(STREAM_DOT))
                .flex_none()
                .rounded_full()
                .bg(dot_color),
        )
        .child(
            Icon::new(icon)
                .small()
                .text_color(cx.theme().muted_foreground),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_sm()
                .strong()
                .child(title),
        );

    if let Some(action) = state.and_then(|s| s.last_action.as_ref())
        && !narrow
    {
        bar = bar.child(action_pill(action, cx));
    }

    if let Some(active) = show_stats {
        bar = bar.child(stats_toggle_button(active, cx));
    }

    match role {
        StageRole::Host => bar.children(host_buttons(stream_cfg, cx)),
        StageRole::Viewer => bar.child(leave_button(cx)),
        // Ohne Transportleiste stehen Lautstaerke, Pop-out und Vollbild hier oben.
        StageRole::Screen => bar
            .when_some(volume, |b, (vol, muted, slider)| {
                b.child(volume_controls(vol, muted, slider, cx))
            })
            .when(show_window_actions, |b| {
                b.child(pop_out_button(cx))
                    .child(fullscreen_button(fullscreen, cx))
            })
            .child(leave_button(cx)),
        StageRole::OwnScreen => bar
            .child(share_audio_button(stream_cfg.share_audio, cx))
            .child(quality_button(role, stream_cfg, narrow, cx))
            .child(own_screen_overview_button(cx))
            .when(show_window_actions, |b| {
                b.child(pop_out_button(cx))
                    .child(fullscreen_button(fullscreen, cx))
            })
            .child(stop_screen_button(cx)),
    }
    .into_any_element()
}

pub(super) fn action_pill(action: &CinemaActionDto, cx: &App) -> AnyElement {
    div()
        .px_2()
        .py_0p5()
        .rounded_full()
        .bg(cx.theme().secondary)
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(describe_action(action))
        .into_any_element()
}

/// Qualitaet, Uebersicht, anderer Film, beenden.
fn host_buttons(stream_cfg: StreamSettings, cx: &mut Context<ClientView>) -> [AnyElement; 4] {
    [
        quality_button(StageRole::Host, stream_cfg, false, cx),
        Button::new("cinema-overview")
            .ghost()
            .small()
            .icon(IconName::LayoutGrid)
            .tooltip(t!("ui_cinema.overview"))
            .on_click(cx.listener(|v, _, window, cx| {
                v.cinema_ui.show_overview(true, window, cx);
                cx.notify();
            }))
            .into_any_element(),
        Button::new("cinema-change-file")
            .ghost()
            .small()
            .icon(IconName::FolderOpen)
            .tooltip(t!("ui_cinema.open_file"))
            .on_click(cx.listener(|v, _, _, cx| pick_movie_file(v, cx)))
            .into_any_element(),
        Button::new("cinema-stop-host")
            .ghost()
            .small()
            .icon(IconName::Square)
            .label(t!("ui_cinema.stop"))
            .on_click(cx.listener(|v, _, window, cx| {
                v.cinema_ui.set_fullscreen(false, window, cx);
                v.close_popout(cx);
                v.client.stop_cinema();
                v.after_change(window, cx);
            }))
            .into_any_element(),
    ]
}

/// Hoert auf zuzuschauen und zeigt wieder die Uebersicht.
fn leave_button(cx: &mut Context<ClientView>) -> AnyElement {
    Button::new("cinema-leave")
        .ghost()
        .small()
        .icon(IconName::X)
        .label(t!("ui_cinema.leave"))
        .on_click(cx.listener(|v, _, window, cx| {
            v.cinema_ui.show_overview(true, window, cx);
            v.close_popout(cx);
            v.client.stop_watching();
            v.after_change(window, cx);
        }))
        .into_any_element()
}

/// Zurueck zur Uebersicht, waehrend der eigene Bildschirm fuer andere weiterlaeuft.
fn own_screen_overview_button(cx: &mut Context<ClientView>) -> AnyElement {
    Button::new("cinema-screen-overview")
        .ghost()
        .small()
        .icon(IconName::LayoutGrid)
        .tooltip(t!("ui_cinema.overview"))
        .on_click(cx.listener(|v, _, window, cx| {
            v.cinema_ui.show_overview(true, window, cx);
            if !v.cinema_ui.is_popped_out() {
                v.client.set_preview_own_screen(false);
            }
            cx.notify();
        }))
        .into_any_element()
}

/// Beendet das Teilen des eigenen Bildschirms.
fn stop_screen_button(cx: &mut Context<ClientView>) -> AnyElement {
    Button::new("cinema-stop-screen")
        .ghost()
        .small()
        .icon(IconName::Square)
        .label(t!("ui_cinema.stop"))
        .on_click(cx.listener(|v, _, window, cx| {
            v.cinema_ui.set_fullscreen(false, window, cx);
            v.close_popout(cx);
            v.client.stop_sharing();
            v.after_change(window, cx);
        }))
        .into_any_element()
}

/// Blendet das Debug-/Statistik-Overlay im Stream ein oder aus.
fn stats_toggle_button(active: bool, cx: &mut Context<ClientView>) -> AnyElement {
    Button::new("cinema-stats-toggle")
        .ghost()
        .small()
        .icon(IconName::Info)
        .selected(active)
        .tooltip(t!("ui_cinema.stats_tooltip"))
        .on_click(cx.listener(|v, _, _, cx| {
            v.cinema_ui.show_stats = !v.cinema_ui.show_stats;
            cx.notify();
        }))
        .into_any_element()
}

fn stage_canvas(
    image: Option<Arc<RenderImage>>,
    waiting: SharedString,
    paused: bool,
    fullscreen: bool,
    stats_overlay: StatsOverlay<'_>,
    shift_top_overlay: bool,
    cx: &mut Context<ClientView>,
) -> AnyElement {
    stage_canvas_frame(
        image,
        waiting,
        paused,
        !fullscreen,
        stats_overlay,
        shift_top_overlay,
        cx,
    )
    .on_mouse_down(
        MouseButton::Left,
        cx.listener(|v, event: &gpui_kit::MouseDownEvent, window, cx| {
            window.focus(&v.cinema_ui.focus, cx);
            if event.click_count >= 2 {
                v.cinema_ui.toggle_fullscreen(window, cx);
                cx.notify();
            }
        }),
    )
    .into_any_element()
}

/// Gemeinsame Videobuehne fuer Haupt- und Pop-out-Fenster.
pub(super) fn stage_canvas_frame(
    image: Option<Arc<RenderImage>>,
    waiting: SharedString,
    paused: bool,
    rounded: bool,
    stats_overlay: StatsOverlay<'_>,
    shift_top_overlay: bool,
    cx: &App,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let picture = match image {
        Some(image) => img(image)
            .absolute()
            .inset_0()
            .size_full()
            .object_fit(ObjectFit::Contain)
            .into_any_element(),
        None => v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_2()
            .note(cx)
            .child(Spinner::new())
            .child(waiting)
            .into_any_element(),
    };

    div()
        .id("cinema-canvas")
        .size_full()
        .relative()
        .when(rounded, gpui_kit::Styled::rounded_lg)
        .bg(rgb(THEATER_BG))
        .overflow_hidden()
        .child(picture)
        .when(paused, |d| {
            d.child(
                div()
                    .absolute()
                    .top_3()
                    .left_3()
                    .px_2p5()
                    .py_1()
                    .rounded_full()
                    .bg(cx.theme().background.opacity(0.85))
                    .text_xs()
                    .strong()
                    .child(t!("ui_cinema.paused_badge")),
            )
        })
        .when(!matches!(stats_overlay, StatsOverlay::Hidden), |d| {
            d.child(stream_stats_overlay(&stats_overlay, shift_top_overlay))
        })
}

/// Kompaktes Diagnose-Overlay fuer Codec, GPU/CPU-Pfad, Aufloesung, FPS,
/// Bitrate, Jitter, Paketverlust und Latenz.
fn stream_stats_overlay(overlay: &StatsOverlay<'_>, shift_top: bool) -> AnyElement {
    let top_px = if shift_top {
        STAGE_BAR_H + STATS_INSET
    } else {
        STATS_INSET
    };
    let mut panel = v_flex()
        .absolute()
        .top(px(top_px))
        .right_3()
        .min_w(px(STATS_MIN_W))
        .px_3()
        .py_2()
        .gap_1()
        .rounded_md()
        .border_1()
        .border_color(rgb(STATS_BORDER).opacity(STATS_BORDER_ALPHA))
        .bg(rgb(STATS_BG).opacity(STATS_BG_ALPHA))
        .text_xs();

    let StatsOverlay::Ready(s) = overlay else {
        return panel
            .child(
                div()
                    .text_color(rgb(STATS_LABEL))
                    .child(t!("ui_cinema.stats_waiting")),
            )
            .into_any_element();
    };

    let codec_val = match (s.encoder_backend, s.decoder_backend) {
        (Some(enc), Some(dec)) => format!(
            "{} · Enc {} / Dec {}",
            codec_label(s.codec),
            backend_label(enc),
            backend_label(dec),
        ),
        (None, Some(dec)) => format!("{} · {}", codec_label(s.codec), backend_label(dec)),
        (Some(enc), None) => format!("{} · Enc {}", codec_label(s.codec), backend_label(enc)),
        (None, None) => codec_label(s.codec).to_owned(),
    };
    panel = panel.child(stats_row(t!("ui_cinema.stats_codec"), codec_val, false));

    if s.width > 0 && s.height > 0 {
        panel = panel.child(stats_row(
            t!("ui_cinema.stats_resolution"),
            format!("{}×{}", s.width, s.height),
            false,
        ));
    }

    let fps_val = match s.tx_fps {
        Some(tx) => format!("{:.1} (TX {:.1})", s.fps, tx),
        None => format!("{:.1}", s.fps),
    };
    panel = panel.child(stats_row(t!("ui_cinema.stats_fps"), fps_val, false));

    let bitrate_val = match s.tx_kbps {
        Some(tx) => format!(
            "RX {} · TX {}",
            format_bitrate(s.rx_kbps),
            format_bitrate(tx)
        ),
        None => format_bitrate(s.rx_kbps),
    };
    panel = panel.child(stats_row(t!("ui_cinema.stats_bitrate"), bitrate_val, false));

    panel = panel.child(stats_row(
        t!("ui_cinema.stats_jitter"),
        format!("{:.1} ms", s.jitter_ms),
        s.jitter_high(),
    ));

    let loss_warn = s.has_losses();
    let loss_val = format!(
        "{:.1}% ({}) · Drops {} · KF {}",
        s.loss_percent, s.frames_lost, s.frames_dropped, s.keyframe_requests
    );
    panel = panel.child(stats_row(t!("ui_cinema.stats_loss"), loss_val, loss_warn));

    let timing_val = match s.encode_ms {
        Some(enc) => format!("Enc {enc:.1} ms · Dec {:.1} ms", s.decode_ms),
        None => format!("Dec {:.1} ms", s.decode_ms),
    };
    panel = panel.child(stats_row(t!("ui_cinema.stats_timing"), timing_val, false));

    if let Some(buf_ms) = s.buffer_ms {
        panel = panel.child(stats_row(
            t!("ui_cinema.stats_buffer"),
            format!("{buf_ms} ms"),
            false,
        ));
    }

    panel.into_any_element()
}

fn stats_row(label: impl Into<SharedString>, value: String, warn: bool) -> AnyElement {
    let val_color = rgb(if warn { STATS_WARN } else { STATS_VALUE });
    h_flex()
        .justify_between()
        .gap_4()
        .child(div().text_color(rgb(STATS_LABEL)).child(label.into()))
        .child(div().text_color(val_color).strong().child(value))
        .into_any_element()
}

fn transport_bar(props: &StageProps<'_>, cx: &mut Context<ClientView>) -> AnyElement {
    let position_ms = props.state.map_or(0, |s| s.position_ms);
    let duration_ms = props.state.map_or(0, |s| s.duration_ms);
    // Liegt immer ueber dem Bild (echo-352); leicht durchscheinend wie die
    // Kopfleiste im Vollbild.
    v_flex()
        .flex_none()
        .px(super::app_inset(props.layout.is_narrow()))
        .py_2()
        .gap_1p5()
        .bg(cx.theme().background.opacity(CHROME_OVERLAY_OPACITY))
        .child(seek_row(
            position_ms,
            duration_ms,
            props.seek_slider,
            props.control,
            cx,
        ))
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap_2()
                .child(if props.control.allowed() {
                    playback_buttons(props, cx)
                } else {
                    locked_note(cx)
                })
                .child(right_transport_controls(props, cx)),
        )
        .into_any_element()
}

pub(super) fn seek_row(
    position_ms: u64,
    duration_ms: u64,
    seek_slider: &Entity<SliderState>,
    control: Control,
    cx: &App,
) -> AnyElement {
    h_flex()
        .w_full()
        .items_center()
        .gap_2p5()
        .child(
            div()
                .w(px(CLOCK_W))
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(format_clock(position_ms)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(Slider::new(seek_slider).disabled(!control.allowed())),
        )
        .child(
            div()
                .w(px(CLOCK_W))
                .flex()
                .justify_end()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(format_clock(duration_ms)),
        )
        .into_any_element()
}

/// Statt der Knoepfe, solange nur der Host steuert.
pub(super) fn locked_note(cx: &App) -> AnyElement {
    h_flex()
        .min_w_0()
        .gap_1p5()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(Icon::new(IconName::Lock).xsmall())
        .child(
            div()
                .min_w_0()
                .truncate()
                .child(t!("ui_cinema.control_locked")),
        )
        .into_any_element()
}

/// Symbol, Beschriftung und Hinweis des Schalters, mit dem der Host die
/// Steuerung freigibt.
pub(super) fn share_control_meta(shared: bool) -> (IconName, SharedString, SharedString) {
    if shared {
        (
            IconName::LockOpen,
            t!("ui_cinema.control_shared").into(),
            t!("ui_cinema.control_take").into(),
        )
    } else {
        (
            IconName::Lock,
            t!("ui_cinema.control_own").into(),
            t!("ui_cinema.control_share").into(),
        )
    }
}

fn share_control_button(shared: bool, narrow: bool, cx: &mut Context<ClientView>) -> AnyElement {
    let (icon, label, tip) = share_control_meta(shared);
    Button::new("cinema-share-control")
        .ghost()
        .small()
        .icon(icon)
        .when(!narrow, |b| b.label(label))
        .selected(shared)
        .tooltip(tip)
        .on_click(cx.listener(move |v, _, _, cx| {
            v.client.share_cinema_control(!shared);
            v.notify_popout(cx);
            cx.notify();
        }))
        .into_any_element()
}

fn playback_buttons(props: &StageProps<'_>, cx: &mut Context<ClientView>) -> AnyElement {
    let position_ms = props.state.map_or(0, |s| s.position_ms);
    let duration_ms = props.state.map_or(0, |s| s.duration_ms);
    let paused = props.state.is_some_and(|s| s.paused);
    let has_state = props.state.is_some();
    let back_target = position_ms.saturating_sub(SEEK_STEP_MS);
    let fwd_target = position_ms.saturating_add(SEEK_STEP_MS).min(duration_ms);
    let play_icon = if paused {
        IconName::Play
    } else {
        IconName::Pause
    };
    let play_tip = if paused {
        t!("ui_cinema.play")
    } else {
        t!("ui_cinema.pause")
    };

    h_flex()
        .items_center()
        .gap_1p5()
        .child(
            Button::new("cinema-back-10")
                .ghost()
                .small()
                .icon(IconName::RotateCcw)
                .tooltip(t!("ui_cinema.seek_back"))
                .disabled(!has_state)
                .on_click(cx.listener(move |v, _, _, cx| {
                    v.client.cinema_control(CinemaCommand::Seek {
                        position_ms: back_target,
                    });
                    cx.notify();
                })),
        )
        .child(
            Button::new("cinema-play-pause")
                .primary()
                .small()
                .icon(play_icon)
                .tooltip(play_tip)
                .disabled(!has_state)
                .on_click(cx.listener(move |v, _, _, cx| {
                    let cmd = if paused {
                        CinemaCommand::Play
                    } else {
                        CinemaCommand::Pause
                    };
                    v.client.cinema_control(cmd);
                    cx.notify();
                })),
        )
        .child(
            Button::new("cinema-fwd-10")
                .ghost()
                .small()
                .icon(IconName::RotateCw)
                .tooltip(t!("ui_cinema.seek_forward"))
                .disabled(!has_state)
                .on_click(cx.listener(move |v, _, _, cx| {
                    v.client.cinema_control(CinemaCommand::Seek {
                        position_ms: fwd_target,
                    });
                    cx.notify();
                })),
        )
        .into_any_element()
}

/// Schmale Lautstaerkeleiste fuer beobachtete Bildschirm-/Spielestreams auf Mobile.
fn screen_audio_bar(props: &StageProps<'_>, cx: &mut Context<ClientView>) -> AnyElement {
    h_flex()
        .flex_none()
        .h(px(STAGE_BAR_H))
        .px(super::app_inset(true))
        .justify_end()
        .items_center()
        .border_t_1()
        .border_color(cx.theme().sidebar_border)
        .bg(cx.theme().background)
        .child(volume_controls(
            props.volume,
            props.muted,
            props.volume_slider,
            cx,
        ))
        .into_any_element()
}

fn volume_controls(
    volume: f32,
    muted: bool,
    slider: &Entity<SliderState>,
    cx: &mut Context<ClientView>,
) -> AnyElement {
    let icon = volume_icon(volume, muted);
    let next_muted = !muted;
    h_flex()
        .items_center()
        .gap_1p5()
        .child(
            Button::new("cinema-mute")
                .ghost()
                .small()
                .icon(icon)
                .tooltip(if muted {
                    t!("ui_cinema.unmute")
                } else {
                    t!("ui_cinema.mute")
                })
                .on_click(cx.listener(move |v, _, _, cx| {
                    v.client.set_cinema_muted(next_muted);
                    cx.notify();
                })),
        )
        .child(div().w(px(VOLUME_SLIDER_W)).child(Slider::new(slider)))
        .into_any_element()
}

fn right_transport_controls(props: &StageProps<'_>, cx: &mut Context<ClientView>) -> AnyElement {
    let mut right = h_flex().flex_none().items_center().gap_2();
    if let Control::Host { shared } = props.control {
        right = right.child(share_control_button(shared, props.layout.is_narrow(), cx));
    }
    if let Some(state) = props.state
        && props.control.allowed()
        && !state.audio_tracks.is_empty()
    {
        right = right.child(audio_track_button(state, props.layout.is_narrow(), cx));
    }

    right
        .child(volume_controls(
            props.volume,
            props.muted,
            props.volume_slider,
            cx,
        ))
        .child(pop_out_button(cx))
        .child(fullscreen_button(props.layout.is_fullscreen(), cx))
        .into_any_element()
}

fn pop_out_button(cx: &mut Context<ClientView>) -> AnyElement {
    Button::new("cinema-pop-out-btn")
        .ghost()
        .small()
        .icon(IconName::PictureInPicture2)
        .tooltip(t!("ui_cinema.pop_out"))
        .on_click(cx.listener(|v, _, window, cx| {
            v.pop_out_cinema(window, cx);
        }))
        .into_any_element()
}

fn fullscreen_button(fullscreen: bool, cx: &mut Context<ClientView>) -> AnyElement {
    let (icon, tip) = fullscreen_button_meta(fullscreen);
    Button::new("cinema-fullscreen-btn")
        .ghost()
        .small()
        .icon(icon)
        .tooltip(tip)
        .on_click(cx.listener(|v, _, window, cx| {
            v.cinema_ui.toggle_fullscreen(window, cx);
            cx.notify();
        }))
        .into_any_element()
}

pub(super) fn fullscreen_button_meta(
    fullscreen: bool,
) -> (IconName, std::borrow::Cow<'static, str>) {
    if fullscreen {
        (IconName::Minimize2, t!("ui_cinema.exit_fullscreen"))
    } else {
        (IconName::Maximize2, t!("ui_cinema.fullscreen"))
    }
}

fn audio_track_button(
    state: &CinemaStateDto,
    narrow: bool,
    cx: &mut Context<ClientView>,
) -> AnyElement {
    let active_label = active_audio_label(state);
    let tracks = state.audio_tracks.clone();
    let active = state.active_audio;
    let view = cx.entity();

    Button::new("cinema-audio-track")
        .ghost()
        .small()
        .icon(IconName::AudioLines)
        .when(!narrow, |b| b.label(active_label))
        .tooltip(t!("ui_cinema.audio_track"))
        .dropdown_menu(move |mut menu, _, _| {
            for track in &tracks {
                let track_id = track.id;
                let view = view.clone();
                let item = PopupMenuItem::new(track.label.clone())
                    .checked(active == Some(track_id))
                    .on_click(move |_, _, cx| {
                        view.update(cx, |v, cx| {
                            v.client
                                .cinema_control(CinemaCommand::SelectAudio { track_id });
                            v.notify_popout(cx);
                            cx.notify();
                        });
                    });
                menu = menu.item(item);
            }
            menu
        })
        .into_any_element()
}

pub(super) fn active_audio_label(state: &CinemaStateDto) -> String {
    state
        .active_audio
        .and_then(|id| state.audio_tracks.iter().find(|t| t.id == id))
        .map_or_else(
            || t!("ui_cinema.audio_track").into_owned(),
            |t| short_label(&t.label, AUDIO_LABEL_CHARS),
        )
}

/// Qualitaet der aktiven eigenen Sendung (Film-Host oder eigener Bildschirm).
pub(super) fn stage_quality(view: &ClientView, role: StageRole) -> VideoQuality {
    match role {
        StageRole::OwnScreen => view.client.screen_quality(),
        _ => view.client.cinema_quality(),
    }
}

/// Waehlbare Qualitaetsstufen fuer eigene Streams.
pub(super) fn quality_choices(role: StageRole) -> &'static [VideoQuality] {
    match role {
        StageRole::OwnScreen => &VideoQuality::ALL,
        _ => &[VideoQuality::P720, VideoQuality::P1080],
    }
}

/// Uebernimmt eine neue Sendequalitaet fuer Film-Host oder eigenen Bildschirm.
pub(super) fn apply_stage_quality(view: &mut ClientView, role: StageRole, quality: VideoQuality) {
    match role {
        StageRole::OwnScreen => view.client.set_screen_quality(quality),
        _ => view.client.set_cinema_quality(quality),
    }
}

/// Beschriftung fuer den Qualitaets-/(FPS-)Knopf: beim eigenen Bildschirm
/// zeigt er zusaetzlich die Bildrate (`1080p · 60 fps`).
pub(super) fn quality_button_label(role: StageRole, cfg: StreamSettings, narrow: bool) -> String {
    match role {
        StageRole::OwnScreen if narrow => format!("{} · {}", cfg.quality.label(), cfg.fps),
        StageRole::OwnScreen => format!("{} · {} fps", cfg.quality.label(), cfg.fps),
        _ => cfg.quality.label().to_owned(),
    }
}

/// Schaltet den mitgeteilten Desktop-/Spielton im eigenen Stream an oder aus.
fn share_audio_button(enabled: bool, cx: &mut Context<ClientView>) -> AnyElement {
    let next = !enabled;
    Button::new("cinema-share-audio")
        .ghost()
        .small()
        .icon(if enabled {
            IconName::Volume2
        } else {
            IconName::VolumeX
        })
        .selected(enabled)
        .tooltip(if enabled {
            t!("ui_cinema.share_audio_on")
        } else {
            t!("ui_cinema.share_audio_off")
        })
        .on_click(cx.listener(move |v, _, _, cx| {
            v.client.set_screen_share_audio(next);
            v.notify_popout(cx);
            cx.notify();
        }))
        .into_any_element()
}

fn quality_button(
    role: StageRole,
    cfg: StreamSettings,
    narrow: bool,
    cx: &mut Context<ClientView>,
) -> AnyElement {
    let label = quality_button_label(role, cfg, narrow);
    let view = cx.entity();
    Button::new("cinema-quality")
        .ghost()
        .small()
        .icon(IconName::SlidersHorizontal)
        .label(label)
        .tooltip(t!("ui_cinema.quality"))
        .dropdown_menu(move |mut menu, _, _| {
            for &q in quality_choices(role) {
                let view = view.clone();
                menu = menu.item(
                    PopupMenuItem::new(q.label())
                        .checked(cfg.quality == q)
                        .on_click(move |_, _, cx| {
                            view.update(cx, |v, cx| {
                                apply_stage_quality(v, role, q);
                                v.notify_popout(cx);
                                cx.notify();
                            });
                        }),
                );
            }
            if role == StageRole::OwnScreen {
                menu = menu.separator();
                for fps in FRAME_RATES {
                    let view = view.clone();
                    menu = menu.item(
                        PopupMenuItem::new(format!("{fps} fps"))
                            .checked(cfg.fps == fps)
                            .on_click(move |_, _, cx| {
                                view.update(cx, |v, cx| {
                                    v.client.set_screen_fps(fps);
                                    v.notify_popout(cx);
                                    cx.notify();
                                });
                            }),
                    );
                }
            }
            menu
        })
        .into_any_element()
}

/// Oeffnet den nativen Dateidialog fuer eine lokale Filmdatei (MKV/MP4/MOV).
pub(super) fn pick_movie_file(_view: &mut ClientView, cx: &mut Context<ClientView>) {
    let prompt = t!("ui_cinema.open_file").into_owned();
    let picked = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some(SharedString::from(prompt)),
    });
    let entity = cx.entity().downgrade();
    cx.spawn(async move |_, cx| {
        if let Ok(Ok(Some(paths))) = picked.await
            && let Some(path) = paths.into_iter().next()
        {
            let _ = entity.update(cx, |v, cx| {
                v.client.stop_watching();
                v.client.open_cinema(&path);
                v.cinema_ui.set_overview_flag(false);
                v.notify_popout(cx);
                cx.notify();
            });
        }
    })
    .detach();
}

/// Tastaturkuerzel auf der Kinobuehne und im Vollbild.
fn on_cinema_key(
    view: &mut ClientView,
    event: &KeyDownEvent,
    window: &mut Window,
    cx: &mut Context<ClientView>,
) {
    let key = event.keystroke.key.as_str();
    match key {
        "escape" if view.cinema_ui.is_fullscreen() => {
            view.cinema_ui.set_fullscreen(false, window, cx);
            cx.notify();
        }
        "f" => {
            view.cinema_ui.toggle_fullscreen(window, cx);
            cx.notify();
        }
        "i" => {
            view.cinema_ui.show_stats = !view.cinema_ui.show_stats;
            cx.notify();
        }
        _ => {
            if apply_cinema_key(&mut view.client, key) {
                view.notify_popout(cx);
                cx.notify();
            }
        }
    }
}

/// Wendet gemeinsame Medien-Tastaturkuerzel (Leertaste, Pfeile, M) an.
pub(super) fn apply_cinema_key(client: &mut Client, key: &str) -> bool {
    match key {
        "space" => {
            let Some(state) = client.cinema_state() else {
                return false;
            };
            let cmd = if state.paused {
                CinemaCommand::Play
            } else {
                CinemaCommand::Pause
            };
            client.cinema_control(cmd);
            true
        }
        "left" => {
            let Some(state) = client.cinema_state() else {
                return false;
            };
            client.cinema_control(CinemaCommand::Seek {
                position_ms: state.position_ms.saturating_sub(SEEK_STEP_MS),
            });
            true
        }
        "right" => {
            let Some(state) = client.cinema_state() else {
                return false;
            };
            client.cinema_control(CinemaCommand::Seek {
                position_ms: state
                    .position_ms
                    .saturating_add(SEEK_STEP_MS)
                    .min(state.duration_ms),
            });
            true
        }
        "m" => {
            let muted = !client.cinema_muted();
            client.set_cinema_muted(muted);
            true
        }
        "up" => {
            let next = (client.cinema_volume() + 0.1).min(1.0);
            client.set_cinema_volume(next);
            true
        }
        "down" => {
            let next = (client.cinema_volume() - 0.1).max(0.0);
            client.set_cinema_volume(next);
            true
        }
        _ => false,
    }
}

pub(super) fn stage_title(
    stream: Option<&VideoStream>,
    state: Option<&CinemaStateDto>,
    role: StageRole,
) -> String {
    stream
        .map(gallery::stream_title)
        .or_else(|| state.map(|s| s.title.clone()))
        .unwrap_or_else(|| {
            if role.has_transport() {
                t!("ui_cinema.kind_movie").into_owned()
            } else {
                t!("ui_cinema.kind_screen").into_owned()
            }
        })
}

pub(super) fn stage_icon(stream: Option<&VideoStream>, role: StageRole) -> IconName {
    stream.map_or_else(
        || {
            if role.has_transport() {
                IconName::Clapperboard
            } else {
                IconName::Monitor
            }
        },
        |s| gallery::source_icon(s.source),
    )
}

pub(super) fn stage_waiting(role: StageRole) -> SharedString {
    if role.has_transport() {
        t!("ui_cinema.buffering").into()
    } else {
        t!("ui_screen.waiting").into()
    }
}

pub(super) fn volume_icon(volume: f32, muted: bool) -> IconName {
    if muted || volume <= 0.001 {
        IconName::VolumeX
    } else if volume < 0.5 {
        IconName::Volume1
    } else {
        IconName::Volume2
    }
}

pub(super) fn seek_permille(state: &CinemaStateDto) -> f32 {
    if state.duration_ms == 0 {
        return 0.0;
    }
    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
    let permille = ((state.position_ms as f64 / state.duration_ms as f64) * f64::from(SEEK_SCALE))
        .clamp(0.0, f64::from(SEEK_SCALE)) as f32;
    permille
}

pub(super) fn permille_to_ms(permille: f32, duration_ms: u64) -> u64 {
    let frac = f64::from((permille / SEEK_SCALE).clamp(0.0, 1.0));
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )]
    let position_ms = (duration_ms as f64 * frac).round() as u64;
    position_ms
}

pub(super) fn describe_action(action: &CinemaActionDto) -> String {
    match &action.command {
        CinemaCommand::Play => t!("ui_cinema.action_play", by = action.by_name).into_owned(),
        CinemaCommand::Pause => t!("ui_cinema.action_pause", by = action.by_name).into_owned(),
        CinemaCommand::Seek { position_ms } => t!(
            "ui_cinema.action_seek",
            by = action.by_name,
            time = format_clock(*position_ms)
        )
        .into_owned(),
        CinemaCommand::SelectAudio { .. } => {
            t!("ui_cinema.action_audio", by = action.by_name).into_owned()
        }
    }
}

/// Formatiert Millisekunden als `mm:ss` oder `h:mm:ss`.
#[must_use]
pub(crate) fn format_clock(ms: u64) -> String {
    let total_secs = ms / 1_000;
    let hours = total_secs / 3_600;
    let mins = (total_secs % 3_600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}")
    } else {
        format!("{mins:02}:{secs:02}")
    }
}

pub(super) fn short_label(text: &str, max_chars: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let cut: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    format!("{cut}…")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_formats_minutes_and_hours() {
        assert_eq!(format_clock(0), "00:00");
        assert_eq!(format_clock(65_000), "01:05");
        assert_eq!(format_clock(3_864_000), "1:04:24");
    }

    #[test]
    fn short_label_cuts_with_ellipsis() {
        assert_eq!(short_label("Kurz", 10), "Kurz");
        assert_eq!(short_label("Ein sehr langer Filmtitel", 10), "Ein sehr …");
    }

    #[test]
    fn fullscreen_sync_handles_async_and_external_exit() {
        let mut fs = FullscreenSync::new(false);
        assert!(!fs.is_fullscreen());
        assert!(!fs.apply_set(false));

        // Einschalten: OS hinkt noch hinterher.
        assert!(fs.apply_set(true));
        assert!(fs.is_fullscreen());
        assert!(!fs.sync(false));
        assert!(fs.is_fullscreen());
        // OS bestaetigt den Wechsel.
        assert!(!fs.sync(true));
        assert!(fs.is_fullscreen());

        // Schnelles Aus-und-An bevor das OS reagiert.
        assert!(fs.apply_set(false));
        assert!(fs.apply_set(true));
        assert!(!fs.sync(false));
        assert!(fs.is_fullscreen());
        assert!(!fs.sync(true));
        assert!(fs.is_fullscreen());

        // Externer Ausstieg durch das Betriebssystem.
        assert!(fs.sync(false));
        assert!(!fs.is_fullscreen());
    }

    #[test]
    fn controls_hide_respects_pause_hover_and_timeout() {
        let mut hide = ControlsHide::default();
        let t0 = Instant::now();
        // Ohne Ausblenden (Bildschirm im Fenster) immer sichtbar.
        assert!(hide.visible(false, false, t0));
        // Im Vollbild ohne Mausbewegung ausgeblendet, ausser pausiert.
        assert!(!hide.visible(true, false, t0));
        assert!(hide.visible(true, true, t0));

        // Mausbewegung zeigt die Leisten bis zum Ablauf.
        let g1 = hide.note_move(t0);
        assert!(hide.is_current(g1));
        assert!(hide.visible(true, false, t0 + Duration::from_secs(1)));
        assert!(!hide.visible(true, false, t0 + CONTROLS_HIDE_DELAY));

        // Hover haelt sie auch nach Ablauf offen.
        hide.set_hover(true);
        assert!(hide.visible(true, false, t0 + CONTROLS_HIDE_DELAY));
        hide.reset();
        assert!(!hide.visible(true, false, t0 + CONTROLS_HIDE_DELAY));
    }

    #[test]
    fn seek_permille_round_trips() {
        let state = CinemaStateDto {
            stream_id: 1,
            title: "Film".into(),
            duration_ms: 120_000,
            position_ms: 30_000,
            paused: false,
            audio_tracks: Vec::new(),
            active_audio: None,
            last_action: None,
            shared_control: false,
        };
        let p = seek_permille(&state);
        assert!((p - 250.0).abs() < 0.01);
        assert_eq!(permille_to_ms(p, state.duration_ms), 30_000);
    }
}
