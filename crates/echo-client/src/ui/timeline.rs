//! Die Timeline als App (echo-285): oben das Feld fuer einen neuen Post,
//! darunter die Posts, neueste zuerst, je mit den letzten Kommentaren. Der
//! ganze Thread eines Posts geht rechts als Drawer auf (`ThreadPane`).

use rust_i18n::t;
use std::path::PathBuf;
use std::rc::Rc;

use echo_core::timeline::Post;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, ElementId, Entity, ExternalPaths, FocusHandle,
    Focusable, InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity, Window,
    div, prelude::FluentBuilder as _, px,
};

use super::ClientView;
use super::emoji_picker::{EmojiPicker, Picked};
use super::layout;
use super::posts::{COLUMN_W, Look, PostActions, Target, comment, post_body};
use super::reactions::CustomEmojis;
use super::typography::Typography as _;
use super::upload_progress;
use crate::client::Client;
use crate::timeline::{PostFilter, SHOWN_COMMENTS, TimelineModel};
use crate::upload_batch::UploadTarget;

/// Breite des Drawers mit dem Thread; schmaler, wenn das Fenster es ist.
const THREAD_W: f32 = 460.0;
/// So viele Posts der gewaehlten Person holt die Timeline von selbst; es sind
/// die, die schon auf ihrer Karte standen.
const AUTHOR_MIN_POSTS: usize = 2;
const COMPOSER_ROWS: (usize, usize) = (2, 8);

/// Was die Timeline zwischen zwei Bildern behaelt.
pub(super) struct TimelineUi {
    composer: Entity<TextareaState>,
    attached: Vec<PathBuf>,
    picker: Entity<EmojiPicker>,
    emojis: CustomEmojis,
    picking: Option<Target>,
    /// Der Kanal, mit dem der naechste Post getaggt wird, 0 ohne (echo-295).
    tag: u64,
    /// Der Filter der Liste nach Kanal oder Person; `None` zeigt alle Posts, der Standard.
    filter: Option<PostFilter>,
    _subscriptions: Vec<Subscription>,
}

impl TimelineUi {
    /// Zeigt nur noch, was zu `filter` passt.
    pub(super) fn show_only(&mut self, filter: PostFilter) {
        self.filter = Some(filter);
    }

    /// Ob vom gewaehlten Autor noch zu wenig geladen ist: seine Posts stehen
    /// vielleicht erst weiter hinten.
    pub(super) fn wants_older(&self, timeline: &TimelineModel) -> bool {
        matches!(self.filter, Some(PostFilter::Author { .. }))
            && timeline.has_more()
            && timeline.filtered(self.filter.as_ref()).count() < AUTHOR_MIN_POSTS
    }

    pub(super) fn new(window: &mut Window, cx: &mut Context<ClientView>) -> Self {
        let composer = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(COMPOSER_ROWS.0, COMPOSER_ROWS.1)
                .placeholder(t!("ui_timeline.whats_new"))
        });
        let picker = cx.new(|cx| EmojiPicker::new(window, cx));
        let on_pick = cx.subscribe(&picker, |view: &mut ClientView, _, Picked(emoji), cx| {
            if let Some((post, comment)) = view.timeline_ui.picking.take() {
                view.client.react_post(post, comment, emoji.clone(), true);
            }
            cx.notify();
        });
        Self {
            composer,
            attached: Vec::new(),
            picker,
            emojis: CustomEmojis::default(),
            picking: None,
            tag: 0,
            filter: None,
            _subscriptions: vec![on_pick],
        }
    }

    /// Haelt die eigenen Server-Emojis im Timeline-Picker aktuell.
    pub(super) fn sync_emojis(&mut self, client: &Client, cx: &mut App) {
        self.emojis.sync(client, &self.picker, cx);
    }
}

/// Die Rueckrufe der Timeline: alles geht an den Client.
fn actions(view: &WeakEntity<ClientView>) -> PostActions {
    let (react, pick, show) = (view.clone(), view.clone(), view.clone());
    let (del_post, del_comment) = (view.clone(), view.clone());
    PostActions {
        react: Rc::new(move |(post, comment), emoji, on, _, cx| {
            let _ = react.update(cx, |v, cx| {
                v.client.react_post(post, comment, emoji, on);
                cx.notify();
            });
        }),
        pick: Rc::new(move |target, open, window, cx| {
            let _ = pick.update(cx, |v, cx| {
                v.timeline_ui.picking = open.then_some(target);
                if open {
                    v.timeline_ui.picker.update(cx, |p, cx| p.reset(window, cx));
                }
                cx.notify();
            });
        }),
        view: Rc::new(move |images, index, window, cx| {
            let _ = show.update(cx, |v, cx| v.open_viewer(images, index, window, cx));
        }),
        delete_post: Rc::new(move |post, _, cx| {
            let _ = del_post.update(cx, |v, _| v.client.delete_post(post));
        }),
        delete_comment: Rc::new(move |comment, _, cx| {
            let _ = del_comment.update(cx, |v, _| v.client.delete_comment(comment));
        }),
    }
}

impl ClientView {
    /// Postet, was im Feld steht, mit den angehaengten Bildern.
    fn publish_post(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.timeline_ui.composer.read(cx).value().to_string();
        let images = std::mem::take(&mut self.timeline_ui.attached);
        if text.trim().is_empty() && images.is_empty() {
            return;
        }
        self.client.create_post(text, self.timeline_ui.tag, images);
        self.timeline_ui
            .composer
            .update(cx, |c, cx| c.set_value("", window, cx));
        cx.notify();
    }

    fn attach_media(window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(media_prompt_options());
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await {
                let _ = this.update(cx, |v, cx| {
                    v.timeline_ui.attached.extend(paths);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Der ganze Post mit allen Kommentaren rechts im Drawer.
    pub(super) fn open_thread(post: i64, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.entity();
        let pane = cx.new(|cx| ThreadPane::new(view, post, window, cx));
        window.open_sheet(cx, move |sheet, window, _| {
            let width = f32::from(window.viewport_size().width).min(THREAD_W);
            sheet
                .title(t!("ui_timeline.thread"))
                .size(px(width))
                .child(pane.clone())
        });
    }
}

pub(super) fn render(
    view: &ClientView,
    window: &mut Window,
    cx: &mut Context<ClientView>,
) -> AnyElement {
    let weak = cx.entity().downgrade();
    let actions = actions(&weak);
    let look = Look {
        place: "",
        client: &view.client,
        picker: &view.timeline_ui.picker,
        picking: view.timeline_ui.picking,
        offset: view.client.offset(),
        may_moderate: crate::people::may_moderate(&view.client.snapshot()),
    };
    let timeline = view.client.timeline();
    let mut column = v_flex()
        .w_full()
        .max_w(px(COLUMN_W))
        .gap_4()
        .child(composer(view, cx))
        .child(filter_row(view, cx));
    for post in timeline.filtered(view.timeline_ui.filter.as_ref()) {
        column = column.child(card(post, &look, &actions, cx));
    }
    column = column.child(if !timeline.loaded() {
        div()
            .py_6()
            .text_center()
            .note(cx)
            .child(t!("ui_timeline.loading"))
            .into_any_element()
    } else if timeline.has_more() {
        Button::new("posts-more")
            .ghost()
            .label(t!("ui_timeline.older_posts"))
            .on_click(cx.listener(|v, _, _, cx| {
                v.client.load_posts();
                cx.notify();
            }))
            .into_any_element()
    } else if view.timeline_ui.filter.is_some()
        && timeline
            .filtered(view.timeline_ui.filter.as_ref())
            .next()
            .is_none()
    {
        div()
            .py_6()
            .text_center()
            .note(cx)
            .child(
                if matches!(view.timeline_ui.filter, Some(PostFilter::Author { .. })) {
                    t!("ui_timeline.no_posts_by_person")
                } else {
                    t!("ui_timeline.no_posts_in_channel")
                },
            )
            .into_any_element()
    } else if timeline.posts().is_empty() {
        div()
            .py_6()
            .text_center()
            .note(cx)
            .child(t!("ui_timeline.no_posts"))
            .into_any_element()
    } else {
        div().into_any_element()
    });
    let narrow = crate::dock::is_narrow(f32::from(window.viewport_size().width));
    div()
        .id("timeline")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .px(super::app_inset(narrow))
        .py_4()
        .child(h_flex().justify_center().child(column))
        .into_any_element()
}

/// Die Kanaele des Servers als (Kennung, Name), fuer Tag und Filter.
fn channels(view: &ClientView) -> Vec<(u64, String)> {
    view.client
        .snapshot()
        .channels
        .iter()
        .map(|c| (c.id, c.name.clone()))
        .collect()
}

/// Waehlt den Kanal, mit dem der Post getaggt wird (echo-295).
fn tag_button(view: &ClientView, cx: &mut Context<ClientView>) -> AnyElement {
    let tag = view.timeline_ui.tag;
    let label = channels(view)
        .into_iter()
        .find(|(id, _)| *id == tag)
        .map_or_else(
            || t!("ui_timeline.no_channel").into_owned(),
            |(_, name)| name,
        );
    let entity = cx.entity();
    Button::new("post-tag")
        .ghost()
        .icon(IconName::Hash)
        .label(label)
        .tooltip(t!("ui_timeline.assign_channel"))
        .dropdown_menu(move |mut menu, _, cx| {
            let choices = channels(entity.read(cx));
            let none = entity.clone();
            menu = menu.item(
                PopupMenuItem::new(t!("ui_timeline.no_channel"))
                    .checked(tag == 0)
                    .on_click(move |_, _, cx| {
                        none.update(cx, |v, cx| {
                            v.timeline_ui.tag = 0;
                            cx.notify();
                        });
                    }),
            );
            for (id, name) in choices {
                let pick = entity.clone();
                menu = menu.item(PopupMenuItem::new(name).checked(tag == id).on_click(
                    move |_, _, cx| {
                        pick.update(cx, |v, cx| {
                            v.timeline_ui.tag = id;
                            cx.notify();
                        });
                    },
                ));
            }
            menu
        })
        .into_any_element()
}

/// Filtert die Liste nach Kanal oder, von der Profilkarte aus, nach Person; Standard sind alle Posts (echo-295). Zur
/// Wahl stehen die Kanaele des Servers und die Tags geloeschter Kanaele.
fn filter_row(view: &ClientView, cx: &mut Context<ClientView>) -> AnyElement {
    let current = view.timeline_ui.filter.clone();
    let choices = filter_choices(view);
    let label = if let Some(PostFilter::Author { name, .. }) = &current {
        name.clone()
    } else {
        choices
            .iter()
            .find(|(f, _)| Some(f) == current.as_ref())
            .map_or_else(
                || t!("ui_timeline.all_posts").into_owned(),
                |(_, name)| format!("# {name}"),
            )
    };
    let entity = cx.entity();
    let menu = Button::new("posts-filter")
        .outline()
        .small()
        .icon(IconName::ListFilter)
        .label(label)
        .tooltip(t!("ui_timeline.filter_by_channel"))
        .dropdown_menu(move |mut menu, _, cx| {
            let choices = filter_choices(entity.read(cx));
            let all = entity.clone();
            menu = menu.item(
                PopupMenuItem::new(t!("ui_timeline.all_posts"))
                    .checked(current.is_none())
                    .on_click(move |_, _, cx| {
                        all.update(cx, |v, cx| {
                            v.timeline_ui.filter = None;
                            cx.notify();
                        });
                    }),
            );
            for (filter, name) in choices {
                let pick = entity.clone();
                let checked = current.as_ref() == Some(&filter);
                menu = menu.item(PopupMenuItem::new(name).checked(checked).on_click(
                    move |_, _, cx| {
                        pick.update(cx, |v, cx| {
                            v.timeline_ui.filter = Some(filter.clone());
                            cx.notify();
                        });
                    },
                ));
            }
            menu
        });
    h_flex()
        .items_center()
        .gap_3()
        .child(menu)
        .child(div().flex_1().h(px(1.)).bg(cx.theme().sidebar_border))
        .into_any_element()
}

/// Die Kanaele des Servers nach ID, dazu die Tags geloeschter Kanaele nach
/// Namen, sortiert nach dem angezeigten Namen.
fn filter_choices(view: &ClientView) -> Vec<(PostFilter, String)> {
    let channels = channels(view);
    let ids: Vec<u64> = channels.iter().map(|(id, _)| *id).collect();
    let mut choices: Vec<(PostFilter, String)> = channels
        .into_iter()
        .map(|(id, name)| (PostFilter::Id(id), name))
        .chain(
            view.client
                .timeline()
                .orphan_tags(&ids)
                .into_iter()
                .map(|name| (PostFilter::Name(name.clone()), name)),
        )
        .collect();
    choices.sort_by(|a, b| a.1.cmp(&b.1));
    choices
}

fn composer(view: &ClientView, cx: &mut Context<ClientView>) -> AnyElement {
    let ui = &view.timeline_ui;
    let chips = attached_chips("attached", &ui.attached, |i| {
        cx.listener(move |v, _, _, cx| {
            if i < v.timeline_ui.attached.len() {
                v.timeline_ui.attached.remove(i);
            }
            cx.notify();
        })
    });
    layout::card(cx)
        .id("composer")
        .gap_3()
        .on_drop(cx.listener(|v, paths: &ExternalPaths, _, cx| {
            v.timeline_ui.attached.extend(paths.paths().iter().cloned());
            cx.notify();
        }))
        .child(Textarea::new(&ui.composer))
        .when(!ui.attached.is_empty(), |col| col.child(chips))
        .when_some(
            view.client.upload_progress(UploadTarget::Post),
            |col, progress| {
                col.child(upload_progress::render(
                    "post-upload",
                    progress,
                    cx.listener(|v, _, _, cx| {
                        v.client.cancel_uploads(UploadTarget::Post);
                        cx.notify();
                    }),
                    cx,
                ))
            },
        )
        .child(
            h_flex()
                .gap_2()
                .child(
                    Button::new("post-attach")
                        .ghost()
                        .icon(IconName::ImagePlus)
                        .tooltip(t!("ui_timeline.attach_media"))
                        .on_click(
                            cx.listener(|_, _, window, cx| ClientView::attach_media(window, cx)),
                        ),
                )
                .child(tag_button(view, cx))
                .child(div().flex_1())
                .child(
                    Button::new("post-send")
                        .primary()
                        .label(t!("ui_timeline.post"))
                        .on_click(cx.listener(|v, _, window, cx| v.publish_post(window, cx))),
                ),
        )
        .into_any_element()
}

/// Abstand zwischen Post, Kommentaren und Kommentar-Knopf.
const CARD_GAP: f32 = 12.0;
/// Abstand zwischen zwei Kommentaren.
const CARD_COMMENT_GAP: f32 = 10.0;

/// Ein Post mit seinen letzten Kommentaren und dem Weg in den Thread.
fn card(
    post: &Post,
    look: &Look<'_>,
    actions: &PostActions,
    cx: &mut Context<ClientView>,
) -> AnyElement {
    let id = post.id;
    let total = post.comments.len();
    let mut comments = v_flex().gap(px(CARD_COMMENT_GAP)).pt_1();
    for c in post.latest_comments(SHOWN_COMMENTS) {
        comments = comments.child(comment(id, c, look, actions, cx));
    }
    let link = if total > SHOWN_COMMENTS {
        t!("ui_timeline.show_all_comments", total = total).into_owned()
    } else {
        t!("ui_timeline.comment").into_owned()
    };
    layout::card(cx)
        .gap(px(CARD_GAP))
        .child(post_body(post, look, actions, cx))
        .when(total > 0, |col| col.child(comments))
        .child(
            div().child(
                Button::new(ElementId::Name(SharedString::from(format!("thread-{id}"))))
                    .text()
                    .small()
                    .text_color(cx.theme().muted_foreground)
                    .icon(IconName::MessageSquare)
                    .label(link)
                    .on_click(cx.listener(move |_, _, window, cx| {
                        ClientView::open_thread(id, window, cx);
                    })),
            ),
        )
        .into_any_element()
}

/// Ein Post mit allen Kommentaren, aelteste zuerst, und dem Feld fuer
/// einen neuen; liest den Stand aus dem Client.
pub(super) struct ThreadPane {
    view: Entity<ClientView>,
    post: i64,
    input: Entity<TextareaState>,
    /// Bilder fuer den naechsten Kommentar (echo-293).
    attached: Vec<PathBuf>,
    picker: Entity<EmojiPicker>,
    emojis: CustomEmojis,
    picking: Option<Target>,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for ThreadPane {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ThreadPane {
    fn new(
        view: Entity<ClientView>,
        post: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, COMPOSER_ROWS.1)
                .placeholder(t!("ui_timeline.comment_placeholder"))
        });
        let picker = cx.new(|cx| EmojiPicker::new(window, cx));
        let observe = cx.observe(&view, |_, _, cx| cx.notify());
        let on_pick = cx.subscribe(&picker, |this: &mut Self, _, Picked(emoji), cx| {
            if let Some((post, comment)) = this.picking.take() {
                let emoji = emoji.clone();
                this.view
                    .update(cx, |v, _| v.client.react_post(post, comment, emoji, true));
            }
            cx.notify();
        });
        Self {
            view,
            post,
            input,
            attached: Vec::new(),
            picker,
            emojis: CustomEmojis::default(),
            picking: None,
            focus: cx.focus_handle(),
            _subscriptions: vec![observe, on_pick],
        }
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().to_string();
        if text.trim().is_empty() && self.attached.is_empty() {
            return;
        }
        let (post, images) = (self.post, std::mem::take(&mut self.attached));
        self.view
            .update(cx, |v, _| v.client.comment_post(post, text, images));
        self.input.update(cx, |i, cx| i.set_value("", window, cx));
        cx.notify();
    }

    fn attach_media(window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(media_prompt_options());
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await {
                let _ = this.update(cx, |this, cx| {
                    this.attached.extend(paths);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Eingabe, angehaengte Bilder und die Knoepfe darunter.
    fn composer(&self, cx: &mut Context<Self>) -> AnyElement {
        let chips = attached_chips("comment-attached", &self.attached, |i| {
            cx.listener(move |this, _, _, cx| {
                if i < this.attached.len() {
                    this.attached.remove(i);
                }
                cx.notify();
            })
        });
        v_flex()
            .id("comment-composer")
            .pt_3()
            .gap_2p5()
            .border_t_1()
            .border_color(cx.theme().border)
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.attached.extend(paths.paths().iter().cloned());
                cx.notify();
            }))
            .child(Textarea::new(&self.input))
            .when(!self.attached.is_empty(), |col| col.child(chips))
            .when_some(
                self.view
                    .read(cx)
                    .client
                    .upload_progress(UploadTarget::Comment(self.post)),
                |col, progress| {
                    col.child(upload_progress::render(
                        "comment-upload",
                        progress,
                        cx.listener(|this, _, _, cx| {
                            let target = UploadTarget::Comment(this.post);
                            this.view.update(cx, |v, _| v.client.cancel_uploads(target));
                            cx.notify();
                        }),
                        cx,
                    ))
                },
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("comment-attach")
                            .ghost()
                            .icon(IconName::ImagePlus)
                            .tooltip(t!("ui_timeline.attach_media"))
                            .on_click(
                                cx.listener(|_, _, window, cx| Self::attach_media(window, cx)),
                            ),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("comment-send")
                            .primary()
                            .label(t!("ui_timeline.comment"))
                            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx))),
                    ),
            )
            .into_any_element()
    }

    fn actions(&self, cx: &Context<Self>) -> PostActions {
        let mut actions = actions(&self.view.downgrade());
        let me = cx.entity().downgrade();
        actions.pick = Rc::new(move |target, open, window, cx| {
            let _ = me.update(cx, |this, cx| {
                this.picking = open.then_some(target);
                if open {
                    this.picker.update(cx, |p, cx| p.reset(window, cx));
                }
                cx.notify();
            });
        });
        actions
    }
}

impl Render for ThreadPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let emoji_update = {
            let view = self.view.read(cx);
            self.emojis
                .needs_sync(&view.client)
                .then(|| CustomEmojis::read(&view.client))
        };
        if let Some((revision, pending, list)) = emoji_update {
            self.emojis.apply(revision, pending, list, &self.picker, cx);
        }
        let actions = self.actions(cx);
        let view = self.view.read(cx);
        let Some(post) = view.client.timeline().post(self.post).cloned() else {
            return v_flex()
                .note(cx)
                .child(t!("ui_timeline.post_deleted"))
                .into_any_element();
        };
        let look = Look {
            place: "thread-",
            client: &view.client,
            picker: &self.picker,
            picking: self.picking,
            offset: view.client.offset(),
            may_moderate: crate::people::may_moderate(&view.client.snapshot()),
        };
        let mut comments = v_flex().gap_3();
        for c in &post.comments {
            comments = comments.child(comment(post.id, c, &look, &actions, cx));
        }
        let body = post_body(&post, &look, &actions, cx);
        let composer = self.composer(cx);
        v_flex()
            .id("thread")
            .w_full()
            .pt_2()
            .pb_4()
            .gap_4()
            .child(body)
            .child(
                div()
                    .pt_3()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .section(cx)
                    .child(match post.comments.len() {
                        0 => t!("ui_timeline.comments_none").into_owned(),
                        1 => t!("ui_timeline.comments_one").into_owned(),
                        n => t!("ui_timeline.comments_many", n = n).into_owned(),
                    }),
            )
            .child(comments)
            .child(composer)
            .into_any_element()
    }
}

fn media_prompt_options() -> PathPromptOptions {
    PathPromptOptions {
        files: true,
        directories: false,
        multiple: true,
        prompt: Some(t!("ui_timeline.attach_media").into()),
    }
}

/// Einheitliche Chip-Leiste fuer angehaengte Bilder im Post- und Kommentar-Composer.
fn attached_chips<F, H>(prefix: &'static str, attached: &[PathBuf], mut on_remove: F) -> AnyElement
where
    F: FnMut(usize) -> H,
    H: Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static,
{
    let mut chips = h_flex().gap_1().flex_wrap();
    for (i, path) in attached.iter().enumerate() {
        let remove = on_remove(i);
        chips = chips.child(
            Button::new((prefix, i))
                .xsmall()
                .outline()
                .label(file_name(path))
                .icon(IconName::X)
                .tooltip(t!("ui_timeline.remove"))
                .on_click(remove),
        );
    }
    chips.into_any_element()
}

fn file_name(path: &std::path::Path) -> String {
    path.file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}
