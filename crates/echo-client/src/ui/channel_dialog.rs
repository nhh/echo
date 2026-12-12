//! Kanaele anlegen, bearbeiten und loeschen (echo-275), wie im C#-Client
//! ueber das Kontextmenue eines Kanals. Was der Kanal ausser Name, Thema und
//! Passwort ausmacht (dauerhaft, Plaetze), steht beim Anlegen fest; die
//! noetige Sprechberechtigung bleibt beim Bearbeiten, wie sie ist.
//!
//! Das Passwort kann der Dialog nicht vorbelegen, weil der Server es nie
//! herausgibt. Darum der Schalter: erst wer ihn setzt, aendert es.

use echo_core::ChannelInfo;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::form::{Field, Form};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
    Window, div,
};

use super::ClientView;
use crate::client::ChannelEdit;

const DIALOG_W: f32 = 460.0;

/// Neu unter einem Elternkanal oder einen bestehenden aendern.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    Create { parent: u64 },
    Edit { channel: u64, had_password: bool },
}

pub(crate) struct ChannelForm {
    view: Entity<ClientView>,
    target: Target,
    name: Entity<InputState>,
    topic: Entity<InputState>,
    password: Entity<InputState>,
    change_password: bool,
    permanent: bool,
    may_permanent: bool,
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
        let name = channel.map_or_else(String::new, |c| c.name.clone());
        let topic = channel.and_then(|c| c.topic.clone()).unwrap_or_default();
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Name des Kanals")
                .default_value(name)
        });
        let topic = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Optional")
                .default_value(topic)
        });
        let password = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Leer lassen entfernt das Passwort")
                .masked(true)
        });
        name.update(cx, |s, cx| s.focus(window, cx));
        Self {
            view,
            target,
            name,
            topic,
            password,
            change_password: false,
            permanent: false,
            may_permanent,
        }
    }

    /// Schickt ab; `false`, solange der Name fehlt (der Dialog bleibt offen).
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let value = |state: &Entity<InputState>| state.read(cx).value().to_string();
        let name = value(&self.name);
        if name.trim().is_empty() {
            return false;
        }
        let topic = value(&self.topic);
        let password = self.change_password.then(|| value(&self.password));
        let (target, permanent) = (self.target, self.permanent);
        self.view.update(cx, |v, cx| {
            match target {
                Target::Create { parent } => {
                    v.client_mut().create_channel(parent, &name, permanent);
                }
                Target::Edit { channel, .. } => v.client_mut().edit_channel(ChannelEdit {
                    channel,
                    name,
                    topic,
                    password,
                }),
            }
            v.after_change(window, cx);
        });
        true
    }
}

impl Render for ChannelForm {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let mut form = Form::new().child(Field::new().label("Name").child(Input::new(&self.name)));
        match self.target {
            Target::Create { .. } => {
                if self.may_permanent {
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
            }
            Target::Edit { had_password, .. } => {
                let label = if had_password {
                    "Passwort ändern"
                } else {
                    "Passwort setzen"
                };
                let mut password = v_flex().gap_2().child(
                    Switch::new("channel-password")
                        .label(label)
                        .checked(self.change_password)
                        .on_click(cx.listener(|this, on: &bool, _, cx| {
                            this.change_password = *on;
                            cx.notify();
                        })),
                );
                if self.change_password {
                    password = password.child(Input::new(&self.password).mask_toggle());
                } else if had_password {
                    password = password.child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child("Dieser Kanal hat ein Passwort."),
                    );
                }
                form = form
                    .child(Field::new().label("Thema").child(Input::new(&self.topic)))
                    .child(Field::new().child(password));
            }
        }
        form
    }
}

/// "Kanal anlegen …" (`parent` 0) und "Unterkanal anlegen …".
/// `may_permanent` liest der Aufrufer: hier kann die Ansicht schon in
/// einem Update stecken, und Lesen darin bricht ab.
pub(super) fn open_create(
    view: Entity<ClientView>,
    parent: u64,
    may_permanent: bool,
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
            may_permanent,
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
