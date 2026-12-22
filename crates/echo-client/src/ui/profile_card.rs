//! Die Profilkarte (echo-42): Banner in der Farbe der Person, das Bild halb
//! darueber, Name und Zustand. Dieselben Teile zeichnen die Vorschau im
//! eigenen Profil, die Karte beim Zeigen und die grosse im Privatchat.

use std::path::Path;

use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::{
    App, Background, Div, FontWeight, Hsla, ParentElement as _, Pixels, Styled as _, div,
    linear_color_stop, linear_gradient, prelude::FluentBuilder as _, px, rgb,
};

use super::portraits;
use super::typography::Typography as _;
use super::user_avatar::{user_avatar, user_circle};
use crate::client::Presence;
use crate::profile_card::CardInfo;

/// Breite der Karte beim Zeigen und im Privatchat.
pub(super) const CARD_W: f32 = 300.0;
/// Innenabstand links, rechts und unten.
pub(super) const CARD_PAD: f32 = 16.0;
/// Rand in der Farbe der Karte, der das Bild vom Banner loest.
const PICTURE_RING: f32 = 4.0;
const STATUS_DOT: f32 = 14.0;
const STATUS_RING: f32 = 3.0;
/// Der Banner laeuft von links dunkel zur Farbe der Person.
const BANNER_ANGLE: f32 = 100.0;
const BANNER_SHADE: f32 = 0.45;
/// Ohne Profilfarbe: grau, aber noch als Banner zu erkennen.
const PLAIN_BANNER_OPACITY: f32 = 0.25;

/// Masse der Karte: klein beim Zeigen, gross im Privatchat.
#[derive(Debug, Clone, Copy)]
pub(super) struct CardSize {
    banner: f32,
    picture: f32,
    name: f32,
}

/// Im Privatchat und im Dialog.
pub(super) const LARGE: CardSize = CardSize {
    banner: 84.0,
    picture: 80.0,
    name: 20.0,
};

pub(super) const SMALL: CardSize = CardSize {
    banner: 60.0,
    picture: 64.0,
    name: 16.0,
};

/// Welches Bild die Karte zeigt.
#[derive(Debug, Clone, Copy)]
pub(super) enum Picture<'a> {
    /// Das, das auf dem Server liegt.
    Current,
    /// Ein noch nicht gespeichertes.
    File(&'a Path),
    /// Keins, also der Farbkreis.
    Missing,
}

/// Das Bild einer Person nach Wahl.
pub(super) fn picture(
    (key, name): (&str, &str),
    picture: Picture<'_>,
    size: Pixels,
    cx: &App,
) -> Div {
    match picture {
        Picture::Current => user_avatar(key, name, size, cx),
        Picture::Missing => user_circle(name, size, cx),
        Picture::File(path) => div()
            .size(size)
            .flex_none()
            .child(portraits::round(path.to_owned(), size)),
    }
}

/// Flaeche, Rand und Rundung der Karte.
pub(super) fn frame(cx: &App) -> Div {
    v_flex()
        .overflow_hidden()
        .rounded_lg()
        .border_1()
        .border_color(cx.theme().border)
        // Was die Karte umgibt, soll nicht durchschlagen: im Baum sind Namen
        // einzeilig und fett.
        .whitespace_normal()
        .font_weight(FontWeight::NORMAL)
        .text_base()
        .bg(cx.theme().popover)
        .text_color(cx.theme().popover_foreground)
}

/// Banner, Bild, Name und Zustand; `face` ist die Flaeche darunter.
pub(super) fn head(
    info: &CardInfo,
    shown: Picture<'_>,
    size: CardSize,
    face: Hsla,
    cx: &App,
) -> Div {
    let ringed = size.picture + 2.0 * PICTURE_RING;
    let portrait = div()
        .absolute()
        .top(px(size.banner - ringed / 2.0))
        .left(px(CARD_PAD - PICTURE_RING))
        .size(px(ringed))
        .p(px(PICTURE_RING))
        .rounded_full()
        .bg(face)
        .child(picture(
            (&info.key, &info.name),
            shown,
            px(size.picture),
            cx,
        ))
        .child(status_dot(info.presence, face, cx));
    v_flex()
        .relative()
        .w_full()
        .child(
            div()
                .w_full()
                .h(px(size.banner))
                // GPUI schneidet nur rechteckig ab, nicht an der Rundung.
                .rounded_t_lg()
                .bg(banner(info.color, cx)),
        )
        .child(portrait)
        .child(
            v_flex()
                .w_full()
                .pt(px(ringed / 2.0 + PICTURE_RING))
                .px(px(CARD_PAD))
                .child(
                    div()
                        .strong()
                        .text_size(px(size.name))
                        .truncate()
                        .child(info.name.clone()),
                )
                .child(div().meta(cx).truncate().child(info.status.clone())),
        )
}

/// "Ueber mich" oder der Kreisel, solange der Server noch nicht antwortete.
pub(super) fn bio(info: &CardInfo) -> Option<Div> {
    if info.loading {
        return Some(div().child(Spinner::new()));
    }
    (!info.bio.is_empty()).then(|| div().w_full().text_sm().child(info.bio.clone()))
}

fn banner(color: Option<[u8; 3]>, cx: &App) -> Background {
    let Some([r, g, b]) = color else {
        return cx
            .theme()
            .muted_foreground
            .opacity(PLAIN_BANNER_OPACITY)
            .into();
    };
    let color: Hsla = rgb(u32::from_be_bytes([0, r, g, b])).into();
    let shade = Hsla {
        l: color.l * BANNER_SHADE,
        ..color
    };
    linear_gradient(
        BANNER_ANGLE,
        linear_color_stop(shade, 0.),
        linear_color_stop(color, 1.),
    )
}

/// Gruen, gelb oder grau unten rechts am Bild.
fn status_dot(presence: Presence, ring: Hsla, cx: &App) -> Div {
    let color = match presence {
        Presence::Online => cx.theme().success,
        Presence::Away => cx.theme().warning,
        Presence::Offline => cx.theme().muted_foreground,
    };
    div()
        .absolute()
        .bottom(px(PICTURE_RING - STATUS_RING))
        .right(px(PICTURE_RING - STATUS_RING))
        .size(px(STATUS_DOT + 2.0 * STATUS_RING))
        .p(px(STATUS_RING))
        .rounded_full()
        .bg(ring)
        .child(div().size_full().rounded_full().bg(color))
}

/// Die kleine Karte ohne Knoepfe, wie andere sie beim Zeigen sehen.
pub(super) fn preview(info: &CardInfo, shown: Picture<'_>, cx: &App) -> Div {
    frame(cx)
        .w_full()
        .pb(px(CARD_PAD))
        .child(head(info, shown, SMALL, cx.theme().popover, cx))
        .when_some(bio(info), |card, bio| {
            card.child(div().px(px(CARD_PAD)).pt_3().child(bio))
        })
}
