//! Der Kino-Tab: Uebersicht aller Streams im Kanal ([`super::gallery`]) oder
//! die Buehne mit einem davon (echo-172). Filme haben dazu die gemeinsame
//! Transportleiste (Abspielen, Pause, +/-10 s, Zeitleiste, Tonspurwahl),
//! Host-Qualitaet und eigene Lautstaerke.

use std::sync::Arc;

use echo_media::video::VideoQuality;
use echo_protocol::{CinemaActionDto, CinemaCommand, CinemaStateDto};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    KeyDownEvent, MouseButton, ObjectFit, ParentElement as _, PathPromptOptions, RenderImage,
    SharedString, Styled as _, StyledImage as _, Subscription, Window, div, img,
    prelude::FluentBuilder as _, px, rgb,
};
use rust_i18n::t;

use super::ClientView;
use super::gallery;
use super::screen::StageImage;
use super::typography::Typography as _;
use crate::client::{StreamSource, VideoStream};

const STAGE_BAR_H: f32 = 44.0;
/// So viele Zeichen des Titels passen auf den Knopf im Kanalkopf.
const HEADER_LABEL: usize = 26;
const HEADER_LABEL_NARROW: usize = 14;
const STREAM_DOT: f32 = 7.0;
const SEEK_SCALE: f32 = 1_000.0;
const VOLUME_SLIDER_W: f32 = 88.0;
const SEEK_STEP_MS: u64 = 10_000;
pub(super) const THEATER_BG: u32 = 0x000b_0c10;

/// UI-Zustand des Kinos in `ClientView`: Bild-Atlas, Schieberegler und Vollbild.
pub(super) struct CinemaUi {
    stage: StageImage,
    seek_slider: Entity<SliderState>,
    volume_slider: Entity<SliderState>,
    fullscreen: bool,
    /// Der Host sieht die Uebersicht, waehrend sein Film weiterlaeuft.
    overview: bool,
    syncing_sliders: bool,
    last_duration_ms: u64,
    last_seek_permille: f32,
    last_volume_pct: f32,
    _subscriptions: Vec<Subscription>,
}

impl CinemaUi {
    pub(super) fn new(initial_volume: f32, cx: &mut Context<ClientView>) -> Self {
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

        let seek_sub = cx.subscribe(&seek_slider, |this, _, event: &SliderEvent, cx| {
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
            let frac = f64::from((value.start() / SEEK_SCALE).clamp(0.0, 1.0));
            #[allow(
                clippy::cast_precision_loss,
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss
            )]
            let position_ms = (duration as f64 * frac).round() as u64;
            this.cinema_ui.last_seek_permille = value.start();
            this.client
                .cinema_control(CinemaCommand::Seek { position_ms });
            cx.notify();
        });

        let vol_sub = cx.subscribe(&volume_slider, |this, _, event: &SliderEvent, cx| {
            let SliderEvent::Change(value) = event else {
                return;
            };
            if this.cinema_ui.syncing_sliders {
                return;
            }
            let pct = value.start().clamp(0.0, 100.0);
            this.cinema_ui.last_volume_pct = pct;
            this.client.set_cinema_volume(pct / 100.0);
            cx.notify();
        });

        Self {
            stage: StageImage::default(),
            seek_slider,
            volume_slider,
            fullscreen: false,
            overview: false,
            syncing_sliders: false,
            last_duration_ms: 0,
            last_seek_permille: 0.0,
            last_volume_pct: initial_pct,
            _subscriptions: vec![seek_sub, vol_sub],
        }
    }

    pub(super) fn is_fullscreen(&self) -> bool {
        self.fullscreen
    }

    pub(super) fn set_fullscreen(&mut self, on: bool) {
        self.fullscreen = on;
    }

    /// Zurueck zur Uebersicht, oder mit `false` auf die Buehne.
    pub(super) fn show_overview(&mut self, on: bool) {
        self.overview = on;
        if on {
            self.fullscreen = false;
        }
    }

    pub(super) fn toggle_fullscreen(&mut self) {
        self.fullscreen = !self.fullscreen;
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
            #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
            let permille = if state.duration_ms > 0 {
                ((state.position_ms as f64 / state.duration_ms as f64) * f64::from(SEEK_SCALE))
                    .clamp(0.0, f64::from(SEEK_SCALE)) as f32
            } else {
                0.0
            };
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
    let button = Button::new("header-streams").when(narrow, Sizable::small);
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

/// Was auf der Buehne steht; `None` = Uebersicht.
fn on_stage(view: &ClientView, streams: &[VideoStream]) -> Option<StageRole> {
    if let Some(id) = view.client.watched_stream() {
        return Some(match streams.iter().find(|s| s.id == id) {
            Some(s) if s.source == StreamSource::Screen => StageRole::Screen,
            _ => StageRole::Viewer,
        });
    }
    (view.client.hosting_cinema() && !view.cinema_ui.overview).then_some(StageRole::Host)
}

/// Der Kino-Tab im Inhaltsbereich.
pub(super) fn render(
    view: &mut ClientView,
    streams: &[VideoStream],
    narrow: bool,
    window: &mut Window,
    cx: &mut Context<ClientView>,
) -> AnyElement {
    render_stage(view, streams, narrow, false, window, cx)
        .unwrap_or_else(|| gallery::render(view, streams, narrow, cx))
}

/// Vollbild-Overlay ueber dem gesamten Fenster (analog `ImageViewer`).
pub(super) fn render_fullscreen(
    view: &mut ClientView,
    streams: &[VideoStream],
    window: &mut Window,
    cx: &mut Context<ClientView>,
) -> Option<AnyElement> {
    if !view.cinema_ui.fullscreen {
        return None;
    }
    let Some(inner) = render_stage(view, streams, false, true, window, cx) else {
        view.cinema_ui.fullscreen = false;
        return None;
    };
    Some(
        div()
            .id("cinema-fullscreen")
            .absolute()
            .inset_0()
            .size_full()
            .bg(rgb(THEATER_BG))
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
    let role = on_stage(view, streams);
    let picture = role.and_then(|_| view.client.stage_picture());
    // Auch ohne Buehne: so faellt das letzte Bild aus dem Atlas.
    let image = view.cinema_ui.stage.update(picture, window);
    let role = role?;
    let state = view.client.cinema_state();
    let volume = view.client.cinema_volume();
    let muted = view.client.cinema_muted();
    view.cinema_ui
        .sync_sliders(state.as_ref(), volume, muted, window, cx);
    let watched = view.client.watched_stream();
    let stream = streams.iter().find(|s| match role {
        StageRole::Host => s.own && s.source == StreamSource::Movie,
        StageRole::Viewer | StageRole::Screen => Some(s.id) == watched,
    });
    Some(stage(
        StageProps {
            stream,
            state: state.as_ref(),
            image,
            role,
            quality: view.client.cinema_quality(),
            volume,
            muted,
            fullscreen,
            narrow,
            seek_slider: &view.cinema_ui.seek_slider,
            volume_slider: &view.cinema_ui.volume_slider,
        },
        cx,
    ))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StageRole {
    /// Der eigene Film.
    Host,
    /// Der Film eines anderen.
    Viewer,
    /// Ein geteilter Bildschirm: ohne Ton und ohne Steuerung.
    Screen,
}

struct StageProps<'a> {
    stream: Option<&'a VideoStream>,
    state: Option<&'a CinemaStateDto>,
    image: Option<Arc<RenderImage>>,
    role: StageRole,
    quality: VideoQuality,
    volume: f32,
    muted: bool,
    fullscreen: bool,
    narrow: bool,
    seek_slider: &'a Entity<SliderState>,
    volume_slider: &'a Entity<SliderState>,
}

fn stage(props: StageProps<'_>, cx: &mut Context<ClientView>) -> AnyElement {
    let inset = if props.fullscreen {
        px(0.0)
    } else {
        super::app_inset(props.narrow)
    };
    let bar = stage_bar(&props, cx);
    let paused = props.state.is_some_and(|s| s.paused);
    let controls = (props.role != StageRole::Screen).then(|| transport_bar(&props, cx));
    let waiting = if props.role == StageRole::Screen {
        t!("ui_screen.waiting")
    } else {
        t!("ui_cinema.buffering")
    };
    let canvas = stage_canvas(props.image, waiting.into(), paused, props.fullscreen, cx);

    v_flex()
        .id("cinema-stage")
        .flex_1()
        .min_h_0()
        .size_full()
        .bg(if props.fullscreen {
            rgb(THEATER_BG).into()
        } else {
            cx.theme().background
        })
        .on_key_down(cx.listener(on_cinema_key))
        .child(bar)
        .child(div().flex_1().min_h_0().p(inset).child(canvas))
        .children(controls)
        .into_any_element()
}

fn stage_bar(props: &StageProps<'_>, cx: &mut Context<ClientView>) -> AnyElement {
    let paused = props.state.is_some_and(|s| s.paused);
    let title = props
        .stream
        .map(gallery::stream_title)
        .or_else(|| props.state.map(|s| s.title.clone()))
        .unwrap_or_else(|| t!("ui_cinema.kind_movie").into_owned());
    let icon = props
        .stream
        .map_or(IconName::Clapperboard, |s| gallery::source_icon(s.source));
    let dot_color = if paused {
        cx.theme().warning
    } else {
        cx.theme().success
    };

    let mut bar = h_flex()
        .h(px(STAGE_BAR_H))
        .flex_none()
        .px(super::app_inset(props.narrow))
        .gap_2()
        .border_b_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().background)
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

    if let Some(action) = props.state.and_then(|s| s.last_action.as_ref())
        && !props.narrow
    {
        bar = bar.child(
            div()
                .px_2()
                .py_0p5()
                .rounded_full()
                .bg(cx.theme().secondary)
                .border_1()
                .border_color(cx.theme().border)
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(describe_action(action)),
        );
    }

    match props.role {
        StageRole::Host => bar.children(host_buttons(props.quality, cx)),
        StageRole::Viewer => bar.child(leave_button(cx)),
        // Ohne Transportleiste steht das Vollbild hier oben.
        StageRole::Screen => bar
            .child(fullscreen_button(props.fullscreen, cx))
            .child(leave_button(cx)),
    }
    .into_any_element()
}

/// Qualitaet, Uebersicht, anderer Film, beenden.
fn host_buttons(quality: VideoQuality, cx: &mut Context<ClientView>) -> [AnyElement; 4] {
    [
        quality_button(quality, cx),
        Button::new("cinema-overview")
            .ghost()
            .small()
            .icon(IconName::LayoutGrid)
            .tooltip(t!("ui_cinema.overview"))
            .on_click(cx.listener(|v, _, _, cx| {
                v.cinema_ui.show_overview(true);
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
                v.cinema_ui.set_fullscreen(false);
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
            v.cinema_ui.show_overview(true);
            v.client.stop_watching();
            v.after_change(window, cx);
        }))
        .into_any_element()
}

fn stage_canvas(
    image: Option<Arc<RenderImage>>,
    waiting: SharedString,
    paused: bool,
    fullscreen: bool,
    cx: &mut Context<ClientView>,
) -> AnyElement {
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
        .when(!fullscreen, |d| {
            d.rounded_lg().border_1().border_color(cx.theme().border)
        })
        .bg(rgb(THEATER_BG))
        .overflow_hidden()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|v, event: &gpui_kit::MouseDownEvent, _, cx| {
                if event.click_count >= 2 {
                    v.cinema_ui.toggle_fullscreen();
                    cx.notify();
                }
            }),
        )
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
                    .border_1()
                    .border_color(cx.theme().border)
                    .text_xs()
                    .strong()
                    .child(t!("ui_cinema.paused_badge")),
            )
        })
        .into_any_element()
}

fn transport_bar(props: &StageProps<'_>, cx: &mut Context<ClientView>) -> AnyElement {
    let position_ms = props.state.map_or(0, |s| s.position_ms);
    let duration_ms = props.state.map_or(0, |s| s.duration_ms);
    let seek_row = h_flex()
        .w_full()
        .items_center()
        .gap_2p5()
        .child(
            div()
                .w(px(54.0))
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(format_clock(position_ms)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(Slider::new(props.seek_slider)),
        )
        .child(
            div()
                .w(px(54.0))
                .flex()
                .justify_end()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(format_clock(duration_ms)),
        );

    v_flex()
        .flex_none()
        .px(super::app_inset(props.narrow))
        .py_2()
        .gap_1p5()
        .border_t_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().background)
        .child(seek_row)
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap_2()
                .child(playback_buttons(props, cx))
                .child(right_transport_controls(props, cx)),
        )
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

fn right_transport_controls(props: &StageProps<'_>, cx: &mut Context<ClientView>) -> AnyElement {
    let volume_icon = if props.muted || props.volume <= 0.001 {
        IconName::VolumeX
    } else if props.volume < 0.5 {
        IconName::Volume1
    } else {
        IconName::Volume2
    };
    let next_muted = !props.muted;

    let mut right = h_flex().items_center().gap_2();
    if let Some(state) = props.state
        && !state.audio_tracks.is_empty()
    {
        right = right.child(audio_track_button(state, props.narrow, cx));
    }

    right
        .child(
            h_flex()
                .items_center()
                .gap_1p5()
                .child(
                    Button::new("cinema-mute")
                        .ghost()
                        .small()
                        .icon(volume_icon)
                        .tooltip(if props.muted {
                            t!("ui_cinema.unmute")
                        } else {
                            t!("ui_cinema.mute")
                        })
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.client.set_cinema_muted(next_muted);
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .w(px(VOLUME_SLIDER_W))
                        .child(Slider::new(props.volume_slider)),
                ),
        )
        .child(fullscreen_button(props.fullscreen, cx))
        .into_any_element()
}

fn fullscreen_button(fullscreen: bool, cx: &mut Context<ClientView>) -> AnyElement {
    let (icon, tip) = if fullscreen {
        (IconName::Minimize2, t!("ui_cinema.exit_fullscreen"))
    } else {
        (IconName::Maximize2, t!("ui_cinema.fullscreen"))
    };
    Button::new("cinema-fullscreen-btn")
        .ghost()
        .small()
        .icon(icon)
        .tooltip(tip)
        .on_click(cx.listener(|v, _, _, cx| {
            v.cinema_ui.toggle_fullscreen();
            cx.notify();
        }))
        .into_any_element()
}

fn audio_track_button(
    state: &CinemaStateDto,
    narrow: bool,
    cx: &mut Context<ClientView>,
) -> AnyElement {
    let active_label = state
        .active_audio
        .and_then(|id| state.audio_tracks.iter().find(|t| t.id == id))
        .map_or_else(
            || t!("ui_cinema.audio_track").into_owned(),
            |t| short_label(&t.label, if narrow { 14 } else { 22 }),
        );
    let tracks = state.audio_tracks.clone();
    let active = state.active_audio;
    let view = cx.entity();

    Button::new("cinema-audio-track")
        .ghost()
        .small()
        .icon(IconName::AudioLines)
        .label(active_label)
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
                            cx.notify();
                        });
                    });
                menu = menu.item(item);
            }
            menu
        })
        .into_any_element()
}

fn quality_button(current: VideoQuality, cx: &mut Context<ClientView>) -> AnyElement {
    let label = current.label();
    let view = cx.entity();
    Button::new("cinema-quality")
        .ghost()
        .small()
        .icon(IconName::SlidersHorizontal)
        .label(label)
        .tooltip(t!("ui_cinema.quality"))
        .dropdown_menu(move |mut menu, _, _| {
            for q in [VideoQuality::P720, VideoQuality::P1080] {
                let view = view.clone();
                menu = menu.item(
                    PopupMenuItem::new(q.label())
                        .checked(current == q)
                        .on_click(move |_, _, cx| {
                            view.update(cx, |v, cx| {
                                v.client.set_cinema_quality(q);
                                cx.notify();
                            });
                        }),
                );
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
                v.cinema_ui.show_overview(false);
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
    _window: &mut Window,
    cx: &mut Context<ClientView>,
) {
    let key = event.keystroke.key.as_str();
    match key {
        "escape" if view.cinema_ui.is_fullscreen() => {
            view.cinema_ui.set_fullscreen(false);
            cx.notify();
        }
        "f" => {
            view.cinema_ui.toggle_fullscreen();
            cx.notify();
        }
        "space" => {
            if let Some(state) = view.client.cinema_state() {
                let cmd = if state.paused {
                    CinemaCommand::Play
                } else {
                    CinemaCommand::Pause
                };
                view.client.cinema_control(cmd);
                cx.notify();
            }
        }
        "left" => {
            if let Some(state) = view.client.cinema_state() {
                view.client.cinema_control(CinemaCommand::Seek {
                    position_ms: state.position_ms.saturating_sub(SEEK_STEP_MS),
                });
                cx.notify();
            }
        }
        "right" => {
            if let Some(state) = view.client.cinema_state() {
                view.client.cinema_control(CinemaCommand::Seek {
                    position_ms: state
                        .position_ms
                        .saturating_add(SEEK_STEP_MS)
                        .min(state.duration_ms),
                });
                cx.notify();
            }
        }
        "m" => {
            let muted = !view.client.cinema_muted();
            view.client.set_cinema_muted(muted);
            cx.notify();
        }
        "up" => {
            let next = (view.client.cinema_volume() + 0.1).min(1.0);
            view.client.set_cinema_volume(next);
            cx.notify();
        }
        "down" => {
            let next = (view.client.cinema_volume() - 0.1).max(0.0);
            view.client.set_cinema_volume(next);
            cx.notify();
        }
        _ => {}
    }
}

fn describe_action(action: &CinemaActionDto) -> String {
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

fn short_label(text: &str, max_chars: usize) -> String {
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
}
