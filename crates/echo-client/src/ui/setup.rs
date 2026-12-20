//! Das eigene Einrichtungsfenster (echo-357): erster Start mit Installation,
//! eine bereits installierte Version, das Update auf die Version des Servers
//! und das Entfernen. Noch reine Ansichten: die Knoepfe wechseln nur den
//! Schritt, kopiert, eingetragen oder geloescht wird nichts. Die Werte
//! (Versionen, Geraete, Fortschritt) sind Platzhalter, bis die Technik
//! dahinter steht.

use gpui_kit::component::avatar::Avatar;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::form::{Field, Form};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::select::{Select, SelectState};
use gpui_kit::component::stepper::{Stepper, StepperItem};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, IndexPath, Sizable as _, Theme, ThemeMode};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, Image, ImageFormat, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, img, prelude::FluentBuilder as _, px,
};
use rust_i18n::t;
use std::sync::Arc;

use super::layout;
use super::typography::Typography as _;
use crate::app_status::VERSION;

/// Feste Groesse des Einrichtungsfensters; es waechst nicht mit dem Inhalt.
pub const SETUP_WINDOW: (f32, f32) = (520.0, 640.0);
/// Breite der Inhaltsspalte; im schmalen Fenster fuellt sie es aus.
const COLUMN_W: f32 = 440.0;
const LOGO: f32 = 88.0;
const LOGO_SMALL: f32 = 56.0;
const CTA_H: f32 = 40.0;
const AVATAR: f32 = 64.0;
const METER_H: f32 = 6.0;
/// Mindestabstand des mittigen Inhalts zu Leiste und Fusszeile.
const CONTENT_PAD_Y: f32 = 24.0;

/// Platzhalter, bis echo-357 die echten Werte liefert.
const DEMO_INSTALLED: &str = "0.5.2";
const DEMO_TARGET: &str = "0.7.0";
const DEMO_PROGRESS: f32 = 42.0;
const DEMO_LEVEL: f32 = 0.62;
const DEMO_NICKNAME: &str = "Thrall";
const DEMO_HEADSET: &str = "Arctis 7";

/// Das Markenzeichen, fest eingebaut: der Client bleibt eine Datei.
const MARK_PNG: &[u8] = include_bytes!("../../../../assets/brand/echo-256.png");

/// Was das Fenster zeigt. Die ersten vier bilden den Ablauf beim ersten
/// Start, die anderen stehen jeweils allein.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupStep {
    Welcome,
    You,
    Audio,
    Done,
    /// Die gestartete Datei liegt nicht am Zielort, dort ist aber schon echo.
    Installed,
    /// Update auf die Version, die der Server verlangt.
    Updating,
    /// `--uninstall`.
    Uninstall,
}

impl SetupStep {
    const FLOW: [SetupStep; 4] = [Self::Welcome, Self::You, Self::Audio, Self::Done];

    /// Stelle im Ablauf des ersten Starts; `None` fuer die Einzelansichten.
    fn flow_index(self) -> Option<usize> {
        Self::FLOW.iter().position(|s| *s == self)
    }

    fn next(self) -> Self {
        self.flow_index()
            .and_then(|i| Self::FLOW.get(i + 1))
            .copied()
            .unwrap_or(self)
    }

    fn previous(self) -> Self {
        self.flow_index()
            .and_then(|i| i.checked_sub(1))
            .and_then(|i| Self::FLOW.get(i))
            .copied()
            .unwrap_or(self)
    }
}

/// Wohin die Datei sich kopiert, wie es der Nutzer lesen soll.
fn install_dir() -> &'static str {
    if cfg!(target_os = "windows") {
        r"%LOCALAPPDATA%\Programs\echo"
    } else if cfg!(target_os = "macos") {
        "/Applications/echo.app"
    } else {
        "~/.local/bin/echo"
    }
}

/// Das Fenster der Einrichtung, unabhaengig vom Hauptfenster.
pub struct SetupView {
    step: SetupStep,
    nickname: Entity<InputState>,
    input_device: Entity<SelectState<Vec<SharedString>>>,
    output_device: Entity<SelectState<Vec<SharedString>>>,
    desktop_shortcut: bool,
    autostart: bool,
    keep_settings: bool,
    mark: Arc<Image>,
}

impl std::fmt::Debug for SetupView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SetupView")
            .field("step", &self.step)
            .finish_non_exhaustive()
    }
}

impl SetupView {
    pub fn new(step: SetupStep, dark: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        super::palette::install(cx);
        let mode = if dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        };
        Theme::change(mode, Some(window), cx);
        let nickname = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("setup.nickname_placeholder"))
                .default_value(DEMO_NICKNAME)
        });
        let devices = |window: &mut Window, cx: &mut Context<Self>| {
            let names: Vec<SharedString> = vec![
                t!("setup.default_device").into_owned().into(),
                DEMO_HEADSET.into(),
            ];
            cx.new(|cx| SelectState::new(names, Some(IndexPath::new(0)), window, cx))
        };
        let input_device = devices(window, cx);
        let output_device = devices(window, cx);
        Self {
            step,
            nickname,
            input_device,
            output_device,
            desktop_shortcut: false,
            autostart: false,
            keep_settings: true,
            mark: Arc::new(Image::from_bytes(ImageFormat::Png, MARK_PNG.to_vec())),
        }
    }

    fn go(&mut self, step: SetupStep, cx: &mut Context<Self>) {
        self.step = step;
        cx.notify();
    }

    fn mark(&self, size: f32) -> impl IntoElement {
        img(self.mark.clone()).size(px(size)).flex_none()
    }

    fn body(&mut self, cx: &mut Context<Self>) -> AnyElement {
        match self.step {
            SetupStep::Welcome => self.welcome(cx),
            SetupStep::You => self.you(cx),
            SetupStep::Audio => self.audio(cx),
            SetupStep::Done => self.done(cx),
            SetupStep::Installed => self.installed(cx),
            SetupStep::Updating => self.updating(cx),
            SetupStep::Uninstall => self.uninstall(cx),
        }
    }

    fn welcome(&self, cx: &mut Context<Self>) -> AnyElement {
        v_flex()
            .gap_6()
            .items_center()
            .child(self.mark(LOGO))
            .child(
                v_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .headline()
                            .text_center()
                            .child(t!("setup.welcome_title")),
                    )
                    .child(
                        div()
                            .note(cx)
                            .text_center()
                            .child(t!("setup.welcome_intro")),
                    ),
            )
            .child(
                layout::card(cx)
                    .w_full()
                    .gap_1()
                    .child(div().meta(cx).child(t!("setup.install_to")))
                    .child(div().strong().truncate().child(install_dir())),
            )
            .child(
                v_flex()
                    .w_full()
                    .gap_2()
                    .child(
                        Button::new("setup-install")
                            .primary()
                            .h(px(CTA_H))
                            .w_full()
                            .label(t!("setup.install"))
                            .on_click(cx.listener(|v, _, _, cx| v.go(SetupStep::You, cx))),
                    )
                    .child(
                        Button::new("setup-portable")
                            .ghost()
                            .w_full()
                            .label(t!("setup.portable"))
                            .on_click(cx.listener(|v, _, _, cx| v.go(SetupStep::You, cx))),
                    ),
            )
            .child(div().meta(cx).child(t!("setup.version", version = VERSION)))
            .into_any_element()
    }

    fn you(&self, cx: &mut Context<Self>) -> AnyElement {
        let name = self.nickname.read(cx).value();
        v_flex()
            .gap_6()
            .child(step_heading(
                t!("setup.you_title"),
                t!("setup.you_intro"),
                cx,
            ))
            .child(
                h_flex()
                    .gap_4()
                    .items_center()
                    .child(Avatar::new().name(name.clone()).size(px(AVATAR)))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(div().strong().truncate().child(name))
                            .child(div().meta(cx).child(t!("setup.identity"))),
                    ),
            )
            .child(
                Form::new().child(
                    Field::new()
                        .label(t!("setup.nickname").into_owned())
                        .child(Input::new(&self.nickname)),
                ),
            )
            .into_any_element()
    }

    fn audio(&self, cx: &mut Context<Self>) -> AnyElement {
        v_flex()
            .gap_6()
            .child(step_heading(
                t!("setup.audio_title"),
                t!("setup.audio_intro"),
                cx,
            ))
            .child(
                Form::new()
                    .child(
                        Field::new()
                            .label(t!("setup.microphone").into_owned())
                            .child(
                                v_flex()
                                    .gap_2()
                                    .child(Select::new(&self.input_device))
                                    .child(level_meter(DEMO_LEVEL, cx)),
                            ),
                    )
                    .child(
                        Field::new().label(t!("setup.speakers").into_owned()).child(
                            h_flex()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(Select::new(&self.output_device)),
                                )
                                .child(
                                    Button::new("setup-test-sound")
                                        .outline()
                                        .label(t!("setup.test_sound")),
                                ),
                        ),
                    ),
            )
            .into_any_element()
    }

    fn done(&self, cx: &mut Context<Self>) -> AnyElement {
        let autostart = if cfg!(target_os = "windows") {
            t!("setup.autostart_windows")
        } else {
            t!("setup.autostart")
        };
        v_flex()
            .gap_6()
            .child(step_heading(
                t!("setup.done_title"),
                t!("setup.done_intro"),
                cx,
            ))
            .child(
                layout::card(cx)
                    .gap_4()
                    .child(
                        Switch::new("setup-desktop")
                            .label(t!("setup.desktop_shortcut").into_owned())
                            .checked(self.desktop_shortcut)
                            .on_click(cx.listener(|v, on: &bool, _, cx| {
                                v.desktop_shortcut = *on;
                                cx.notify();
                            })),
                    )
                    .child(
                        Switch::new("setup-autostart")
                            .label(autostart.into_owned())
                            .checked(self.autostart)
                            .on_click(cx.listener(|v, on: &bool, _, cx| {
                                v.autostart = *on;
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element()
    }

    fn installed(&self, cx: &mut Context<Self>) -> AnyElement {
        v_flex()
            .gap_6()
            .items_center()
            .child(self.mark(LOGO_SMALL))
            .child(
                v_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .headline()
                            .text_center()
                            .child(t!("setup.installed_title")),
                    )
                    .child(
                        div()
                            .note(cx)
                            .text_center()
                            .child(t!("setup.installed_intro")),
                    ),
            )
            .child(
                layout::card(cx)
                    .w_full()
                    .gap_3()
                    .child(version_row(
                        t!("setup.installed_version"),
                        DEMO_INSTALLED,
                        cx,
                    ))
                    .child(version_row(t!("setup.this_file"), VERSION, cx)),
            )
            .child(
                v_flex()
                    .w_full()
                    .gap_2()
                    .child(
                        Button::new("setup-update")
                            .primary()
                            .h(px(CTA_H))
                            .w_full()
                            .label(t!("setup.update_to", version = VERSION)),
                    )
                    .child(
                        Button::new("setup-start-installed")
                            .ghost()
                            .w_full()
                            .label(t!("setup.start_installed")),
                    ),
            )
            .into_any_element()
    }

    fn updating(&self, cx: &mut Context<Self>) -> AnyElement {
        v_flex()
            .gap_6()
            .items_center()
            .child(self.mark(LOGO_SMALL))
            .child(
                v_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .headline()
                            .text_center()
                            .child(t!("setup.updating_title")),
                    )
                    .child(div().note(cx).text_center().child(t!(
                        "setup.updating_versions",
                        from = VERSION,
                        to = DEMO_TARGET
                    ))),
            )
            .child(
                v_flex()
                    .w_full()
                    .gap_2()
                    .child(Progress::new("setup-progress").value(DEMO_PROGRESS))
                    .child(
                        h_flex()
                            .justify_between()
                            .meta(cx)
                            .child(t!("setup.downloading"))
                            .child(format!("{DEMO_PROGRESS:.0} %")),
                    ),
            )
            .child(
                div()
                    .note(cx)
                    .text_center()
                    .child(t!("setup.updating_hint")),
            )
            .child(
                Button::new("setup-cancel-update")
                    .ghost()
                    .label(t!("setup.cancel")),
            )
            .into_any_element()
    }

    fn uninstall(&self, cx: &mut Context<Self>) -> AnyElement {
        v_flex()
            .gap_6()
            .child(step_heading(
                t!("setup.uninstall_title"),
                t!("setup.uninstall_intro"),
                cx,
            ))
            .child(
                layout::card(cx).child(
                    Checkbox::new("setup-keep")
                        .label(t!("setup.keep_settings").into_owned())
                        .checked(self.keep_settings)
                        .on_click(cx.listener(|v, on: &bool, _, cx| {
                            v.keep_settings = *on;
                            cx.notify();
                        })),
                ),
            )
            .into_any_element()
    }

    /// Fusszeile der Schritte; Willkommen, Installiert und Update tragen
    /// ihre Knoepfe selbst in der Mitte.
    fn footer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (back, forward): (Option<Button>, Button) = match self.step {
            SetupStep::You | SetupStep::Audio => (
                Some(Self::back_button(cx)),
                Button::new("setup-next")
                    .primary()
                    .label(t!("setup.next"))
                    .on_click(cx.listener(|v, _, _, cx| {
                        let next = v.step.next();
                        v.go(next, cx);
                    })),
            ),
            SetupStep::Done => (
                Some(Self::back_button(cx)),
                Button::new("setup-start")
                    .primary()
                    .label(t!("setup.start")),
            ),
            SetupStep::Uninstall => (
                Some(
                    Button::new("setup-cancel")
                        .ghost()
                        .label(t!("setup.cancel")),
                ),
                Button::new("setup-remove")
                    .danger()
                    .label(t!("setup.remove")),
            ),
            SetupStep::Welcome | SetupStep::Installed | SetupStep::Updating => return None,
        };
        Some(
            layout::dialog_footer(cx)
                .justify_between()
                .child(div().when_some(back, gpui_kit::ParentElement::child))
                .child(forward)
                .into_any_element(),
        )
    }

    fn back_button(cx: &mut Context<Self>) -> Button {
        Button::new("setup-back")
            .ghost()
            .label(t!("setup.back"))
            .on_click(cx.listener(|v, _, _, cx| {
                let previous = v.step.previous();
                v.go(previous, cx);
            }))
    }

    /// Punkte des Ablaufs, nur in den Schritten nach Willkommen.
    fn stepper(&self) -> Option<AnyElement> {
        let at = self.step.flow_index().filter(|i| *i > 0)?;
        let labels = [
            t!("setup.step_welcome"),
            t!("setup.step_you"),
            t!("setup.step_audio"),
            t!("setup.step_done"),
        ];
        Some(
            Stepper::new("setup-steps")
                .small()
                .text_center(true)
                .selected_index(at)
                .items(labels.map(|l| StepperItem::new().child(l.into_owned())))
                .into_any_element(),
        )
    }
}

fn step_heading(
    title: impl Into<SharedString>,
    intro: impl Into<SharedString>,
    cx: &App,
) -> impl IntoElement {
    v_flex()
        .gap_2()
        .child(div().headline().child(title.into()))
        .child(div().note(cx).child(intro.into()))
}

fn version_row(label: impl Into<SharedString>, version: &str, cx: &App) -> impl IntoElement {
    h_flex()
        .justify_between()
        .gap_4()
        .child(div().note(cx).child(label.into()))
        .child(div().strong().child(version.to_owned()))
}

/// Pegel des Mikrofons; ohne Geraet ein fester Platzhalterwert.
fn level_meter(level: f32, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    div()
        .h(px(METER_H))
        .w_full()
        .rounded_full()
        .bg(theme.secondary)
        .child(
            div()
                .h_full()
                .w(gpui_kit::relative(level.clamp(0.0, 1.0)))
                .rounded_full()
                .bg(theme.success),
        )
}

impl Render for SetupView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title_bar = super::title_bar(cx);
        let footer = self.footer(cx);
        // Die Schritt-Leiste steht fest oben, damit sie beim Blaettern nicht
        // springt; der Inhalt darunter sitzt mittig im freien Platz.
        let stepper = self.stepper().map(|stepper| {
            h_flex()
                .flex_none()
                .justify_center()
                .px_6()
                .pt(px(CONTENT_PAD_Y))
                .child(div().w_full().max_w(px(COLUMN_W)).child(stepper))
        });
        // `my_auto` statt `justify_center`: zu hoher Inhalt laeuft so nach
        // unten aus und bleibt scrollbar, statt oben abgeschnitten zu werden.
        let column = v_flex()
            .w_full()
            .max_w(px(COLUMN_W))
            .my_auto()
            .child(self.body(cx));
        let content = v_flex()
            .id("setup-content")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .items_center()
            .px_6()
            .py(px(CONTENT_PAD_Y))
            .child(column);
        gpui_kit::component::window_border().child(
            v_flex()
                .size_full()
                .bg(cx.theme().background)
                .text_color(cx.theme().foreground)
                .child(title_bar)
                .when_some(stepper, gpui_kit::ParentElement::child)
                .child(content)
                .when_some(footer, |root, footer| {
                    root.child(
                        div()
                            .flex()
                            .justify_center()
                            .px_6()
                            .pb_5()
                            .child(div().w_full().max_w(px(COLUMN_W)).child(footer)),
                    )
                }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flow_moves_forward_and_back_within_its_bounds() {
        assert_eq!(SetupStep::Welcome.next(), SetupStep::You);
        assert_eq!(SetupStep::Audio.next(), SetupStep::Done);
        assert_eq!(SetupStep::Done.next(), SetupStep::Done);
        assert_eq!(SetupStep::You.previous(), SetupStep::Welcome);
        assert_eq!(SetupStep::Welcome.previous(), SetupStep::Welcome);
    }

    #[test]
    fn single_views_stay_where_they_are() {
        for s in [
            SetupStep::Installed,
            SetupStep::Updating,
            SetupStep::Uninstall,
        ] {
            assert_eq!(s.flow_index(), None);
            assert_eq!(s.next(), s);
            assert_eq!(s.previous(), s);
        }
    }

    #[test]
    fn install_dir_is_never_empty() {
        assert!(!install_dir().is_empty());
    }
}
