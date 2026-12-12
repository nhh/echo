//! Die Dialoge hinter dem Menue einer Person und "Freigaben" (echo-277):
//! eine Frage nach einem Text (Anstupsen, Werfen), Bannen mit Dauer und die
//! Liste der Anklopfenden. Was erlaubt ist, entscheidet `people`; hier wird
//! nur gefragt und abgeschickt.

use echo_protocol::{ApprovalDto, ApprovalState};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::form::{Field, Form};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::radio::RadioGroup;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::{
    App, AppContext as _, Context, ElementId, Entity, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Subscription, Window, div,
};

use super::ClientView;
use crate::client::Client;
use crate::people::BAN_DURATIONS;

const DIALOG_W: f32 = 420.0;
const APPROVALS_W: f32 = 560.0;

/// Eine Frage nach einem Text: Titel, Feld, Knopf und was mit dem Text an
/// der Person geschieht.
#[derive(Debug, Clone)]
pub(super) struct Ask {
    pub(super) title: String,
    pub(super) label: &'static str,
    pub(super) confirm: &'static str,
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
    let input = cx.new(|cx| InputState::new(window, cx).placeholder("Optional"));
    input.update(cx, |s, cx| s.focus(window, cx));
    window.open_dialog(cx, move |dialog, window, _| {
        let (send, text) = (view.clone(), input.clone());
        let run = ask.run;
        dialog
            .title(ask.title.clone())
            .w(super::dialog_w(DIALOG_W, window))
            .child(Form::new().child(Field::new().label(ask.label).child(Input::new(&input))))
            .footer(footer(ask.confirm, move |window, cx| {
                let value = text.read(cx).value().to_string();
                send.update(cx, |v, cx| {
                    run(v.client_mut(), client, &value);
                    v.after_change(window, cx);
                });
            }))
    });
}

/// Abbrechen und Bestaetigen; `confirm` schliesst den Dialog danach.
fn footer(
    confirm: &'static str,
    run: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    h_flex()
        .gap_2()
        .justify_end()
        .child(
            Button::new("people-cancel")
                .label("Abbrechen")
                .on_click(|_, window, cx| window.close_dialog(cx)),
        )
        .child(
            Button::new("people-confirm")
                .primary()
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
            .child(Field::new().label("Grund").child(Input::new(&self.reason)))
            .child(
                Field::new().label("Dauer").child(
                    RadioGroup::vertical("ban-duration")
                        .children(BAN_DURATIONS.map(|(label, _)| label))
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
    let reason = cx.new(|cx| InputState::new(window, cx).placeholder("Optional"));
    reason.update(cx, |s, cx| s.focus(window, cx));
    let form = cx.new(|_| BanForm {
        reason,
        duration: 0,
    });
    window.open_dialog(cx, move |dialog, window, _| {
        let (send, form_for_send) = (view.clone(), form.clone());
        dialog
            .title(format!("{name} bannen"))
            .w(super::dialog_w(DIALOG_W, window))
            .child(form.clone())
            .footer(footer("Bannen", move |window, cx| {
                let f = form_for_send.read(cx);
                let reason = f.reason.read(cx).value().to_string();
                let seconds = BAN_DURATIONS.get(f.duration).map_or(0, |(_, s)| *s);
                send.update(cx, |v, cx| {
                    v.client_mut().ban(client, &reason, seconds);
                    v.after_change(window, cx);
                });
            }))
    });
}

/// Die Liste der Anklopfenden; zeichnet neu, wenn die Ansicht sich aendert
/// (neue Liste vom Server).
pub(crate) struct ApprovalsList {
    view: Entity<ClientView>,
    _observe: Subscription,
}

impl Render for ApprovalsList {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let entries: Vec<ApprovalDto> = self
            .view
            .read(cx)
            .client()
            .approvals()
            .map_or_else(Vec::new, <[ApprovalDto]>::to_vec);
        if entries.is_empty() {
            return div()
                .text_sm()
                .text_color(muted)
                .child("Niemand klopft an.")
                .into_any_element();
        }
        let mut list = v_flex().gap_2();
        for entry in entries {
            list = list.child(approval_row(&self.view, &entry, cx));
        }
        list.into_any_element()
    }
}

fn approval_row(
    view: &Entity<ClientView>,
    entry: &ApprovalDto,
    cx: &Context<ApprovalsList>,
) -> impl IntoElement {
    let state = match entry.state {
        ApprovalState::Pending => "wartet",
        ApprovalState::Allowed => "zugelassen",
        ApprovalState::Denied => "abgewiesen",
    };
    let decide = |allow: bool, label: &'static str| {
        let (view, fingerprint) = (view.clone(), entry.fingerprint.clone());
        let id = ElementId::Name(SharedString::from(format!(
            "{}-{}",
            if allow { "allow" } else { "deny" },
            entry.fingerprint
        )));
        let done = if allow {
            entry.state == ApprovalState::Allowed
        } else {
            entry.state == ApprovalState::Denied
        };
        let button = Button::new(id).small().label(label).disabled(done);
        let button = if allow { button.primary() } else { button };
        button.on_click(move |_, window, cx| {
            view.update(cx, |v, cx| {
                v.client_mut().decide_approval(&fingerprint, allow);
                v.after_change(window, cx);
            });
        })
    };
    h_flex()
        .gap_2()
        .flex_wrap()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(div().truncate().child(entry.name.clone()))
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .truncate()
                        .child(format!("{state} · {}", entry.fingerprint)),
                ),
        )
        .child(decide(true, "Zulassen"))
        .child(decide(false, "Abweisen"))
}

pub(super) fn open_approvals(view: Entity<ClientView>, window: &mut Window, cx: &mut App) {
    let list = cx.new(|cx| {
        let observe = cx.observe(&view, |_, _, cx| cx.notify());
        ApprovalsList {
            view: view.clone(),
            _observe: observe,
        }
    });
    window.open_dialog(cx, move |dialog, window, _| {
        let closed = view.clone();
        dialog
            .title("Freigaben")
            .w(super::dialog_w(APPROVALS_W, window))
            .child(list.clone())
            .on_close(move |_, _, cx| {
                closed.update(cx, |v, _| v.client_mut().close_approvals());
            })
    });
}
