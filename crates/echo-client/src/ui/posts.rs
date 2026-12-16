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
use super::layout;
use super::typography::Typography as _;
use super::user_avatar::{self, user_avatar};
use crate::client::Client;

/// Breite der Spalte, in der Posts stehen; breiter liest sich schlecht.
pub(super) const COLUMN_W: f32 = 640.0;
/// Nutzbare Breite innerhalb einer Post-Karte fuer Einzelbilder.
const POST_IMAGES_W: f32 = 608.0;
const TILE_H: f32 = 180.0;
const SINGLE_MAX_H: f32 = 360.0;
const COMMENT_SINGLE_MAX_H: f32 = 220.0;
const COMMENT_TILE_H: f32 = 128.0;
const TILE_GAP: f32 = 4.0;
/// Kacheln einer Bildergruppe; die letzte zeigt "+n".
const TILES: usize = 4;
/// Abstand zwischen Kreis und Name/Zeit im Kopf.
const HEAD_GAP: f32 = 10.0;
/// Abstand zwischen Name und Zeit; beide stehen auf einer Grundlinie.
const NAME_GAP: f32 = 6.0;
/// Innenabstand des Kanal-Schilds am Post.
const TAG_PAD_X: f32 = 6.0;
const TAG_PAD_Y: f32 = 2.0;
/// Abstand zwischen Name und Text in der Kommentar-Blase.
const COMMENT_INNER_GAP: f32 = 2.0;
/// Abstand zwischen Blase, Bildern und Meta-Zeile eines Kommentars.
const COMMENT_STACK_GAP: f32 = 6.0;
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
const DELETE_PAD: f32 = 4.0;

/// Der Kanal eines Posts als kleines Schild unter dem Namen (echo-295).
fn channel_tag(name: &str, cx: &App) -> AnyElement {
    div()
        .flex_none()
        .px(px(TAG_PAD_X))
        .py(px(TAG_PAD_Y))
        .rounded_sm()
        .border_1()
        .border_color(cx.theme().border)
        .text_xs()
        .bg(cx.theme().muted)
        .text_color(cx.theme().muted_foreground)
        .child(format!("# {name}"))
        .into_any_element()
}

/// Kreis, Name mit Zeit, Kanal-Tag darunter und Loeschen, wenn man darf.
fn head(
    id: ElementId,
    author: &str,
    (when, tag): (String, &str),
    deletable: bool,
    on_delete: Rc<ActFn>,
    cx: &App,
) -> AnyElement {
    let title = v_flex()
        .flex_1()
        .min_w_0()
        .gap_1()
        .child(
            h_flex()
                .items_baseline()
                .gap(px(NAME_GAP))
                .min_w_0()
                .child(div().strong().truncate().child(author.to_owned()))
                .child(div().flex_none().meta(cx).child(when)),
        )
        .when(!tag.is_empty(), |col| {
            col.child(h_flex().child(channel_tag(tag, cx)))
        });
    h_flex()
        .items_center()
        .gap(px(HEAD_GAP))
        .child(user_avatar(author, user_avatar::SMALL, cx))
        .child(title)
        .when(deletable, |row| {
            row.child(
                // Der Ghost-Knopf hat eigenen Innenabstand; der negative Rand
                // setzt das Symbol buendig mit dem Avatar auf der anderen Seite.
                div().mr(px(-DELETE_PAD)).child(
                    Button::new(id)
                        .ghost()
                        .small()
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
                POST_IMAGE_BOUNDS,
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
        .gap(px(COMMENT_INNER_GAP))
        .px(px(layout::BUBBLE_PAD_X))
        .py(px(layout::BUBBLE_PAD_Y))
        .rounded_lg()
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().muted)
        .child(
            div()
                .text_sm()
                .strong()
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
        .meta(cx)
        .child(look.when(comment.time))
        .when(comment.own || look.may_moderate, |row| {
            row.child(
                Button::new(ElementId::Name(SharedString::from(format!(
                    "comment-delete-{id}"
                ))))
                .text()
                .xsmall()
                .text_color(cx.theme().muted_foreground)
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
        .child(user_avatar(&comment.author, user_avatar::SMALL, cx))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .items_start()
                .gap(px(COMMENT_STACK_GAP))
                .child(bubble)
                .when(!comment.images.is_empty(), |col| {
                    col.child(div().w_full().max_w(px(COMMENT_IMAGES_W)).child(images(
                        &format!("comment-{id}"),
                        &comment.images,
                        COMMENT_IMAGE_BOUNDS,
                        look,
                        actions,
                        cx,
                    )))
                })
                .child(meta),
        )
        .into_any_element()
}

/// Grenzen fuer Bildvorschauen im Post oder Kommentar.
#[derive(Clone, Copy)]
struct ImageBounds {
    max_w: f32,
    max_h: f32,
    tile_h: f32,
}

const POST_IMAGE_BOUNDS: ImageBounds = ImageBounds {
    max_w: POST_IMAGES_W,
    max_h: SINGLE_MAX_H,
    tile_h: TILE_H,
};

const COMMENT_IMAGE_BOUNDS: ImageBounds = ImageBounds {
    max_w: COMMENT_IMAGES_W,
    max_h: COMMENT_SINGLE_MAX_H,
    tile_h: COMMENT_TILE_H,
};

/// Skaliert ein Einzelbild proportional in `(max_w, max_h)`, ohne kleine
/// Bilder zu vergroessern; `None`, wenn keine Masse bekannt sind.
fn fit_preview(width: u32, height: u32, max_w: f32, max_h: f32) -> Option<(f32, f32)> {
    if width == 0 || height == 0 {
        return None;
    }
    #[allow(clippy::cast_precision_loss)] // Bildseiten bis 16384 passen genau.
    let (w, h) = (width as f32, height as f32);
    let scale = (max_w / w).min(max_h / h).min(1.0);
    Some((w * scale, h * scale))
}

/// Ein Bild proportional, mehrere als zweispaltiges Raster; ein Klick zeigt sie gross.
/// `key` macht die Element-Ids eindeutig (`post-3`, `comment-7`).
fn images(
    key: &str,
    pictures: &[ChatImage],
    bounds: ImageBounds,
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
    if states.len() == 1 {
        return single_image(
            key,
            pictures.first(),
            &states[0],
            &ready,
            bounds,
            actions,
            cx,
        );
    }
    let shown = states.len().min(TILES);
    let more = states.len().saturating_sub(TILES);
    let mut grid = v_flex()
        .id(ElementId::Name(SharedString::from(format!("{key}-images"))))
        .w_full()
        .gap(px(TILE_GAP));
    for (row_idx, chunk) in states[..shown].chunks(2).enumerate() {
        let mut row = h_flex().w_full().gap(px(TILE_GAP));
        for (offset, state) in chunk.iter().enumerate() {
            let i = row_idx * 2 + offset;
            let badge = (i + 1 == shown && more > 0).then_some(more);
            row = row.child(image_tile(
                key,
                i,
                state,
                &ready,
                bounds.tile_h,
                badge,
                actions,
                cx,
            ));
        }
        if chunk.len() == 1 {
            row = row.child(div().flex_1().min_w_0());
        }
        grid = grid.child(row);
    }
    grid.into_any_element()
}

fn single_image(
    key: &str,
    meta: Option<&ChatImage>,
    state: &ChatImageState,
    ready: &[PathBuf],
    bounds: ImageBounds,
    actions: &PostActions,
    cx: &App,
) -> AnyElement {
    let fitted = meta.and_then(|m| fit_preview(m.width, m.height, bounds.max_w, bounds.max_h));
    if let ChatImageState::Ready(path) = state
        && is_gif(path)
    {
        return native_gif(key, fitted, path, ready, bounds, actions, cx);
    }
    let frame = div()
        .id(ElementId::Name(SharedString::from(format!("{key}-tile-0"))))
        .relative()
        .rounded_md()
        .border_1()
        .border_color(cx.theme().border)
        .overflow_hidden()
        .bg(cx.theme().muted)
        .flex()
        .items_center()
        .justify_center();
    let frame = match fitted {
        Some((w, h)) => frame.w(px(w)).max_w_full().aspect_ratio(w / h),
        None => frame.w_full().h(px(bounds.max_h)),
    };
    match state {
        ChatImageState::Ready(path) => {
            let at = ready.iter().position(|p| p == path).unwrap_or(0);
            let (all, view) = (ready.to_vec(), Rc::clone(&actions.view));
            frame
                .cursor_pointer()
                .on_click(move |_, window, cx| view(all.clone(), at, window, cx))
                .child(
                    img(path.clone())
                        // Mit Id spielt GPUI ein GIF ab, ohne nur das erste Bild.
                        .id(ElementId::Name(SharedString::from(format!("{key}-img-0"))))
                        .absolute()
                        .inset_0()
                        .size_full()
                        .object_fit(ObjectFit::Contain),
                )
        }
        ChatImageState::Loading => {
            frame.child(Icon::new(IconName::LoaderCircle).text_color(cx.theme().muted_foreground))
        }
        ChatImageState::Failed(_) => {
            frame.child(Icon::new(IconName::ImageOff).text_color(cx.theme().muted_foreground))
        }
    }
    .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn image_tile(
    key: &str,
    i: usize,
    state: &ChatImageState,
    ready: &[PathBuf],
    tile_h: f32,
    more: Option<usize>,
    actions: &PostActions,
    cx: &App,
) -> AnyElement {
    let tile = div()
        .id(ElementId::Name(SharedString::from(format!(
            "{key}-tile-{i}"
        ))))
        .relative()
        .flex_1()
        .min_w_0()
        .h(px(tile_h))
        .rounded_md()
        .border_1()
        .border_color(cx.theme().border)
        .overflow_hidden()
        .bg(cx.theme().muted)
        .flex()
        .items_center()
        .justify_center();
    let tile = match state {
        ChatImageState::Ready(path) => {
            let at = ready.iter().position(|p| p == path).unwrap_or(0);
            let (all, view) = (ready.to_vec(), Rc::clone(&actions.view));
            tile.cursor_pointer()
                .on_click(move |_, window, cx| view(all.clone(), at, window, cx))
                .child(
                    img(path.clone())
                        // Mit Id spielt GPUI ein GIF ab, ohne nur das erste Bild.
                        .id(ElementId::Name(SharedString::from(format!(
                            "{key}-img-{i}"
                        ))))
                        .absolute()
                        .inset_0()
                        .size_full()
                        .object_fit(ObjectFit::Cover),
                )
        }
        ChatImageState::Loading => {
            tile.child(Icon::new(IconName::LoaderCircle).text_color(cx.theme().muted_foreground))
        }
        ChatImageState::Failed(_) => {
            tile.child(Icon::new(IconName::ImageOff).text_color(cx.theme().muted_foreground))
        }
    };
    tile.when_some(more, |t, extra| {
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
                .child(format!("+{extra}")),
        )
    })
    .into_any_element()
}

/// Ein GIF laeuft in seiner echten Groesse (echo-292), hoechstens auf die
/// Kartenbreite und Maximalhoehe verkleinert, nie vergroessert. Ohne Element-Id
/// spielt GPUI nur das erste Bild ab.
fn native_gif(
    key: &str,
    fitted: Option<(f32, f32)>,
    path: &PathBuf,
    ready: &[PathBuf],
    bounds: ImageBounds,
    actions: &PostActions,
    cx: &App,
) -> AnyElement {
    let at = ready.iter().position(|p| p == path).unwrap_or(0);
    let (all, view) = (ready.to_vec(), Rc::clone(&actions.view));
    let frame = div()
        .id(ElementId::Name(SharedString::from(format!(
            "{key}-gif-box"
        ))))
        .relative()
        .rounded_md()
        .border_1()
        .border_color(cx.theme().border)
        .overflow_hidden()
        .cursor_pointer()
        .on_click(move |_, window, cx| view(all.clone(), at, window, cx));
    match fitted {
        Some((w, h)) => frame
            .w(px(w))
            .max_w_full()
            .aspect_ratio(w / h)
            .child(
                img(path.clone())
                    .id(ElementId::Name(SharedString::from(format!("{key}-gif-0"))))
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Contain),
            )
            .into_any_element(),
        None => frame
            .max_w_full()
            .max_h(px(bounds.max_h))
            .child(
                img(path.clone())
                    .id(ElementId::Name(SharedString::from(format!("{key}-gif-0"))))
                    .max_w_full()
                    .max_h(px(bounds.max_h))
                    .object_fit(ObjectFit::Contain),
            )
            .into_any_element(),
    }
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
                // Mit Id spielt GPUI animierte GIF-Emojis ab.
                .id(ElementId::Name(SharedString::from(format!(
                    "post-reaction-img-{post}-{comment}-{i}"
                ))))
                .size(px(layout::REACTION_IMAGE))
                .object_fit(ObjectFit::Contain)
                .into_any_element(),
            None => div().child(reaction.emoji.clone()).into_any_element(),
        };
        let (border, fill) = if mine {
            (
                cx.theme().primary,
                cx.theme().primary.opacity(layout::OWN_TINT),
            )
        } else {
            (cx.theme().border, cx.theme().background)
        };
        let react = Rc::clone(&actions.react);
        row = row.child(
            h_flex()
                .id(("reaction", i))
                .h(px(layout::REACTION_H))
                .px_2()
                .gap_1()
                .rounded_full()
                .border_1()
                .border_color(border)
                .bg(fill)
                .text_sm()
                .cursor_pointer()
                .hover(|s| s.bg(cx.theme().accent))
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
        .h(px(layout::REACTION_H))
        .rounded_full()
        .label("🙂")
        .tooltip(t!("ui_posts.react")),
    )
    .content(move |_, _, _| picker.clone());
    row.child(popover).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{COMMENT_IMAGE_BOUNDS, POST_IMAGE_BOUNDS, fit_preview, is_gif};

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

    #[test]
    fn fit_preview_respects_aspect_and_bounds() {
        // Kleine Bilder bleiben originalgross.
        assert_eq!(
            fit_preview(240, 180, POST_IMAGE_BOUNDS.max_w, POST_IMAGE_BOUNDS.max_h),
            Some((240.0, 180.0))
        );
        // Hochformat begrenzt ueber die Hoehe statt abgeschnitten zu werden.
        let (w, h) =
            fit_preview(900, 1600, POST_IMAGE_BOUNDS.max_w, POST_IMAGE_BOUNDS.max_h).unwrap();
        assert!((h - POST_IMAGE_BOUNDS.max_h).abs() < 0.01);
        assert!((w / h - 9.0 / 16.0).abs() < 0.01);
        // Kommentar-Bilder bleiben kompakt.
        let (w, h) = fit_preview(
            1600,
            900,
            COMMENT_IMAGE_BOUNDS.max_w,
            COMMENT_IMAGE_BOUNDS.max_h,
        )
        .unwrap();
        assert!((w - COMMENT_IMAGE_BOUNDS.max_w).abs() < 0.01);
        assert!((h - 180.0).abs() < 0.01);
        // Fehlende Masse ergeben None.
        assert_eq!(fit_preview(0, 100, 600.0, 360.0), None);
    }
}
