//! Ein Bild waehlen oder entfernen, im Profil (echo-375) und beim Server
//! (echo-379): der Entwurf, bis der Dialog ihn uebernimmt. Schneidet neben
//! dem UI-Thread zu; wo das Bild hinkommt, weiss nur der Dialog.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use echo_core::AvatarChange;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{Disableable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, Entity, IntoElement as _, ParentElement as _,
    PathPromptOptions, Pixels, Styled as _, Window, div, prelude::FluentBuilder as _,
};
use rust_i18n::t;

use super::typography::Typography as _;
use crate::avatar_picture::{AVATAR_SIDE, prepare_avatar};
use crate::client::Client;

pub(super) struct PictureChoice {
    change: AvatarChange,
    preparing: bool,
    error: Option<String>,
    min_loading: Duration,
}

impl PictureChoice {
    pub(super) fn new(min_loading: Duration) -> Self {
        Self {
            change: AvatarChange::Keep,
            preparing: false,
            error: None,
            min_loading,
        }
    }

    pub(super) fn change(&self) -> &AvatarChange {
        &self.change
    }

    pub(super) fn is_preparing(&self) -> bool {
        self.preparing
    }

    /// Warum die gewaehlte Datei nicht geht.
    pub(super) fn error(&self) -> Option<&String> {
        self.error.as_ref()
    }

    fn choose(window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(t!("ui_profile.choose").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update(cx, |this, cx| this.prepare(path, cx));
            }
        })
        .detach();
    }

    fn prepare(&mut self, source: PathBuf, cx: &mut Context<Self>) {
        self.preparing = true;
        self.error = None;
        cx.notify();
        let started = Instant::now();
        let min = self.min_loading;
        let work =
            cx.background_spawn(async move { prepare_avatar(&source, &Client::avatar_folder()) });
        cx.spawn(async move |this, cx| {
            let ready = work.await;
            cx.background_executor()
                .timer(min.saturating_sub(started.elapsed()))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.preparing = false;
                match ready {
                    Ok(path) => {
                        this.change = AvatarChange::Set {
                            path,
                            side: AVATAR_SIDE,
                        };
                    }
                    Err(refusal) => this.error = Some(refusal.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Ohne Bild auf dem Server (`current`) verwirft es nur den Entwurf.
    fn remove(&mut self, current: bool, cx: &mut Context<Self>) {
        self.error = None;
        self.change = if current {
            AvatarChange::Remove
        } else {
            AvatarChange::Keep
        };
        cx.notify();
    }
}

/// Das Bild neben den Knoepfen; `current` sagt, ob schon eins auf dem Server
/// liegt.
pub(super) fn row(
    choice: &Entity<PictureChoice>,
    picture: AnyElement,
    size: Pixels,
    current: bool,
    cx: &App,
) -> Div {
    let state = choice.read(cx);
    let preparing = state.preparing;
    let removable = match state.change {
        AvatarChange::Set { .. } => true,
        AvatarChange::Remove => false,
        AvatarChange::Keep => current,
    };
    let shown = if preparing { waiting(size) } else { picture };
    let (choose, remove) = (choice.clone(), choice.clone());
    let buttons = h_flex()
        .gap_2()
        .child(
            Button::new("picture-choose")
                .icon(IconName::Camera)
                .label(t!("ui_profile.choose"))
                .disabled(preparing)
                .on_click(move |_, window, cx| {
                    choose.update(cx, |_, cx| PictureChoice::choose(window, cx));
                }),
        )
        .when(removable, |row| {
            row.child(
                Button::new("picture-remove")
                    .icon(IconName::Trash)
                    .tooltip(t!("ui_profile.remove"))
                    .disabled(preparing)
                    .on_click(move |_, _, cx| {
                        remove.update(cx, |this, cx| this.remove(current, cx));
                    }),
            )
        });
    h_flex().gap_4().child(shown).child(
        v_flex()
            .min_w_0()
            .gap_2()
            .child(buttons)
            .child(div().meta(cx).child(t!("ui_profile.crop_hint"))),
    )
}

fn waiting(size: Pixels) -> AnyElement {
    div()
        .size(size)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(Spinner::new())
        .into_any_element()
}
