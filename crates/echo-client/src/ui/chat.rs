//! Der Chat rechts: oben die Gespraeche (Kanal und private) mit
//! ungelesenen Nachrichten, darunter der Verlauf mit Tagen, der Linie
//! "Neu", gruppierten Nachrichten, Links und Bildern, unten die Eingabe mit
//! dem Knopf fuer Bilder. Die Eintraege entstehen ohne Zeichnen
//! ([`entries`]); die Entity behaelt Eingabe und Scrollstand (am Ende
//! kleben, beim Nachladen oben die Stelle halten) und meldet, was der Nutzer
//! will, als [`ChatEvent`].

use rust_i18n::t;
use std::path::PathBuf;
use std::rc::Rc;

use echo_core::text::{day_label, find_links};
use echo_core::{ChatArchive, ChatImageState, ChatLine, ChatScope, SystemKind, starts_group};

use super::clip;
use super::image_cache;
use super::upload_progress;
use crate::upload_batch::{BatchProgress, UploadTarget};
use gpui_kit::assets::IconName;
use gpui_kit::component::badge::Badge;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{InputEvent, Paste, Textarea, TextareaState};
use gpui_kit::component::menu::ContextMenuExt as _;
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::popover::Popover;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _,
};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClipboardEntry, ClipboardItem, Context, Entity, EventEmitter,
    ExternalPaths, HighlightStyle, Hsla, ImageFormat, InteractiveElement as _, InteractiveText,
    IntoElement, ObjectFit, ParentElement as _, PathPromptOptions, Pixels, Render, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, StyledText, Subscription,
    UnderlineStyle, Window, div, point, prelude::FluentBuilder as _, px,
};
use time::{Date, OffsetDateTime, UtcOffset};

use super::emoji_picker::{EmojiPicker, Picked};
use super::image_grid;
use super::layout;
use super::palette;
use super::person_card::person_picture;
use super::reactions::{self, CustomEmojis, PickerTrigger};
use super::typography::Typography as _;
use super::user_avatar::{self, user_avatar};
use crate::chat::{ChatModel, ConversationKind};
use crate::chat_images::viewable_copy;
use crate::client::Client;

/// Ein- bis sechszeilige Chateingabe; waechst mit Umbruechen und langen Texten.
const INPUT_ROWS: (usize, usize) = (1, 6);

/// Breite des kleinen Avatars; Text und Systemzeilen fluchten mit dem Namen.
const AVATAR_W: f32 = 24.0;
const AVATAR_GAP: f32 = 12.0;
/// Laengere Namen kuerzt der Reiter.
const TAB_NAME_W: f32 = 180.0;
const GROUP_GAP: f32 = 12.0;
/// Groesser zeigt der Verlauf kein Bild; kleinere bleiben, wie sie sind.
const IMAGE_MAX_W: f32 = 360.0;
const IMAGE_MAX_H: f32 = 280.0;
/// Videos duerfen hoeher stehen: vom Telefon kommen sie meist hochkant.
const VIDEO_BOUNDS: (f32, f32) = (IMAGE_MAX_W, 360.0);
/// Gruppe einer Zeile im Verlauf, fuer den Knopf, der beim Darueberfahren
/// erscheint.
const LINE_GROUP: &str = "chat-line";
const TILE_H: f32 = 136.0;
/// So nah am Ende gilt der Verlauf noch als "unten".
const STICK_SLACK: f32 = 4.0;
/// Deckkraft von Hintergrund und Rahmen eines Anstups-Hinweises.
const POKE_BG_OPACITY: f32 = 0.14;
const POKE_BORDER_OPACITY: f32 = 0.35;

/// Was der Nutzer im Chat will.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ChatEvent {
    Send(String),
    /// Ein anderes Gespraech oeffnen.
    Activate(usize),
    /// Ein privates Gespraech schliessen.
    Close(usize),
    SendMedia(Vec<PathBuf>),
    /// Was gerade hochgeht, doch nicht senden.
    CancelUploads,
    /// Oben angekommen: die Seite davor holen.
    LoadOlder,
    /// Bilder gross ansehen, beginnend bei `index`.
    View {
        images: Vec<PathBuf>,
        index: usize,
    },
    /// Emoji unter einer Nachricht setzen (`on`) oder nehmen.
    React {
        archive: ChatArchive,
        seq: i64,
        emoji: String,
        on: bool,
    },
}

/// Was im Verlauf steht.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Entry {
    Day(String),
    New,
    /// Eine Nachricht; `head` mit Kreis, Name und Zeit, wenn sie eine
    /// Gruppe beginnt. Text, Bilder oder beides (echo-345).
    Message {
        line: ChatLine,
        head: bool,
        /// Wie es um jedes ihrer Bilder steht, in ihrer Reihenfolge.
        images: Vec<ChatImageState>,
    },
    /// Mehrere Bilder ohne Text als Raster: die Bilder einer Nachricht oder
    /// reine Bildnachrichten hintereinander vom selben Absender. Name und
    /// Zeit kommen vom ersten.
    Gallery {
        head: bool,
        items: Vec<(ChatLine, ChatImageState)>,
    },
    System(ChatLine),
    Poke(ChatLine),
}

/// Die Eintraege des offenen Gespraechs; `images` sagt, wie es um die
/// Bilder einer Zeile steht.
#[must_use]
pub(crate) fn entries(
    chat: &ChatModel,
    offset: UtcOffset,
    today: Date,
    images: impl Fn(&ChatLine) -> Vec<ChatImageState>,
) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut previous: Option<&ChatLine> = None;
    for (key, line) in chat.visible() {
        let day = local(line, offset).date();
        let mut divided = false;
        if previous.is_none_or(|p| local(p, offset).date() != day) {
            out.push(Entry::Day(crate::texts::day_label(day_label(day, today))));
            divided = true;
        }
        if chat.new_since() == Some(key) {
            out.push(Entry::New);
            divided = true;
        }
        let head = divided || starts_group(previous, line);
        if line.kind == Some(SystemKind::Poke) {
            out.push(Entry::Poke(line.clone()));
        } else if line.archive.scope == ChatScope::System {
            out.push(Entry::System(line.clone()));
        } else {
            let states = images(line);
            let pictures_only =
                line.text.is_empty() && line.videos.is_empty() && !states.is_empty();
            match out.last_mut() {
                Some(last) if pictures_only && !divided && joins_gallery(last, line) => {
                    add_to_gallery(last, line, states);
                }
                _ if pictures_only && states.len() > 1 => out.push(Entry::Gallery {
                    head,
                    items: states.into_iter().map(|s| (line.clone(), s)).collect(),
                }),
                _ => out.push(Entry::Message {
                    line: line.clone(),
                    head,
                    images: states,
                }),
            }
        }
        previous = Some(line);
    }
    out
}

/// Steht davor eine reine Bildnachricht oder eine Galerie desselben
/// Absenders?
fn joins_gallery(last: &Entry, line: &ChatLine) -> bool {
    let same = |other: &ChatLine| other.from == line.from && other.own == line.own;
    match last {
        Entry::Message {
            line: before,
            images,
            ..
        } => {
            before.text.is_empty() && before.videos.is_empty() && !images.is_empty() && same(before)
        }
        Entry::Gallery { items, .. } => items.first().is_some_and(|(first, _)| same(first)),
        _ => false,
    }
}

/// Haengt die Bilder einer Zeile an eine Galerie oder macht aus der
/// Bildnachricht davor eine.
fn add_to_gallery(last: &mut Entry, line: &ChatLine, states: Vec<ChatImageState>) {
    let added = states.into_iter().map(|s| (line.clone(), s));
    match last {
        Entry::Gallery { items, .. } => items.extend(added),
        Entry::Message {
            line: first,
            head,
            images,
        } => {
            let mut items: Vec<_> = images.drain(..).map(|s| (first.clone(), s)).collect();
            items.extend(added);
            *last = Entry::Gallery { head: *head, items };
        }
        _ => {}
    }
}

fn local(line: &ChatLine, offset: UtcOffset) -> OffsetDateTime {
    OffsetDateTime::from(line.time).to_offset(offset)
}

/// Wie gross ein Bild im Verlauf steht: hoechstens [`IMAGE_MAX_W`] mal
/// [`IMAGE_MAX_H`], Seitenverhaeltnis gehalten, nie vergroessert.
#[must_use]
pub(crate) fn fit_image(width: u32, height: u32) -> (f32, f32) {
    if width == 0 || height == 0 {
        return (IMAGE_MAX_W, IMAGE_MAX_H);
    }
    #[allow(clippy::cast_precision_loss)] // Bildseiten bis 16384 passen genau.
    let (w, h) = (width as f32, height as f32);
    let scale = (IMAGE_MAX_W / w).min(IMAGE_MAX_H / h).min(1.0);
    (w * scale, h * scale)
}

/// Die Endung, unter der ein eingefuegtes Bild gespeichert wird; `None` fuer
/// Formate, die der Chat nicht nimmt.
#[must_use]
pub(crate) fn pasted_extension(format: ImageFormat) -> Option<&'static str> {
    match format {
        ImageFormat::Png => Some("png"),
        ImageFormat::Jpeg => Some("jpg"),
        ImageFormat::Gif => Some("gif"),
        ImageFormat::Webp => Some("webp"),
        ImageFormat::Bmp => Some("bmp"),
        _ => None,
    }
}

/// "1 neue Nachricht", "3 neue Nachrichten".
#[must_use]
pub(crate) fn unseen_label(count: u32) -> String {
    if count == 1 {
        t!("ui_chat.unseen_one").into_owned()
    } else {
        t!("ui_chat.unseen_many", count = count).into_owned()
    }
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
    /// Der Fingerabdruck des Gegenuebers; der Kanal hat keinen.
    peer: Option<String>,
}

/// Der Chat mit Eingabe und Scrollstand.
pub(crate) struct ChatPane {
    input: Entity<TextareaState>,
    scroll: ScrollHandle,
    tabs: Vec<ConversationTab>,
    active: usize,
    entries: Vec<Entry>,
    offset: UtcOffset,
    revision: Option<u64>,
    /// Ein Bild laedt noch: der naechste Abgleich fragt wieder nach.
    images_pending: bool,
    /// Der Verlauf folgt neuen Nachrichten, bis der Nutzer hochscrollt.
    stuck: bool,
    /// Neue Nachrichten, seit der Nutzer hochgescrollt hat.
    unseen: u32,
    /// Abstand zum Ende, der nach dem Nachladen oben gehalten wird.
    keep_from_bottom: Option<Pixels>,
    has_older: bool,
    placeholder: String,
    /// Name des eigenen Kanals fuer seinen Reiter.
    channel: String,
    /// Wie weit die Bilder der letzten Nachrichten sind (echo-346).
    upload: Option<BatchProgress>,
    picker: Entity<EmojiPicker>,
    emojis: CustomEmojis,
    /// Fuer welche Nachricht der Picker offen ist.
    picking: Option<(ChatArchive, i64)>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ChatEvent> for ChatPane {}

impl ChatPane {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(INPUT_ROWS.0, INPUT_ROWS.1)
                .soft_wrap(true)
                .submit_on_enter(true)
                .placeholder(t!("ui_chat.write"))
        });
        let enter = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { shift: false, .. }) {
                this.send(window, cx);
            }
        });
        let picker = cx.new(|cx| EmojiPicker::new(window, cx));
        let on_pick = cx.subscribe(&picker, |this: &mut Self, _, Picked(emoji), cx| {
            if let Some((archive, seq)) = this.picking.take() {
                cx.emit(ChatEvent::React {
                    archive,
                    seq,
                    emoji: emoji.clone(),
                    on: true,
                });
            }
            cx.notify();
        });
        Self {
            input,
            scroll: ScrollHandle::new(),
            tabs: Vec::new(),
            active: 0,
            entries: Vec::new(),
            offset: UtcOffset::UTC,
            revision: None,
            images_pending: false,
            stuck: true,
            unseen: 0,
            keep_from_bottom: None,
            has_older: false,
            placeholder: String::new(),
            channel: String::new(),
            upload: None,
            picker,
            emojis: CustomEmojis::default(),
            picking: None,
            _subscriptions: vec![enter, on_pick],
        }
    }

    /// Die eigenen Emojis mit ihren Bildern, fuer Reaktionen und Picker;
    /// fragt nach, solange eins laedt.
    fn sync_emojis(&mut self, client: &Client, cx: &mut Context<Self>) {
        if self.emojis.sync(client, &self.picker, cx) {
            // Die Reaktionen zeigen die Bilder; der Verlauf zeichnet neu.
            self.revision = None;
        }
    }

    /// Das Bild eines eigenen Emojis, wenn es geladen ist.
    fn custom_image(&self, emoji: &str) -> Option<PathBuf> {
        self.emojis.image(emoji)
    }

    pub(crate) fn sync(&mut self, client: &Client, window: &mut Window, cx: &mut Context<Self>) {
        // Vor dem Vergleich der Revision: der Fortschritt aendert keine
        // Nachricht, die Anzeige soll trotzdem mitlaufen.
        let upload = client.upload_progress(UploadTarget::Chat);
        if upload != self.upload {
            self.upload = upload;
            cx.notify();
        }
        let channel = client.snapshot().own_channel().map_or_else(
            || t!("chat.channel").into_owned(),
            |c| c.display_name().to_owned(),
        );
        if channel != self.channel {
            self.channel = channel;
            self.revision = None;
        }
        let chat = client.chat();
        self.sync_emojis(client, cx);
        if self.revision == Some(chat.revision()) && !self.images_pending {
            return;
        }
        let switched = self.active != chat.active() || self.revision.is_none();
        self.revision = Some(chat.revision());
        self.offset = client.offset();
        let today = OffsetDateTime::now_utc().to_offset(self.offset).date();
        let entries = entries(chat, self.offset, today, |line| {
            line.images
                .iter()
                .map(|i| client.image_state(&line.archive, i))
                .collect()
        });
        self.images_pending = entries.iter().any(|e| match e {
            Entry::Message { images, .. } => {
                images.iter().any(|s| matches!(s, ChatImageState::Loading))
            }
            Entry::Gallery { items, .. } => items
                .iter()
                .any(|(_, s)| matches!(s, ChatImageState::Loading)),
            _ => false,
        });
        self.follow(&entries, switched);
        self.entries = entries;
        self.tabs = chat
            .conversations()
            .iter()
            .map(|c| ConversationTab {
                name: match c.kind {
                    ConversationKind::Channel => self.channel.clone(),
                    ConversationKind::Private(_) => c.name.clone(),
                },
                unread: c.unread,
                peer: match &c.kind {
                    ConversationKind::Channel => None,
                    ConversationKind::Private(peer) => Some(peer.clone()),
                },
            })
            .collect();
        self.active = chat.active();
        self.has_older = chat.has_older();
        let placeholder = client.chat_placeholder();
        if placeholder != self.placeholder {
            self.input.update(cx, |s, cx| {
                s.set_placeholder(placeholder.clone(), window, cx);
            });
            self.placeholder = placeholder;
        }
        cx.notify();
    }

    /// Haelt die Stelle im Verlauf: unten bleibt unten; kam oben Aelteres
    /// dazu, bleibt der Abstand zum Ende; neue Nachrichten beim
    /// Hochgescrollt-Sein zaehlen fuer den Hinweis.
    fn follow(&mut self, entries: &[Entry], switched: bool) {
        if switched {
            self.stuck = true;
            self.unseen = 0;
        }
        if self.stuck {
            self.scroll.scroll_to_bottom();
            return;
        }
        let last = |list: &[Entry]| list.iter().rev().find_map(message_key);
        if last(entries) == last(&self.entries) {
            let bottom = self.scroll.max_offset().y + self.scroll.offset().y;
            self.keep_from_bottom = Some(bottom);
        } else {
            let fresh = entries
                .iter()
                .rev()
                .take_while(|e| message_key(e) != last(&self.entries))
                .filter(|e| matches!(e, Entry::Message { line, .. } if !line.own))
                .count();
            self.unseen += u32::try_from(fresh).unwrap_or(u32::MAX);
        }
    }

    /// Nach dem Layout mit dem neuen Inhalt: den gemerkten Abstand zum Ende
    /// wieder herstellen.
    fn restore_position(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bottom) = self.keep_from_bottom.take() else {
            return;
        };
        let scroll = self.scroll.clone();
        let this = cx.entity().downgrade();
        window.on_next_frame(move |_, cx| {
            let max = scroll.max_offset().y;
            scroll.set_offset(point(px(0.), (bottom - max).min(px(0.))));
            let _ = this.update(cx, |_, cx| cx.notify());
        });
    }

    /// Nach jedem Scrollen: unten angekommen klebt der Verlauf wieder, oben
    /// angekommen kommt die Seite davor.
    fn scrolled(&mut self, cx: &mut Context<Self>) {
        let (offset, max) = (self.scroll.offset().y, self.scroll.max_offset().y);
        self.stuck = offset <= -max + px(STICK_SLACK);
        if self.stuck {
            self.unseen = 0;
        }
        if offset >= px(-STICK_SLACK) && self.has_older {
            cx.emit(ChatEvent::LoadOlder);
        }
        cx.notify();
    }

    fn jump_to_end(&mut self, cx: &mut Context<Self>) {
        self.stuck = true;
        self.unseen = 0;
        self.scroll.scroll_to_bottom();
        cx.notify();
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = normalize_message(&self.input.read(cx).value()) else {
            return;
        };
        self.input.update(cx, |s, cx| s.set_value("", window, cx));
        self.jump_to_end(cx);
        cx.emit(ChatEvent::Send(text));
    }

    fn pick_media(cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(t!("ui_chat.send_media").into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await {
                let _ = this.update(cx, |this, cx| this.send_media(paths, cx));
            }
        })
        .detach();
    }

    fn send_media(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        self.jump_to_end(cx);
        cx.emit(ChatEvent::SendMedia(paths));
    }

    /// Strg+V: ein Bild in der Zwischenablage geht in den Chat, Text in die
    /// Eingabe wie immer.
    fn paste(cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        let mut files = Vec::new();
        let mut pictures = Vec::new();
        for entry in item.entries() {
            match entry {
                ClipboardEntry::ExternalPaths(paths) => files.extend(paths.paths().iter().cloned()),
                ClipboardEntry::Image(image) => {
                    if let Some(ext) = pasted_extension(image.format) {
                        pictures.push((image.bytes.clone(), image.id, ext));
                    }
                }
                ClipboardEntry::String(_) => {}
            }
        }
        if files.is_empty() && pictures.is_empty() {
            return;
        }
        cx.stop_propagation();
        let write = cx.background_spawn(async move {
            for (bytes, id, ext) in pictures {
                let path = std::env::temp_dir().join(format!("echo-eingefuegt-{id}.{ext}"));
                if std::fs::write(&path, bytes).is_ok() {
                    files.push(path);
                }
            }
            files
        });
        cx.spawn(async move |this, cx| {
            let files = write.await;
            let _ = this.update(cx, |this, cx| this.send_media(files, cx));
        })
        .detach();
    }

    fn entry(&self, index: usize, entry: &Entry, cx: &Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        match entry {
            Entry::Day(label) => divider(label, cx.theme().border, muted),
            Entry::New => divider(&t!("ui_chat.new"), cx.theme().danger, cx.theme().danger),
            Entry::System(line) => h_flex()
                .gap_2()
                .pl(px(AVATAR_W + AVATAR_GAP))
                .meta(cx)
                .child(Icon::new(system_icon(line.kind)).xsmall())
                .child(format!("{} · {}", line.text, clock(line, self.offset)))
                .into_any_element(),
            Entry::Poke(line) => h_flex()
                .gap_2p5()
                .px_3()
                .py_2()
                .rounded_md()
                .border_1()
                .border_color(cx.theme().warning.opacity(POKE_BORDER_OPACITY))
                .bg(cx.theme().warning.opacity(POKE_BG_OPACITY))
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
                .child(div().meta(cx).child(clock(line, self.offset)))
                .into_any_element(),
            Entry::Message { line, head, images } => {
                let body = message_body(index, line, images, cx);
                let text = with_copy_menu(
                    div()
                        .id(("message", index))
                        .relative()
                        .group(LINE_GROUP)
                        .pl(px(AVATAR_W + AVATAR_GAP))
                        .child(self.with_react_on_hover(body, line, cx))
                        .children(self.reactions(line, cx)),
                    line.text.clone(),
                );
                self.with_head(index, line, *head, text, cx)
            }
            Entry::Gallery { head, items } => {
                // Reaktionen auf eine Galerie gehoeren ihrem ersten Bild.
                let first = items.first().map(|(l, _)| l);
                let body = div()
                    .id(("gallery-line", index))
                    .relative()
                    .group(LINE_GROUP)
                    .pl(px(AVATAR_W + AVATAR_GAP))
                    .child(match first {
                        Some(l) => self.with_react_on_hover(gallery(index, items, cx), l, cx),
                        None => gallery(index, items, cx),
                    })
                    .children(first.and_then(|l| self.reactions(l, cx)))
                    .into_any_element();
                match items.first() {
                    Some((first, _)) => self.with_head(index, first, *head, body, cx),
                    None => body,
                }
            }
        }
    }

    /// Die Emojis unter einer Nachricht; ein Klick setzt oder nimmt das
    /// eigene, der letzte Knopf oeffnet den Picker.
    fn reactions(&self, line: &ChatLine, cx: &Context<Self>) -> Option<AnyElement> {
        if line.reactions.is_empty() || line.seq <= 0 {
            return None;
        }
        let pane = cx.entity().downgrade();
        let (archive, seq) = (line.archive.clone(), line.seq);
        let on_toggle: Rc<reactions::ToggleFn> = Rc::new(move |emoji, on, _, cx| {
            let _ = pane.update(cx, |_, cx| {
                cx.emit(ChatEvent::React {
                    archive: archive.clone(),
                    seq,
                    emoji,
                    on,
                });
            });
        });
        let bar = reactions::bar(
            ("reactions", line.seq.unsigned_abs()).into(),
            &format!("chat-reaction-img-{}", line.seq),
            &line.reactions,
            |emoji| self.custom_image(emoji),
            &on_toggle,
            self.picker_trigger(line, "react-more", cx),
            cx,
        );
        Some(div().mt_1().child(bar).into_any_element())
    }

    /// Haengt den Knopf zum Reagieren direkt rechts neben die Blase (echo-304),
    /// sichtbar solange die Maus ueber der Nachricht ist (oder der Picker
    /// dafuer offen). Absolut an der Zeile sass er am Rand der Ansicht.
    fn with_react_on_hover(
        &self,
        body: AnyElement,
        line: &ChatLine,
        cx: &Context<Self>,
    ) -> AnyElement {
        // Mit Reaktionen sitzt der Knopf schon in deren Zeile.
        if line.seq <= 0 || !line.reactions.is_empty() {
            return body;
        }
        let open = self.is_picking(line);
        let button = div()
            .flex_none()
            .mt(px(layout::BUBBLE_GAP))
            .when(!open, |d| {
                d.invisible()
                    .group_hover(LINE_GROUP, gpui_kit::Styled::visible)
            })
            .child(self.react_button(line, "react", cx));
        h_flex()
            .items_start()
            .gap_1()
            .child(div().min_w_0().child(body))
            .child(button)
            .into_any_element()
    }

    /// Oeffnet den Picker fuer eine Nachricht.
    pub(crate) fn pick(
        &mut self,
        key: (ChatArchive, i64),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.picker.update(cx, |p, cx| p.reset(window, cx));
        self.picking = Some(key);
        cx.notify();
    }

    fn is_picking(&self, line: &ChatLine) -> bool {
        self.picking
            .as_ref()
            .is_some_and(|(a, s)| *a == line.archive && *s == line.seq)
    }

    fn picker_trigger(
        &self,
        line: &ChatLine,
        id: &'static str,
        cx: &Context<Self>,
    ) -> PickerTrigger {
        let key = (line.archive.clone(), line.seq);
        let pane = cx.entity().downgrade();
        let picker = self.picker.clone();
        PickerTrigger {
            popover_id: (id, line.seq.unsigned_abs()).into(),
            button_id: id.into(),
            open: self.is_picking(line),
            tooltip: t!("ui_chat.react"),
            picker: self.picker.clone(),
            on_open_change: Rc::new(move |open, window, cx| {
                let key = key.clone();
                let picker = picker.clone();
                // Die Ansicht kann schon weg sein; dann gibt es nichts zu tun.
                let _ = pane.update(cx, |this, cx| {
                    this.picking = open.then_some(key);
                    if open {
                        picker.update(cx, |p, cx| p.reset(window, cx));
                    }
                    cx.notify();
                });
            }),
        }
    }

    fn react_button(&self, line: &ChatLine, id: &'static str, cx: &Context<Self>) -> Popover {
        reactions::trigger(self.picker_trigger(line, id, cx))
    }

    /// Kreis, Name und Zeit ueber dem Inhalt, wenn er eine Gruppe beginnt.
    fn with_head(
        &self,
        index: usize,
        line: &ChatLine,
        head: bool,
        body: AnyElement,
        cx: &Context<Self>,
    ) -> AnyElement {
        if !head {
            return body;
        }
        let name_color = if line.own {
            cx.theme().primary
        } else {
            cx.theme().foreground
        };
        v_flex()
            .mt(px(GROUP_GAP))
            .child(
                h_flex()
                    .gap(px(AVATAR_GAP))
                    .child(person_picture(
                        format_args!("chat-{index}"),
                        (&line.author, &line.from),
                        user_avatar::SMALL,
                        cx,
                    ))
                    .child(
                        div()
                            .strong()
                            .text_color(name_color)
                            .child(line.from.clone()),
                    )
                    .child(div().meta(cx).child(clock(line, self.offset))),
            )
            .child(body)
            .into_any_element()
    }

    /// Kanal und Privatchats; der offene ist gefuellt.
    fn tabs(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut row = h_flex().gap_1();
        for (index, tab) in self.tabs.iter().enumerate() {
            row = row.child(self.tab(index, tab, cx));
        }
        div()
            .id("conversations")
            .flex_none()
            .py_1p5()
            .overflow_x_scroll()
            .child(row)
            .into_any_element()
    }

    fn tab(&self, index: usize, tab: &ConversationTab, cx: &mut Context<Self>) -> Button {
        let icon = match &tab.peer {
            Some(peer) => user_avatar(peer, &tab.name, user_avatar::XSMALL, cx).into_any_element(),
            None => Icon::new(IconName::Hash)
                .small()
                .text_color(cx.theme().muted_foreground)
                .into_any_element(),
        };
        let close = tab.peer.is_some().then(|| {
            Button::new(("close", index))
                .ghost()
                .xsmall()
                .icon(IconName::X)
                .tooltip(t!("ui_chat.close_conversation"))
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.stop_propagation();
                    cx.emit(ChatEvent::Close(index));
                }))
        });
        Button::new(("conversation", index))
            .ghost()
            .flex_none()
            .selected(index == self.active)
            .child(
                h_flex()
                    .gap_1p5()
                    .child(icon)
                    .child(
                        div()
                            .max_w(px(TAB_NAME_W))
                            .truncate()
                            .child(tab.name.clone()),
                    )
                    .when(tab.unread > 0, |row| {
                        row.child(Badge::new().count(tab.unread as usize))
                    })
                    .children(close),
            )
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(ChatEvent::Activate(index))))
    }

    fn history(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.restore_position(window, cx);
        // Passt alles auf den Schirm, kommt nie ein Scrollen: dann gleich
        // nachladen.
        if self.has_older && self.scroll.max_offset().y <= px(0.) && !self.entries.is_empty() {
            cx.defer_in(window, |_, _, cx| cx.emit(ChatEvent::LoadOlder));
        }
        let mut history = v_flex()
            .id("history")
            .size_full()
            .px(super::app_inset(narrow(window)))
            .py_3()
            .gap_1()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            // Erst nach dem Scrollen selbst steht der neue Versatz fest.
            .on_scroll(cx.listener(|_, _, window, cx| {
                cx.defer_in(window, |this, _, cx| this.scrolled(cx));
            }));
        for (index, entry) in self.entries.iter().enumerate() {
            history = history.child(self.entry(index, entry, cx));
        }
        div()
            .id("history-area")
            .relative()
            .flex_1()
            .min_h_0()
            .drag_over::<ExternalPaths>(|style, _, _, cx| {
                style.bg(cx.theme().primary.opacity(layout::DROP_AREA_TINT))
            })
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.send_media(paths.paths().to_vec(), cx);
            }))
            .child(history)
            .when(!self.stuck && self.unseen > 0, |area| {
                area.child(
                    div().absolute().bottom_3().right_6().child(
                        Button::new("jump")
                            .primary()
                            .small()
                            .icon(IconName::ArrowDown)
                            .label(unseen_label(self.unseen))
                            .on_click(cx.listener(|this, _, _, cx| this.jump_to_end(cx))),
                    ),
                )
            })
            .into_any_element()
    }
}

/// Woran eine Nachricht im Verlauf wiederzuerkennen ist.
fn message_key(entry: &Entry) -> Option<(std::time::SystemTime, i64)> {
    match entry {
        Entry::Message { line, .. } | Entry::System(line) | Entry::Poke(line) => {
            Some((line.time, line.seq))
        }
        Entry::Gallery { items, .. } => items.last().map(|(l, _)| (l.time, l.seq)),
        Entry::Day(_) | Entry::New => None,
    }
}

/// Die Sprechblase um eine Textnachricht; eigene Nachrichten sind staerker
/// abgesetzt als fremde.
fn bubble(own: bool, body: AnyElement, cx: &Context<ChatPane>) -> AnyElement {
    h_flex()
        .min_w_0()
        .child(
            div()
                .max_w(px(layout::BUBBLE_MAX_W))
                .min_w_0()
                .mt(px(layout::BUBBLE_GAP))
                .px(px(layout::BUBBLE_PAD_X))
                .py(px(layout::BUBBLE_PAD_Y))
                .rounded_lg()
                .bg(palette::bubble(own, cx))
                .child(body),
        )
        .into_any_element()
}

/// Der Text einer Nachricht; Links sind blau, unterstrichen und oeffnen
/// den Browser.
fn message_text(index: usize, text: &str, cx: &Context<ChatPane>) -> AnyElement {
    linked_text(("text", index).into(), text, cx)
}

/// Text, in dem Links blau, unterstrichen und klickbar sind. Normiert
/// Zeilenumbrueche, damit eingefuegte Windows-Texte sauber umbrechen.
pub(super) fn linked_text(id: gpui_kit::ElementId, text: &str, cx: &App) -> AnyElement {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let links = find_links(&normalized);
    if links.is_empty() {
        return div().child(normalized).into_any_element();
    }
    let style = HighlightStyle {
        color: Some(cx.theme().blue),
        underline: Some(UnderlineStyle {
            thickness: px(1.),
            ..UnderlineStyle::default()
        }),
        ..HighlightStyle::default()
    };
    let ranges: Vec<_> = links.iter().map(echo_core::text::LinkSpan::range).collect();
    let urls: Vec<String> = ranges
        .iter()
        .map(|r| normalized[r.clone()].to_owned())
        .collect();
    let styled =
        StyledText::new(normalized).with_highlights(ranges.iter().map(|r| (r.clone(), style)));
    InteractiveText::new(id, styled)
        .on_click(ranges, move |link, _, cx| cx.open_url(&urls[link]))
        .into_any_element()
}

/// Bereinigt eine Chateingabe vor dem Senden: vereinheitlicht Zeilenumbrueche
/// (`\r\n` / `\r` -> `\n`), entfernt Leerraum aussen und behaelt innere
/// Umbrueche bei.
fn normalize_message(raw: &str) -> Option<String> {
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let trimmed = normalized.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

/// Text als Sprechblase, darunter die Bilder: eins gross, mehrere als
/// Raster (echo-345); zuletzt die Videos (echo-386).
fn message_body(
    index: usize,
    line: &ChatLine,
    images: &[ChatImageState],
    cx: &Context<ChatPane>,
) -> AnyElement {
    let text =
        (!line.text.is_empty()).then(|| bubble(line.own, message_text(index, &line.text, cx), cx));
    let pictures = match images {
        [] => None,
        [one] => Some(picture(line, one, cx)),
        many => {
            let items: Vec<_> = many.iter().map(|s| (line.clone(), s.clone())).collect();
            Some(gallery(index, &items, cx))
        }
    };
    let videos = (!line.videos.is_empty()).then(|| {
        // Die Stelle haengt an der Nachricht, nicht am Index: der wandert,
        // wenn oben Aelteres dazukommt.
        let key = format!(
            "chat-{}{}-{}",
            line.archive.channel, line.archive.peer, line.seq
        );
        div()
            .mt_1()
            .w(px(IMAGE_MAX_W))
            .max_w_full()
            .child(clip::frames(&key, &line.videos, VIDEO_BOUNDS, cx))
            .into_any_element()
    });
    match (text, pictures, videos) {
        (Some(only), None, None) | (None, Some(only), None) | (None, None, Some(only)) => only,
        (text, pictures, videos) => v_flex()
            .items_start()
            .children(text)
            .children(pictures)
            .children(videos)
            .into_any_element(),
    }
}

/// Ein Bild im Verlauf: Platz nach den Massen des Absenders, damit nichts
/// springt; ein Klick oeffnet es in der Vollbild-Ansicht.
fn picture(line: &ChatLine, state: &ChatImageState, cx: &Context<ChatPane>) -> AnyElement {
    let (w, h) = line
        .images
        .first()
        .map_or((IMAGE_MAX_W, IMAGE_MAX_H), |i| fit_image(i.width, i.height));
    let frame = div()
        .relative()
        .w(px(w))
        .max_w_full()
        .aspect_ratio(w / h)
        .mt_1()
        .rounded_md()
        .overflow_hidden()
        .bg(cx.theme().muted);
    match state {
        ChatImageState::Ready(path) => {
            let open = path.clone();
            frame
                .id(("image", line.seq.unsigned_abs()))
                .cursor_pointer()
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(ChatEvent::View {
                        images: vec![open.clone()],
                        index: 0,
                    });
                }))
                .child(
                    image_cache::picture(path.clone(), cx)
                        .id(("chat-img", line.seq.unsigned_abs()))
                        .absolute()
                        .inset_0()
                        .size_full()
                        .object_fit(ObjectFit::Contain),
                )
                .into_any_element()
        }
        ChatImageState::Loading => frame
            .flex()
            .items_center()
            .justify_center()
            .bg(cx.theme().muted)
            .child(image_grid::state_icon(true, cx))
            .into_any_element(),
        ChatImageState::Failed(reason) => h_flex()
            .gap_2()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(Icon::new(IconName::ImageOff).small())
            .child(crate::texts::image_failure(reason))
            .into_any_element(),
    }
}

/// Bis zu vier Kacheln im zweispaltigen Raster; die vierte zeigt, wie viele
/// noch kommen. Ein Klick oeffnet die Galerie an diesem Bild.
fn gallery(
    index: usize,
    items: &[(ChatLine, ChatImageState)],
    cx: &Context<ChatPane>,
) -> AnyElement {
    let states: Vec<ChatImageState> = items.iter().map(|(_, s)| s.clone()).collect();
    let pane = cx.entity().downgrade();
    let on_open: Rc<image_grid::OpenImageFn> = Rc::new(move |images, at, _, cx| {
        let _ = pane.update(cx, |_, cx| {
            cx.emit(ChatEvent::View { images, index: at });
        });
    });
    div()
        .mt_1()
        .w(px(IMAGE_MAX_W))
        .max_w_full()
        .child(image_grid::render(
            &format!("chat-gallery-{index}"),
            &states,
            TILE_H,
            &on_open,
            cx,
        ))
        .into_any_element()
}

/// Oeffnet ein Chatbild im Bildbetrachter des Systems; die Kopie mit Endung
/// entsteht abseits der UI.
pub(crate) fn open_picture(cached: PathBuf, cx: &mut App) {
    let dir = std::env::temp_dir().join("echo-bilder");
    let copy = cx
        .background_executor()
        .spawn(async move { viewable_copy(&cached, &dir) });
    cx.spawn(async move |cx| {
        if let Ok(path) = copy.await {
            cx.update(|cx| cx.open_with_system(&path));
        }
    })
    .detach();
}

/// Rechtsklick auf eine Nachricht: der Text in die Zwischenablage. Der
/// Verlauf laesst sich nicht markieren.
fn with_copy_menu(line: gpui_kit::Stateful<gpui_kit::Div>, text: String) -> AnyElement {
    if text.is_empty() {
        return line.into_any_element();
    }
    line.context_menu(move |menu, _, _| {
        let text = text.clone();
        menu.item(
            PopupMenuItem::new(t!("ui_chat.copy_text"))
                .icon(IconName::Copy)
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                }),
        )
    })
    .into_any_element()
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
        Some(SystemKind::Join) => IconName::LogIn,
        Some(SystemKind::Leave) => IconName::LogOut,
        Some(SystemKind::Away) => IconName::Moon,
        Some(SystemKind::Poke) => IconName::Bell,
        Some(SystemKind::Info) | None => IconName::Info,
    }
}

impl Render for ChatPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let has_text = !self.input.read(cx).value().trim().is_empty();
        // Ein einziger Tab ist immer der Kanal und sagt nichts (echo-322);
        // die Leiste erscheint erst mit dem ersten privaten Gespraech.
        let tabs = (self.tabs.len() > 1).then(|| self.tabs(cx));
        let history = self.history(window, cx);
        let inset = super::app_inset(narrow(window));
        v_flex()
            .flex_1()
            .min_h_0()
            .children(tabs.map(|tabs| div().px(inset).child(tabs)))
            .child(history)
            .children(self.upload.map(|progress| {
                div()
                    .flex_none()
                    .px(inset)
                    .pt_2()
                    .child(upload_progress::render(
                        "chat-upload",
                        progress,
                        cx.listener(|_, _, _, cx| cx.emit(ChatEvent::CancelUploads)),
                        cx,
                    ))
            }))
            // Schwebt wie die Command-Bar unter dem Baum und liegt mit ihr
            // auf einer Linie (echo-348).
            .child(
                layout::floating_bar_slot().child(
                    layout::floating_bar(palette::input_bar(cx), cx)
                        .items_end()
                        .py_1p5()
                        .child(
                            Button::new("image")
                                .ghost()
                                .mb_0p5()
                                .icon(IconName::ImagePlus)
                                .tooltip(t!("ui_chat.send_media"))
                                .on_click(cx.listener(|_, _, _, cx| Self::pick_media(cx))),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .capture_action(cx.listener(|_, _: &Paste, _, cx| Self::paste(cx)))
                                .child(Textarea::new(&self.input).appearance(false)),
                        )
                        .child(
                            Button::new("send")
                                .primary()
                                .mb_0p5()
                                .icon(IconName::SendHorizontal)
                                .tooltip(t!("ui_chat.send"))
                                .disabled(!has_text)
                                .on_click(cx.listener(|this, _, window, cx| this.send(window, cx))),
                        ),
                ),
            )
    }
}

/// Ob das Fenster so schmal ist, dass die Apps den kleinen Rand bekommen.
fn narrow(window: &Window) -> bool {
    crate::dock::is_narrow(f32::from(window.viewport_size().width))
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
        let all = entries(&chat, UtcOffset::UTC, today, |_| Vec::new());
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
        let all = entries(&chat, UtcOffset::UTC, today, |_| Vec::new());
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
        assert_eq!(system_icon(Some(SystemKind::Join)), IconName::LogIn);
        assert_eq!(system_icon(None), IconName::Info);
    }

    #[test]
    fn images_shrink_into_the_box_and_never_grow() {
        assert_eq!(fit_image(100, 50), (100.0, 50.0));
        assert_eq!(fit_image(720, 280), (360.0, 140.0));
        assert_eq!(fit_image(280, 560), (140.0, 280.0));
        assert_eq!(fit_image(0, 0), (IMAGE_MAX_W, IMAGE_MAX_H));
    }

    #[test]
    fn pasted_pictures_keep_their_format() {
        assert_eq!(pasted_extension(ImageFormat::Png), Some("png"));
        assert_eq!(pasted_extension(ImageFormat::Jpeg), Some("jpg"));
        assert_eq!(pasted_extension(ImageFormat::Svg), None);
    }

    #[test]
    fn normalize_message_keeps_inner_newlines_and_normalizes_crlf() {
        assert_eq!(normalize_message("   \r\n\t "), None);
        assert_eq!(
            normalize_message("  Zeile 1\r\n\r\nZeile 2\rZeile 3  \n"),
            Some("Zeile 1\n\nZeile 2\nZeile 3".into())
        );
    }

    #[test]
    fn the_jump_pill_counts() {
        crate::locale::german_for_tests();
        assert_eq!(unseen_label(1), "1 neue Nachricht");
        assert_eq!(unseen_label(4), "4 neue Nachrichten");
    }
}
