//! Das rausloesbare eigene Videofenster des Kinos (echo-172): laeuft als
//! eigenes GPUI-Fenster mit eigenem Textur-Atlas, eigener Steuerung und
//! echtem OS-Vollbild — ideal fuer den zweiten Bildschirm, waehrend das
//! Hauptfenster Chat und Kanaele offen haelt.

use std::sync::Arc;
use std::time::Instant;

use echo_media::video::FRAME_RATES;
use echo_protocol::{CinemaCommand, CinemaStateDto};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Bounds, Context, Entity, FocusHandle,
    Focusable, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseMoveEvent,
    ParentElement as _, Render, RenderImage, StatefulInteractiveElement as _, Styled as _,
    Subscription, TitlebarOptions, WeakEntity, Window, WindowBounds, WindowOptions, div,
    prelude::FluentBuilder as _, px, rgb, size,
};
use rust_i18n::t;

use super::cinema::{
    self, CHROME_OVERLAY_OPACITY, CONTROLS_HIDE_DELAY, Control, ControlsHide, FullscreenSync,
    SEEK_SCALE, SEEK_STEP_MS, STAGE_BAR_H, STREAM_DOT, StageRole, StreamSettings, THEATER_BG,
    VOLUME_SLIDER_W,
};
use super::screen::StageImage;
use super::typography::Typography as _;
use super::{ClientView, Feature};
use crate::client::VideoStream;
use crate::stream_stats::StreamStats;

/// Startgroesse 16:9 (960 x 540 Video + Kopfleiste).
const POPOUT_W: f32 = 960.0;
const POPOUT_H: f32 = 584.0;
const POPOUT_MIN_W: f32 = 480.0;
const POPOUT_MIN_H: f32 = 320.0;
const BAR_PAD_X: f32 = 12.0;
const NARROW_POPOUT_W: f32 = 620.0;

/// Griff auf das offene Pop-out-Fenster aus Sicht von `ClientView`.
pub(super) struct PopoutHandle {
    window: AnyWindowHandle,
    view: Entity<CinemaWindow>,
}

impl PopoutHandle {
    /// Weckt das Pop-out-Fenster fuer das naechste Videobild oder neuen Zustand.
    pub(super) fn notify(&self, cx: &mut App) -> bool {
        let view = self.view.clone();
        self.window
            .update(cx, |_, _, cx| {
                view.update(cx, |_, cx| cx.notify());
            })
            .is_ok()
    }

    /// Holt das Pop-out-Fenster nach vorn.
    pub(super) fn focus(&self, cx: &mut App) -> bool {
        self.window
            .update(cx, |_, window, _| {
                window.activate_window();
            })
            .is_ok()
    }

    /// Schliesst das Pop-out-Fenster und gibt sein Bild aus dem Atlas frei.
    pub(super) fn close(self, cx: &mut App) {
        let view = self.view;
        let _ = self.window.update(cx, |_, window, cx| {
            view.update(cx, |this, _| this.drop_image(window));
            window.remove_window();
        });
    }
}

/// Eigenstaendiges Videofenster fuer Film oder geteilten Bildschirm.
pub(super) struct CinemaWindow {
    owner: WeakEntity<ClientView>,
    stage: StageImage,
    seek_slider: Entity<SliderState>,
    volume_slider: Entity<SliderState>,
    fullscreen: FullscreenSync,
    controls: ControlsHide,
    focus: FocusHandle,
    show_stats: bool,
    syncing_sliders: bool,
    last_duration_ms: u64,
    last_seek_permille: f32,
    last_volume_pct: f32,
    last_title: String,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for CinemaWindow {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl CinemaWindow {
    fn new(
        owner: WeakEntity<ClientView>,
        initial_volume: f32,
        initial_title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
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
        let seek_sub = subscribe_seek(&seek_slider, cx);
        let vol_sub = subscribe_volume(&volume_slider, cx);
        let bounds_sub = cx.observe_window_bounds(window, |this, window, cx| {
            if this.fullscreen.sync(window.is_fullscreen()) {
                cx.notify();
            }
        });

        let focus = cx.focus_handle();
        window.focus(&focus, cx);

        let closing_owner = owner.clone();
        let closing_self = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            let _ = closing_self.update(cx, |this, _| this.drop_image(window));
            let _ = closing_owner.update(cx, ClientView::on_popout_closed);
            true
        });

        Self {
            owner,
            stage: StageImage::default(),
            seek_slider,
            volume_slider,
            fullscreen: FullscreenSync::new(window.is_fullscreen()),
            controls: ControlsHide::default(),
            focus,
            show_stats: false,
            syncing_sliders: false,
            last_duration_ms: 0,
            last_seek_permille: 0.0,
            last_volume_pct: initial_pct,
            last_title: initial_title,
            _subscriptions: vec![seek_sub, vol_sub, bounds_sub],
        }
    }

    fn drop_image(&mut self, window: &mut Window) {
        let _ = self.stage.update(None, window);
    }

    fn set_fullscreen(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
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

    fn toggle_fullscreen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = !self.fullscreen.is_fullscreen();
        self.set_fullscreen(next, window, cx);
    }

    fn schedule_controls_hide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let generation = self.controls.note_move(Instant::now());
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(CONTROLS_HIDE_DELAY).await;
            let _ = this.update(cx, |v, cx| {
                if v.controls.is_current(generation) {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn sync_sliders(
        &mut self,
        state: Option<&CinemaStateDto>,
        volume: f32,
        muted: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.syncing_sliders = true;
        if let Some(state) = state {
            self.last_duration_ms = state.duration_ms;
            let permille = cinema::seek_permille(state);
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

    fn dock_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.drop_image(window);
        let _ = self.owner.update(cx, ClientView::on_popout_dock_back);
        window.remove_window();
    }

    fn stop_host(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.drop_image(window);
        let _ = self.owner.update(cx, |v, cx| {
            v.cinema_ui.clear_popout();
            v.client.stop_cinema();
            v.client.pump();
            cx.notify();
        });
        window.remove_window();
    }

    fn stop_screen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.drop_image(window);
        let _ = self.owner.update(cx, |v, cx| {
            v.cinema_ui.clear_popout();
            v.client.stop_sharing();
            v.client.pump();
            cx.notify();
        });
        window.remove_window();
    }

    fn leave_stream(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.drop_image(window);
        let _ = self.owner.update(cx, |v, cx| {
            v.cinema_ui.clear_popout();
            v.cinema_ui.set_overview_flag(true);
            v.client.stop_watching();
            v.client.pump();
            cx.notify();
        });
        window.remove_window();
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        match key {
            "escape" if self.fullscreen.is_fullscreen() => {
                self.set_fullscreen(false, window, cx);
                cx.notify();
            }
            "f" => {
                self.toggle_fullscreen(window, cx);
                cx.notify();
            }
            "i" => {
                self.show_stats = !self.show_stats;
                cx.notify();
            }
            _ => {
                let mut handled = false;
                let _ = self.owner.update(cx, |v, cx| {
                    if cinema::apply_cinema_key(&mut v.client, key) {
                        handled = true;
                        cx.notify();
                    }
                });
                if handled {
                    cx.notify();
                }
            }
        }
    }
}

struct PopoutSnapshot {
    role: StageRole,
    stream: Option<VideoStream>,
    state: Option<CinemaStateDto>,
    image: Option<Arc<RenderImage>>,
    stream_cfg: StreamSettings,
    control: Control,
    volume: f32,
    muted: bool,
    stats: Option<StreamStats>,
}

impl Render for CinemaWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.fullscreen.sync(window.is_fullscreen());
        let snap = self.owner.upgrade().and_then(|owner_entity| {
            let owner = owner_entity.read(cx);
            let streams = owner.client.video_streams();
            let role = cinema::active_stage_role(owner, &streams, true)?;
            let watched = owner.client.watched_stream();
            let stream = cinema::active_stream(&streams, role, watched).cloned();
            let picture = owner.client.stage_picture();
            let state = owner.client.cinema_state();
            let stream_cfg = StreamSettings {
                quality: cinema::stage_quality(owner, role),
                fps: owner.client.screen_fps(),
                share_audio: owner.client.screen_share_audio(),
            };
            let volume = owner.client.cinema_volume();
            let muted = owner.client.cinema_muted();
            let metrics = self
                .show_stats
                .then(|| owner.client.stage_stats())
                .flatten();
            let image = self.stage.update(picture, window);
            Some(PopoutSnapshot {
                control: Control::new(role, state.as_ref()),
                role,
                stream,
                state,
                image,
                stream_cfg,
                volume,
                muted,
                stats: metrics,
            })
        });

        let Some(snap) = snap else {
            self.drop_image(window);
            return div().size_full().bg(rgb(THEATER_BG)).into_any_element();
        };

        let title = cinema::stage_title(snap.stream.as_ref(), snap.state.as_ref(), snap.role);
        if title != self.last_title {
            window.set_window_title(&title);
            self.last_title.clone_from(&title);
        }
        self.sync_sliders(snap.state.as_ref(), snap.volume, snap.muted, window, cx);

        let fullscreen = self.fullscreen.is_fullscreen();
        let paused = snap.state.as_ref().is_some_and(|s| s.paused);
        let narrow = f32::from(window.viewport_size().width) < NARROW_POPOUT_W;
        let show_controls = self.controls.visible(fullscreen, paused, Instant::now());
        let canvas = cinema::stage_canvas_frame(
            snap.image.clone(),
            cinema::stage_waiting(snap.role),
            paused,
            false,
            cinema::StatsOverlay::new(self.show_stats, snap.stats.as_ref()),
            fullscreen && show_controls,
            cx,
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|v, event: &gpui_kit::MouseDownEvent, window, cx| {
                window.focus(&v.focus, cx);
                if event.click_count >= 2 {
                    v.toggle_fullscreen(window, cx);
                    cx.notify();
                }
            }),
        )
        .into_any_element();

        let root = div()
            .id("cinema-popout-root")
            .size_full()
            .bg(rgb(THEATER_BG))
            .text_color(cx.theme().foreground)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key));

        if fullscreen {
            return self
                .render_fullscreen(root, &snap, canvas, show_controls, narrow, cx)
                .into_any_element();
        }
        let bar = self.stage_bar(&snap, false, narrow, cx);
        let controls = if snap.role.has_transport() {
            Some(self.transport_bar(&snap, false, narrow, cx))
        } else if snap.role == StageRole::Screen && narrow {
            Some(self.screen_audio_bar(&snap, cx))
        } else {
            None
        };
        root.child(
            v_flex()
                .size_full()
                .child(bar)
                .child(div().flex_1().min_h_0().child(canvas))
                .children(controls),
        )
        .into_any_element()
    }
}

impl CinemaWindow {
    fn render_fullscreen(
        &self,
        root: gpui_kit::Stateful<gpui_kit::Div>,
        snap: &PopoutSnapshot,
        canvas: AnyElement,
        show_controls: bool,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let top_bar = show_controls.then(|| {
            div()
                .id("popout-fs-top")
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .on_hover(cx.listener(|v, hovered: &bool, _, cx| {
                    v.controls.set_hover(*hovered);
                    cx.notify();
                }))
                .child(self.stage_bar(snap, true, narrow, cx))
        });
        let bottom_bar = (show_controls && snap.role.has_transport()).then(|| {
            div()
                .id("popout-fs-bottom")
                .absolute()
                .bottom_0()
                .left_0()
                .right_0()
                .on_hover(cx.listener(|v, hovered: &bool, _, cx| {
                    v.controls.set_hover(*hovered);
                    cx.notify();
                }))
                .child(self.transport_bar(snap, true, narrow, cx))
        });
        root.relative()
            .on_mouse_move(cx.listener(|v, _: &MouseMoveEvent, window, cx| {
                v.schedule_controls_hide(window, cx);
                cx.notify();
            }))
            .child(div().absolute().inset_0().size_full().child(canvas))
            .children(top_bar)
            .children(bottom_bar)
            .into_any_element()
    }

    fn stage_bar(
        &self,
        snap: &PopoutSnapshot,
        fullscreen: bool,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let paused = snap.state.as_ref().is_some_and(|s| s.paused);
        let title = cinema::stage_title(snap.stream.as_ref(), snap.state.as_ref(), snap.role);
        let icon = cinema::stage_icon(snap.stream.as_ref(), snap.role);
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
            .px(px(BAR_PAD_X))
            .gap_2()
            .border_b_1()
            .border_color(cx.theme().border)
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

        if let Some(action) = snap.state.as_ref().and_then(|s| s.last_action.as_ref())
            && !narrow
        {
            bar = bar.child(cinema::action_pill(action, cx));
        }

        bar = bar.child(Self::stats_button(self.show_stats, cx));

        match snap.role {
            StageRole::Host => bar.children(self.host_buttons(snap.stream_cfg, cx)),
            StageRole::Viewer => bar.child(Self::leave_button(cx)),
            StageRole::Screen => bar
                .when(!narrow, |b| b.child(self.volume_controls(snap, cx)))
                .child(Self::dock_back_button(cx))
                .child(Self::fullscreen_button(fullscreen, cx))
                .child(Self::leave_button(cx)),
            StageRole::OwnScreen => bar
                .child(Self::share_audio_button(snap.stream_cfg.share_audio, cx))
                .child(self.quality_button(snap.role, snap.stream_cfg, narrow, cx))
                .child(Self::dock_back_button(cx))
                .child(Self::fullscreen_button(fullscreen, cx))
                .child(Self::stop_screen_button(cx)),
        }
        .into_any_element()
    }

    fn host_buttons(&self, cfg: StreamSettings, cx: &mut Context<Self>) -> [AnyElement; 3] {
        [
            self.quality_button(StageRole::Host, cfg, false, cx),
            Button::new("popout-change-file")
                .ghost()
                .small()
                .icon(IconName::FolderOpen)
                .tooltip(t!("ui_cinema.open_file"))
                .on_click(cx.listener(|v, _, _, cx| {
                    let _ = v.owner.update(cx, |owner, cx| {
                        cinema::pick_movie_file(owner, cx);
                    });
                }))
                .into_any_element(),
            Button::new("popout-stop-host")
                .ghost()
                .small()
                .icon(IconName::Square)
                .label(t!("ui_cinema.stop"))
                .on_click(cx.listener(|v, _, window, cx| v.stop_host(window, cx)))
                .into_any_element(),
        ]
    }

    fn stats_button(active: bool, cx: &mut Context<Self>) -> AnyElement {
        Button::new("popout-stats-toggle")
            .ghost()
            .small()
            .icon(IconName::Info)
            .selected(active)
            .tooltip(t!("ui_cinema.stats_tooltip"))
            .on_click(cx.listener(|v, _, _, cx| {
                v.show_stats = !v.show_stats;
                cx.notify();
            }))
            .into_any_element()
    }

    fn leave_button(cx: &mut Context<Self>) -> AnyElement {
        Button::new("popout-leave")
            .ghost()
            .small()
            .icon(IconName::X)
            .label(t!("ui_cinema.leave"))
            .on_click(cx.listener(|v, _, window, cx| v.leave_stream(window, cx)))
            .into_any_element()
    }

    fn stop_screen_button(cx: &mut Context<Self>) -> AnyElement {
        Button::new("popout-stop-screen")
            .ghost()
            .small()
            .icon(IconName::Square)
            .label(t!("ui_cinema.stop"))
            .on_click(cx.listener(|v, _, window, cx| v.stop_screen(window, cx)))
            .into_any_element()
    }

    fn dock_back_button(cx: &mut Context<Self>) -> AnyElement {
        Button::new("popout-dock-back")
            .ghost()
            .small()
            .icon(IconName::PictureInPicture)
            .tooltip(t!("ui_cinema.dock_back"))
            .on_click(cx.listener(|v, _, window, cx| v.dock_back(window, cx)))
            .into_any_element()
    }

    fn fullscreen_button(fullscreen: bool, cx: &mut Context<Self>) -> AnyElement {
        let (icon, tip) = cinema::fullscreen_button_meta(fullscreen);
        Button::new("popout-fullscreen-btn")
            .ghost()
            .small()
            .icon(icon)
            .tooltip(tip)
            .on_click(cx.listener(|v, _, window, cx| {
                v.toggle_fullscreen(window, cx);
                cx.notify();
            }))
            .into_any_element()
    }

    fn transport_bar(
        &self,
        snap: &PopoutSnapshot,
        fullscreen: bool,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let position_ms = snap.state.as_ref().map_or(0, |s| s.position_ms);
        let duration_ms = snap.state.as_ref().map_or(0, |s| s.duration_ms);
        let bar_bg = if fullscreen {
            cx.theme().background.opacity(CHROME_OVERLAY_OPACITY)
        } else {
            cx.theme().background
        };
        v_flex()
            .flex_none()
            .px(px(BAR_PAD_X))
            .py_2()
            .gap_1p5()
            .border_t_1()
            .border_color(cx.theme().border)
            .bg(bar_bg)
            .child(cinema::seek_row(
                position_ms,
                duration_ms,
                &self.seek_slider,
                snap.control,
                cx,
            ))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(if snap.control.allowed() {
                        Self::playback_buttons(snap.state.as_ref(), cx)
                    } else {
                        cinema::locked_note(cx)
                    })
                    .child(self.right_controls(snap, fullscreen, narrow, cx)),
            )
            .into_any_element()
    }

    fn playback_buttons(state: Option<&CinemaStateDto>, cx: &mut Context<Self>) -> AnyElement {
        let position_ms = state.map_or(0, |s| s.position_ms);
        let duration_ms = state.map_or(0, |s| s.duration_ms);
        let paused = state.is_some_and(|s| s.paused);
        let has_state = state.is_some();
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
                Button::new("popout-back-10")
                    .ghost()
                    .small()
                    .icon(IconName::RotateCcw)
                    .tooltip(t!("ui_cinema.seek_back"))
                    .disabled(!has_state)
                    .on_click(cx.listener(move |v, _, _, cx| {
                        let _ = v.owner.update(cx, |owner, cx| {
                            owner.client.cinema_control(CinemaCommand::Seek {
                                position_ms: back_target,
                            });
                            cx.notify();
                        });
                        cx.notify();
                    })),
            )
            .child(
                Button::new("popout-play-pause")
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
                        let _ = v.owner.update(cx, |owner, cx| {
                            owner.client.cinema_control(cmd);
                            cx.notify();
                        });
                        cx.notify();
                    })),
            )
            .child(
                Button::new("popout-fwd-10")
                    .ghost()
                    .small()
                    .icon(IconName::RotateCw)
                    .tooltip(t!("ui_cinema.seek_forward"))
                    .disabled(!has_state)
                    .on_click(cx.listener(move |v, _, _, cx| {
                        let _ = v.owner.update(cx, |owner, cx| {
                            owner.client.cinema_control(CinemaCommand::Seek {
                                position_ms: fwd_target,
                            });
                            cx.notify();
                        });
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    fn right_controls(
        &self,
        snap: &PopoutSnapshot,
        fullscreen: bool,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let icon = cinema::volume_icon(snap.volume, snap.muted);
        let next_muted = !snap.muted;
        let mut right = h_flex().flex_none().items_center().gap_2();
        if let Control::Host { shared } = snap.control {
            right = right.child(Self::share_control_button(shared, narrow, cx));
        }
        if let Some(state) = snap.state.as_ref()
            && snap.control.allowed()
            && !state.audio_tracks.is_empty()
        {
            right = right.child(self.audio_track_button(state, narrow, cx));
        }
        right
            .child(
                h_flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        Button::new("popout-mute")
                            .ghost()
                            .small()
                            .icon(icon)
                            .tooltip(if snap.muted {
                                t!("ui_cinema.unmute")
                            } else {
                                t!("ui_cinema.mute")
                            })
                            .on_click(cx.listener(move |v, _, _, cx| {
                                let _ = v.owner.update(cx, |owner, cx| {
                                    owner.client.set_cinema_muted(next_muted);
                                    cx.notify();
                                });
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .w(px(VOLUME_SLIDER_W))
                            .child(Slider::new(&self.volume_slider)),
                    ),
            )
            .child(Self::dock_back_button(cx))
            .child(Self::fullscreen_button(fullscreen, cx))
            .into_any_element()
    }

    fn share_control_button(shared: bool, narrow: bool, cx: &mut Context<Self>) -> AnyElement {
        let (icon, label, tip) = cinema::share_control_meta(shared);
        Button::new("popout-share-control")
            .ghost()
            .small()
            .icon(icon)
            .when(!narrow, |b| b.label(label))
            .selected(shared)
            .tooltip(tip)
            .on_click(cx.listener(move |v, _, _, cx| {
                let _ = v.owner.update(cx, |owner, cx| {
                    owner.client.share_cinema_control(!shared);
                    cx.notify();
                });
                cx.notify();
            }))
            .into_any_element()
    }

    fn audio_track_button(
        &self,
        state: &CinemaStateDto,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active_label = cinema::active_audio_label(state);
        let tracks = state.audio_tracks.clone();
        let active = state.active_audio;
        let owner = self.owner.clone();
        let this = cx.entity().downgrade();
        Button::new("popout-audio-track")
            .ghost()
            .small()
            .icon(IconName::AudioLines)
            .when(!narrow, |b| b.label(active_label))
            .tooltip(t!("ui_cinema.audio_track"))
            .dropdown_menu(move |mut menu, _, _| {
                for track in &tracks {
                    let track_id = track.id;
                    let owner = owner.clone();
                    let this = this.clone();
                    let item = PopupMenuItem::new(track.label.clone())
                        .checked(active == Some(track_id))
                        .on_click(move |_, _, cx| {
                            let _ = owner.update(cx, |v, cx| {
                                v.client
                                    .cinema_control(CinemaCommand::SelectAudio { track_id });
                                cx.notify();
                            });
                            let _ = this.update(cx, |_, cx| cx.notify());
                        });
                    menu = menu.item(item);
                }
                menu
            })
            .into_any_element()
    }

    fn screen_audio_bar(&self, snap: &PopoutSnapshot, cx: &mut Context<Self>) -> AnyElement {
        h_flex()
            .flex_none()
            .h(px(STAGE_BAR_H))
            .px(px(BAR_PAD_X))
            .justify_end()
            .items_center()
            .border_t_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .child(self.volume_controls(snap, cx))
            .into_any_element()
    }

    fn volume_controls(&self, snap: &PopoutSnapshot, cx: &mut Context<Self>) -> AnyElement {
        let icon = cinema::volume_icon(snap.volume, snap.muted);
        let next_muted = !snap.muted;
        h_flex()
            .items_center()
            .gap_1p5()
            .child(
                Button::new("popout-mute")
                    .ghost()
                    .small()
                    .icon(icon)
                    .tooltip(if snap.muted {
                        t!("ui_cinema.unmute")
                    } else {
                        t!("ui_cinema.mute")
                    })
                    .on_click(cx.listener(move |v, _, _, cx| {
                        let _ = v.owner.update(cx, |owner, cx| {
                            owner.client.set_cinema_muted(next_muted);
                            cx.notify();
                        });
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .w(px(VOLUME_SLIDER_W))
                    .child(Slider::new(&self.volume_slider)),
            )
            .into_any_element()
    }

    fn share_audio_button(enabled: bool, cx: &mut Context<Self>) -> AnyElement {
        let next = !enabled;
        Button::new("popout-share-audio")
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
                let _ = v.owner.update(cx, |owner, cx| {
                    owner.client.set_screen_share_audio(next);
                    cx.notify();
                });
                cx.notify();
            }))
            .into_any_element()
    }

    fn quality_button(
        &self,
        role: StageRole,
        cfg: StreamSettings,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let owner = self.owner.clone();
        let this = cx.entity().downgrade();
        Button::new("popout-quality")
            .ghost()
            .small()
            .icon(IconName::SlidersHorizontal)
            .label(cinema::quality_button_label(role, cfg, narrow))
            .tooltip(t!("ui_cinema.quality"))
            .dropdown_menu(move |mut menu, _, _| {
                for &q in cinema::quality_choices(role) {
                    let owner = owner.clone();
                    let this = this.clone();
                    menu = menu.item(
                        PopupMenuItem::new(q.label())
                            .checked(cfg.quality == q)
                            .on_click(move |_, _, cx| {
                                let _ = owner.update(cx, |v, cx| {
                                    cinema::apply_stage_quality(v, role, q);
                                    cx.notify();
                                });
                                let _ = this.update(cx, |_, cx| cx.notify());
                            }),
                    );
                }
                if role == StageRole::OwnScreen {
                    menu = menu.separator();
                    for fps in FRAME_RATES {
                        let owner = owner.clone();
                        let this = this.clone();
                        menu = menu.item(
                            PopupMenuItem::new(format!("{fps} fps"))
                                .checked(cfg.fps == fps)
                                .on_click(move |_, _, cx| {
                                    let _ = owner.update(cx, |v, cx| {
                                        v.client.set_screen_fps(fps);
                                        cx.notify();
                                    });
                                    let _ = this.update(cx, |_, cx| cx.notify());
                                }),
                        );
                    }
                }
                menu
            })
            .into_any_element()
    }
}

fn subscribe_seek(slider: &Entity<SliderState>, cx: &mut Context<CinemaWindow>) -> Subscription {
    cx.subscribe(slider, |this, _, event: &SliderEvent, cx| {
        let SliderEvent::Change(value) = event else {
            return;
        };
        if this.syncing_sliders || this.last_duration_ms == 0 {
            return;
        }
        let position_ms = cinema::permille_to_ms(value.start(), this.last_duration_ms);
        this.last_seek_permille = value.start();
        let _ = this.owner.update(cx, |v, cx| {
            v.client.cinema_control(CinemaCommand::Seek { position_ms });
            cx.notify();
        });
        cx.notify();
    })
}

fn subscribe_volume(slider: &Entity<SliderState>, cx: &mut Context<CinemaWindow>) -> Subscription {
    cx.subscribe(slider, |this, _, event: &SliderEvent, cx| {
        let SliderEvent::Change(value) = event else {
            return;
        };
        if this.syncing_sliders {
            return;
        }
        let pct = value.start().clamp(0.0, 100.0);
        this.last_volume_pct = pct;
        let _ = this.owner.update(cx, |v, cx| {
            v.client.set_cinema_volume(pct / 100.0);
            cx.notify();
        });
        cx.notify();
    })
}

impl ClientView {
    /// Loest das laufende Video in ein eigenes GPUI-Fenster heraus.
    pub(super) fn pop_out_cinema(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(popout) = self.cinema_ui.popout() {
            if popout.focus(cx) {
                return;
            }
            self.cinema_ui.clear_popout();
        }
        if self.cinema_ui.is_popout_opening() {
            return;
        }
        let streams = self.client.video_streams();
        let Some(role) = cinema::active_stage_role(self, &streams, true) else {
            return;
        };
        let state = self.client.cinema_state();
        let stream = cinema::active_stream(&streams, role, self.client.watched_stream());
        let title = cinema::stage_title(stream, state.as_ref(), role);

        self.cinema_ui.set_fullscreen(false, window, cx);
        self.cinema_ui.drop_stage_image(window);
        self.cinema_ui.set_popout_opening();

        let owner = cx.entity().downgrade();
        let initial_volume = self.client.cinema_volume();
        let bounds = Bounds::centered(None, size(px(POPOUT_W), px(POPOUT_H)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(POPOUT_MIN_W), px(POPOUT_MIN_H))),
            titlebar: Some(TitlebarOptions {
                title: Some(title.clone().into()),
                ..TitlebarOptions::default()
            }),
            focus: true,
            // Wie das Hauptfenster: Video auch ohne Fokus fluessig (echo-359).
            inactive_frame_interval: None,
            ..WindowOptions::default()
        };
        let task = gpui_kit::open_window(options, cx, move |window, cx| {
            cx.new(|cx| CinemaWindow::new(owner, initial_volume, title, window, cx))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |view, cx| view.popout_opened(result, cx));
        })
        .detach();
        cx.notify();
    }

    fn popout_opened(
        &mut self,
        result: anyhow::Result<(AnyWindowHandle, Entity<CinemaWindow>)>,
        cx: &mut Context<Self>,
    ) {
        let streams = self.client.video_streams();
        let still_active = cinema::active_stage_role(self, &streams, true).is_some();
        match result {
            Ok((window, view)) if still_active => {
                self.cinema_ui.set_popout(PopoutHandle { window, view });
                cx.notify();
            }
            Ok((window, view)) => {
                self.cinema_ui.clear_popout();
                PopoutHandle { window, view }.close(cx);
                cx.notify();
            }
            Err(_) => {
                self.cinema_ui.clear_popout();
                cx.notify();
            }
        }
    }

    /// Bringt das offene Pop-out-Fenster wieder nach vorn.
    pub(super) fn focus_popout(&mut self, cx: &mut Context<Self>) {
        if let Some(popout) = self.cinema_ui.popout()
            && !popout.focus(cx)
        {
            self.cinema_ui.clear_popout();
            cx.notify();
        }
    }

    /// Holt das Video aus dem Pop-out zurueck auf die Hauptbuehne.
    pub(super) fn dock_back_cinema(&mut self, cx: &mut Context<Self>) {
        if let Some(popout) = self.cinema_ui.take_popout() {
            popout.close(cx);
        }
        self.cinema_ui.set_overview_flag(false);
        self.show_feature(Feature::Cinema, cx);
    }

    /// Schliesst das Pop-out-Fenster, z. B. beim Beenden oder Verlassen.
    pub(super) fn close_popout(&mut self, cx: &mut Context<Self>) {
        if let Some(popout) = self.cinema_ui.take_popout() {
            popout.close(cx);
        }
    }

    /// Weckt das Pop-out-Fenster bei neuen Bildern oder schliesst es, wenn der
    /// Stream geendet hat.
    pub(super) fn notify_popout(&mut self, cx: &mut Context<Self>) {
        if !self.cinema_ui.is_popped_out() {
            return;
        }
        let streams = self.client.video_streams();
        if cinema::active_stage_role(self, &streams, true).is_none() {
            self.close_popout(cx);
            return;
        }
        if let Some(popout) = self.cinema_ui.popout()
            && !popout.notify(cx)
        {
            self.cinema_ui.clear_popout();
        }
    }

    fn on_popout_closed(&mut self, cx: &mut Context<Self>) {
        self.cinema_ui.clear_popout();
        if self.cinema_ui.is_overview() {
            self.client.set_preview_own_screen(false);
        }
        cx.notify();
    }

    fn on_popout_dock_back(&mut self, cx: &mut Context<Self>) {
        self.cinema_ui.clear_popout();
        self.cinema_ui.set_overview_flag(false);
        self.show_feature(Feature::Cinema, cx);
    }
}
