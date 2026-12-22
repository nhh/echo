//! Der Einstellungsdialog (wie `SettingsDialog.cs`): links Ton (Senden,
//! Geraete, Pegel, Schwelle, Rauschunterdrueckung), rechts Allgemein (Name,
//! Darstellung, Toene). Er wirkt sofort: was im Entwurf steht, gilt fuer
//! Ton und Aussehen; gespeichert wird erst mit "Übernehmen", "Abbrechen"
//! und Escape stellen den Stand von vorher wieder her.

use echo_devices::hotkey::CHOICES;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::color_picker::{ColorPickerEvent, ColorPickerState, ColorSelect};
use gpui_kit::component::form::{Field, Form};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::radio::RadioGroup;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, IndexPath, Sizable as _, WindowExt as _};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Entity, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Rgba, SharedString, Styled as _, Subscription, Window, div,
    prelude::FluentBuilder as _, px, relative, rgb,
};

use rust_i18n::t;

use super::ClientView;
use super::layout;
use super::typography::Typography as _;
use crate::accent::{self, Accent};
use crate::settings::{Appearance, Settings, Transmit};
use crate::voice::{AudioDevice, Direction};

const DIALOG_W: f32 = 720.0;
const TRANSMIT_MODES: [Transmit; 3] = [
    Transmit::VoiceActivation,
    Transmit::PushToTalk,
    Transmit::Continuous,
];
const APPEARANCES: [Appearance; 3] = [Appearance::System, Appearance::Light, Appearance::Dark];
const ACTIVATION_MIN_DB: f32 = -60.0;
const ACTIVATION_MAX_DB: f32 = 0.0;
const METER_H: f32 = 6.0;
const MARKER_H: f32 = 10.0;
const MARKER_W: f32 = 2.0;
/// Verstaerkung und Lautstaerke gehen bis 200 %.
const MAX_PERCENT: f32 = 200.0;
const PERCENT: f32 = 100.0;

/// So steht das Standardgeraet in der Auswahl.
fn default_device() -> SharedString {
    t!("ui_settings.default_device").into()
}

/// Die Beschriftungen in der Reihenfolge von `APPEARANCES`.
fn appearance_labels() -> [SharedString; 3] {
    [
        t!("ui_settings.appearance_system").into(),
        t!("ui_settings.appearance_light").into(),
        t!("ui_settings.appearance_dark").into(),
    ]
}

/// Die Namen fuer ein Auswahlfeld: zuerst das Standardgeraet, das des
/// Systems mit Stern.
fn device_names(devices: &[AudioDevice]) -> Vec<SharedString> {
    std::iter::once(default_device())
        .chain(devices.iter().map(|d| {
            SharedString::from(if d.is_default {
                format!("{} ★", d.name)
            } else {
                d.name.clone()
            })
        }))
        .collect()
}

/// Index im Auswahlfeld; ein unbekanntes Geraet steht als "Standard" da.
fn device_index(devices: &[AudioDevice], id: Option<&str>) -> usize {
    id.and_then(|id| devices.iter().position(|d| d.id == id))
        .map_or(0, |i| i + 1)
}

/// Die Wahl aus dem Auswahlfeld zurueck in eine Geraete-ID.
fn device_at(devices: &[AudioDevice], index: usize) -> Option<String> {
    index
        .checked_sub(1)
        .and_then(|i| devices.get(i))
        .map(|d| d.id.clone())
}

fn to_hsla(accent: Accent) -> Hsla {
    let [r, g, b] = accent.0;
    rgb(u32::from_be_bytes([0, r, g, b])).into()
}

/// Die Deckkraft aus der Farbauswahl zaehlt nicht: der Hintergrund ist
/// immer deckend.
// Auf 0 bis 255 begrenzt, passt also immer.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn to_accent(color: Hsla) -> Accent {
    let color = Rgba::from(color);
    Accent([color.r, color.g, color.b].map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8))
}

/// Ein Schieber schreibt seinen Wert mit `set` in den Entwurf.
fn on_slider(
    slider: &Entity<SliderState>,
    cx: &mut Context<SettingsForm>,
    set: fn(&mut Settings, f32),
) -> Subscription {
    cx.subscribe(slider, move |this, _, event: &SliderEvent, cx| {
        if let SliderEvent::Change(v) = event {
            set(&mut this.draft, v.start());
            this.preview(cx);
        }
    })
}

/// Der Entwurf mit seinen Feldern. `subscriptions` haelt die Abos am
/// Leben, gelesen wird es nie.
pub(crate) struct SettingsForm {
    view: Entity<ClientView>,
    original: Settings,
    draft: Settings,
    applied: bool,
    inputs: Vec<AudioDevice>,
    outputs: Vec<AudioDevice>,
    nickname: Entity<InputState>,
    input_device: Entity<SelectState<Vec<SharedString>>>,
    output_device: Entity<SelectState<Vec<SharedString>>>,
    key: Entity<SelectState<Vec<SharedString>>>,
    gain: Entity<SliderState>,
    volume: Entity<SliderState>,
    threshold: Entity<SliderState>,
    accent: Entity<ColorPickerState>,
    subscriptions: Vec<Subscription>,
}

impl SettingsForm {
    fn new(
        view: Entity<ClientView>,
        start: Start,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let Start {
            settings: original,
            inputs,
            outputs,
        } = start;
        let draft = original.clone();
        let nickname = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("ui_settings.nickname"))
                .default_value(draft.nickname.clone())
        });
        let select =
            |names: Vec<SharedString>, at: usize, window: &mut Window, cx: &mut Context<Self>| {
                cx.new(|cx| SelectState::new(names, Some(IndexPath::new(at)), window, cx))
            };
        let input_device = select(
            device_names(&inputs),
            device_index(&inputs, draft.input_device_id.as_deref()),
            window,
            cx,
        );
        let output_device = select(
            device_names(&outputs),
            device_index(&outputs, draft.output_device_id.as_deref()),
            window,
            cx,
        );
        let keys = CHOICES
            .iter()
            .map(|k| SharedString::from(crate::texts::key_name(k.key)))
            .collect();
        let key_at = CHOICES
            .iter()
            .position(|k| k.virtual_key == draft.push_to_talk_key)
            .unwrap_or(0);
        let key = select(keys, key_at, window, cx);
        let slider = |min: f32, max: f32, value: f32, cx: &mut Context<Self>| {
            cx.new(|_| {
                SliderState::new()
                    .min(min)
                    .max(max)
                    .step(1.)
                    .default_value(value.clamp(min, max))
            })
        };
        let gain = slider(0., MAX_PERCENT, draft.input_gain * PERCENT, cx);
        let volume = slider(0., MAX_PERCENT, draft.output_volume * PERCENT, cx);
        let threshold = slider(
            ACTIVATION_MIN_DB,
            ACTIVATION_MAX_DB,
            draft.voice_activation_db,
            cx,
        );
        let accent = cx.new(|cx| {
            let state = ColorPickerState::new(window, cx);
            match draft.accent {
                Some(accent) => state.default_value(to_hsla(accent)),
                None => state,
            }
        });
        let mut form = Self {
            view,
            original,
            draft,
            applied: false,
            inputs,
            outputs,
            nickname,
            input_device,
            output_device,
            key,
            gain,
            volume,
            threshold,
            accent,
            subscriptions: Vec::new(),
        };
        form.subscriptions = form.subscribe(cx);
        form
    }

    /// Jede Aenderung eines Feldes geht sofort in den Entwurf.
    fn subscribe(&self, cx: &mut Context<Self>) -> Vec<Subscription> {
        vec![
            cx.subscribe(&self.nickname, |this, state, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    state
                        .read(cx)
                        .value()
                        .trim()
                        .clone_into(&mut this.draft.nickname);
                    this.preview(cx);
                }
            }),
            cx.subscribe(&self.input_device, |this, _, event: &SelectEvent<_>, cx| {
                let SelectEvent::Confirm(value) = event;
                let at = this.position(value.as_ref(), Direction::Capture);
                this.draft.input_device_id = device_at(&this.inputs, at);
                this.preview(cx);
            }),
            cx.subscribe(
                &self.output_device,
                |this, _, event: &SelectEvent<_>, cx| {
                    let SelectEvent::Confirm(value) = event;
                    let at = this.position(value.as_ref(), Direction::Render);
                    this.draft.output_device_id = device_at(&this.outputs, at);
                    this.preview(cx);
                },
            ),
            cx.subscribe(&self.key, |this, _, event: &SelectEvent<_>, cx| {
                let SelectEvent::Confirm(Some(name)) = event else {
                    return;
                };
                if let Some(k) = CHOICES
                    .iter()
                    .find(|k| crate::texts::key_name(k.key) == name.as_ref())
                {
                    this.draft.push_to_talk_key = k.virtual_key;
                    this.preview(cx);
                }
            }),
            on_slider(&self.gain, cx, |d, v| d.input_gain = v / PERCENT),
            on_slider(&self.volume, cx, |d, v| d.output_volume = v / PERCENT),
            on_slider(&self.threshold, cx, |d, v| d.voice_activation_db = v),
            cx.subscribe(&self.accent, |this, _, event: &ColorPickerEvent, cx| {
                let ColorPickerEvent::Change(color) = event;
                this.set_accent(color.map(to_accent), cx);
            }),
            cx.observe(&self.view, |_, _, cx| cx.notify()),
        ]
    }

    /// Wo ein gewaehlter Name in der Liste steht.
    fn position(&self, value: Option<&SharedString>, direction: Direction) -> usize {
        let devices = match direction {
            Direction::Capture => &self.inputs,
            Direction::Render => &self.outputs,
        };
        value
            .and_then(|v| device_names(devices).iter().position(|n| n == v))
            .unwrap_or(0)
    }

    fn preview(&mut self, cx: &mut Context<Self>) {
        let draft = self.draft.clone();
        self.view
            .update(cx, |v, _| v.client_mut().preview_settings(&draft));
        cx.notify();
    }

    fn apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.applied = true;
        let draft = self.draft.clone();
        self.view.update(cx, |v, cx| {
            v.client_mut().apply_settings(&draft);
            v.after_change(window, cx);
        });
    }

    /// Escape, "Abbrechen" oder das Kreuz: der alte Stand gilt wieder.
    fn restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.applied {
            return;
        }
        let original = self.original.clone();
        self.view.update(cx, |v, cx| {
            v.client_mut().preview_settings(&original);
            v.after_change(window, cx);
        });
    }

    fn set_accent(&mut self, accent: Option<Accent>, cx: &mut Context<Self>) {
        self.draft.accent = accent;
        self.preview(cx);
        self.view.update(cx, |_, cx| cx.notify());
    }

    fn reset_accent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.accent.update(cx, |s, cx| s.clear_value(window, cx));
        self.set_accent(None, cx);
    }

    fn set_appearance(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(a) = APPEARANCES.get(at) {
            self.draft.appearance = *a;
            self.preview(cx);
            self.view.update(cx, |v, cx| v.apply_theme(window, cx));
        }
    }
}

impl SettingsForm {
    fn sound(&self, cx: &mut Context<Self>) -> Form {
        let d = &self.draft;
        let transmit_at = TRANSMIT_MODES.iter().position(|m| *m == d.transmit_mode);
        Form::new()
            .child(
                Field::new()
                    .label(t!("ui_settings.transmit").into_owned())
                    .child(
                        RadioGroup::vertical("transmit")
                            .children(TRANSMIT_MODES.map(|m| m.label().into_owned()))
                            .selected_index(transmit_at)
                            .on_click(cx.listener(|this, at: &usize, _, cx| {
                                if let Some(m) = TRANSMIT_MODES.get(*at) {
                                    this.draft.transmit_mode = *m;
                                    this.preview(cx);
                                }
                            })),
                    ),
            )
            .child(
                Field::new()
                    .label(t!("ui_settings.ptt_key").into_owned())
                    .child(
                        Select::new(&self.key).disabled(d.transmit_mode != Transmit::PushToTalk),
                    ),
            )
            .child(
                Field::new()
                    .label(t!("ui_settings.microphone").into_owned())
                    .child(Select::new(&self.input_device)),
            )
            .child(
                Field::new()
                    .label(t!("ui_settings.speaker").into_owned())
                    .child(Select::new(&self.output_device)),
            )
            .child(
                Field::new()
                    .label(
                        t!(
                            "ui_settings.gain",
                            percent = format!("{:.0}", d.input_gain * PERCENT)
                        )
                        .into_owned(),
                    )
                    .child(Slider::new(&self.gain)),
            )
            .child(
                Field::new()
                    .label(
                        t!(
                            "ui_settings.volume",
                            percent = format!("{:.0}", d.output_volume * PERCENT)
                        )
                        .into_owned(),
                    )
                    .child(Slider::new(&self.volume)),
            )
            .child(
                Field::new()
                    .label(
                        t!(
                            "ui_settings.threshold",
                            db = format!("{:.0}", d.voice_activation_db)
                        )
                        .into_owned(),
                    )
                    .child({
                        let (level, transmitting) = self.view.read(cx).client().voice_level();
                        let active = d.transmit_mode == Transmit::VoiceActivation;
                        v_flex()
                            .w_full()
                            .gap_2()
                            .child(Slider::new(&self.threshold).disabled(!active))
                            .when(active, |col| {
                                col.child(activation_meter(
                                    level,
                                    transmitting,
                                    d.voice_activation_db,
                                    cx,
                                ))
                            })
                    }),
            )
            .child(
                Field::new().label_indent(false).child(
                    Switch::new("noise")
                        .label(t!("ui_settings.noise").into_owned())
                        .checked(d.noise_suppression)
                        .on_click(cx.listener(|this, on: &bool, _, cx| {
                            this.draft.noise_suppression = *on;
                            this.preview(cx);
                        })),
                ),
            )
    }

    fn accent_field(&self, cx: &mut Context<Self>) -> Field {
        let select = ColorSelect::new(&self.accent)
            .featured_colors(accent::QUICK.map(to_hsla).to_vec())
            .placeholder(t!("ui_settings.accent_none"))
            .accessibility_label(t!("ui_settings.accent"));
        let reset = Button::new("accent-reset")
            .ghost()
            .small()
            .icon(IconName::Undo2)
            .tooltip(t!("ui_settings.accent_reset"))
            .on_click(cx.listener(|this, _, window, cx| this.reset_accent(window, cx)));
        Field::new()
            .label(t!("ui_settings.accent").into_owned())
            .description(t!("ui_settings.accent_hint").into_owned())
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(select))
                    .when(self.draft.accent.is_some(), |row| row.child(reset)),
            )
    }

    fn general(&self, cx: &mut Context<Self>) -> Form {
        let d = &self.draft;
        let appearance_at = APPEARANCES.iter().position(|a| *a == d.appearance);
        let tray_available = self.view.read(cx).docking.available();
        Form::new()
            .child(
                Field::new()
                    .label(t!("ui_settings.nickname").into_owned())
                    .child(Input::new(&self.nickname)),
            )
            .child(
                Field::new()
                    .label(t!("ui_settings.appearance").into_owned())
                    .child(
                        RadioGroup::vertical("appearance")
                            .children(appearance_labels())
                            .selected_index(appearance_at)
                            .on_click(cx.listener(|this, at: &usize, window, cx| {
                                this.set_appearance(*at, window, cx);
                            })),
                    ),
            )
            .child(self.accent_field(cx))
            .child(
                Field::new().label_indent(false).child(
                    div().w_full().pt_2().child(
                        Switch::new("join-sounds")
                            .label(t!("ui_settings.join_sounds").into_owned())
                            .checked(d.sounds.join_leave)
                            .on_click(cx.listener(|this, on: &bool, _, cx| {
                                this.draft.sounds.join_leave = *on;
                                this.preview(cx);
                            })),
                    ),
                ),
            )
            .child(
                Field::new().label_indent(false).child(
                    Switch::new("chat-sounds")
                        .label(t!("ui_settings.chat_sounds").into_owned())
                        .checked(d.sounds.chat)
                        .on_click(cx.listener(|this, on: &bool, _, cx| {
                            this.draft.sounds.chat = *on;
                            this.preview(cx);
                        })),
                ),
            )
            .when(tray_available, |form| {
                form.child(
                    Field::new().label_indent(false).child(
                        div().w_full().pt_2().child(
                            Switch::new("close-to-tray")
                                .label(t!("ui_settings.close_to_tray").into_owned())
                                .checked(d.close_to_tray)
                                .on_click(cx.listener(|this, on: &bool, _, cx| {
                                    this.draft.close_to_tray = *on;
                                    this.preview(cx);
                                })),
                        ),
                    ),
                )
            })
            .child(
                Field::new().label_indent(false).child(
                    div()
                        .w_full()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .bg(cx.theme().muted)
                        .note(cx)
                        .child(t!("ui_settings.hint").into_owned()),
                ),
            )
    }
}

impl Render for SettingsForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        let narrow = crate::dock::is_narrow(f32::from(viewport.width));
        // Abschnitte ordnen leise unter dem Dialogtitel (echo-323).
        let sound_heading = layout::section_header(t!("ui_settings.sound"), cx);
        let general_heading = layout::section_header(t!("ui_settings.general"), cx);
        let sound = self.sound(cx);
        let general = self.general(cx);
        // Schmal untereinander und scrollbar, sonst passt der Dialog nicht
        // ins Fenster.
        let layout = if narrow {
            layout::dialog_scroll("settings-body", window)
        } else {
            h_flex().id("settings-body").items_stretch()
        };
        let border = cx.theme().border;
        layout
            .pt_1()
            .gap_6()
            .child(
                v_flex()
                    .flex_1()
                    .gap_3()
                    .when(!narrow, |col| col.pr_6().border_r_1().border_color(border))
                    .child(sound_heading)
                    .child(sound),
            )
            .child(
                v_flex()
                    .flex_1()
                    .gap_3()
                    .child(general_heading)
                    .child(general),
            )
    }
}

/// Womit der Dialog aufgeht: der Stand und die Geraete zur Wahl.
pub(super) struct Start {
    pub(super) settings: Settings,
    pub(super) inputs: Vec<AudioDevice>,
    pub(super) outputs: Vec<AudioDevice>,
}

pub(super) fn open(view: Entity<ClientView>, start: Start, window: &mut Window, cx: &mut App) {
    let form = cx.new(|cx| SettingsForm::new(view, start, window, cx));
    window.open_dialog(cx, move |dialog, window, cx| {
        let (cancel, apply, closed) = (form.clone(), form.clone(), form.clone());
        dialog
            .title(t!("ui_settings.title"))
            .w(super::dialog_w(DIALOG_W, window))
            .child(form.clone())
            .on_close(move |_, window, cx| {
                closed.update(cx, |f, cx| f.restore(window, cx));
            })
            .footer(
                layout::dialog_footer(cx)
                    .child(
                        Button::new("settings-cancel")
                            .label(t!("ui_settings.cancel").into_owned())
                            .on_click(move |_, window, cx| {
                                cancel.update(cx, |f, cx| f.restore(window, cx));
                                window.close_dialog(cx);
                            }),
                    )
                    .child(
                        Button::new("settings-apply")
                            .primary()
                            .label(t!("ui_settings.apply").into_owned())
                            .on_click(move |_, window, cx| {
                                apply.update(cx, |f, cx| f.apply(window, cx));
                                window.close_dialog(cx);
                            }),
                    ),
            )
    });
}

/// Position der Aktivierungsschwelle auf dem Pegel (0..1, passend zu `db_to_meter`).
fn threshold_fraction(db: f32) -> f32 {
    ((db - ACTIVATION_MIN_DB) / (ACTIVATION_MAX_DB - ACTIVATION_MIN_DB)).clamp(0.0, 1.0)
}

/// Live-Mikrofonpegel mit sichtbarem Aktivierungsmarker unter dem Schwellen-Schieber.
fn activation_meter(
    level: f32,
    transmitting: bool,
    threshold_db: f32,
    cx: &App,
) -> impl IntoElement {
    let fill = level.clamp(0.0, 1.0);
    let marker = threshold_fraction(threshold_db);
    let color = if transmitting {
        cx.theme().success
    } else {
        cx.theme().muted_foreground
    };
    div()
        .relative()
        .w_full()
        .h(px(MARKER_H))
        .flex()
        .items_center()
        .child(
            div()
                .w_full()
                .h(px(METER_H))
                .rounded_full()
                .bg(cx.theme().muted)
                .overflow_hidden()
                .child(div().h_full().w(relative(fill)).bg(color)),
        )
        .child(
            div()
                .absolute()
                .top_0()
                .left(relative(marker))
                .w(px(MARKER_W))
                .h(px(MARKER_H))
                .rounded_full()
                .bg(cx.theme().foreground),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn threshold_fraction_maps_db_range_to_unit_interval() {
        assert!((threshold_fraction(-60.0) - 0.0).abs() < f32::EPSILON);
        assert!((threshold_fraction(-30.0) - 0.5).abs() < f32::EPSILON);
        assert!((threshold_fraction(0.0) - 1.0).abs() < f32::EPSILON);
        assert!((threshold_fraction(-90.0) - 0.0).abs() < f32::EPSILON);
        assert!((threshold_fraction(10.0) - 1.0).abs() < f32::EPSILON);
    }

    fn devices() -> Vec<AudioDevice> {
        vec![
            AudioDevice {
                id: "a".into(),
                name: "Headset".into(),
                is_default: true,
            },
            AudioDevice {
                id: "b".into(),
                name: "Kamera".into(),
                is_default: false,
            },
        ]
    }

    #[test]
    fn device_choices_map_to_ids_and_back() {
        let d = devices();
        assert_eq!(
            device_names(&d),
            [default_device(), "Headset ★".into(), "Kamera".into()]
        );
        assert_eq!(device_index(&d, None), 0);
        assert_eq!(device_index(&d, Some("b")), 2);
        assert_eq!(device_index(&d, Some("weg")), 0, "unbekannt ist Standard");
        assert_eq!(device_at(&d, 0), None);
        assert_eq!(device_at(&d, 1).as_deref(), Some("a"));
        assert_eq!(device_at(&d, 9), None);
    }
}
