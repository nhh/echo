//! Die Karte einer Person (echo-376): klein ueber jedem Profilbild, solange
//! der Zeiger auf Bild oder Karte steht, und gross im Privatchat, rechts
//! neben dem Verlauf oder als Dialog, wenn dafuer der Platz fehlt.

use std::fmt::Display;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::hover_card::HoverCard;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, StyledExt as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::{
    Anchor, AnyElement, App, AppContext as _, Context, Div, ElementId, Entity, Global,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, SharedString,
    StatefulInteractiveElement as _, StyleRefinement, Styled as _, Subscription, WeakEntity,
    Window, div, prelude::FluentBuilder as _, px,
};
use rust_i18n::t;

use super::profile_card::{self, CARD_PAD, CARD_W, LARGE, Picture, SMALL};
use super::typography::Typography as _;
use super::user_avatar::user_avatar;
use super::{ClientView, Feature, layout, palette, people_dialog, person_menu, vpn};
use crate::chat::ConversationKind;
use crate::client::Presence;
use crate::profile_card::CardInfo;
use crate::timeline::PostFilter;

/// Kurz genug zum Nachsehen, lang genug, um nicht jedem Zeiger zu folgen.
const OPEN_DELAY: Duration = Duration::from_millis(400);
/// So lange darf der Zeiger zwischen Bild und Karte unterwegs sein.
const CLOSE_DELAY: Duration = Duration::from_millis(200);
/// So viele Posts zeigt die grosse Karte.
const CARD_POSTS: usize = 2;
/// Laengere Posts enden mit Auslassungspunkten.
const POST_LINES: usize = 2;
const SECTION_GAP: f32 = 18.0;
/// Bild im Kopf des Privatchats.
const HEADER_PICTURE: f32 = 36.0;
/// So viel Platz braucht der Verlauf neben der Karte mindestens.
const CHAT_MIN_W: f32 = 420.0;
const CLOSE_INSET: f32 = 12.0;
const DIALOG_W: f32 = 400.0;

/// Woher die Karten beim Zeigen ihren Inhalt haben. Als Global, weil Bilder
/// auch dort stehen, wo niemand die Ansicht des Clients kennt.
struct PersonCards {
    view: WeakEntity<ClientView>,
    /// Steckt in der Kennung jeder Karte: gezaehlt wird, um eine offene zu
    /// schliessen, denn `HoverCard` hat dafuer keinen Weg.
    generation: usize,
}

impl Global for PersonCards {}

pub(super) fn install(view: WeakEntity<ClientView>, cx: &mut App) {
    cx.set_global(PersonCards {
        view,
        generation: 0,
    });
}

/// Schliesst die Karte unter dem Zeiger, etwa nach einem Klick darin.
pub(super) fn close_hover_card(cx: &mut App) {
    if cx.has_global::<PersonCards>() {
        cx.global_mut::<PersonCards>().generation += 1;
    }
}

/// Ein Profilbild, das beim Zeigen die Karte der Person oeffnet. `place`
/// unterscheidet die Bilder derselben Person im Fenster.
pub(super) fn person_picture(
    place: impl Display,
    (key, name): (&str, &str),
    size: Pixels,
    cx: &App,
) -> AnyElement {
    let picture = user_avatar(key, name, size, cx);
    let Some(cards) = cx.try_global::<PersonCards>().filter(|_| !key.is_empty()) else {
        return picture.into_any_element();
    };
    let id = SharedString::from(format!("person-{place}-{}", cards.generation));
    let (loading, view) = (cards.view.clone(), cards.view.clone());
    let who = key.to_owned();
    let (key, name) = (key.to_owned(), name.to_owned());
    HoverCard::new(ElementId::Name(id))
        .anchor(Anchor::TopLeft)
        .appearance(false)
        .open_delay(OPEN_DELAY)
        .close_delay(CLOSE_DELAY)
        .trigger_style(StyleRefinement::default().flex_none())
        .trigger(picture)
        .on_open_change(move |open, window, cx| {
            if *open {
                // Ist das Fenster schon zu, gibt es nichts zu laden.
                let _ = loading.update(cx, |v, cx| {
                    v.client.open_profile(&who);
                    v.pump(window, cx);
                    cx.notify();
                });
            }
        })
        .content(move |_, _, cx| {
            view.upgrade().map_or_else(
                || div().into_any_element(),
                |view| {
                    let info = view.read(cx).client.card_info(&key, &name);
                    hover_card(&info, &view, cx).into_any_element()
                },
            )
        })
        .into_any_element()
}

fn hover_card(info: &CardInfo, view: &Entity<ClientView>, cx: &App) -> Div {
    let place = info.place.as_ref().map(|place| {
        h_flex()
            .gap_2()
            .min_w_0()
            .child(muted_icon(IconName::Hash, cx))
            .child(div().min_w_0().truncate().child(place.channel.clone()))
    });
    let body = v_flex()
        .px(px(CARD_PAD))
        .pt_3()
        .gap_3()
        .children(profile_card::bio(info))
        .children(place)
        .when(!info.is_self, |col| col.child(actions(info, view)));
    profile_card::frame(cx)
        .w(px(CARD_W))
        .pb(px(CARD_PAD))
        .shadow_lg()
        .child(profile_card::head(
            info,
            Picture::Current,
            SMALL,
            cx.theme().popover,
            cx,
        ))
        .child(body)
}

/// "Nachricht" und, solange die Person da ist, "Anstupsen".
fn actions(info: &CardInfo, view: &Entity<ClientView>) -> Div {
    let (key, name) = (info.key.clone(), info.name.clone());
    let owner = view.clone();
    h_flex()
        .gap_2()
        .child(
            Button::new("card-message")
                .primary()
                .flex_1()
                .icon(IconName::MessageSquare)
                .label(t!("profile.message"))
                .on_click(move |_, window, cx| {
                    close_hover_card(cx);
                    owner.update(cx, |v, cx| {
                        v.open_private_chat(&key, &name, cx);
                        v.after_change(window, cx);
                    });
                }),
        )
        .children(info.client.map(|client| {
            poke_button(client, &info.name, view)
                .flex_1()
                .label(t!("ui_person_menu.poke"))
        }))
}

fn poke_button(client: u16, name: &str, view: &Entity<ClientView>) -> Button {
    let (view, name) = (view.clone(), name.to_owned());
    Button::new("person-poke")
        .icon(IconName::Bell)
        .on_click(move |_, window, cx| {
            close_hover_card(cx);
            people_dialog::open_text(
                view.clone(),
                client,
                person_menu::poke_ask(&name),
                window,
                cx,
            );
        })
}

/// Die grosse Karte ohne Flaeche; `face` ist die Farbe darunter.
fn full_card(
    info: &CardInfo,
    view: &Entity<ClientView>,
    face: gpui_kit::Hsla,
    in_dialog: bool,
    cx: &App,
) -> Div {
    let sections = v_flex()
        .px(px(CARD_PAD))
        .pt(px(SECTION_GAP))
        .pb(px(CARD_PAD))
        .gap(px(SECTION_GAP))
        .children(profile_card::bio(info).map(|bio| {
            section()
                .when(!info.loading, |s| {
                    s.child(title(t!("ui_profile.about"), cx))
                })
                .child(bio)
        }))
        .children(whereabouts(info, cx))
        .children(private_network(info, cx))
        .children(membership(info, cx))
        .children(recent_posts(info, view, in_dialog, cx));
    v_flex()
        .w_full()
        .child(profile_card::head(info, Picture::Current, LARGE, face, cx))
        .child(sections)
}

fn section() -> Div {
    v_flex().w_full().gap_2()
}

fn title(text: impl IntoElement, cx: &App) -> Div {
    div().meta(cx).font_semibold().child(text)
}

fn muted_icon(icon: IconName, cx: &App) -> Icon {
    Icon::new(icon)
        .small()
        .text_color(cx.theme().muted_foreground)
}

/// Ein Kasten in der Karte fuer Kanal und Posts.
fn tile(cx: &App) -> Div {
    let (border, fill) = palette::card(cx);
    div()
        .w_full()
        .px_3()
        .py_2()
        .rounded_md()
        .border_1()
        .border_color(border)
        .bg(fill)
}

fn whereabouts(info: &CardInfo, cx: &App) -> Option<Div> {
    let place = info.place.as_ref()?;
    let lines = v_flex()
        .flex_1()
        .min_w_0()
        .child(div().text_sm().truncate().child(place.channel.clone()))
        .child(div().meta(cx).truncate().child(place.detail.clone()));
    Some(
        section().child(title(t!("profile.now_in"), cx)).child(
            tile(cx).child(
                h_flex()
                    .gap_3()
                    .child(muted_icon(IconName::Hash, cx))
                    .child(lines),
            ),
        ),
    )
}

/// Die feste Adresse im privaten Netz zum Kopieren (echo-393).
fn private_network(info: &CardInfo, cx: &App) -> Option<Div> {
    let member = info.vpn?;
    let state = if member.active {
        t!("profile.vpn_on")
    } else {
        t!("profile.vpn_off")
    };
    let color = if member.active {
        cx.theme().success
    } else {
        cx.theme().muted_foreground
    };
    let lines = v_flex()
        .flex_1()
        .min_w_0()
        .child(div().text_sm().child(member.address.to_string()))
        .child(div().meta(cx).truncate().text_color(color).child(state));
    Some(
        section().child(title(t!("ui_vpn.title"), cx)).child(
            tile(cx).child(
                h_flex()
                    .gap_3()
                    .child(muted_icon(IconName::Network, cx))
                    .child(lines)
                    .child(vpn::copy_button(
                        "person-copy-address".into(),
                        member.address,
                    )),
            ),
        ),
    )
}

/// Seit wann jemand dabei ist und in welcher Rolle.
fn membership(info: &CardInfo, cx: &App) -> Option<Div> {
    let role = info.role.clone()?;
    let line = |icon, text: String| {
        h_flex()
            .gap_2()
            .text_sm()
            .child(muted_icon(icon, cx))
            .child(div().min_w_0().truncate().child(text))
    };
    Some(
        section()
            .child(title(t!("profile.on_server", server = info.server), cx).truncate())
            .children(
                info.joined
                    .clone()
                    .map(|joined| line(IconName::Calendar, joined)),
            )
            .child(line(IconName::Shield, role)),
    )
}

fn recent_posts(
    info: &CardInfo,
    view: &Entity<ClientView>,
    in_dialog: bool,
    cx: &App,
) -> Option<Div> {
    if info.posts.is_empty() {
        return None;
    }
    let (owner, author) = (
        view.clone(),
        PostFilter::Author {
            key: info.key.clone(),
            name: info.name.clone(),
        },
    );
    let all = Button::new("person-posts")
        .link()
        .xsmall()
        .label(t!("profile.show_all"))
        .on_click(move |_, window, cx| {
            if in_dialog {
                window.close_dialog(cx);
            }
            owner.update(cx, |v, cx| v.show_posts_of(author.clone(), cx));
        });
    let posts = info.posts.iter().take(CARD_POSTS).map(|post| {
        tile(cx)
            .child(
                div()
                    .w_full()
                    .text_sm()
                    .overflow_hidden()
                    .text_ellipsis()
                    .line_clamp(POST_LINES)
                    .child(post.text.clone()),
            )
            .child(div().meta(cx).child(post.when.clone()))
    });
    Some(
        section()
            .child(
                h_flex()
                    .justify_between()
                    .child(title(t!("profile.recent"), cx))
                    .child(all),
            )
            .children(posts),
    )
}

/// Ob neben Baum und Verlauf noch Platz fuer die Karte ist.
fn fits_beside(window_w: f32, tree_w: f32) -> bool {
    let content = window_w - layout::APP_BAR_W - tree_w;
    !crate::dock::is_narrow(window_w) && content >= CHAT_MIN_W + CARD_W
}

impl ClientView {
    fn open_private_chat(&mut self, key: &str, name: &str, cx: &mut Context<Self>) {
        self.client.message_person(key, name);
        self.show_feature(Feature::Chat, cx);
    }

    fn show_posts_of(&mut self, author: PostFilter, cx: &mut Context<Self>) {
        self.timeline_ui.show_only(author);
        self.show_feature(Feature::Timeline, cx);
    }

    /// Mit wem man gerade privat schreibt: Fingerabdruck und Name.
    pub(super) fn private_partner(&self) -> Option<(String, String)> {
        let chat = self.client.chat();
        match chat.active_kind() {
            ConversationKind::Private(key) if self.feature == Feature::Chat => Some((
                key.clone(),
                chat.conversations()[chat.active()].name.clone(),
            )),
            _ => None,
        }
    }

    /// Holt das Profil des Gegenuebers, einmal je Wechsel.
    pub(super) fn load_partner(&mut self) {
        let partner = self.private_partner().map(|(key, _)| key);
        if partner == self.partner_card {
            return;
        }
        if let Some(key) = &partner {
            self.client.open_profile(key);
        }
        self.partner_card = partner;
    }

    /// Kopf und Inhalt eines Privatchats; `extra` steht im Kopf vor den
    /// eigenen Knoepfen.
    pub(super) fn private_page(
        &self,
        (key, name): (&str, &str),
        extra: Option<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> (AnyElement, AnyElement) {
        let width = window.viewport_size().width;
        let tree = f32::from(self.saved_tree_width(width));
        let beside = fits_beside(f32::from(width), tree);
        let narrow = crate::dock::is_narrow(f32::from(width));
        let view = cx.entity();
        let info = self.client.card_info(key, name);
        let header = header(&info, &view, extra, (beside, narrow), cx);
        let chat = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(self.chat.clone());
        let body = div()
            .flex()
            .size_full()
            .child(chat)
            .when(beside, |row| row.child(column(&info, &view, cx)));
        (header, body.into_any_element())
    }
}

/// Die grosse Karte rechts neben dem Verlauf, so hoch wie der Inhalt.
fn column(info: &CardInfo, view: &Entity<ClientView>, cx: &App) -> Div {
    let (border, fill) = palette::card(cx);
    let card = v_flex()
        .id("person-column")
        .size_full()
        .overflow_y_scroll()
        .rounded_lg()
        .border_1()
        .border_color(border)
        .bg(fill)
        .child(full_card(info, view, palette::content(cx), false, cx));
    layout::floating_bar_slot()
        .h_full()
        .w(px(CARD_W))
        .child(card)
}

/// Bild, Name und Zustand des Gegenuebers statt des Kanals. Ohne Karte
/// daneben oeffnen das Bild und ein Knopf sie als Dialog.
fn header(
    info: &CardInfo,
    view: &Entity<ClientView>,
    extra: Option<AnyElement>,
    (beside, narrow): (bool, bool),
    cx: &App,
) -> AnyElement {
    let status = match &info.place {
        Some(place) if info.presence == Presence::Online => {
            t!("profile.online_in", channel = place.channel).into_owned()
        }
        _ => info.status.clone(),
    };
    let open = {
        let (view, key, name) = (view.clone(), info.key.clone(), info.name.clone());
        move |window: &mut Window, cx: &mut App| open(&view, (&key, &name), window, cx)
    };
    let picture = user_avatar(&info.key, &info.name, px(HEADER_PICTURE), cx);
    let picture = if beside {
        picture.into_any_element()
    } else {
        let open = open.clone();
        picture
            .id("header-picture")
            .cursor_pointer()
            .on_click(move |_, window, cx| open(window, cx))
            .into_any_element()
    };
    let poke = info.client.map(|client| {
        let button = poke_button(client, &info.name, view);
        if narrow {
            button.tooltip(t!("ui_person_menu.poke"))
        } else {
            button.label(t!("ui_person_menu.poke"))
        }
    });
    layout::header_bar(narrow)
        .px(super::app_inset(narrow))
        .child(picture)
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(div().strong().truncate().child(info.name.clone()))
                .child(div().meta(cx).truncate().child(status)),
        )
        .children(extra)
        .children(poke)
        .when(!beside, |row| {
            row.child(
                Button::new("person-open")
                    .icon(IconName::User)
                    .tooltip(t!("profile.show"))
                    .on_click(move |_, window, cx| open(window, cx)),
            )
        })
        .into_any_element()
}

/// Die grosse Karte als Dialog.
struct PersonDialog {
    view: Entity<ClientView>,
    key: String,
    name: String,
    _changed: Subscription,
}

impl Render for PersonDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let info = self.view.read(cx).client.card_info(&self.key, &self.name);
        let close = div()
            .absolute()
            .top(px(CLOSE_INSET))
            .right(px(CLOSE_INSET))
            .rounded_md()
            .bg(cx.theme().popover)
            .child(
                Button::new("person-close")
                    .ghost()
                    .small()
                    .icon(IconName::X)
                    .tooltip(t!("profile.close"))
                    .on_click(|_, window, cx| window.close_dialog(cx)),
            );
        div()
            .relative()
            .w_full()
            .child(
                layout::dialog_scroll("person-dialog", window).child(full_card(
                    &info,
                    &self.view,
                    cx.theme().background,
                    true,
                    cx,
                )),
            )
            .child(close)
    }
}

pub(super) fn open(
    view: &Entity<ClientView>,
    (key, name): (&str, &str),
    window: &mut Window,
    cx: &mut App,
) {
    view.update(cx, |v, cx| {
        v.client.open_profile(key);
        v.pump(window, cx);
    });
    let content = cx.new(|cx| PersonDialog {
        view: view.clone(),
        key: key.to_owned(),
        name: name.to_owned(),
        _changed: cx.observe(view, |_, _, cx| cx.notify()),
    });
    window.open_dialog(cx, move |dialog, window, _| {
        dialog
            .close_button(false)
            .p_0()
            .w(super::dialog_w(DIALOG_W, window))
            .child(content.clone())
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_card_stands_beside_the_chat_only_with_room_for_both() {
        assert!(fits_beside(1280.0, 308.0));
        assert!(!fits_beside(1280.0, 640.0));
        assert!(!fits_beside(800.0, 240.0));
        assert!(!fits_beside(400.0, 0.0));
    }
}
