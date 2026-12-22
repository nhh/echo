//! Videos in Chat und Timeline (echo-386): ein Standbild mit Abspielknopf,
//! und an der Stelle, die gerade spielt, der Player mit seiner Leiste. Auf
//! Wunsch fuellt er das ganze Fenster.
//!
//! [`ClipPane`] gibt es einmal; [`frame`] setzt es dort ein, wo das Video
//! laeuft. So stoert es niemanden, dass derselbe Post in der Timeline und
//! im Thread steht.

use std::time::Instant;

use echo_core::{ChatImageState, ChatVideo};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Global,
    InteractiveElement as _, IntoElement, KeyDownEvent, ObjectFit, ParentElement as _, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, StyledImage as _, Subscription,
    WeakEntity, Window, black, div, img, prelude::FluentBuilder as _, px, rgb, white,
};
use rust_i18n::t;

use super::ClientView;
use super::cinema::{
    CONTROLS_HIDE_DELAY, ControlsHide, THEATER_BG, format_clock, permille_to_ms, volume_icon,
};
use super::image_cache;
use super::portraits;
use super::screen::StageImage;
use crate::clip::{Clip, ClipCommand, ClipState};

/// Schmaler wird ein Hochkant-Video nicht gezeigt, sonst passt die Leiste
/// nicht darunter; daneben bleibt es schwarz.
const MIN_W: f32 = 200.0;
/// Darunter laesst die Leiste Laenge und Lautstaerkeregler weg.
const FULL_BAR_W: f32 = 300.0;
const PLAY_SIZE: f32 = 52.0;
const VOLUME_W: f32 = 72.0;
const VEIL: f32 = 0.55;
const BADGE_INSET: f32 = 8.0;
/// Die Zeitleiste rechnet in Tausendsteln.
const SEEK_STEPS: f32 = 1_000.0;
/// So weit springen die Pfeiltasten in der grossen Ansicht.
const KEY_JUMP_MS: u64 = 5_000;
/// So oft darf ein laufendes Video beim Zeichnen fehlen, bevor es endet:
/// direkt nach dem Klick steht es erst im naechsten Bild.
const UNSEEN_FRAMES: u8 = 2;

/// Der eine Player, fuer alle Ansichten erreichbar.
struct SharedPane(Entity<ClipPane>);

impl Global for SharedPane {}

pub(super) struct ClipPane {
    view: WeakEntity<ClientView>,
    seek: Entity<SliderState>,
    volume: Entity<SliderState>,
    duration_ms: u64,
    stage: StageImage,
    controls: ControlsHide,
    large: bool,
    /// Wurde seit dem letzten Bild gezeichnet.
    seen: bool,
    unseen_frames: u8,
    /// Breite an der Stelle im Verlauf.
    width: f32,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

/// Legt den Player an und macht ihn allen Ansichten bekannt.
pub(super) fn install(
    view: WeakEntity<ClientView>,
    cx: &mut Context<ClientView>,
) -> Entity<ClipPane> {
    let pane = cx.new(|cx| ClipPane::new(view, cx));
    cx.set_global(SharedPane(pane.clone()));
    pane
}

impl ClipPane {
    fn new(view: WeakEntity<ClientView>, cx: &mut Context<Self>) -> Self {
        let seek = cx.new(|_| SliderState::new().min(0.0).max(SEEK_STEPS).step(1.0));
        let volume = cx.new(|_| SliderState::new().min(0.0).max(100.0).step(1.0));
        let on_seek = cx.subscribe(&seek, |this: &mut Self, _, event: &SliderEvent, cx| {
            if let SliderEvent::Change(value) = event {
                let target = permille_to_ms(value.start(), this.duration_ms);
                this.control(ClipCommand::Seek(target), cx);
            }
        });
        let on_volume = cx.subscribe(&volume, |this: &mut Self, _, event: &SliderEvent, cx| {
            if let SliderEvent::Change(value) = event {
                let volume = value.start() / 100.0;
                this.with_view(cx, |v| v.client.set_clip_volume(volume));
            }
        });
        Self {
            view,
            seek,
            volume,
            duration_ms: 0,
            stage: StageImage::default(),
            controls: ControlsHide::default(),
            large: false,
            seen: false,
            unseen_frames: 0,
            width: FULL_BAR_W,
            focus: cx.focus_handle(),
            _subscriptions: vec![on_seek, on_volume],
        }
    }

    fn with_view(&self, cx: &mut Context<Self>, change: impl FnOnce(&mut ClientView)) {
        let _ = self.view.update(cx, |view, cx| {
            change(view);
            cx.notify();
        });
    }

    fn control(&self, command: ClipCommand, cx: &mut Context<Self>) {
        self.with_view(cx, |v| v.client.control_clip(command));
    }

    fn play(&mut self, clip: Clip, width: f32, window: &mut Window, cx: &mut Context<Self>) {
        self.width = width;
        self.large = false;
        self.unseen_frames = 0;
        self.with_view(cx, |v| v.client.play_clip(clip));
        self.show_controls(window, cx);
    }

    /// Fuellt das Fenster oder kehrt in den Verlauf zurueck.
    pub(super) fn set_large(&mut self, large: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.large = large;
        if large {
            window.focus(&self.focus, cx);
        }
        self.control(ClipCommand::Large(large), cx);
        self.show_controls(window, cx);
    }

    /// Zeigt die Leiste und blendet sie nach etwas Ruhe wieder aus.
    pub(super) fn show_controls(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let generation = self.controls.note_move(Instant::now());
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(CONTROLS_HIDE_DELAY).await;
            let _ = this.update(cx, |this, cx| {
                if this.controls.is_current(generation) {
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let position = self
            .view
            .read_with(cx, |v, _| v.client.clip().map_or(0, |(_, s)| s.position_ms))
            .unwrap_or(0);
        match event.keystroke.key.as_str() {
            "escape" => self.set_large(false, window, cx),
            "space" => self.control(ClipCommand::Toggle, cx),
            "left" => self.control(ClipCommand::Seek(position.saturating_sub(KEY_JUMP_MS)), cx),
            "right" => self.control(ClipCommand::Seek(position + KEY_JUMP_MS), cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn sync_sliders(
        &mut self,
        state: ClipState,
        volume: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.duration_ms = state.duration_ms;
        set_slider(
            &self.seek,
            permille(state.position_ms, state.duration_ms),
            window,
            cx,
        );
        set_slider(&self.volume, (volume * 100.0).round(), window, cx);
    }

    fn bar(
        &self,
        state: ClipState,
        muted: bool,
        volume: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roomy = self.large || self.width >= FULL_BAR_W;
        let time = if roomy {
            format!(
                "{} / {}",
                format_clock(state.position_ms),
                format_clock(state.duration_ms)
            )
        } else {
            format_clock(state.position_ms)
        };
        let (play_icon, play_tip) = if state.paused {
            (IconName::Play, t!("ui_clip.play"))
        } else {
            (IconName::Pause, t!("ui_clip.pause"))
        };
        let (size_icon, size_tip) = if self.large {
            (IconName::Minimize, t!("ui_clip.small"))
        } else {
            (IconName::Maximize, t!("ui_clip.large"))
        };
        let next_large = !self.large;
        v_flex()
            .id("clip-bar")
            // Verdeckt das Bild: ein Klick auf die Leiste haelt nicht an.
            .occlude()
            .absolute()
            .bottom_0()
            .left_0()
            .right_0()
            .px_2()
            .pt_2()
            .pb_1()
            .gap_1()
            .bg(black().opacity(VEIL))
            .text_color(white())
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                this.controls.set_hover(*over);
                cx.notify();
            }))
            .child(on_dark(&self.seek))
            .child(
                h_flex()
                    .gap_1()
                    .child(
                        bar_button("clip-play", play_icon, play_tip).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.control(ClipCommand::Toggle, cx);
                            },
                        )),
                    )
                    .child(div().text_xs().whitespace_nowrap().child(time))
                    .child(div().flex_1())
                    .child(
                        bar_button(
                            "clip-mute",
                            volume_icon(volume, muted),
                            if muted {
                                t!("ui_clip.unmute")
                            } else {
                                t!("ui_clip.mute")
                            },
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.with_view(cx, |v| v.client.set_clip_muted(!muted));
                        })),
                    )
                    .when(roomy, |row| {
                        row.child(div().w(px(VOLUME_W)).mr_1().child(on_dark(&self.volume)))
                    })
                    .child(
                        bar_button("clip-size", size_icon, size_tip).on_click(cx.listener(
                            move |this, _, window, cx| this.set_large(next_large, window, cx),
                        )),
                    ),
            )
            .into_any_element()
    }
}

/// Ein Regler, der auch im hellen Thema auf dem dunklen Bild zu sehen ist.
fn on_dark(slider: &Entity<SliderState>) -> Slider {
    Slider::new(slider).bg(white()).text_color(white())
}

fn bar_button(id: &'static str, icon: IconName, tip: std::borrow::Cow<'static, str>) -> Button {
    Button::new(id)
        .ghost()
        .small()
        .icon(icon)
        .tooltip(tip)
        .text_color(white())
}

/// Stellt einen Regler nach; nur bei Aenderung, sonst zeichnete jedes Bild
/// das naechste.
fn set_slider(slider: &Entity<SliderState>, value: f32, window: &mut Window, cx: &mut App) {
    if (slider.read(cx).value().start() - value).abs() >= 1.0 {
        slider.update(cx, |s, cx| s.set_value(value, window, cx));
    }
}

fn permille(position_ms: u64, duration_ms: u64) -> f32 {
    let steps = position_ms.min(duration_ms) * 1_000 / duration_ms.max(1);
    f32::from(u16::try_from(steps).unwrap_or(1_000))
}

impl Render for ClipPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.seen = true;
        let now = self.view.read_with(cx, |view, _| {
            let client = &view.client;
            client.clip().map(|(clip, state)| {
                let (volume, muted) = client.clip_volume();
                (
                    clip.video.clone(),
                    state,
                    client.clip_picture(),
                    volume,
                    muted,
                )
            })
        });
        let Ok(Some((video, state, picture, volume, muted))) = now else {
            return div().into_any_element();
        };
        let shown_volume = if muted { 0.0 } else { volume };
        self.sync_sliders(state, shown_volume, window, cx);
        let image = self.stage.update(picture, window);
        let bar = self
            .controls
            .visible(true, state.paused, Instant::now())
            .then(|| self.bar(state, muted, volume, cx));
        div()
            .id("clip")
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(rgb(THEATER_BG))
            .when(self.large, |d| {
                d.track_focus(&self.focus)
                    .on_key_down(cx.listener(Self::key))
            })
            .on_mouse_move(cx.listener(|this, _, window, cx| this.show_controls(window, cx)))
            .on_click(cx.listener(|this, _, _, cx| this.control(ClipCommand::Toggle, cx)))
            .map(|d| match image {
                Some(image) => d.child(
                    img(image)
                        .absolute()
                        .inset_0()
                        .size_full()
                        .object_fit(ObjectFit::Contain),
                ),
                None => d.children(poster(&video, cx)),
            })
            .when(state.loading, |d| {
                d.child(centered(Spinner::new().large().color(white())))
            })
            .when(state.paused && !state.loading, |d| {
                d.child(centered(play_disc()))
            })
            .children(bar)
            .into_any_element()
    }
}

fn centered(child: impl IntoElement) -> gpui_kit::Div {
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .child(child)
}

fn play_disc() -> gpui_kit::Div {
    div()
        .size(px(PLAY_SIZE))
        .rounded_full()
        .bg(black().opacity(VEIL))
        .flex()
        .items_center()
        .justify_center()
        .text_color(white())
        .child(Icon::new(IconName::Play).large())
}

/// Das Standbild, sobald es da ist.
fn poster(video: &ChatVideo, cx: &App) -> Option<AnyElement> {
    match portraits::server_image(video.poster.as_ref()?, cx)? {
        ChatImageState::Ready(path) => Some(
            image_cache::picture(path, cx)
                .id("clip-poster")
                .absolute()
                .inset_0()
                .size_full()
                .object_fit(ObjectFit::Contain)
                .into_any_element(),
        ),
        ChatImageState::Loading | ChatImageState::Failed(_) => None,
    }
}

/// Wie gross ein Video steht: hoechstens `bounds`, im Seitenverhaeltnis,
/// aber breit genug fuer die Leiste.
#[must_use]
fn fit(video: &ChatVideo, bounds: (f32, f32)) -> (f32, f32) {
    if video.width == 0 || video.height == 0 {
        return bounds;
    }
    #[allow(clippy::cast_precision_loss)] // Bildseiten passen genau.
    let (w, h) = (video.width as f32, video.height as f32);
    let scale = (bounds.0 / w).min(bounds.1 / h).min(1.0);
    ((w * scale).max(MIN_W).min(bounds.0), h * scale)
}

/// Ein Video an der Stelle `place`: der Player, wenn es hier spielt, sonst
/// das Standbild.
pub(super) fn frame(place: String, video: &ChatVideo, bounds: (f32, f32), cx: &App) -> AnyElement {
    let (w, h) = fit(video, bounds);
    let frame = div()
        .id(SharedString::from(format!("clip-{place}")))
        .relative()
        .w(px(w))
        .max_w_full()
        .aspect_ratio(w / h)
        .overflow_hidden()
        .bg(rgb(THEATER_BG));
    let Some(SharedPane(pane)) = cx.try_global::<SharedPane>() else {
        return frame.into_any_element();
    };
    let here = Clip {
        place,
        video: video.clone(),
    };
    let playing = cx.try_global::<Playing>().and_then(|p| p.0.as_ref());
    if !pane.read(cx).large && playing == Some(&here.place) {
        return frame.child(pane.clone()).into_any_element();
    }
    let pane = pane.clone();
    frame
        .cursor_pointer()
        .on_click(move |_, window, cx| {
            pane.update(cx, |p, cx| p.play(here.clone(), w, window, cx));
        })
        .children(poster(video, cx))
        .child(centered(play_disc()))
        .child(
            div()
                .absolute()
                .bottom(px(BADGE_INSET))
                .right(px(BADGE_INSET))
                .px_1p5()
                .rounded_sm()
                .bg(black().opacity(VEIL))
                .text_xs()
                .text_color(white())
                .child(format_clock(video.duration_ms)),
        )
        .into_any_element()
}

/// Mehrere Videos untereinander; `key` nennt Nachricht, Post oder Kommentar.
pub(super) fn frames(key: &str, videos: &[ChatVideo], bounds: (f32, f32), cx: &App) -> AnyElement {
    v_flex()
        .w_full()
        .gap_1()
        .children(
            videos
                .iter()
                .enumerate()
                .map(|(i, video)| frame(format!("{key}-{i}"), video, bounds, cx)),
        )
        .into_any_element()
}

/// Die Stelle des laufenden Videos, je Bild von [`ClientView`] hinterlegt:
/// waehrend die Ansicht zeichnet, laesst sie sich nicht lesen.
#[derive(Default)]
struct Playing(Option<String>);

impl Global for Playing {}

impl ClientView {
    /// Vor dem Zeichnen: haelt fest, wo etwas laeuft, und beendet, was
    /// niemand mehr sieht (anderer Bereich, anderes Gespraech, geloeschter
    /// Post). Liefert die grosse Ansicht, wenn sie offen ist.
    pub(super) fn prepare_clip(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let playing = self.client.clip().is_some();
        let (large, gone) = self.clip_pane.update(cx, |pane, _| {
            if !playing {
                pane.large = false;
                pane.seen = false;
                pane.unseen_frames = 0;
                // So faellt das letzte Bild aus dem Atlas.
                let _ = pane.stage.update(None, window);
                return (false, false);
            }
            pane.unseen_frames = if std::mem::take(&mut pane.seen) {
                0
            } else {
                pane.unseen_frames.saturating_add(1)
            };
            (pane.large, pane.unseen_frames > UNSEEN_FRAMES)
        });
        if gone {
            self.client.stop_clip();
        }
        let place = self.client.clip().map(|(clip, _)| clip.place.clone());
        cx.set_global(Playing(place));
        (large && !gone).then(|| {
            div()
                .id("clip-large")
                .occlude()
                .absolute()
                .inset_0()
                .size_full()
                .child(self.clip_pane.clone())
                .into_any_element()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video(width: u32, height: u32) -> ChatVideo {
        ChatVideo {
            width,
            height,
            ..crate::demo::video()
        }
    }

    #[test]
    fn videos_fit_and_stay_wide_enough_for_the_bar() {
        assert_eq!(fit(&video(1920, 1080), (360.0, 360.0)), (360.0, 202.5));
        let (w, h) = fit(&video(1080, 1920), (360.0, 320.0));
        assert!((w - MIN_W).abs() < 0.01 && (h - 320.0).abs() < 0.01);
        assert_eq!(fit(&video(0, 0), (360.0, 320.0)), (360.0, 320.0));
    }

    #[test]
    fn the_seek_bar_reaches_both_ends() {
        assert!(permille(0, 0).abs() < f32::EPSILON);
        assert!((permille(500, 1_000) - 500.0).abs() < f32::EPSILON);
        assert!((permille(9_000, 1_000) - 1_000.0).abs() < f32::EPSILON);
    }
}
