//! Der rechte Bereich: ohne Verbindung die Begruessung mit den Favoriten
//! als Karten (wie `WelcomePane.cs`), verbunden der Kopf des eigenen Kanals
//! (wie `ChannelHeader.cs`) mit Pfad, Thema und den Leuten darin.

use echo_core::{ClientInfo, ServerSnapshot, clients_in, path_to};
use echo_storage::Favorite;
use echo_ui::gfx::lerp;
use echo_ui::input::Cursor;
use echo_ui::tokens as tok;
use echo_ui::widgets::Button;
use echo_ui::widgets::badge::tile;
use echo_ui::{Align, Ui};
use kurbo::{Point, Rect};

use super::chrome;
use super::server_tree::avatar_key;
use crate::units::f64_of;

const WELCOME_W: f64 = 520.0;
const CARD_H: f64 = 64.0;
const CARD_TILE: f64 = 40.0;
const MAX_CARDS: usize = 5;
const WELCOME_BUTTON_H: f64 = 36.0;

pub(crate) const CHANNEL_HEADER_H: f64 = 64.0;
const STACK_RADIUS: f64 = 12.0;
const STACK_OVERLAP: f64 = 6.0;
/// Der weisse Rand, der Kreise im Stapel trennt.
const STACK_RIM: f64 = 2.0;
const STACK_MAX: usize = 4;
/// Unter dieser Breite fehlt der Kreis-Stapel (Board "Schmal").
const MIN_WIDTH_FOR_STACK: f64 = 640.0;

/// Was auf der Begruessung gewollt ist.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct WelcomeResult {
    pub(crate) connect: Option<Favorite>,
    pub(crate) open_connect: bool,
}

pub(crate) fn welcome(ui: &mut Ui, r: Rect, favorites: &[Favorite]) -> WelcomeResult {
    let t = ui.theme;
    let mut res = WelcomeResult::default();
    ui.push_id("welcome");
    ui.fill(r, t.neutral_bg2, 0.0);
    let cards = &favorites[..favorites.len().min(MAX_CARDS)];
    let title_h = tok::TITLE2.line_height + tok::XS + tok::BODY1.line_height;
    let height =
        title_h + tok::XL + f64_of(cards.len()) * (CARD_H + tok::S) + tok::M + WELCOME_BUTTON_H;
    let width = WELCOME_W.min(r.width() - 2.0 * tok::XXL);
    let left = r.center().x - width / 2.0;
    let mut y = (r.y0 + tok::XXL).max(r.center().y - height / 2.0);
    let row = Rect::new(left, y, left + width, y + tok::TITLE2.line_height);
    ui.text_in(
        row,
        left,
        "Mit einem Server verbinden",
        tok::TITLE2,
        t.neutral_fg1,
        Align::Left,
    );
    y += tok::TITLE2.line_height + tok::XS;
    let hint = "Adresse des echo-Servers, etwa echo://host oder host:port.";
    let hint = ui.ellipsize(hint, tok::BODY1, width).into_owned();
    let row = Rect::new(left, y, left + width, y + tok::BODY1.line_height);
    ui.text_in(row, left, &hint, tok::BODY1, t.neutral_fg3, Align::Left);
    y += tok::BODY1.line_height + tok::XL;
    for (i, f) in cards.iter().enumerate() {
        if card(ui, Rect::new(left, y, left + width, y + CARD_H), f, i) {
            res.connect = Some(f.clone());
        }
        y += CARD_H + tok::S;
    }
    y += tok::M - tok::S;
    let new = Button::primary("Neuer Server …");
    let w = new.measure(ui).width + 2.0 * tok::L;
    res.open_connect = new.show(ui, Rect::new(left, y, left + w, y + WELCOME_BUTTON_H));
    ui.pop_id();
    res
}

/// Eine Karte je Favorit; ein Klick verbindet.
fn card(ui: &mut Ui, r: Rect, f: &Favorite, index: usize) -> bool {
    let t = ui.theme;
    let id = Ui::hash_int(ui.id("fav"), u64::try_from(index).unwrap_or(u64::MAX));
    let over = ui.hit(r);
    let focused = ui.focusable(id, r, false);
    let h = ui.hover(id, over);
    let bg = if over && ui.input.left_down {
        t.neutral_bg1_pressed
    } else {
        lerp(t.neutral_bg1, t.neutral_bg1_hover, h)
    };
    ui.fill(r, bg, tok::R_XLARGE);
    let stroke = if h > 0.5 { t.stroke1 } else { t.stroke2 };
    ui.stroke(r, stroke, tok::R_XLARGE, tok::STROKE_THIN);
    let cy = r.center().y;
    let tile_r = Rect::new(
        r.x0 + tok::M,
        cy - CARD_TILE / 2.0,
        r.x0 + tok::M + CARD_TILE,
        cy + CARD_TILE / 2.0,
    );
    let color = if index == 0 {
        t.brand_bg
    } else {
        tok::AVATAR_COLORS[usize::from(echo_core::avatar_color(&f.address))]
    };
    tile(ui, tile_r, &chrome::initials(&f.name), color);
    let action = "Verbinden";
    let action_w = ui.text_width(action, tok::CAPTION1_STRONG);
    ui.text_in(
        r,
        r.x1 - tok::L,
        action,
        tok::CAPTION1_STRONG,
        t.brand_fg1,
        Align::Right,
    );
    let text = Rect::new(
        tile_r.x1 + tok::M,
        r.y0,
        r.x1 - tok::L - action_w - tok::M,
        r.y1,
    );
    let (name_st, line_st) = (tok::BODY1_STRONG, tok::CAPTION1);
    let top = cy - f64::midpoint(name_st.line_height, line_st.line_height);
    let name = ui.ellipsize(&f.name, name_st, text.width()).into_owned();
    let row = Rect::new(text.x0, top, text.x1, top + name_st.line_height);
    ui.text_in(row, text.x0, &name, name_st, t.neutral_fg1, Align::Left);
    let detail = format!("{} · als {}", f.address, f.nickname);
    let detail = ui.ellipsize(&detail, line_st, text.width()).into_owned();
    let row = Rect::new(text.x0, row.y1, text.x1, row.y1 + line_st.line_height);
    ui.text_in(row, text.x0, &detail, line_st, t.neutral_fg3, Align::Left);
    if focused && ui.focus_visible() {
        ui.focus_ring(r, tok::R_XLARGE);
    }
    if over {
        ui.set_cursor(Cursor::Hand);
    }
    ui.clicked(r) || ui.activated(id)
}

/// Der Kopf ueber dem Chat: wo man ist, das Thema, wer drin ist.
pub(crate) fn channel_header(ui: &mut Ui, r: Rect, snapshot: &ServerSnapshot) {
    let Some(own) = snapshot.own_channel() else {
        return;
    };
    let t = ui.theme;
    ui.push_id("channelheader");
    ui.fill(Rect::new(r.x0, r.y1 - 1.0, r.x1, r.y1), t.stroke2, 0.0);
    let members = clients_in(&snapshot.clients, own.id);
    let mut right = r.x1 - tok::XXL;
    let count = if own.max_clients >= 0 {
        format!("{}/{}", members.len(), own.max_clients)
    } else {
        members.len().to_string()
    };
    ui.text_in(r, right, &count, tok::CAPTION1, t.neutral_fg3, Align::Right);
    right -= ui.text_width(&count, tok::CAPTION1) + tok::S;
    if r.width() >= MIN_WIDTH_FOR_STACK {
        right = stack(ui, right, r.center().y, &members) - tok::L;
    }
    let left = r.x0 + tok::XXL;
    let (title_st, topic_st) = (tok::SUBTITLE2, tok::CAPTION1);
    let topic = own.topic.as_deref().filter(|s| !s.is_empty());
    let top = if topic.is_some() {
        r.center().y - f64::midpoint(title_st.line_height, topic_st.line_height)
    } else {
        r.center().y - title_st.line_height / 2.0
    };
    let title_row = Rect::new(left, top, right, top + title_st.line_height);
    let mut parents: Vec<&str> = path_to(snapshot, own.id)
        .iter()
        .map(|c| c.display_name())
        .collect();
    parents.pop();
    let mut name_left = left;
    if !parents.is_empty() {
        let path = format!("{} / ", parents.join(" / "));
        let w = ui
            .text_width(&path, tok::BODY2)
            .min(title_row.width() / 2.0);
        let shown = ui.ellipsize(&path, tok::BODY2, w).into_owned();
        ui.text_in(
            title_row,
            left,
            &shown,
            tok::BODY2,
            t.neutral_fg3,
            Align::Left,
        );
        name_left += w;
    }
    let name = ui
        .ellipsize(own.display_name(), title_st, title_row.x1 - name_left)
        .into_owned();
    ui.text_in(
        title_row,
        name_left,
        &name,
        title_st,
        t.neutral_fg1,
        Align::Left,
    );
    if let Some(topic) = topic {
        let row = Rect::new(
            left,
            title_row.y1,
            right,
            title_row.y1 + topic_st.line_height,
        );
        let shown = ui
            .ellipsize(&format!("Thema: {topic}"), topic_st, row.width())
            .into_owned();
        ui.text_in(row, left, &shown, topic_st, t.neutral_fg3, Align::Left);
    }
    ui.pop_id();
}

/// Die ersten Kreise der Leute im Kanal, rechtsbuendig; liefert die linke Kante.
fn stack(ui: &mut Ui, right: f64, cy: f64, members: &[&ClientInfo]) -> f64 {
    let rim = ui.theme.neutral_bg1;
    let shown = &members[..members.len().min(STACK_MAX)];
    let mut x = right - STACK_RADIUS;
    for client in shown.iter().rev() {
        ui.circle(Point::new(x, cy), STACK_RADIUS + STACK_RIM, rim);
        chrome::avatar(
            ui,
            Point::new(x, cy),
            STACK_RADIUS,
            avatar_key(client),
            &client.name,
            0.0,
            1.0,
        );
        x -= 2.0 * STACK_RADIUS - STACK_OVERLAP;
    }
    x + STACK_RADIUS - STACK_OVERLAP
}
