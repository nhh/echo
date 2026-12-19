//! Kanaele anlegen, bearbeiten und loeschen (echo-275), wie im C#-Client
//! ueber das Kontextmenue eines Kanals. Dauerhaft oder temporaer steht beim
//! Anlegen fest; die noetige Sprechberechtigung nimmt der Server erst beim
//! Aendern an, darum hat nur "Kanal bearbeiten" ihren Schieber.
//!
//! Das Passwort kann der Dialog nicht vorbelegen, weil der Server es nie
//! herausgibt. Darum der Schalter: erst wer ihn setzt, aendert es.

use std::borrow::Cow;

use echo_core::{ChannelDraft, ChannelInfo};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::form::{Field, Form};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{WindowExt as _, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Subscription, Window, div,
};
use rust_i18n::t;

use super::ClientView;
use super::layout;
use super::typography::Typography as _;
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
#[allow(clippy::struct_excessive_bools)] // Unabhaengige Schalter im Kanalformular.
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
    is_deep: bool,
    may_deep: bool,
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
        may_deep: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let text = |placeholder: SharedString,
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
            t!("ui_channel_dialog.name_placeholder").into(),
            channel.map_or_else(String::new, |c| c.name.clone()),
            window,
            cx,
        );
        let topic = text(
            t!("ui_channel_dialog.optional").into(),
            channel.and_then(|c| c.topic.clone()).unwrap_or_default(),
            window,
            cx,
        );
        let placeholder = if matches!(target, Target::Create { .. }) {
            t!("ui_channel_dialog.optional")
        } else {
            t!("ui_channel_dialog.password_keep_empty")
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
            permanent: channel.is_some_and(|c| c.permanent),
            may_permanent,
            is_deep: channel.is_some_and(|c| c.is_deep),
            may_deep,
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
        let (target, permanent, is_deep) = (self.target, self.permanent, self.is_deep);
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
                    is_deep: permanent && is_deep,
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
                    is_deep,
                }),
            }
            v.after_change(window, cx);
        });
        true
    }

    fn seats_label(&self, cx: &App) -> String {
        match max_clients(self.seats(cx)) {
            UNLIMITED => t!("ui_channel_dialog.seats_unlimited").into_owned(),
            seats => t!("ui_channel_dialog.seats", seats = seats).into_owned(),
        }
    }

    fn password_field(&self, had_password: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let label = if had_password {
            t!("ui_channel_dialog.change_password").into_owned()
        } else {
            t!("ui_channel_dialog.set_password").into_owned()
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
            field = field.child(div().note(cx).child(t!("ui_channel_dialog.has_password")));
        }
        field
    }
}

impl Render for ChannelForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut form = Form::new()
            .child(
                Field::new()
                    .label(t!("ui_channel_dialog.name").into_owned())
                    .child(Input::new(&self.name)),
            )
            .child(
                Field::new()
                    .label(t!("ui_channel_dialog.topic").into_owned())
                    .child(Input::new(&self.topic)),
            );
        form = match self.target {
            Target::Create { .. } => form.child(
                Field::new()
                    .label(t!("ui_channel_dialog.password").into_owned())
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
                        .label(
                            t!("ui_channel_dialog.talk_power", power = self.talk_power(cx))
                                .into_owned(),
                        )
                        .child(Slider::new(&self.talk_power)),
                );
                if self.may_deep {
                    form = form.child(
                        Field::new().child(
                            Switch::new("channel-deep")
                                .label(t!("ui_channel_dialog.deep").into_owned())
                                .checked(self.is_deep)
                                .on_click(cx.listener(|this, on: &bool, _, cx| {
                                    this.is_deep = *on;
                                    cx.notify();
                                })),
                        ),
                    );
                }
            }
            Target::Create { .. } if self.may_permanent => {
                form = form.child(
                    Field::new().child(
                        Switch::new("channel-permanent")
                            .label(t!("ui_channel_dialog.permanent").into_owned())
                            .checked(self.permanent)
                            .on_click(cx.listener(|this, on: &bool, _, cx| {
                                this.permanent = *on;
                                if !*on {
                                    this.is_deep = false;
                                }
                                cx.notify();
                            })),
                    ),
                );
                if self.may_deep {
                    form = form.child(
                        Field::new().child(
                            Switch::new("channel-deep")
                                .label(t!("ui_channel_dialog.deep").into_owned())
                                .checked(self.is_deep)
                                .on_click(cx.listener(|this, on: &bool, _, cx| {
                                    this.is_deep = *on;
                                    if *on {
                                        this.permanent = true;
                                    }
                                    cx.notify();
                                })),
                        ),
                    );
                }
            }
            Target::Create { .. } => {}
        }
        layout::dialog_scroll("channel-form", window).child(form)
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
        t!("ui_channel_dialog.new_channel")
    } else {
        t!("ui_channel_dialog.new_subchannel")
    };
    let form = cx.new(|cx| {
        ChannelForm::new(
            view,
            Target::Create { parent },
            None,
            rights.create_permanent,
            rights.create_permanent && rights.set_deep,
            window,
            cx,
        )
    });
    open(form, title, t!("ui_channel_dialog.create"), window, cx);
}

pub(super) fn open_edit(
    view: Entity<ClientView>,
    channel: &ChannelInfo,
    may_deep: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let target = Target::Edit {
        channel: channel.id,
        had_password: channel.has_password,
    };
    let form =
        cx.new(|cx| ChannelForm::new(view, target, Some(channel), false, may_deep, window, cx));
    open(
        form,
        t!("ui_channel_dialog.edit_title"),
        t!("ui_channel_dialog.save"),
        window,
        cx,
    );
}

fn open(
    form: Entity<ChannelForm>,
    title: Cow<'static, str>,
    confirm: Cow<'static, str>,
    window: &mut Window,
    cx: &mut App,
) {
    window.open_dialog(cx, move |dialog, window, cx| {
        let submit = form.clone();
        dialog
            .title(title.clone().into_owned())
            .w(super::dialog_w(DIALOG_W, window))
            .child(form.clone())
            .footer(
                layout::dialog_footer(cx)
                    .child(
                        Button::new("channel-cancel")
                            .label(t!("ui_channel_dialog.cancel"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("channel-submit")
                            .primary()
                            .label(confirm.clone().into_owned())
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
            .title(t!("ui_channel_dialog.delete_title", name = name))
            .w(super::dialog_w(DIALOG_W, window))
            .child(div().note(cx).child(t!("ui_channel_dialog.delete_body")))
            .footer(
                layout::dialog_footer(cx)
                    .child(
                        Button::new("delete-cancel")
                            .label(t!("ui_channel_dialog.cancel"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("delete-confirm")
                            .danger()
                            .label(t!("ui_channel_dialog.delete"))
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
