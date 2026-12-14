//! Die Auswahl eines Emojis fuer eine Reaktion (echo-283): oben eine
//! Schnellauswahl, darunter Suche und Liste. Weiss nichts von Nachrichten;
//! wer ihn zeigt, bekommt das gewaehlte Emoji als Ereignis.

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AppContext as _, Context, Div, Entity, EventEmitter, InteractiveElement as _, IntoElement,
    ObjectFit, ParentElement as _, Render, Stateful, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, Subscription, Window, div, img, prelude::FluentBuilder as _, px,
};
use rust_i18n::t;

use std::path::PathBuf;

use crate::emoji::{QUICK, search};

const PICKER_W: f32 = 296.0;
const LIST_H: f32 = 220.0;
const CELL: f32 = 32.0;
const CUSTOM_IMAGE: f32 = 24.0;

/// Ein Emoji wurde gewaehlt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Picked(pub(crate) String);

pub(crate) struct EmojiPicker {
    search: Entity<InputState>,
    query: String,
    /// Die eigenen des Servers als `:name:`, mit Bild, sobald geladen.
    custom: Vec<(String, Option<PathBuf>)>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Picked> for EmojiPicker {}

impl EmojiPicker {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder(t!("ui_emoji_picker.search")));
        let typed = cx.subscribe(&search, |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.query = input.read(cx).value().to_string();
                cx.notify();
            }
        });
        Self {
            search,
            query: String::new(),
            custom: Vec::new(),
            _subscriptions: vec![typed],
        }
    }

    pub(crate) fn set_custom(
        &mut self,
        custom: Vec<(String, Option<PathBuf>)>,
        cx: &mut Context<Self>,
    ) {
        self.custom = custom;
        cx.notify();
    }

    /// Die eigenen, deren Name zur Suche passt.
    fn custom_found(&self) -> Vec<(String, Option<PathBuf>)> {
        let query = self.query.trim().to_lowercase();
        self.custom
            .iter()
            .filter(|(code, _)| query.is_empty() || code.contains(&query))
            .cloned()
            .collect()
    }

    /// Leert die Suche, bevor der Picker wieder aufgeht.
    pub(crate) fn reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.query.clear();
        self.search
            .update(cx, |input, cx| input.set_value("", window, cx));
    }

    fn cell(
        id: (&'static str, usize),
        emoji: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .size(px(CELL))
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .text_lg()
            .cursor_pointer()
            .hover(|s| s.bg(cx.theme().accent))
            .child(emoji)
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(Picked(emoji.to_owned()))))
    }
}

impl Render for EmojiPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let found = search(&self.query);
        let mut own = h_flex().flex_wrap().gap_0p5();
        let custom = self.custom_found();
        for (i, (code, path)) in custom.iter().enumerate() {
            let pick = code.clone();
            let face = match path {
                Some(path) => img(path.clone())
                    .size(px(CUSTOM_IMAGE))
                    .object_fit(ObjectFit::Contain)
                    .into_any_element(),
                None => div().text_xs().child("…").into_any_element(),
            };
            own = own.child(
                div()
                    .id(("custom", i))
                    .size(px(CELL))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().accent))
                    .tooltip({
                        let code = code.clone();
                        move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(code.clone())
                                .build(window, cx)
                        }
                    })
                    .child(face)
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(Picked(pick.clone())))),
            );
        }
        let muted = cx.theme().muted_foreground;
        let has_custom = !custom.is_empty();
        let mut quick = h_flex().gap_1();
        for (i, emoji) in QUICK.into_iter().enumerate() {
            quick = quick.child(Self::cell(("quick", i), emoji, cx));
        }
        let mut list = h_flex().flex_wrap().gap_0p5();
        for (i, emoji) in found.iter().enumerate() {
            list = list.child(Self::cell(("emoji", i), emoji, cx));
        }
        let empty = found.is_empty();
        v_flex()
            .w(px(PICKER_W))
            .max_w_full()
            .gap_2()
            .child(quick)
            .child(Input::new(&self.search).small())
            .child(
                div()
                    .id("emoji-list")
                    .h(px(LIST_H))
                    .overflow_y_scroll()
                    .when(has_custom, |d| {
                        d.child(
                            div()
                                .text_xs()
                                .text_color(muted)
                                .child(t!("ui_emoji_picker.server")),
                        )
                        .child(own)
                        .child(
                            div()
                                .mt_1()
                                .text_xs()
                                .text_color(muted)
                                .child(t!("ui_emoji_picker.standard")),
                        )
                    })
                    .child(list)
                    .when(empty && !has_custom, |d| {
                        d.child(
                            div()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child(t!("ui_emoji_picker.none_found")),
                        )
                    }),
            )
    }
}
