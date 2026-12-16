//! "Emojis …" im Servermenue (echo-284): die eigenen Emojis des Servers mit
//! Bild und Namen, Hinzufuegen aus Dateien (auch mehrere, auch GIFs) und
//! Loeschen. Nur fuer Admins; der Server prueft das noch einmal.

use echo_core::ChatImageState;
use echo_protocol::Wire;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, ElementId, Entity, ExternalPaths, InteractiveElement as _,
    IntoElement, ObjectFit, ParentElement as _, PathPromptOptions, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, Subscription, Window, div, img,
    prelude::FluentBuilder as _, px,
};
use rust_i18n::t;

use super::ClientView;
use super::typography::Typography as _;

const DIALOG_W: f32 = 480.0;
const LIST_MAX_H: f32 = 360.0;
const PREVIEW: f32 = 32.0;

struct EmojiList {
    view: Entity<ClientView>,
    _observe: Subscription,
}

impl EmojiList {
    fn add(&self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(t!("ui_emoji_dialog.add_as_emoji").into()),
        });
        let view = self.view.clone();
        cx.spawn_in(window, async move |_, cx| {
            if let Ok(Ok(Some(paths))) = picked.await {
                let _ = cx.update(|window, cx| upload(&view, paths, window, cx));
            }
        })
        .detach();
    }
}

fn upload(
    view: &Entity<ClientView>,
    paths: Vec<std::path::PathBuf>,
    window: &mut Window,
    cx: &mut App,
) {
    view.update(cx, |v, cx| {
        v.client_mut().upload_emojis(paths);
        v.after_change(window, cx);
    });
}

impl Render for EmojiList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let client = self.view.read(cx).client();
        let rows: Vec<_> = client
            .emojis()
            .iter()
            .map(|e| (e.name.clone(), client.emoji_image(&e.code())))
            .collect();
        let has_rows = !rows.is_empty();
        let mut list = v_flex().gap_0p5();
        if !has_rows {
            list = list.child(
                div()
                    .px_2()
                    .py_3()
                    .note(cx)
                    .child(t!("ui_emoji_dialog.empty")),
            );
        }
        for (name, state) in rows {
            list = list.child(emoji_row(&self.view, &name, state, cx));
        }
        let drop_view = self.view.clone();
        v_flex()
            .id("emoji-dialog")
            .gap_3()
            .on_drop(move |paths: &ExternalPaths, window, cx| {
                upload(&drop_view, paths.paths().to_vec(), window, cx);
            })
            .child(
                h_flex().justify_end().child(
                    Button::new("emoji-add")
                        .primary()
                        .icon(IconName::Plus)
                        .label(t!("ui_emoji_dialog.add"))
                        .on_click(cx.listener(|this, _, window, cx| this.add(window, cx))),
                ),
            )
            .child(div().w_full().note(cx).child(t!(
                "ui_emoji_dialog.hint",
                mb = Wire::MAX_EMOJI_BYTES / (1024 * 1024),
                side = Wire::MAX_EMOJI_SIDE
            )))
            .child(
                div()
                    .id("emoji-rows")
                    .max_h(px(LIST_MAX_H))
                    .overflow_y_scroll()
                    .when(has_rows, |box_| {
                        box_.p_1()
                            .rounded_md()
                            .border_1()
                            .border_color(cx.theme().border)
                    })
                    .child(list),
            )
    }
}

fn emoji_row(
    view: &Entity<ClientView>,
    name: &str,
    state: Option<ChatImageState>,
    cx: &Context<EmojiList>,
) -> impl IntoElement {
    let preview = div()
        .size(px(PREVIEW))
        .flex()
        .items_center()
        .justify_center();
    let preview = match state {
        Some(ChatImageState::Ready(path)) => preview.child(
            img(path)
                // Mit Id spielt GPUI animierte GIF-Emojis ab.
                .id(ElementId::Name(SharedString::from(format!(
                    "emoji-preview-{name}"
                ))))
                .size_full()
                .object_fit(ObjectFit::Contain),
        ),
        Some(ChatImageState::Failed(_)) => preview.child(Icon::new(IconName::ImageOff)),
        _ => {
            preview.child(Icon::new(IconName::LoaderCircle).text_color(cx.theme().muted_foreground))
        }
    };
    let (view, delete) = (view.clone(), name.to_owned());
    h_flex()
        .id(ElementId::Name(SharedString::from(format!(
            "emoji-row-{name}"
        ))))
        .gap_3()
        .px_2()
        .py_1p5()
        .rounded_md()
        .hover(|s| s.bg(cx.theme().list_hover))
        .child(preview)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(format!(":{name}:")),
        )
        .child(
            Button::new(ElementId::Name(SharedString::from(format!(
                "emoji-delete-{name}"
            ))))
            .ghost()
            .small()
            .icon(IconName::Trash)
            .tooltip(t!("ui_emoji_dialog.delete"))
            .on_click(move |_, window, cx| {
                view.update(cx, |v, cx| {
                    v.client_mut().delete_emoji(&delete);
                    v.after_change(window, cx);
                });
            }),
        )
}

pub(super) fn open(view: &Entity<ClientView>, window: &mut Window, cx: &mut App) {
    let list = cx.new(|cx| {
        let observe = cx.observe(view, |_, _, cx| cx.notify());
        EmojiList {
            view: view.clone(),
            _observe: observe,
        }
    });
    window.open_dialog(cx, move |dialog, window, _| {
        dialog
            .title(t!("ui_emoji_dialog.title"))
            .w(super::dialog_w(DIALOG_W, window))
            .child(list.clone())
    });
}
