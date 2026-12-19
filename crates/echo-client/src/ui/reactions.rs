//! Einheitliche Reaktionsleiste und Emoji-Picker-Abgleich fuer Chat,
//! Timeline-Posts und Kommentare: dieselben Pills, derselbe `🙂`-Knopf und
//! derselbe Server-Emoji-Abgleich fuer alle Picker.

use std::borrow::Cow;
use std::path::PathBuf;
use std::rc::Rc;

use echo_core::{ChatImageState, Reaction};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex};
use gpui_kit::{
    AnyElement, App, ElementId, Entity, InteractiveElement as _, IntoElement, ObjectFit,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, Window, div, img, px,
};

use super::emoji_picker::EmojiPicker;
use super::layout;
use crate::client::Client;

pub(super) type ToggleFn = dyn Fn(String, bool, &mut Window, &mut App);
pub(super) type OpenFn = dyn Fn(bool, &mut Window, &mut App);

/// Eigene Emojis des Servers mit ihren geladenen Bildern, fuer Reaktions-Pills
/// und [`EmojiPicker`]. Fragt nach, solange ein Bild noch laedt.
#[derive(Default)]
pub(super) struct CustomEmojis {
    list: Vec<(String, Option<PathBuf>)>,
    revision: Option<u64>,
    pending: bool,
}

impl CustomEmojis {
    /// Ob sich beim Client etwas geaendert hat oder ein Bild noch laedt.
    #[must_use]
    pub(super) fn needs_sync(&self, client: &Client) -> bool {
        self.revision != Some(client.emoji_revision()) || self.pending
    }

    /// Liest den aktuellen Stand aus `client`, ohne `cx` zu mutieren (nuetzlich,
    /// wenn `client` aus einer fremden Entity gelesen wird).
    #[must_use]
    pub(super) fn read(client: &Client) -> (u64, bool, Vec<(String, Option<PathBuf>)>) {
        let revision = client.emoji_revision();
        let states: Vec<_> = client
            .emojis()
            .iter()
            .map(|e| (e.code(), client.emoji_image(&e.code())))
            .collect();
        let pending = states
            .iter()
            .any(|(_, s)| matches!(s, Some(ChatImageState::Loading)));
        let list = states
            .into_iter()
            .map(|(code, s)| match s {
                Some(ChatImageState::Ready(path)) => (code, Some(path)),
                _ => (code, None),
            })
            .collect();
        (revision, pending, list)
    }

    /// Gleicht `picker` mit dem Serverstand ab; `true`, wenn sich die Liste
    /// geaendert hat.
    pub(super) fn sync(
        &mut self,
        client: &Client,
        picker: &Entity<EmojiPicker>,
        cx: &mut App,
    ) -> bool {
        if !self.needs_sync(client) {
            return false;
        }
        let (revision, pending, list) = Self::read(client);
        self.apply(revision, pending, list, picker, cx)
    }

    /// Uebernimmt einen zuvor gelesenen Stand in Cache und [`EmojiPicker`].
    pub(super) fn apply(
        &mut self,
        revision: u64,
        pending: bool,
        list: Vec<(String, Option<PathBuf>)>,
        picker: &Entity<EmojiPicker>,
        cx: &mut App,
    ) -> bool {
        let changed = self.revision != Some(revision) || self.list != list;
        self.revision = Some(revision);
        self.pending = pending;
        if changed {
            self.list.clone_from(&list);
            picker.update(cx, |p, cx| p.set_custom(list, cx));
        }
        changed
    }

    /// Das geladene Bild eines eigenen Emojis (`:name:`), falls bereit.
    #[must_use]
    pub(super) fn image(&self, emoji: &str) -> Option<PathBuf> {
        self.list
            .iter()
            .find(|(code, _)| code == emoji)
            .and_then(|(_, path)| path.clone())
    }
}

/// Eigenschaften fuer den `🙂`-Knopf mit angehaengtem [`EmojiPicker`].
pub(super) struct PickerTrigger {
    pub(super) popover_id: ElementId,
    pub(super) button_id: ElementId,
    pub(super) open: bool,
    pub(super) tooltip: Cow<'static, str>,
    pub(super) picker: Entity<EmojiPicker>,
    pub(super) on_open_change: Rc<OpenFn>,
}

/// Der einheitliche `🙂`-Knopf mit Popover fuer Chat, Posts und Kommentare.
pub(super) fn trigger(spec: PickerTrigger) -> Popover {
    let PickerTrigger {
        popover_id,
        button_id,
        open,
        tooltip,
        picker,
        on_open_change,
    } = spec;
    Popover::new(popover_id)
        .open(open)
        .on_open_change(move |is_open, window, cx| on_open_change(*is_open, window, cx))
        .trigger(
            Button::new(button_id)
                .ghost()
                .small()
                .h(px(layout::REACTION_H))
                .rounded_full()
                .label("🙂")
                .tooltip(tooltip),
        )
        .content(move |_, _, _| picker.clone())
}

/// Einheitliche Reaktionszeile aus Pills + abschliessendem `🙂`-Knopf.
pub(super) fn bar(
    row_id: ElementId,
    img_prefix: &str,
    all: &[Reaction],
    custom_image: impl Fn(&str) -> Option<PathBuf>,
    on_toggle: &Rc<ToggleFn>,
    picker: PickerTrigger,
    cx: &App,
) -> AnyElement {
    let mut row = h_flex().id(row_id).gap_1().flex_wrap().items_center();
    for (i, reaction) in all.iter().enumerate() {
        let (emoji, mine) = (reaction.emoji.clone(), reaction.mine);
        let names = reaction.by.join(", ");
        let face = match custom_image(&reaction.emoji) {
            Some(path) => img(path)
                // Mit Id spielt GPUI animierte GIF-Emojis ab.
                .id(ElementId::Name(SharedString::from(format!(
                    "{img_prefix}-{i}"
                ))))
                .size(px(layout::REACTION_IMAGE))
                .object_fit(ObjectFit::Contain)
                .into_any_element(),
            None => div().child(reaction.emoji.clone()).into_any_element(),
        };
        let (border, fill) = if mine {
            (
                cx.theme().primary.opacity(layout::OWN_BORDER_TINT),
                cx.theme().primary.opacity(layout::OWN_TINT),
            )
        } else {
            (gpui_kit::transparent_black(), cx.theme().muted)
        };
        let toggle = Rc::clone(on_toggle);
        let pill = h_flex()
            .id(("reaction", i))
            .h(px(layout::REACTION_H))
            .px_2()
            .gap_1()
            .rounded_full()
            .border_1()
            .border_color(border)
            .bg(fill)
            .text_sm()
            .text_color(cx.theme().foreground)
            .cursor_pointer()
            .hover(|s| s.bg(cx.theme().accent))
            .tooltip(move |window, cx| Tooltip::new(names.clone()).build(window, cx))
            .child(face)
            .child(reaction.by.len().to_string())
            .on_click(move |_, window, cx| toggle(emoji.clone(), !mine, window, cx));
        row = row.child(pill);
    }
    row.child(trigger(picker)).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_emojis_look_up_ready_images_by_code() {
        let path = PathBuf::from("emoji.png");
        let emojis = CustomEmojis {
            list: vec![
                (":raid:".into(), Some(path.clone())),
                (":loading:".into(), None),
            ],
            revision: Some(1),
            pending: true,
        };
        assert_eq!(emojis.image(":raid:"), Some(path));
        assert_eq!(emojis.image(":loading:"), None);
        assert_eq!(emojis.image(":missing:"), None);
    }
}
