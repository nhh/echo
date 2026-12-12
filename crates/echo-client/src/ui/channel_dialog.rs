//! Kanaele anlegen, bearbeiten und loeschen (echo-275), wie im C#-Client
//! ueber das Kontextmenue eines Kanals. Dauerhaft oder temporaer steht beim
//! Anlegen fest; die noetige Sprechberechtigung nimmt der Server erst beim
//! Aendern an, darum hat nur "Kanal bearbeiten" ihren Schieber.
//!
//! Das Passwort kann der Dialog nicht vorbelegen, weil der Server es nie
//! herausgibt. Darum der Schalter: erst wer ihn setzt, aendert es.

use echo_core::{ChannelDraft, ChannelInfo};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::form::{Field, Form};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
    Subscription, Window, div,
};

use super::ClientView;
use crate::channels::ChannelRights;
use crate::client::{ChannelEdit, UNLIMITED};

const DIALOG_W: f32 = 460.0;
/// Hoechste Platzzahl und Sprechberechtigung, die die Schieber anbieten.
const MAX_SEATS: f32 = 100.0;
const MAX_TALK_POWER: f32 = 100.0;

/// Neu unter einem Elternkanal oder einen bestehenden aendern.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    Create { parent: u64 },
    Edit { channel: u64, had_password: bool },
}

/// Die Felder des Dialogs. `subscriptions` halten die Schieber am Leben,
/// damit ihre Beschriftung mitlaeuft; gelesen werden sie nie.
pub(crate) struct ChannelForm {
    view: Entity<ClientView>,
    target: Target,
    name: Entity<InputState>,
    topic: Entity<InputState>,
    password: Entity<InputState>,
    seats: Entity<SliderState>,
    talk_power: Entity<SliderState>,
    change_password: bool,
    permanent: bool,
    may_permanent: bool,
    _subscriptions: Vec<Subscription>,
}

/// Plaetze auf dem Schieber: 0 heisst unbegrenzt.
fn seats_value(max_clients: i32) -> f32 {
    #[allow(clippy::cast_precision_loss)] // Platzzahlen bleiben klein.
    let seats = max_clients.max(0) as f32;
    seats.min(MAX_SEATS)
}

fn max_clients(seats: f32) -> i32 {
    #[allow(clippy::cast_possible_truncation)] // 0 bis MAX_SEATS.
    let seats = seats.round() as i32;
    if seats <= 0 { UNLIMITED } else { seats }
}

impl ChannelForm {
    fn new(
        view: Entity<ClientView>,
        target: Target,
        channel: Option<&ChannelInfo>,
        may_permanent: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let text = |placeholder: &'static str,
                    value: String,
                    window: &mut Window,
                    cx: &mut Context<Self>| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(value)
            })
        };
        let name = text(
            "Name des Kanals",
            channel.map_or_else(String::new, |c| c.name.clone()),
            window,
            cx,
        );
        let topic = text(
            "Optional",
            channel.and_then(|c| c.topic.clone()).unwrap_or_default(),
            window,
            cx,
        );
        let placeholder = if matches!(target, Target::Create { .. }) {
            "Optional"
        } else {
            "Leer lassen entfernt das Passwort"
        };
        let password = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(placeholder)
                .masked(true)
        });
        let slider = |max: f32, value: f32, cx: &mut Context<Self>| {
            cx.new(|_| {
                SliderState::new()
                    .min(0.)
                    .max(max)
                    .step(1.)
                    .default_value(value)
            })
        };
        let seats = slider(
            MAX_SEATS,
            seats_value(channel.map_or(UNLIMITED, |c| c.max_clients)),
            cx,
        );
        #[allow(clippy::cast_precision_loss)] // Sprechberechtigung bleibt klein.
        let power = channel.map_or(0, |c| c.needed_talk_power.max(0)) as f32;
        let talk_power = slider(MAX_TALK_POWER, power.min(MAX_TALK_POWER), cx);
        let redraw = |this: &mut Self, _, _: &SliderEvent, cx: &mut Context<Self>| {
            let _ = this;
            cx.notify();
        };
        let subscriptions = vec![
            cx.subscribe(&seats, redraw),
            cx.subscribe(&talk_power, redraw),
        ];
        name.update(cx, |s, cx| s.focus(window, cx));
        Self {
            view,
            target,
            name,
            topic,
            password,
            seats,
            talk_power,
            change_password: false,
            permanent: false,
            may_permanent,
            _subscriptions: subscriptions,
        }
    }

    fn seats(&self, cx: &App) -> f32 {
        self.seats.read(cx).value().start()
    }

    fn talk_power(&self, cx: &App) -> i32 {
        #[allow(clippy::cast_possible_truncation)] // 0 bis MAX_TALK_POWER.
        let power = self.talk_power.read(cx).value().start().round() as i32;
        power
    }

    /// Schickt ab; `false`, solange der Name fehlt (der Dialog bleibt offen).
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let value = |state: &Entity<InputState>| state.read(cx).value().to_string();
        let name = value(&self.name);
        if name.trim().is_empty() {
            return false;
        }
        let topic = value(&self.topic);
        let max_clients = max_clients(self.seats(cx));
        let (target, permanent) = (self.target, self.permanent);
        let password = match target {
            Target::Create { .. } => Some(value(&self.password)),
            Target::Edit { .. } => self.change_password.then(|| value(&self.password)),
        };
        let needed_talk_power = self.talk_power(cx);
        self.view.update(cx, |v, cx| {
            match target {
                Target::Create { parent } => v.client_mut().create_channel(ChannelDraft {
                    name,
                    parent,
                    permanent,
                    password,
                    max_clients,
                    topic: Some(topic),
                }),
                Target::Edit { channel, .. } => v.client_mut().edit_channel(ChannelEdit {
                    channel,
                    name,
                    topic,
                    password,
                    needed_talk_power,
                    max_clients,
                }),
            }
            v.after_change(window, cx);
        });
        true
    }

    fn seats_label(&self, cx: &App) -> String {
        match max_clients(self.seats(cx)) {
            UNLIMITED => "Plätze · unbegrenzt".to_owned(),
            seats => format!("Plätze · {seats}"),
        }
    }

    fn password_field(&self, had_password: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let label = if had_password {
            "Passwort ändern"
        } else {
            "Passwort setzen"
        };
        let mut field = v_flex().gap_2().child(
            Switch::new("channel-password")
                .label(label)
                .checked(self.change_password)
                .on_click(cx.listener(|this, on: &bool, _, cx| {
                    this.change_password = *on;
                    cx.notify();
                })),
        );
        if self.change_password {
            field = field.child(Input::new(&self.password).mask_toggle());
        } else if had_password {
            field = field.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("Dieser Kanal hat ein Passwort."),
            );
        }
        field
    }
}

impl Render for ChannelForm {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut form = Form::new()
            .child(Field::new().label("Name").child(Input::new(&self.name)))
            .child(Field::new().label("Thema").child(Input::new(&self.topic)));
        form = match self.target {
            Target::Create { .. } => form.child(
                Field::new()
                    .label("Passwort")
                    .child(Input::new(&self.password).mask_toggle()),
            ),
            Target::Edit { had_password, .. } => {
                form.child(Field::new().child(self.password_field(had_password, cx)))
            }
        };
        form = form.child(
            Field::new()
                .label(self.seats_label(cx))
                .child(Slider::new(&self.seats)),
        );
        match self.target {
            // Der Server nimmt die Sprechberechtigung nur beim Aendern an.
            Target::Edit { .. } => {
                form = form.child(
                    Field::new()
                        .label(format!(
                            "Nötige Sprechberechtigung · {}",
                            self.talk_power(cx)
                        ))
                        .child(Slider::new(&self.talk_power)),
                );
            }
            Target::Create { .. } if self.may_permanent => {
                form = form.child(
                    Field::new().child(
                        Switch::new("channel-permanent")
                            .label("Dauerhaft: bleibt, wenn alle gegangen sind")
                            .checked(self.permanent)
                            .on_click(cx.listener(|this, on: &bool, _, cx| {
                                this.permanent = *on;
                                cx.notify();
                            })),
                    ),
                );
            }
            Target::Create { .. } => {}
        }
        form
    }
}

/// "Kanal anlegen …" (`parent` 0) und "Unterkanal anlegen …". Die Rechte
/// liest der Aufrufer: hier kann die Ansicht schon in einem Update stecken,
/// und Lesen darin bricht ab.
pub(super) fn open_create(
    view: Entity<ClientView>,
    parent: u64,
    rights: ChannelRights,
    window: &mut Window,
    cx: &mut App,
) {
    let title = if parent == 0 {
        "Neuer Kanal"
    } else {
        "Neuer Unterkanal"
    };
    let form = cx.new(|cx| {
        ChannelForm::new(
            view,
            Target::Create { parent },
            None,
            rights.create_permanent,
            window,
            cx,
        )
    });
    open(form, title, "Anlegen", window, cx);
}

pub(super) fn open_edit(
    view: Entity<ClientView>,
    channel: &ChannelInfo,
    window: &mut Window,
    cx: &mut App,
) {
    let target = Target::Edit {
        channel: channel.id,
        had_password: channel.has_password,
    };
    let form = cx.new(|cx| ChannelForm::new(view, target, Some(channel), false, window, cx));
    open(form, "Kanal bearbeiten", "Speichern", window, cx);
}

fn open(
    form: Entity<ChannelForm>,
    title: &'static str,
    confirm: &'static str,
    window: &mut Window,
    cx: &mut App,
) {
    window.open_dialog(cx, move |dialog, window, _| {
        let submit = form.clone();
        dialog
            .title(title)
            .w(super::dialog_w(DIALOG_W, window))
            .child(form.clone())
            .footer(
                h_flex()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new("channel-cancel")
                            .label("Abbrechen")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("channel-submit")
                            .primary()
                            .label(confirm)
                            .on_click(move |_, window, cx| {
                                if submit.update(cx, |f, cx| f.submit(window, cx)) {
                                    window.close_dialog(cx);
                                }
                            }),
                    ),
            )
    });
}

/// Loeschen fragt nach: Unterkanaele und Dateien gehen mit.
pub(super) fn open_delete(
    view: Entity<ClientView>,
    channel: u64,
    name: String,
    window: &mut Window,
    cx: &mut App,
) {
    window.open_dialog(cx, move |dialog, window, cx| {
        let delete = view.clone();
        dialog
            .title(format!("„{name}“ löschen?"))
            .w(super::dialog_w(DIALOG_W, window))
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child("Der Kanal verschwindet mit allen Unterkanälen. Wer darin ist, landet im Standardkanal."),
            )
            .footer(
                h_flex()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new("delete-cancel")
                            .label("Abbrechen")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("delete-confirm")
                            .danger()
                            .label("Löschen")
                            .on_click(move |_, window, cx| {
                                delete.update(cx, |v, cx| {
                                    v.client_mut().delete_channel(channel);
                                    v.after_change(window, cx);
                                });
                                window.close_dialog(cx);
                            }),
                    ),
            )
    });
}
