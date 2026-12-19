//! Die Dialoge hinter dem Menue einer Person: eine Frage nach einem Text
//! (Anstupsen, Werfen) und Bannen mit Dauer. Was erlaubt ist, entscheidet `people`; hier wird
//! nur gefragt und abgeschickt.

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::form::{Field, Form};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::radio::RadioGroup;
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Subscription, Window, div, prelude::FluentBuilder as _,
};
use rust_i18n::t;

use super::ClientView;
use super::layout;
use crate::client::Client;
use crate::people::ban_durations;

const DIALOG_W: f32 = 420.0;

/// Eine Frage nach einem Text: Titel, Feld, Knopf und was mit dem Text an
/// der Person geschieht.
#[derive(Debug, Clone)]
pub(super) struct Ask {
    pub(super) title: String,
    pub(super) label: SharedString,
    pub(super) confirm: SharedString,
    pub(super) danger: bool,
    pub(super) run: fn(&mut Client, u16, &str),
}

/// Fragt nach einem Text und fuehrt `ask.run` damit aus; der Text darf
/// leer sein (ein Wurf ohne Grund ist erlaubt).
pub(super) fn open_text(
    view: Entity<ClientView>,
    client: u16,
    ask: Ask,
    window: &mut Window,
    cx: &mut App,
) {
    let input =
        cx.new(|cx| InputState::new(window, cx).placeholder(t!("ui_people_dialog.optional")));
    input.update(cx, |s, cx| s.focus(window, cx));
    window.open_dialog(cx, move |dialog, window, cx| {
        let (send, text) = (view.clone(), input.clone());
        let (run, danger) = (ask.run, ask.danger);
        dialog
            .title(ask.title.clone())
            .w(super::dialog_w(DIALOG_W, window))
            .child(
                Form::new().child(
                    Field::new()
                        .label(ask.label.clone())
                        .child(Input::new(&input)),
                ),
            )
            .footer(footer(
                ask.confirm.clone(),
                danger,
                cx,
                move |window, cx| {
                    let value = text.read(cx).value().to_string();
                    send.update(cx, |v, cx| {
                        run(v.client_mut(), client, &value);
                        v.after_change(window, cx);
                    });
                },
            ))
    });
}

/// Abbrechen und Bestaetigen; `confirm` schliesst den Dialog danach.
fn footer(
    confirm: impl Into<SharedString>,
    danger: bool,
    cx: &App,
    run: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    layout::dialog_footer(cx)
        .child(
            Button::new("people-cancel")
                .label(t!("ui_people_dialog.cancel"))
                .on_click(|_, window, cx| window.close_dialog(cx)),
        )
        .child(
            Button::new("people-confirm")
                .when(danger, ButtonVariants::danger)
                .when(!danger, ButtonVariants::primary)
                .label(confirm)
                .on_click(move |_, window, cx| {
                    run(window, cx);
                    window.close_dialog(cx);
                }),
        )
}

/// Grund und Dauer eines Banns.
pub(crate) struct BanForm {
    reason: Entity<InputState>,
    duration: usize,
}

impl Render for BanForm {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        Form::new()
            .child(
                Field::new()
                    .label(t!("ui_people_dialog.reason").into_owned())
                    .child(Input::new(&self.reason)),
            )
            .child(
                Field::new()
                    .label(t!("ui_people_dialog.duration").into_owned())
                    .child(
                        RadioGroup::vertical("ban-duration")
                            .children(ban_durations().map(|(label, _)| label.into_owned()))
                            .selected_index(Some(self.duration))
                            .on_click(cx.listener(|this, at: &usize, _, cx| {
                                this.duration = *at;
                                cx.notify();
                            })),
                    ),
            )
    }
}

pub(super) fn open_ban(
    view: Entity<ClientView>,
    client: u16,
    name: String,
    window: &mut Window,
    cx: &mut App,
) {
    let reason =
        cx.new(|cx| InputState::new(window, cx).placeholder(t!("ui_people_dialog.optional")));
    reason.update(cx, |s, cx| s.focus(window, cx));
    let form = cx.new(|_| BanForm {
        reason,
        duration: 0,
    });
    window.open_dialog(cx, move |dialog, window, cx| {
        let (send, form_for_send) = (view.clone(), form.clone());
        dialog
            .title(t!("ui_people_dialog.ban_title", name = name))
            .w(super::dialog_w(DIALOG_W, window))
            .child(form.clone())
            .footer(footer(
                t!("ui_people_dialog.ban"),
                true,
                cx,
                move |window, cx| {
                    let f = form_for_send.read(cx);
                    let reason = f.reason.read(cx).value().to_string();
                    let seconds = ban_durations().get(f.duration).map_or(0, |(_, s)| *s);
                    send.update(cx, |v, cx| {
                        v.client_mut().ban(client, &reason, seconds);
                        v.after_change(window, cx);
                    });
                },
            ))
    });
}

/// Persoenliche Lautstaerke fuer einen Nutzer (echo-129); wirkt sofort im Mixer
/// und wird beim Schliessen gespeichert.
pub(crate) struct VolumeForm {
    slider: Entity<SliderState>,
    volume: f32,
    _sub: Subscription,
}

impl Render for VolumeForm {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let pct = (self.volume * 100.0).round().clamp(0.0, 200.0) as u32;
        v_flex()
            .gap_3()
            .child(
                h_flex()
                    .justify_between()
                    .child(div().text_sm().child(t!("ui_people_dialog.volume_label")))
                    .child(div().text_sm().child(format!("{pct} %"))),
            )
            .child(Slider::new(&self.slider))
    }
}

pub(super) fn open_volume(
    view: Entity<ClientView>,
    client: u16,
    name: String,
    initial: f32,
    window: &mut Window,
    cx: &mut App,
) {
    let initial_pct = (initial * 100.0).round().clamp(0.0, 200.0);
    let slider = cx.new(|_| {
        SliderState::new()
            .min(0.0)
            .max(200.0)
            .step(1.0)
            .default_value(initial_pct)
    });
    let form = cx.new(|cx| {
        let preview_view = view.clone();
        let sub = cx.subscribe(
            &slider,
            move |this: &mut VolumeForm, _, ev: &SliderEvent, cx| {
                if let SliderEvent::Change(v) = ev {
                    let vol = (v.start() / 100.0).clamp(0.0, 2.0);
                    this.volume = vol;
                    preview_view.update(cx, |v, _| {
                        v.client_mut().preview_person_volume(client, vol);
                    });
                    cx.notify();
                }
            },
        );
        VolumeForm {
            slider: slider.clone(),
            volume: initial.clamp(0.0, 2.0),
            _sub: sub,
        }
    });
    window.open_dialog(cx, move |dialog, window, cx| {
        let reset_view = view.clone();
        let reset_form = form.clone();
        let save_view = view.clone();
        let save_form = form.clone();
        dialog
            .title(t!("ui_people_dialog.volume_title", name = name))
            .w(super::dialog_w(DIALOG_W, window))
            .child(form.clone())
            .footer(
                layout::dialog_footer(cx)
                    .child(
                        Button::new("voice-vol-reset")
                            .label(t!("ui_people_dialog.volume_reset"))
                            .on_click(move |_, window, cx| {
                                reset_form.update(cx, |f, cx| {
                                    f.volume = 1.0;
                                    f.slider.update(cx, |s, cx| s.set_value(100.0, window, cx));
                                    cx.notify();
                                });
                                reset_view.update(cx, |v, _| {
                                    v.client_mut().preview_person_volume(client, 1.0);
                                });
                            }),
                    )
                    .child(
                        Button::new("voice-vol-done")
                            .primary()
                            .label(t!("ui_people_dialog.volume_done"))
                            .on_click(move |_, window, cx| {
                                let vol = save_form.read(cx).volume;
                                save_view.update(cx, |v, cx| {
                                    v.client_mut().set_person_volume(client, vol);
                                    v.after_change(window, cx);
                                });
                                window.close_dialog(cx);
                            }),
                    ),
            )
    });
}
