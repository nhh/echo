//! Was Timeline und Thread (echo-285) gemeinsam zeigen: Kopf eines Posts
//! oder Kommentars, Bilder, Reaktionen. Kennt die Ansicht nicht, die es
//! zeigt; Klicks gehen an Rueckrufe des Aufrufers.

use rust_i18n::t;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::SystemTime;

use echo_core::timeline::{Comment, Post};
use echo_core::{ChatArchive, ChatImage, ChatImageState, Reaction};
use gpui_kit::assets::IconName;
use gpui_kit::component::avatar::Avatar;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, ElementId, Entity, InteractiveElement as _, IntoElement, ObjectFit,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, Window, div, img, prelude::FluentBuilder as _, px,
};
use time::{OffsetDateTime, UtcOffset};

use super::chat::linked_text;
use super::emoji_picker::EmojiPicker;
use crate::client::Client;

/// Breite der Spalte, in der Posts stehen; breiter liest sich schlecht.
pub(super) const COLUMN_W: f32 = 640.0;
const TILE_H: f32 = 180.0;
const SINGLE_MAX_H: f32 = 360.0;
const TILE_GAP: f32 = 4.0;
const REACTION_H: f32 = 26.0;
const REACTION_IMAGE: f32 = 18.0;
/// Kacheln einer Bildergruppe; die letzte zeigt "+n".
const TILES: usize = 4;
/// Abstand zwischen Kreis und Name/Zeit im Kopf.
const HEAD_GAP: f32 = 10.0;
/// Abstand zwischen Name und Zeit; beide stehen auf einer Grundlinie.
const NAME_GAP: f32 = 6.0;
/// Seitlicher Innenabstand des Kanal-Schilds am Post.
const TAG_PAD_X: f32 = 6.0;
/// Innenabstand eines Kommentars.
const COMMENT_PAD_X: f32 = 12.0;
const COMMENT_PAD_Y: f32 = 8.0;
/// Abstand zwischen Name und Text eines Kommentars und zwischen Blase und Zeile darunter.
const COMMENT_GAP: f32 = 2.0;
/// Abstand zwischen Kreis und Blase eines Kommentars.
const COMMENT_AVATAR_GAP: f32 = 8.0;
/// Bilder im Kommentar bleiben kleiner als im Post (echo-293).
const COMMENT_IMAGES_W: f32 = 320.0;
/// Abstand zwischen Kopf, Text, Bildern und Reaktionen eines Posts.
const POST_GAP: f32 = 10.0;

/// Wer auf welche Reaktion klickt: Post und Kommentar (0 fuer den Post).
pub(super) type Target = (i64, i64);

type ReactFn = dyn Fn(Target, String, bool, &mut Window, &mut App);
type PickFn = dyn Fn(Target, bool, &mut Window, &mut App);
type ViewFn = dyn Fn(Vec<PathBuf>, usize, &mut Window, &mut App);
type ActFn = dyn Fn(&mut Window, &mut App);
type IdFn = dyn Fn(i64, &mut Window, &mut App);

/// Die Rueckrufe einer Ansicht, die Posts zeigt.
#[derive(Clone)]
pub(super) struct PostActions {
    /// Emoji setzen (`true`) oder nehmen.
    pub(super) react: Rc<ReactFn>,
    /// Picker fuer dieses Ziel auf oder zu.
    pub(super) pick: Rc<PickFn>,
    /// Bilder gross, ab diesem.
    pub(super) view: Rc<ViewFn>,
    pub(super) delete_post: Rc<IdFn>,
    pub(super) delete_comment: Rc<IdFn>,
}

/// Was zum Zeichnen gebraucht wird, ausser dem Post selbst.
pub(super) struct Look<'a> {
    pub(super) client: &'a Client,
    pub(super) picker: &'a Entity<EmojiPicker>,
    /// Fuer welches Ziel der Picker offen ist.
    pub(super) picking: Option<Target>,
    pub(super) offset: UtcOffset,
    pub(super) may_moderate: bool,
}

impl Look<'_> {
    fn image(&self, image: &echo_core::ChatImage) -> ChatImageState {
        self.client.image_state(&ChatArchive::server(), image)
    }

    fn custom(&self, emoji: &str) -> Option<PathBuf> {
        match self.client.emoji_image(emoji)? {
            ChatImageState::Ready(path) => Some(path),
            _ => None,
        }
    }

    fn when(&self, time: SystemTime) -> String {
        let ms = time
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
        crate::files::uploaded_label(ms, self.offset, OffsetDateTime::now_utc())
    }
}

/// Eigener Innenabstand des kleinen Ghost-Knopfs neben dem Symbol.
const DELETE_PAD: f32 = 6.0;

/// Der Kanal eines Posts als kleines Schild hinter der Zeit (echo-295).
fn channel_tag(name: &str, cx: &App) -> AnyElement {
    div()
        .flex_none()
        .px(px(TAG_PAD_X))
        .rounded_sm()
        .text_xs()
        .bg(cx.theme().muted)
        .text_color(cx.theme().muted_foreground)
        .child(format!("# {name}"))
        .into_any_element()
}

/// Kreis, Name, Zeit und Loeschen, wenn man darf.
fn head(
    id: ElementId,
    author: &str,
    (when, tag): (String, &str),
    deletable: bool,
    on_delete: Rc<ActFn>,
    cx: &App,
) -> AnyElement {
    h_flex()
        .items_center()
        .gap(px(HEAD_GAP))
        .child(Avatar::new().name(author.to_owned()).small())
        .child(
            h_flex()
                .items_baseline()
                .gap(px(NAME_GAP))
                .min_w_0()
                .child(div().font_semibold().truncate().child(author.to_owned()))
                .child(
                    div()
                        .flex_none()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(when),
                )
                .when(!tag.is_empty(), |row| row.child(channel_tag(tag, cx))),
        )
        .child(div().flex_1())
        .when(deletable, |row| {
            row.child(
                // Der Ghost-Knopf hat eigenen Innenabstand; der negative Rand
                // setzt das Symbol buendig mit dem Avatar auf der anderen Seite.
                div().mr(px(-DELETE_PAD)).child(
                    Button::new(id)
                        .ghost()
                        .xsmall()
                        .icon(IconName::Trash)
                        .tooltip(t!("ui_posts.delete"))
                        .on_click(move |_, window, cx| on_delete(window, cx)),
                ),
            )
        })
        .into_any_element()
}

/// Kopf, Text, Bilder und Reaktionen eines Posts; die Kommentare setzt
/// der Aufrufer darunter.
pub(super) fn post_body(
    post: &Post,
    look: &Look<'_>,
    actions: &PostActions,
    cx: &App,
) -> AnyElement {
    let id = post.id;
    let delete = Rc::clone(&actions.delete_post);
    v_flex()
        .gap(px(POST_GAP))
        .child(head(
            ElementId::Name(SharedString::from(format!("post-delete-{id}"))),
            &post.author,
            (look.when(post.time), &post.channel_name),
            post.own || look.may_moderate,
            Rc::new(move |window, cx| delete(id, window, cx)),
            cx,
        ))
        .when(!post.text.is_empty(), |col| {
            col.child(linked_text(
                ElementId::Name(SharedString::from(format!("post-text-{id}"))),
                &post.text,
                cx,
            ))
        })
        .when(!post.images.is_empty(), |col| {
            col.child(images(
                &format!("post-{id}"),
                &post.images,
                look,
                actions,
                cx,
            ))
        })
        .child(reactions((id, 0), &post.reactions, look, actions, cx))
        .into_any_element()
}

/// Ein Kommentar wie in sozialen Netzen (echo-296): Kreis links, Name und
/// Text in einer Blase, die nur so breit ist wie ihr Inhalt; Zeit,
/// Loeschen und Reaktionen klein darunter.
pub(super) fn comment(
    post: i64,
    comment: &Comment,
    look: &Look<'_>,
    actions: &PostActions,
    cx: &App,
) -> AnyElement {
    let id = comment.id;
    let delete = Rc::clone(&actions.delete_comment);
    let bubble = v_flex()
        .max_w_full()
        .min_w_0()
        .gap(px(COMMENT_GAP))
        .px(px(COMMENT_PAD_X))
        .py(px(COMMENT_PAD_Y))
        .rounded_2xl()
        .bg(cx.theme().muted)
        .child(
            div()
                .text_sm()
                .font_semibold()
                .truncate()
                .child(comment.author.clone()),
        )
        .when(!comment.text.is_empty(), |col| {
            col.child(linked_text(
                ElementId::Name(SharedString::from(format!("comment-text-{id}"))),
                &comment.text,
                cx,
            ))
        });
    let meta = h_flex()
        .items_center()
        .gap(px(NAME_GAP))
        .pl(px(COMMENT_PAD_X))
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(look.when(comment.time))
        .when(comment.own || look.may_moderate, |row| {
            row.child(
                Button::new(ElementId::Name(SharedString::from(format!(
                    "comment-delete-{id}"
                ))))
                .ghost()
                .xsmall()
                .label(t!("ui_posts.delete"))
                .on_click(move |_, window, cx| delete(id, window, cx)),
            )
        })
        // Immer da, damit auch ein Kommentar ohne Reaktion den Picker
        // oeffnen kann (echo-294); in der Zeile mit Zeit und "Loeschen".
        .child(reactions((post, id), &comment.reactions, look, actions, cx));
    h_flex()
        .items_start()
        .gap(px(COMMENT_AVATAR_GAP))
        .child(Avatar::new().name(comment.author.clone()).small())
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .items_start()
                .gap(px(COMMENT_GAP))
                .child(bubble)
                .when(!comment.images.is_empty(), |col| {
                    col.child(div().w_full().max_w(px(COMMENT_IMAGES_W)).child(images(
                        &format!("comment-{id}"),
                        &comment.images,
                        look,
                        actions,
                        cx,
                    )))
                })
                .child(meta),
        )
        .into_any_element()
}

/// Ein Bild gross, mehrere als Kacheln; ein Klick zeigt sie gross.
/// Die Bilder eines Posts oder Kommentars; `key` macht die Element-Ids
/// eindeutig (`post-3`, `comment-7`).
fn images(
    key: &str,
    pictures: &[ChatImage],
    look: &Look<'_>,
    actions: &PostActions,
    cx: &App,
) -> AnyElement {
    let states: Vec<_> = pictures.iter().map(|i| look.image(i)).collect();
    let ready: Vec<PathBuf> = states
        .iter()
        .filter_map(|s| match s {
            ChatImageState::Ready(p) => Some(p.clone()),
            _ => None,
        })
        .collect();
    let single = states.len() == 1;
    let shown = states.len().min(TILES);
    let more = states.len().saturating_sub(TILES);
    let mut grid = h_flex()
        .id(ElementId::Name(SharedString::from(format!("{key}-images"))))
        .w_full()
        .flex_wrap()
        .gap(px(TILE_GAP));
    for (i, state) in states.iter().take(shown).enumerate() {
        if single
            && let ChatImageState::Ready(path) = state
            && is_gif(path)
        {
            grid = grid.child(native_gif((key, pictures), i, path, &ready, actions));
            continue;
        }
        let tile = div()
            .id(ElementId::Name(SharedString::from(format!(
                "{key}-tile-{i}"
            ))))
            .relative()
            .h(px(if single { SINGLE_MAX_H } else { TILE_H }))
            .when(single, gpui_kit::Styled::w_full)
            .when(!single, |t| t.w(gpui_kit::relative(0.49)))
            .rounded_md()
            .overflow_hidden()
            .bg(cx.theme().muted)
            .flex()
            .items_center()
            .justify_center();
        let tile = match state {
            ChatImageState::Ready(path) => {
                let at = ready.iter().position(|p| p == path).unwrap_or(0);
                let (all, view) = (ready.clone(), Rc::clone(&actions.view));
                tile.cursor_pointer()
                    .on_click(move |_, window, cx| view(all.clone(), at, window, cx))
                    .child(
                        img(path.clone())
                            // Mit Id spielt GPUI ein GIF ab, ohne nur das erste Bild.
                            .id(ElementId::Name(SharedString::from(format!(
                                "{key}-img-{i}"
                            ))))
                            .size_full()
                            .object_fit(if single {
                                ObjectFit::Contain
                            } else {
                                ObjectFit::Cover
                            }),
                    )
            }
            ChatImageState::Loading => tile
                .child(Icon::new(IconName::LoaderCircle).text_color(cx.theme().muted_foreground)),
            ChatImageState::Failed(_) => {
                tile.child(Icon::new(IconName::ImageOff).text_color(cx.theme().muted_foreground))
            }
        };
        let last = i + 1 == shown;
        grid = grid.child(tile.when(last && more > 0, |t| {
            t.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(gpui_kit::black().opacity(0.55))
                    .text_color(gpui_kit::white())
                    .text_xl()
                    .font_semibold()
                    .child(format!("+{more}")),
            )
        }));
    }
    grid.into_any_element()
}

/// Ein GIF laeuft in seiner echten Groesse (echo-292): hoechstens auf die
/// Kartenbreite verkleinert, nie vergroessert. Ohne Element-Id spielt GPUI
/// nur das erste Bild ab.
fn native_gif(
    (key, pictures): (&str, &[ChatImage]),
    i: usize,
    path: &PathBuf,
    ready: &[PathBuf],
    actions: &PostActions,
) -> AnyElement {
    let at = ready.iter().position(|p| p == path).unwrap_or(0);
    let (all, view) = (ready.to_vec(), Rc::clone(&actions.view));
    let mut gif = img(path.clone())
        .id(ElementId::Name(SharedString::from(format!(
            "{key}-gif-{i}"
        ))))
        .max_w_full()
        .object_fit(ObjectFit::Contain)
        .cursor_pointer()
        .on_click(move |_, window, cx| view(all.clone(), at, window, cx));
    // Groessen ueber u16 gibt es bei GIFs nicht; dann bleibt die Groesse,
    // die GPUI aus der Datei liest.
    let size = pictures.get(i).and_then(|m| {
        Some((
            f32::from(u16::try_from(m.width).ok()?),
            f32::from(u16::try_from(m.height).ok()?),
        ))
    });
    if let Some((w, h)) = size.filter(|(w, h)| *w > 0.0 && *h > 0.0) {
        gif = gif.w(px(w)).max_w_full().aspect_ratio(w / h);
    }
    gif.into_any_element()
}

/// Ob die Datei ein GIF ist; der Cache speichert Bilder ohne Endung, also
/// entscheidet die Signatur. Das Ergebnis wird je Pfad gemerkt: ein GIF
/// rendert jedes Animationsbild neu, und die UI liest nicht jedes Mal von
/// der Platte (CLAUDE.md §4).
fn is_gif(path: &std::path::Path) -> bool {
    thread_local! {
        static KNOWN: std::cell::RefCell<std::collections::HashMap<PathBuf, bool>> =
            std::cell::RefCell::default();
    }
    KNOWN.with_borrow_mut(|known| {
        *known
            .entry(path.to_path_buf())
            .or_insert_with(|| sniff_gif(path))
    })
}

fn sniff_gif(path: &std::path::Path) -> bool {
    use echo_protocol::ImageFormat;
    use std::io::Read as _;
    let mut head = [0u8; ImageFormat::HEADER_BYTES];
    std::fs::File::open(path)
        .and_then(|mut f| f.read(&mut head))
        .is_ok_and(|n| ImageFormat::sniff(&head[..n]) == Some(ImageFormat::Gif))
}

/// Die Reaktionen und der Knopf, der den Picker oeffnet.
fn reactions(
    target: Target,
    all: &[Reaction],
    look: &Look<'_>,
    actions: &PostActions,
    cx: &App,
) -> AnyElement {
    let (post, comment) = target;
    let mut row = h_flex()
        .id(ElementId::Name(SharedString::from(format!(
            "reactions-{post}-{comment}"
        ))))
        .gap_1()
        .flex_wrap();
    for (i, reaction) in all.iter().enumerate() {
        let (emoji, mine) = (reaction.emoji.clone(), reaction.mine);
        let names = reaction.by.join(", ");
        let face = match look.custom(&reaction.emoji) {
            Some(path) => img(path)
                .size(px(REACTION_IMAGE))
                .object_fit(ObjectFit::Contain)
                .into_any_element(),
            None => div().child(reaction.emoji.clone()).into_any_element(),
        };
        let (border, fill) = if mine {
            (cx.theme().primary, cx.theme().primary.opacity(0.12))
        } else {
            (cx.theme().border, cx.theme().background)
        };
        let react = Rc::clone(&actions.react);
        row = row.child(
            h_flex()
                .id(("reaction", i))
                .h(px(REACTION_H))
                .px_2()
                .gap_1()
                .rounded_full()
                .border_1()
                .border_color(border)
                .bg(fill)
                .text_sm()
                .cursor_pointer()
                .tooltip(move |window, cx| Tooltip::new(names.clone()).build(window, cx))
                .child(face)
                .child(reaction.by.len().to_string())
                .on_click(move |_, window, cx| react(target, emoji.clone(), !mine, window, cx)),
        );
    }
    let pick = Rc::clone(&actions.pick);
    let picker = look.picker.clone();
    let popover = Popover::new(ElementId::Name(SharedString::from(format!(
        "react-{post}-{comment}"
    ))))
    .open(look.picking == Some(target))
    .on_open_change(move |open, window, cx| pick(target, *open, window, cx))
    .trigger(
        Button::new(ElementId::Name(SharedString::from(format!(
            "react-button-{post}-{comment}"
        ))))
        .ghost()
        .small()
        .label("🙂")
        .tooltip(t!("ui_posts.react")),
    )
    .content(move |_, _, _| picker.clone());
    row.child(popover).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::is_gif;

    #[test]
    fn is_gif_reads_the_signature_not_the_name() {
        let dir = tempfile::tempdir().unwrap();
        let gif = dir.path().join("91f0");
        let png = dir.path().join("d3e0");
        std::fs::write(&gif, b"GIF89a....").unwrap();
        std::fs::write(&png, b"\x89PNG\r\n\x1a\n").unwrap();
        assert!(is_gif(&gif));
        assert!(!is_gif(&png));
        assert!(!is_gif(&dir.path().join("fehlt")));
    }
}
