//! Der Chat rechts: oben die Gespraeche (Kanal, Server, private) mit
//! ungelesenen Nachrichten, darunter der Verlauf mit Tagen, der Linie
//! "Neu" und gruppierten Nachrichten, unten die Eingabe. Die Eintraege
//! entstehen ohne Zeichnen ([`entries`]); die Entity behaelt Eingabe und
//! Scrollstand und meldet, was der Nutzer will, als [`ChatEvent`].

use echo_core::text::day_label;
use echo_core::{ChatLine, ChatScope, SystemKind, starts_group};
use gpui_kit::assets::IconName;
use gpui_kit::component::avatar::Avatar;
use gpui_kit::component::badge::Badge;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, EventEmitter, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, ScrollHandle, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window, div, prelude::FluentBuilder as _, px,
};
use time::{Date, OffsetDateTime, UtcOffset};

use crate::chat::ChatModel;
use crate::client::Client;

const INPUT_BAR_H: f32 = 72.0;
/// Breite des kleinen Avatars; Text und Systemzeilen fluchten mit dem Namen.
const AVATAR_W: f32 = 24.0;
const AVATAR_GAP: f32 = 12.0;
const GROUP_GAP: f32 = 12.0;

/// Was der Nutzer im Chat will.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ChatEvent {
    Send(String),
    /// Ein anderes Gespraech oeffnen.
    Activate(usize),
}

/// Was im Verlauf steht.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Entry {
    Day(String),
    New,
    /// Eine Nachricht; `head` mit Kreis, Name und Zeit, wenn sie eine
    /// Gruppe beginnt.
    Message {
        line: ChatLine,
        head: bool,
    },
    System(ChatLine),
    Poke(ChatLine),
}

/// Die Eintraege des offenen Gespraechs.
#[must_use]
pub(crate) fn entries(chat: &ChatModel, offset: UtcOffset, today: Date) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut previous: Option<&ChatLine> = None;
    for (key, line) in chat.visible() {
        let day = local(line, offset).date();
        let mut divided = false;
        if previous.is_none_or(|p| local(p, offset).date() != day) {
            out.push(Entry::Day(day_label(day, today)));
            divided = true;
        }
        if chat.new_since() == Some(key) {
            out.push(Entry::New);
            divided = true;
        }
        out.push(if line.kind == Some(SystemKind::Poke) {
            Entry::Poke(line.clone())
        } else if line.archive.scope == ChatScope::System {
            Entry::System(line.clone())
        } else {
            Entry::Message {
                line: line.clone(),
                head: divided || starts_group(previous, line),
            }
        });
        previous = Some(line);
    }
    out
}

fn local(line: &ChatLine, offset: UtcOffset) -> OffsetDateTime {
    OffsetDateTime::from(line.time).to_offset(offset)
}

/// "14:05" in der Zeitzone des Nutzers.
#[must_use]
pub(crate) fn clock(line: &ChatLine, offset: UtcOffset) -> String {
    let t = local(line, offset);
    format!("{:02}:{:02}", t.hour(), t.minute())
}

/// Ein Reiter je Gespraech mit seinen ungelesenen Nachrichten.
struct ConversationTab {
    name: String,
    unread: u32,
}

/// Der Chat mit Eingabe und Scrollstand.
pub(crate) struct ChatPane {
    input: Entity<InputState>,
    scroll: ScrollHandle,
    tabs: Vec<ConversationTab>,
    active: usize,
    entries: Vec<Entry>,
    offset: UtcOffset,
    revision: Option<u64>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ChatEvent> for ChatPane {}

impl ChatPane {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Nachricht schreiben …"));
        let enter = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { shift: false, .. }) {
                this.send(window, cx);
            }
        });
        Self {
            input,
            scroll: ScrollHandle::new(),
            tabs: Vec::new(),
            active: 0,
            entries: Vec::new(),
            offset: UtcOffset::UTC,
            revision: None,
            _subscriptions: vec![enter],
        }
    }

    /// Uebernimmt den Stand des Chats, wenn er sich geaendert hat.
    pub(crate) fn sync(&mut self, client: &Client, cx: &mut Context<Self>) {
        let chat = client.chat();
        if self.revision == Some(chat.revision()) {
            return;
        }
        self.revision = Some(chat.revision());
        self.offset = client.offset();
        let today = OffsetDateTime::now_utc().to_offset(self.offset).date();
        self.entries = entries(chat, self.offset, today);
        self.tabs = chat
            .conversations()
            .iter()
            .map(|c| ConversationTab {
                name: c.name.clone(),
                unread: c.unread,
            })
            .collect();
        self.active = chat.active();
        self.scroll.scroll_to_bottom();
        cx.notify();
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().trim().to_owned();
        if text.is_empty() {
            return;
        }
        self.input.update(cx, |s, cx| s.set_value("", window, cx));
        cx.emit(ChatEvent::Send(text));
    }

    fn entry(&self, entry: &Entry, cx: &Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        match entry {
            Entry::Day(label) => divider(label, cx.theme().border, muted),
            Entry::New => divider("Neu", cx.theme().danger, cx.theme().danger),
            Entry::System(line) => h_flex()
                .gap_2()
                .pl(px(AVATAR_W + AVATAR_GAP))
                .text_xs()
                .text_color(muted)
                .child(Icon::new(system_icon(line.kind)).xsmall())
                .child(format!("{} · {}", line.text, clock(line, self.offset)))
                .into_any_element(),
            Entry::Poke(line) => h_flex()
                .gap_2()
                .p_2()
                .rounded_md()
                .bg(cx.theme().warning.opacity(0.15))
                .child(
                    Icon::new(IconName::Bell)
                        .small()
                        .text_color(cx.theme().warning),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(format!("{} {}", line.from, line.text)),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child(clock(line, self.offset)),
                )
                .into_any_element(),
            Entry::Message { line, head } => {
                let text = div().pl(px(AVATAR_W + AVATAR_GAP)).child(line.text.clone());
                if *head {
                    v_flex()
                        .mt(px(GROUP_GAP))
                        .child(
                            h_flex()
                                .gap(px(AVATAR_GAP))
                                .child(Avatar::new().name(line.from.clone()).small())
                                .child(div().font_semibold().child(line.from.clone()))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(muted)
                                        .child(clock(line, self.offset)),
                                ),
                        )
                        .child(text)
                        .into_any_element()
                } else {
                    text.into_any_element()
                }
            }
        }
    }
}

fn divider(label: &str, line: Hsla, text: Hsla) -> AnyElement {
    h_flex()
        .gap_2()
        .my_2()
        .child(div().flex_1().h(px(1.)).bg(line))
        .child(div().text_xs().text_color(text).child(label.to_owned()))
        .child(div().flex_1().h(px(1.)).bg(line))
        .into_any_element()
}

fn system_icon(kind: Option<SystemKind>) -> IconName {
    match kind {
        Some(SystemKind::Error) => IconName::CircleX,
        Some(SystemKind::Join) => IconName::CircleCheck,
        Some(SystemKind::Poke) => IconName::Bell,
        _ => IconName::Info,
    }
}

impl Render for ChatPane {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut tabs = TabBar::new("conversations")
            .underline()
            .selected_index(self.active)
            .on_click(cx.listener(|_, index: &usize, _, cx| cx.emit(ChatEvent::Activate(*index))));
        for tab in &self.tabs {
            tabs = tabs.child(
                Tab::new()
                    .label(tab.name.clone())
                    .when(tab.unread > 0, |t| {
                        t.suffix(Badge::new().count(tab.unread as usize))
                    }),
            );
        }
        let mut history = v_flex()
            .id("history")
            .flex_1()
            .min_h_0()
            .px_6()
            .py_2()
            .gap_1()
            .overflow_y_scroll()
            .track_scroll(&self.scroll);
        for entry in &self.entries {
            history = history.child(self.entry(entry, cx));
        }
        let has_text = !self.input.read(cx).value().trim().is_empty();
        v_flex()
            .flex_1()
            .min_h_0()
            .child(div().px_6().child(tabs))
            .child(history)
            .child(
                h_flex()
                    .h(px(INPUT_BAR_H))
                    .px_6()
                    .gap_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(div().flex_1().child(Input::new(&self.input)))
                    .child(
                        Button::new("send")
                            .primary()
                            .icon(IconName::SendHorizontal)
                            .tooltip("Senden")
                            .disabled(!has_text)
                            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx))),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use super::*;
    use crate::demo;

    #[test]
    fn entries_group_divide_and_mark_new_lines() {
        let mut chat = ChatModel::default();
        chat.set_current_channel(demo::snapshot().own_channel().unwrap().id);
        chat.load(demo::history());
        // Zwei Nachrichten hintereinander: die zweite gehoert zur Gruppe.
        let last = demo::history()
            .into_iter()
            .filter(|l| l.seq > 0)
            .max_by_key(|l| l.seq)
            .unwrap();
        chat.add(ChatLine {
            seq: last.seq + 1,
            text: "Noch was".into(),
            ..last
        });
        let today = OffsetDateTime::now_utc().date();
        let all = entries(&chat, UtcOffset::UTC, today);
        assert!(matches!(all[0], Entry::Day(_)), "{all:?}");
        let heads = all
            .iter()
            .filter(|e| matches!(e, Entry::Message { head: true, .. }))
            .count();
        let bodies = all
            .iter()
            .filter(|e| matches!(e, Entry::Message { head: false, .. }))
            .count();
        assert!(heads > 0 && bodies > 0, "{all:?}");

        chat.system(SystemKind::Info, "Hallo");
        let poke = ChatLine {
            from: "Jaina".into(),
            ..ChatLine::system(SystemKind::Poke, "stupst dich an")
        };
        chat.add(poke);
        let all = entries(&chat, UtcOffset::UTC, today);
        assert!(matches!(all[all.len() - 2], Entry::System(_)));
        assert!(matches!(all[all.len() - 1], Entry::Poke(_)));
    }

    #[test]
    fn the_clock_follows_the_offset() {
        let line = ChatLine {
            time: SystemTime::UNIX_EPOCH + Duration::from_mins(13 * 60 + 5),
            ..ChatLine::system(SystemKind::Info, "x")
        };
        assert_eq!(clock(&line, UtcOffset::UTC), "13:05");
        let plus_one = UtcOffset::from_hms(1, 0, 0).unwrap();
        assert_eq!(clock(&line, plus_one), "14:05");
    }

    #[test]
    fn system_lines_have_icons() {
        assert_eq!(system_icon(Some(SystemKind::Error)), IconName::CircleX);
        assert_eq!(system_icon(None), IconName::Info);
    }
}
