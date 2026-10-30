//! Zeichnet den Chat (wie `ChatPane.cs`): oben die Gespraeche als Chips,
//! darunter der Verlauf, gruppiert nach Absender mit Tagestrennern und der
//! Linie "Neu", die Eingabe in der Leiste unten. Das Layout des Verlaufs
//! entsteht als Liste von Eintraegen mit Hoehe ([`layout`]) und wird nur
//! neu gerechnet, wenn sich Zeilen, Breite, Gespraech oder Tag aendern.

use std::cell::RefCell;

use echo_core::text::{day_label, wrap_lines};
use echo_core::{ChatLine, ChatScope, SystemKind, starts_group};
use echo_ui::gfx::{Color, lerp};
use echo_ui::icons::Icon;
use echo_ui::input::Cursor;
use echo_ui::tokens::{self as tok, Theme};
use echo_ui::widgets::badge::{badge, badge_width};
use echo_ui::widgets::scroll::{ScrollArea, ScrollState, visible};
use echo_ui::widgets::{TextField, TextState};
use echo_ui::{Align, Ui};
use kurbo::{Point, Rect};
use time::{Date, OffsetDateTime, UtcOffset};

use super::chat::{ChatModel, ConversationKind};
use super::chrome;
use crate::units::f64_of;

pub(crate) const CHIP_ROW_H: f64 = 48.0;
const CHIP_H: f64 = 28.0;
const CHIP_PAD_X: f64 = 12.0;
const CHIP_GAP: f64 = 8.0;
const INPUT_H: f64 = 40.0;
const AVATAR_RADIUS: f64 = 16.0;
/// Der Text steht rechts vom Kreis.
const TEXT_INDENT: f64 = 2.0 * AVATAR_RADIUS + tok::M;
const NAME_GAP: f64 = 2.0;
const LINE_GAP: f64 = 4.0;
const GROUP_GAP: f64 = 16.0;
const DIVIDER_H: f64 = 20.0;
const DIVIDER_GAP: f64 = 10.0;
/// So lang laeuft die Linie "Neu" rechts hinter ihrer Beschriftung weiter.
const NEW_TAIL: f64 = 24.0;
const SYSTEM_ICON: f64 = 14.0;
const POKE_ICON: f64 = 16.0;
const POKE_ICON_GAP: f64 = tok::M_NUDGE;
/// Schmaler wird eine Textspalte nicht, auch im engsten Fenster.
const MIN_TEXT_W: f64 = 40.0;
const SEND_ICON: f64 = 16.0;

/// Was der Chat ueber Frames behaelt, das nicht Daten sind.
#[derive(Debug, Default)]
pub(crate) struct ChatView {
    pub(crate) input: TextState,
    scroll: ScrollState,
    cache: Option<Layout>,
}

#[derive(Debug)]
struct Layout {
    key: (u64, u64, usize, Date),
    entries: Vec<Entry>,
}

/// Was im Verlauf steht.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum EntryKind {
    /// Eine Nachricht; `head` mit Kreis, Name und Zeit, wenn sie eine
    /// Gruppe beginnt.
    Message {
        head: bool,
    },
    System,
    Poke,
    Day(String),
    New,
}

/// Ein Eintrag mit seinen umbrochenen Zeilen. `height` enthaelt den
/// Abstand `gap` davor.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Entry {
    pub(crate) kind: EntryKind,
    pub(crate) line: Option<ChatLine>,
    pub(crate) wrapped: Vec<String>,
    pub(crate) gap: f64,
    pub(crate) height: f64,
}

/// Was der Nutzer im Chat getan hat.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct ChatResult {
    pub(crate) send: Option<String>,
}

/// Misst Text in einem Stil; im Fenster die Schrift, in Tests eine Attrappe.
pub(crate) trait Measure {
    fn width(&mut self, text: &str, style: tok::Style) -> f64;
}

impl Measure for Ui {
    fn width(&mut self, text: &str, style: tok::Style) -> f64 {
        self.text_width(text, style)
    }
}

impl ChatView {
    /// Zeichnet Chips und Verlauf in `r`, die Eingabe in die Leiste `bar`.
    pub(crate) fn show(
        &mut self,
        ui: &mut Ui,
        r: Rect,
        bar: Rect,
        chat: &mut ChatModel,
        connected: bool,
        offset: UtcOffset,
    ) -> ChatResult {
        ui.push_id("chat");
        let chips = Rect::new(r.x0, r.y0, r.x1, r.y0 + CHIP_ROW_H);
        if let Some(i) = chip_row(ui, chips, chat) {
            chat.activate(i);
            self.scroll.stick_to_bottom = true;
        }
        let log = Rect::new(r.x0, chips.y1, r.x1, r.y1);
        self.log(ui, log, chat, offset);
        let input = Rect::new(
            bar.x0,
            bar.center().y - INPUT_H / 2.0,
            bar.x1,
            bar.center().y + INPUT_H / 2.0,
        );
        let send = self.composer(ui, input, chat, connected);
        if send.is_some() {
            self.scroll.stick_to_bottom = true;
        }
        ui.pop_id();
        ChatResult { send }
    }

    fn log(&mut self, ui: &mut Ui, r: Rect, chat: &ChatModel, offset: UtcOffset) {
        let area = ScrollArea::begin(ui, r, &mut self.scroll, "log");
        let content = area.content();
        let width = content.width() - tok::XS;
        let today = OffsetDateTime::now_utc().to_offset(offset).date();
        let key = (chat.revision(), width.to_bits(), chat.active(), today);
        if self.cache.as_ref().is_none_or(|c| c.key != key) {
            let entries = layout(ui, chat, width, offset, today);
            self.cache = Some(Layout { key, entries });
        }
        let mut y = content.y0;
        let mut total = 0.0;
        if let Some(cache) = &self.cache {
            for entry in &cache.entries {
                if visible(ui, y, y + entry.height) {
                    draw_entry(ui, content.x0, y, width, entry, offset);
                }
                y += entry.height;
                total += entry.height;
            }
        }
        area.end(ui, &mut self.scroll, total);
    }

    fn composer(
        &mut self,
        ui: &mut Ui,
        r: Rect,
        chat: &ChatModel,
        connected: bool,
    ) -> Option<String> {
        let placeholder = if connected {
            match chat.active_kind() {
                ConversationKind::Private(_) => {
                    format!("Nachricht an {}", chat.conversations()[chat.active()].name)
                }
                ConversationKind::Channel => "Nachricht an den Kanal".to_owned(),
                ConversationKind::Server => "Nachricht an den Server".to_owned(),
            }
        } else {
            "Nicht verbunden".to_owned()
        };
        let send = Rect::new(r.x1 - INPUT_H, r.y0, r.x1, r.y1);
        let field = Rect::new(r.x0, r.y0, send.x0 - tok::S, r.y1);
        let response = TextField {
            key: Some("chatinput"),
            disabled: !connected,
            ..TextField::new(&placeholder)
        }
        .show(ui, field, &mut self.input);
        let ready = connected && !self.input.text().trim().is_empty();
        let clicked = send_button(ui, send, ready);
        if (response.submitted || clicked) && ready {
            let text = self.input.text().trim().to_owned();
            self.input.set_text("");
            return Some(text);
        }
        None
    }
}

/// Die Chips; liefert das angeklickte Gespraech.
fn chip_row(ui: &mut Ui, r: Rect, chat: &ChatModel) -> Option<usize> {
    let mut picked = None;
    let mut x = r.x0;
    let cy = r.center().y;
    for (i, c) in chat.conversations().iter().enumerate() {
        let private = matches!(c.kind, ConversationKind::Private(_));
        let style = if private {
            tok::CAPTION1_STRONG
        } else {
            tok::CAPTION1
        };
        let mut w = 2.0 * CHIP_PAD_X + ui.text_width(&c.name, style);
        if c.unread > 0 {
            w += tok::S_NUDGE + badge_width(ui, c.unread);
        }
        if x + w > r.x1 {
            break;
        }
        let chip = Rect::new(x, cy - CHIP_H / 2.0, x + w, cy + CHIP_H / 2.0);
        if chip_button(ui, chip, &c.name, style, c.unread, i == chat.active(), i) {
            picked = Some(i);
        }
        x += w + CHIP_GAP;
    }
    picked
}

fn chip_button(
    ui: &mut Ui,
    r: Rect,
    name: &str,
    style: tok::Style,
    unread: u32,
    active: bool,
    index: usize,
) -> bool {
    let t = ui.theme;
    let id = Ui::hash_int(ui.id("chip"), u64::try_from(index).unwrap_or(u64::MAX));
    let over = ui.hit(r);
    let h = ui.hover(id, over);
    let (bg, fg, stroke) = if active {
        (t.brand_bg2, t.brand_fg2, t.brand_stroke2)
    } else {
        (
            lerp(t.neutral_bg1, t.neutral_bg1_hover, h),
            t.neutral_fg1,
            t.stroke1,
        )
    };
    ui.fill(r, bg, CHIP_H / 2.0);
    ui.stroke(r, stroke, CHIP_H / 2.0, tok::STROKE_THIN);
    let x = r.x0 + CHIP_PAD_X;
    ui.text_in(r, x, name, style, fg, Align::Left);
    if unread > 0 {
        let bx = x + ui.text_width(name, style) + tok::S_NUDGE;
        badge(ui, bx, r.center().y, unread);
    }
    if over {
        ui.set_cursor(Cursor::Hand);
    }
    ui.clicked(r)
}

/// Der eine betonte Knopf neben der Eingabe.
fn send_button(ui: &mut Ui, r: Rect, enabled: bool) -> bool {
    let t = ui.theme;
    let id = ui.id("send");
    let over = enabled && ui.hit(r);
    let focused = ui.focusable(id, r, !enabled);
    let h = ui.hover(id, over);
    let bg = if !enabled {
        t.neutral_bg4
    } else if over && ui.input.left_down {
        t.brand_bg_pressed
    } else {
        lerp(t.brand_bg, t.brand_bg_hover, h)
    };
    ui.fill(r, bg, tok::R_MEDIUM);
    let fg = if enabled {
        t.neutral_fg_on_brand
    } else {
        t.neutral_fg_disabled
    };
    ui.icon_in(Icon::Send, r, SEND_ICON, fg);
    if focused && ui.focus_visible() {
        ui.focus_ring(r, tok::R_MEDIUM);
    }
    if over {
        ui.set_cursor(Cursor::Hand);
    }
    enabled && (ui.clicked(r) || ui.activated(id))
}

fn local(time: std::time::SystemTime, offset: UtcOffset) -> OffsetDateTime {
    OffsetDateTime::from(time).to_offset(offset)
}

fn clock(line: &ChatLine, offset: UtcOffset) -> String {
    let t = local(line.time, offset);
    format!("{:02}:{:02}", t.hour(), t.minute())
}

/// Die Eintraege des offenen Gespraechs fuer die Breite `width`.
pub(crate) fn layout(
    m: &mut impl Measure,
    chat: &ChatModel,
    width: f64,
    offset: UtcOffset,
    today: Date,
) -> Vec<Entry> {
    let mut entries = Vec::new();
    let text_w = (width - TEXT_INDENT).max(MIN_TEXT_W);
    let mut previous: Option<&ChatLine> = None;
    for (key, line) in chat.visible() {
        let day = local(line.time, offset).date();
        let mut divided = false;
        if previous.is_none_or(|p| local(p.time, offset).date() != day) {
            divider(&mut entries, EntryKind::Day(day_label(day, today)));
            divided = true;
        }
        if chat.new_since() == Some(key) {
            divider(&mut entries, EntryKind::New);
            divided = true;
        }
        let head = divided || starts_group(previous, line);
        let gap = if divided {
            DIVIDER_GAP
        } else if head {
            GROUP_GAP
        } else {
            LINE_GAP
        };
        entries.push(entry(m, line, head, gap, text_w, width, offset));
        previous = Some(line);
    }
    entries
}

fn divider(entries: &mut Vec<Entry>, kind: EntryKind) {
    let gap = if entries.is_empty() { 0.0 } else { GROUP_GAP };
    entries.push(Entry {
        kind,
        line: None,
        wrapped: Vec::new(),
        gap,
        height: gap + DIVIDER_H,
    });
}

fn entry(
    m: &mut impl Measure,
    line: &ChatLine,
    head: bool,
    gap: f64,
    text_w: f64,
    width: f64,
    offset: UtcOffset,
) -> Entry {
    let (kind, wrapped, height) = if line.kind == Some(SystemKind::Poke) {
        let text = format!("{} {}", line.from, line.text);
        let time_w = m.width(&clock(line, offset), tok::CAPTION1);
        let room =
            (width - TEXT_INDENT - 2.0 * tok::M - POKE_ICON - POKE_ICON_GAP - tok::S - time_w)
                .max(MIN_TEXT_W);
        let wrapped = wrap(m, tok::BODY1, &text, room);
        let h = f64_of(wrapped.len()) * tok::BODY1.line_height + 2.0 * tok::S;
        (EntryKind::Poke, wrapped, h)
    } else if line.archive.scope == ChatScope::System {
        let text = format!("{} · {}", line.text, clock(line, offset));
        let room = text_w - SYSTEM_ICON - tok::S;
        let wrapped = wrap(m, tok::CAPTION1, &text, room);
        let h = f64_of(wrapped.len()) * tok::CAPTION1.line_height;
        (EntryKind::System, wrapped, h)
    } else {
        let wrapped = if line.text.is_empty() {
            Vec::new()
        } else {
            wrap(m, tok::BODY1, &line.text, text_w)
        };
        let head_h = if head {
            tok::BODY1.line_height + NAME_GAP
        } else {
            0.0
        };
        let h = f64_of(wrapped.len()) * tok::BODY1.line_height + head_h;
        (EntryKind::Message { head }, wrapped, h)
    };
    Entry {
        kind,
        line: Some(line.clone()),
        wrapped,
        gap,
        height: gap + height,
    }
}

/// Bricht `text` auf `width` um. Der Umbruch in echo-core misst in `f32`
/// ueber `&self`; die Oberflaeche misst mit `&mut`, daher die Zelle.
pub(crate) fn wrap(m: &mut impl Measure, style: tok::Style, text: &str, width: f64) -> Vec<String> {
    let m = RefCell::new(m);
    #[allow(clippy::cast_possible_truncation)] // Pixel passen in f32.
    let measure = |s: &str| m.borrow_mut().width(s, style) as f32;
    #[allow(clippy::cast_possible_truncation)]
    let width = width as f32;
    wrap_lines(text, &measure, width)
        .into_iter()
        .map(|l| text[l.range()].to_owned())
        .collect()
}

fn draw_entry(ui: &mut Ui, x: f64, y: f64, width: f64, entry: &Entry, offset: UtcOffset) {
    let t = ui.theme;
    let y = y + entry.gap;
    let text_left = x + TEXT_INDENT;
    let body = Rect::new(x, y, x + width, y + DIVIDER_H);
    let Some(line) = &entry.line else {
        match &entry.kind {
            EntryKind::Day(label) => divider_line(ui, body, label, t.stroke2, t.neutral_fg3, true),
            _ => divider_line(ui, body, "Neu", t.brand_bg, t.brand_fg1, false),
        }
        return;
    };
    match entry.kind {
        EntryKind::System => system_line(ui, text_left, y, x + width, entry, line),
        EntryKind::Poke => {
            let r = Rect::new(text_left, y, x + width, y + entry.height - entry.gap);
            poke_line(ui, r, entry, line, offset);
        }
        EntryKind::Message { head } => {
            message(ui, x, y, width, entry, line, head, offset);
        }
        EntryKind::Day(_) | EntryKind::New => {}
    }
}

// Lage, Breite, Eintrag und Zeile gehoeren zusammen; ein Struct dafuer
// waere nur ein Umweg.
#[allow(clippy::too_many_arguments)]
fn message(
    ui: &mut Ui,
    x: f64,
    mut y: f64,
    width: f64,
    entry: &Entry,
    line: &ChatLine,
    head: bool,
    offset: UtcOffset,
) {
    let t = ui.theme;
    let text_left = x + TEXT_INDENT;
    let lh = tok::BODY1.line_height;
    if head {
        let center = Point::new(x + AVATAR_RADIUS, y + AVATAR_RADIUS);
        chrome::avatar(ui, center, AVATAR_RADIUS, &line.from, &line.from, 0.0, 1.0);
        let row = Rect::new(text_left, y, x + width, y + lh);
        let fg = if line.own { t.brand_fg2 } else { t.neutral_fg1 };
        ui.text_in(
            row,
            text_left,
            &line.from,
            tok::BODY1_STRONG,
            fg,
            Align::Left,
        );
        let after = text_left + ui.text_width(&line.from, tok::BODY1_STRONG) + tok::S;
        ui.text_in(
            row,
            after,
            &clock(line, offset),
            tok::CAPTION1,
            t.neutral_fg3,
            Align::Left,
        );
        y += lh + NAME_GAP;
    }
    for (i, text) in entry.wrapped.iter().enumerate() {
        let top = y + f64_of(i) * lh;
        let row = Rect::new(text_left, top, x + width, top + lh);
        ui.text_in(row, text_left, text, tok::BODY1, t.neutral_fg1, Align::Left);
    }
}

/// Klein und grau mit einem Symbol davor, das die Art zeigt (echo-110).
fn system_line(ui: &mut Ui, left: f64, y: f64, right: f64, entry: &Entry, line: &ChatLine) {
    let t = ui.theme;
    let lh = tok::CAPTION1.line_height;
    let (icon, color) = system_icon(line.kind.unwrap_or(SystemKind::Info), &t);
    ui.icon(
        icon,
        Point::new(left, y + (lh - SYSTEM_ICON) / 2.0),
        SYSTEM_ICON,
        color,
    );
    let text_left = left + SYSTEM_ICON + tok::S;
    for (i, text) in entry.wrapped.iter().enumerate() {
        let top = y + f64_of(i) * lh;
        let row = Rect::new(text_left, top, right, top + lh);
        ui.text_in(
            row,
            text_left,
            text,
            tok::CAPTION1,
            t.neutral_fg3,
            Align::Left,
        );
    }
}

fn system_icon(kind: SystemKind, t: &Theme) -> (Icon, Color) {
    match kind {
        SystemKind::Join => (Icon::SignIn, t.success),
        SystemKind::Leave => (Icon::SignOut, t.neutral_fg3),
        SystemKind::Away => (Icon::Moon, t.neutral_fg3),
        SystemKind::Error => (Icon::Alert, t.danger_fg1),
        SystemKind::Poke => (Icon::Bell, t.notice_fg),
        SystemKind::Info => (Icon::Info, t.neutral_fg3),
    }
}

/// Anstupsen meint dich direkt: gelbe Zeile mit Glocke, der Absender fett,
/// die Uhrzeit rechts.
fn poke_line(ui: &mut Ui, r: Rect, entry: &Entry, line: &ChatLine, offset: UtcOffset) {
    let t = ui.theme;
    let lh = tok::BODY1.line_height;
    ui.fill(r, t.notice_bg, tok::R_LARGE);
    let top = r.y0 + tok::S;
    ui.icon(
        Icon::Bell,
        Point::new(r.x0 + tok::M, top + (lh - POKE_ICON) / 2.0),
        POKE_ICON,
        t.notice_fg,
    );
    let time_right = r.x1 - tok::M;
    let time_row = Rect::new(r.x0, top, time_right, top + lh);
    ui.text_in(
        time_row,
        time_right,
        &clock(line, offset),
        tok::CAPTION1,
        t.neutral_fg3,
        Align::Right,
    );
    let text_left = r.x0 + tok::M + POKE_ICON + POKE_ICON_GAP;
    for (i, text) in entry.wrapped.iter().enumerate() {
        let y = top + f64_of(i) * lh;
        let row = Rect::new(text_left, y, time_right, y + lh);
        if i == 0
            && let Some(rest) = text.strip_prefix(line.from.as_str())
        {
            ui.text_in(
                row,
                text_left,
                &line.from,
                tok::BODY1_STRONG,
                t.neutral_fg1,
                Align::Left,
            );
            let after = text_left + ui.text_width(&line.from, tok::BODY1_STRONG);
            ui.text_in(row, after, rest, tok::BODY1, t.neutral_fg1, Align::Left);
        } else {
            ui.text_in(row, text_left, text, tok::BODY1, t.neutral_fg1, Align::Left);
        }
    }
}

/// Eine Linie mit Beschriftung: mittig fuer Tage, rechts fuer "Neu".
fn divider_line(ui: &mut Ui, r: Rect, label: &str, line: Color, text: Color, centred: bool) {
    let style = tok::CAPTION1_STRONG;
    let w = ui.text_width(label, style);
    let cy = r.center().y;
    if centred {
        let left = r.center().x - w / 2.0 - tok::M;
        let right = r.center().x + w / 2.0 + tok::M;
        ui.fill(Rect::new(r.x0, cy, left, cy + 1.0), line, 0.0);
        ui.fill(Rect::new(right, cy, r.x1, cy + 1.0), line, 0.0);
        ui.text_in(r, r.center().x, label, style, text, Align::Center);
    } else {
        let label_left = r.x1 - NEW_TAIL - w - tok::M;
        ui.fill(
            Rect::new(r.x0, cy, label_left - tok::M, cy + 1.0),
            line,
            0.0,
        );
        ui.text_in(r, label_left, label, style, text, Align::Left);
        ui.fill(Rect::new(r.x1 - NEW_TAIL, cy, r.x1, cy + 1.0), line, 0.0);
    }
}

#[cfg(test)]
mod tests {
    use echo_core::ChatArchive;

    use super::*;
    use crate::app::chat::LineKey;
    use crate::demo;

    /// Jedes Zeichen 8 Pixel breit.
    struct Fixed;

    impl Measure for Fixed {
        fn width(&mut self, text: &str, _style: tok::Style) -> f64 {
            f64_of(text.chars().count()) * 8.0
        }
    }

    fn today() -> Date {
        OffsetDateTime::now_utc().date()
    }

    #[test]
    fn days_groups_and_new_line_in_the_layout() {
        let mut chat = ChatModel::default();
        chat.set_current_channel(5);
        chat.load(demo::history());
        for line in demo::unread() {
            chat.add(line);
        }
        let entries = layout(&mut Fixed, &chat, 600.0, UtcOffset::UTC, today());
        let kinds: Vec<_> = entries.iter().map(|e| e.kind.clone()).collect();
        assert!(
            matches!(kinds[0], EntryKind::Day(ref d) if d == "Gestern"),
            "{kinds:?}"
        );
        assert!(
            kinds
                .iter()
                .any(|k| matches!(k, EntryKind::Day(d) if d == "Heute"))
        );
        assert!(kinds.contains(&EntryKind::Poke));
        assert!(kinds.contains(&EntryKind::System));
        // Sylvanas schreibt zweimal hintereinander: nur der erste hat Kopf.
        let sylvanas: Vec<_> = entries
            .iter()
            .filter(|e| e.line.as_ref().is_some_and(|l| l.from == "Sylvanas"))
            .map(|e| e.kind.clone())
            .collect();
        assert_eq!(
            sylvanas,
            [
                EntryKind::Message { head: true },
                EntryKind::Message { head: false }
            ]
        );
        let long = entries
            .iter()
            .find(|e| {
                e.line
                    .as_ref()
                    .is_some_and(|l| l.text.starts_with("Mein Mikro"))
            })
            .unwrap();
        assert!(long.wrapped.len() > 1, "lange Zeilen brechen um");
        assert!(entries[0].gap.abs() < f64::EPSILON);
    }

    #[test]
    fn the_new_line_stands_before_the_first_unread() {
        let mut chat = ChatModel::default();
        chat.add(ChatLine {
            seq: 7,
            ..ChatLine {
                archive: ChatArchive::server(),
                from: "Anduin".into(),
                ..ChatLine::system(SystemKind::Info, "hallo")
            }
        });
        chat.activate(1);
        let entries = layout(&mut Fixed, &chat, 600.0, UtcOffset::UTC, today());
        let kinds: Vec<_> = entries.iter().map(|e| e.kind.clone()).collect();
        assert_eq!(kinds[1], EntryKind::New, "{kinds:?}");
        assert_eq!(
            chat.new_since(),
            Some(&LineKey::Archived(ChatArchive::server(), 7))
        );
    }

    #[test]
    fn system_icons_carry_their_meaning() {
        let t = Theme::LIGHT;
        assert_eq!(system_icon(SystemKind::Join, &t), (Icon::SignIn, t.success));
        assert_eq!(system_icon(SystemKind::Error, &t).0, Icon::Alert);
        assert_eq!(system_icon(SystemKind::Leave, &t).0, Icon::SignOut);
        assert_eq!(system_icon(SystemKind::Away, &t).0, Icon::Moon);
        assert_eq!(system_icon(SystemKind::Poke, &t).0, Icon::Bell);
        assert_eq!(system_icon(SystemKind::Info, &t).0, Icon::Info);
    }
}
