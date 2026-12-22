//! Das Bild des Servers (echo-379): wie es ueberall aussieht und der Dialog,
//! in dem Admins es aendern. Gespeichert wird erst mit "Uebernehmen"; geht
//! das schief, bleibt der Dialog offen und nennt den Grund.

use std::path::PathBuf;

use echo_core::AvatarChange;
use gpui_kit::component::avatar::Avatar;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _, v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, Entity, IntoElement, ParentElement as _,
    Pixels, Render, Styled as _, Subscription, Window, div, px,
};
use rust_i18n::t;

use super::ClientView;
use super::layout;
use super::picture_choice::{self, PictureChoice};
use super::portraits;
use super::typography::Typography as _;

/// Im Kopf und auf den Karten der Startseite.
pub(super) const SIZE: Pixels = px(48.);
const DIALOG_W: f32 = 440.0;
const DIALOG_PICTURE: Pixels = px(80.);

/// Das Bild, oder die Initialen, solange keins da ist.
pub(super) fn server_picture(name: &str, path: Option<PathBuf>, size: Pixels) -> AnyElement {
    match path {
        Some(path) => div()
            .flex_none()
            .size(size)
            .child(portraits::round(path, size))
            .into_any_element(),
        None => Avatar::new()
            .name(name.to_owned())
            .with_size(size)
            .into_any_element(),
    }
}

/// Der Entwurf, bis er uebernommen oder verworfen ist.
struct ServerPictureForm {
    view: Entity<ClientView>,
    picture: Entity<PictureChoice>,
    saving: bool,
    error: Option<String>,
    _subscriptions: [Subscription; 2],
}

impl ServerPictureForm {
    fn new(view: Entity<ClientView>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let min_loading = view.read(cx).client().settings().min_loading();
        let picture = cx.new(|_| PictureChoice::new(min_loading));
        let chosen = cx.observe(&picture, |this, _, cx| {
            this.error = None;
            cx.notify();
        });
        let changed = cx.observe_in(&view, window, |this, _, window, cx| this.sync(window, cx));
        Self {
            view,
            picture,
            saving: false,
            error: None,
            _subscriptions: [chosen, changed],
        }
    }

    /// Der Client meldet etwas: vielleicht, dass das Bild gespeichert ist.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving
            && let Some(result) = self
                .view
                .update(cx, |v, _| v.client_mut().take_server_picture_saved())
        {
            self.saving = false;
            match result {
                Ok(()) => window.close_dialog(cx),
                Err(error) => self.error = Some(error),
            }
        }
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.saving = true;
        self.error = None;
        let change = self.picture.read(cx).change().clone();
        self.view.update(cx, |v, cx| {
            v.client_mut().save_server_picture(change);
            v.after_change(window, cx);
        });
        cx.notify();
    }

    fn picture_row(&self, name: &str, cx: &App) -> Div {
        let client = self.view.read(cx).client();
        let path = match self.picture.read(cx).change() {
            AvatarChange::Keep => client.server_picture(),
            AvatarChange::Remove => None,
            AvatarChange::Set { path, .. } => Some(path.clone()),
        };
        picture_choice::row(
            &self.picture,
            server_picture(name, path, DIALOG_PICTURE),
            DIALOG_PICTURE,
            client.has_server_picture(),
            cx,
        )
    }

    fn footer(&self, cx: &mut Context<Self>) -> Div {
        let choice = self.picture.read(cx);
        let ready =
            !self.saving && !choice.is_preparing() && *choice.change() != AvatarChange::Keep;
        let error = self.error.as_ref().or(choice.error()).cloned();
        layout::dialog_footer(cx)
            .items_center()
            .children(error.map(|error| {
                div()
                    .flex_1()
                    .min_w_0()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(error)
            }))
            .child(
                Button::new("server-picture-cancel")
                    .label(t!("ui_profile.cancel"))
                    .on_click(|_, window, cx| window.close_dialog(cx)),
            )
            .child(
                Button::new("server-picture-save")
                    .primary()
                    .label(t!("ui_profile.apply"))
                    .loading(self.saving)
                    .disabled(!ready)
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
            )
    }
}

impl Render for ServerPictureForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let name = self.view.read(cx).client().snapshot().server_name.clone();
        v_flex()
            .gap_4()
            .child(
                div()
                    .meta(cx)
                    .child(t!("ui_server_picture.seen_by", server = name)),
            )
            .child(self.picture_row(&name, cx))
            .child(self.footer(cx))
    }
}

pub(super) fn open(view: &Entity<ClientView>, window: &mut Window, cx: &mut App) {
    view.update(cx, |v, _| {
        // Das Ergebnis eines frueheren, abgebrochenen Dialogs.
        let _ = v.client_mut().take_server_picture_saved();
    });
    let form = cx.new(|cx| ServerPictureForm::new(view.clone(), window, cx));
    window.open_dialog(cx, move |dialog, window, _| {
        dialog
            .title(t!("ui_server_picture.title"))
            .w(super::dialog_w(DIALOG_W, window))
            .child(form.clone())
    });
}
