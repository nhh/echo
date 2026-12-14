//! Die Dialoge ausser den Einstellungen: "Mit Server verbinden" mit den
//! Favoriten, die Warnung bei einem anderen Serverschluessel (echo-2) und
//! das Passwort eines Kanals. Ihr Zustand lebt in einer Entity, damit die
//! Eingaben ueber Bilder erhalten bleiben; der Dialog selbst ist nur Rahmen.

use echo_storage::Favorite;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::form::{Field, Form};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, StyledExt as _, WindowExt as _};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, ElementId, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    div, px,
};
use rust_i18n::t;

use super::ClientView;
use crate::client::{HostKeyPrompt, Prompt};

const CONNECT_W: f32 = 720.0;
const LIST_W: f32 = 220.0;
/// Hoehe der Favoritenliste ueber dem Formular im schmalen Fenster.
const LIST_NARROW_H: f32 = 120.0;
const HOST_KEY_W: f32 = 520.0;
const PROMPT_W: f32 = 420.0;

/// Die Felder von "Mit Server verbinden".
pub(crate) struct ConnectForm {
    view: Entity<ClientView>,
    name: Entity<InputState>,
    address: Entity<InputState>,
    nickname: Entity<InputState>,
    password: Entity<InputState>,
}

impl ConnectForm {
    fn new(
        view: Entity<ClientView>,
        (address, nickname): (String, String),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = |placeholder: SharedString,
                     value: String,
                     window: &mut Window,
                     cx: &mut Context<Self>| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(value)
            })
        };
        let name = input(
            t!("ui_dialogs.name_placeholder").into(),
            String::new(),
            window,
            cx,
        );
        let address = input("server.example:9988".into(), address, window, cx);
        let nickname = input(t!("ui_dialogs.nickname").into(), nickname, window, cx);
        let password = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("ui_dialogs.optional"))
                .masked(true)
        });
        Self {
            view,
            name,
            address,
            nickname,
            password,
        }
    }

    /// Was in den Feldern steht, als Favorit; der Name faellt auf die
    /// Adresse zurueck.
    fn favorite(&self, cx: &App) -> Option<Favorite> {
        let value = |state: &Entity<InputState>| state.read(cx).value().trim().to_owned();
        let address = value(&self.address);
        let nickname = value(&self.nickname);
        if address.is_empty() || nickname.is_empty() {
            return None;
        }
        let name = value(&self.name);
        let password = self.password.read(cx).value().to_string();
        Some(Favorite {
            name: if name.is_empty() {
                address.clone()
            } else {
                name
            },
            address,
            nickname,
            server_password: (!password.is_empty()).then_some(password),
            default_channel: None,
            default_channel_password: None,
        })
    }

    fn fill(&mut self, f: &Favorite, window: &mut Window, cx: &mut Context<Self>) {
        let password = f.server_password.clone().unwrap_or_default();
        for (state, value) in [
            (&self.name, &f.name),
            (&self.address, &f.address),
            (&self.nickname, &f.nickname),
            (&self.password, &password),
        ] {
            state.update(cx, |s, cx| s.set_value(value.clone(), window, cx));
        }
    }

    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(f) = self.favorite(cx) else {
            return false;
        };
        self.view.update(cx, |v, cx| {
            v.client_mut().connect(&f);
            v.after_change(window, cx);
        });
        true
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(f) = self.favorite(cx) {
            self.view.update(cx, |v, cx| {
                v.client_mut().save_favorite(f);
                v.after_change(window, cx);
            });
            cx.notify();
        }
    }
}

impl Render for ConnectForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let narrow = crate::dock::is_narrow(f32::from(window.viewport_size().width));
        let favorites = self.view.read(cx).client().favorites().to_vec();
        let list = v_flex()
            .id("favorites")
            .gap_1()
            .border_color(cx.theme().border);
        // Schmal stehen die Favoriten ueber dem Formular statt daneben.
        let mut list = if narrow {
            list.w_full().max_h(px(LIST_NARROW_H)).pb_2().border_b_1()
        } else {
            list.w(px(LIST_W)).h_full().pr_4().border_r_1()
        }
        .child(
            div()
                .px_2()
                .pb_1()
                .text_xs()
                .font_semibold()
                .text_color(cx.theme().muted_foreground)
                .child(t!("ui_dialogs.favorites")),
        )
        .overflow_y_scroll();
        if favorites.is_empty() {
            list = list.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(t!("ui_dialogs.no_favorites")),
            );
        }
        for f in favorites {
            let (fill, remove) = (f.clone(), f.address.clone());
            list = list.child(
                h_flex()
                    .id(ElementId::Name(SharedString::from(format!(
                        "pick-{}",
                        f.address
                    ))))
                    .px_2()
                    .py_1()
                    .gap_2()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(|d| d.bg(cx.theme().list_hover))
                    .on_click(cx.listener(move |this, _, window, cx| this.fill(&fill, window, cx)))
                    .child(div().flex_1().min_w_0().truncate().child(f.name.clone()))
                    .child(
                        Button::new(ElementId::Name(SharedString::from(format!(
                            "remove-{}",
                            f.address
                        ))))
                        .ghost()
                        .xsmall()
                        .icon(IconName::Trash)
                        .tooltip(t!("ui_dialogs.remove"))
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                let address = remove.clone();
                                this.view.update(cx, |v, cx| {
                                    v.client_mut().remove_favorite(&address);
                                    v.after_change(window, cx);
                                });
                                cx.notify();
                            },
                        )),
                    ),
            );
        }
        let layout = if narrow {
            v_flex()
        } else {
            h_flex().items_stretch()
        };
        layout.gap_4().child(list).child(
            div().flex_1().child(
                Form::new()
                    .child(
                        Field::new()
                            .label(t!("ui_dialogs.name").into_owned())
                            .child(Input::new(&self.name)),
                    )
                    .child(
                        Field::new()
                            .label(t!("ui_dialogs.address").into_owned())
                            .child(Input::new(&self.address)),
                    )
                    .child(
                        Field::new()
                            .label(t!("ui_dialogs.nickname").into_owned())
                            .child(Input::new(&self.nickname)),
                    )
                    .child(
                        Field::new()
                            .label(t!("ui_dialogs.server_password").into_owned())
                            .child(Input::new(&self.password).mask_toggle()),
                    ),
            ),
        )
    }
}

/// `defaults` sind Adresse und Name, mit denen die Felder aufgehen.
pub(super) fn open_connect(
    view: Entity<ClientView>,
    defaults: (String, String),
    window: &mut Window,
    cx: &mut App,
) {
    let form = cx.new(|cx| ConnectForm::new(view, defaults, window, cx));
    window.open_dialog(cx, move |dialog, window, _| {
        let (save, connect) = (form.clone(), form.clone());
        dialog
            .title(t!("ui_dialogs.connect_title"))
            .w(super::dialog_w(CONNECT_W, window))
            .child(form.clone())
            .footer(
                h_flex()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new("save-favorite")
                            .label(t!("ui_dialogs.save_favorite"))
                            .on_click(move |_, window, cx| {
                                save.update(cx, |f, cx| f.save(window, cx));
                            }),
                    )
                    .child(
                        Button::new("do-connect")
                            .primary()
                            .label(t!("ui_dialogs.connect"))
                            .on_click(move |_, window, cx| {
                                if connect.update(cx, |f, cx| f.connect(window, cx)) {
                                    window.close_dialog(cx);
                                }
                            }),
                    ),
            )
    });
}

pub(super) fn open_prompt(
    prompt: Prompt,
    view: Entity<ClientView>,
    window: &mut Window,
    cx: &mut App,
) {
    match prompt {
        Prompt::HostKey(prompt) => open_host_key(*prompt, view, window, cx),
        Prompt::ChannelPassword { channel, name } => {
            open_password(channel, name, view, window, cx);
        }
    }
}

fn open_host_key(
    prompt: HostKeyPrompt,
    view: Entity<ClientView>,
    window: &mut Window,
    cx: &mut App,
) {
    window.open_dialog(cx, move |dialog, window, cx| {
        let muted = cx.theme().muted_foreground;
        let mono = cx.theme().mono_font_family.clone();
        let (accept, prompt) = (view.clone(), prompt.clone());
        let fingerprint = |label: &str, value: &str| {
            v_flex()
                .child(div().text_xs().text_color(muted).child(label.to_owned()))
                .child(
                    div()
                        .font_family(mono.clone())
                        .text_sm()
                        .child(value.to_owned()),
                )
        };
        dialog
            .title(t!("ui_dialogs.key_changed_title"))
            .w(super::dialog_w(HOST_KEY_W, window))
            .child(
                v_flex()
                    .gap_3()
                    .child(t!("ui_dialogs.key_changed_body", host = prompt.host))
                    .child(fingerprint(&t!("ui_dialogs.key_known"), &prompt.known))
                    .child(fingerprint(&t!("ui_dialogs.key_now"), &prompt.offered))
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().danger)
                            .child(t!("ui_dialogs.key_changed_hint")),
                    ),
            )
            .footer(
                h_flex()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new("cancel-key")
                            .label(t!("ui_dialogs.cancel"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("trust-key")
                            .danger()
                            .label(t!("ui_dialogs.trust"))
                            .on_click(move |_, window, cx| {
                                let prompt = prompt.clone();
                                accept.update(cx, |v, cx| {
                                    v.client_mut().trust_host_key(prompt);
                                    v.after_change(window, cx);
                                });
                                window.close_dialog(cx);
                            }),
                    ),
            )
    });
}

fn open_password(
    channel: u64,
    name: String,
    view: Entity<ClientView>,
    window: &mut Window,
    cx: &mut App,
) {
    let input = cx.new(|cx| {
        InputState::new(window, cx)
            .masked(true)
            .placeholder(t!("ui_dialogs.password"))
    });
    input.update(cx, |s, cx| s.focus(window, cx));
    window.open_dialog(cx, move |dialog, window, _| {
        let (join, input_for_join) = (view.clone(), input.clone());
        dialog
            .title(t!("ui_dialogs.join_title", name = name))
            .w(super::dialog_w(PROMPT_W, window))
            .child(Input::new(&input).mask_toggle())
            .footer(
                h_flex()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new("cancel-join")
                            .label(t!("ui_dialogs.cancel"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("do-join")
                            .primary()
                            .label(t!("ui_dialogs.join"))
                            .on_click(move |_, window, cx| {
                                let password = input_for_join.read(cx).value().to_string();
                                join.update(cx, |v, cx| {
                                    v.client_mut().join_with_password(channel, password);
                                    v.after_change(window, cx);
                                });
                                window.close_dialog(cx);
                            }),
                    ),
            )
    });
}
