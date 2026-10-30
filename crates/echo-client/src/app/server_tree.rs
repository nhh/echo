//! Der Serverbaum (wie `ServerTree.cs`): Kanaele in Serverreihenfolge,
//! verschachtelt, darunter die Leute darin. Kreise mit Initiale und
//! Sprechring, Zeichen statt rotem Text, der eigene Kanal hinterlegt,
//! Spacer ohne Text als Linie. Die Zeilen entstehen zuerst als Liste
//! ([`rows`]), dann werden sie gezeichnet; so lassen sich Aufklappen und
//! Tastatur ohne Bild pruefen. Ausgabe sind Absichten, die App fuehrt sie aus.

use std::collections::HashSet;

use echo_core::{ChannelInfo, ClientInfo, ServerSnapshot, children_of, clients_in};
use echo_protocol::{Role, StreamKind};
use echo_ui::gfx::{Color, rgb};
use echo_ui::icons::Icon;
use echo_ui::input::{Cursor, Key};
use echo_ui::tokens::{self as tok, Style, Theme};
use echo_ui::widgets::scroll::{ScrollArea, ScrollState, visible};
use echo_ui::{Align, Ui};
use kurbo::{Affine, Point, Rect};

use super::chrome;
use crate::units::f64_of;

const ROW_H: f64 = 28.0;
const INDENT: f64 = 16.0;
const PAD_X: f64 = tok::S;
const CHEVRON: f64 = 14.0;
/// So weit neben dem Pfeil trifft ein Klick noch das Aufklappen.
const CHEVRON_SLOP: f64 = 4.0;
const AVATAR_RADIUS: f64 = 10.0;
/// Zeichen neben Namen: Schloss, Note, Krone, stummes Mikro.
const MARK: f64 = 14.0;
const PILL_H: f64 = 16.0;
const PILL_PAD_X: f64 = 6.0;
/// So viel Luft bleibt mindestens zwischen Name und Zeichen.
const MIN_NAME_GAP: f64 = tok::S;
/// Abwesende treten zurueck, bleiben aber erkennbar.
const AWAY_OPACITY: f32 = 0.5;
/// Die Krone in Messing, dieselbe Farbe wie ein Kreis der Palette.
const OWNER_LIGHT: Color = rgb(0x8A_6A22);
const OWNER_DARK: Color = rgb(0xD9_B25B);
/// Zeichen, aus denen ein Spacer ohne Text besteht.
const SPACER_LINE: [char; 5] = ['-', '_', '.', '=', '*'];

/// Was gewaehlt ist: ein Kanal oder eine Person.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Selection {
    Channel(u64),
    Client(u16),
}

/// Was der Baum ueber Frames behaelt.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct TreeState {
    pub(crate) scroll: ScrollState,
    /// Zugeklappte Kanaele; neue sind offen.
    pub(crate) collapsed: HashSet<u64>,
    pub(crate) selected: Option<Selection>,
}

/// Eine Zeile des Baums.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Row<'a> {
    Channel {
        channel: &'a ChannelInfo,
        depth: usize,
        clients: usize,
        expandable: bool,
        expanded: bool,
    },
    Client {
        client: &'a ClientInfo,
        depth: usize,
    },
}

impl Row<'_> {
    fn selection(&self) -> Selection {
        match self {
            Row::Channel { channel, .. } => Selection::Channel(channel.id),
            Row::Client { client, .. } => Selection::Client(client.id),
        }
    }
}

/// Was im Baum passiert ist.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct TreeResult {
    /// Doppelklick oder Enter auf einen Kanal.
    pub(crate) join: Option<u64>,
    /// Doppelklick oder Enter auf eine andere Person: privat schreiben.
    pub(crate) open_chat: Option<u16>,
}

/// Die sichtbaren Zeilen in Reihenfolge: je Kanal erst seine Leute, dann
/// seine Unterkanaele.
pub(crate) fn rows<'a>(snapshot: &'a ServerSnapshot, st: &TreeState) -> Vec<Row<'a>> {
    let mut out = Vec::new();
    walk(snapshot, st, 0, 0, &mut out);
    out
}

fn walk<'a>(
    snapshot: &'a ServerSnapshot,
    st: &TreeState,
    parent: u64,
    depth: usize,
    out: &mut Vec<Row<'a>>,
) {
    for channel in children_of(&snapshot.channels, parent) {
        let clients = clients_in(&snapshot.clients, channel.id);
        let has_children = !children_of(&snapshot.channels, channel.id).is_empty();
        let expandable = !clients.is_empty() || has_children;
        let expanded = expandable && !st.collapsed.contains(&channel.id);
        out.push(Row::Channel {
            channel,
            depth,
            clients: clients.len(),
            expandable,
            expanded,
        });
        if !expanded {
            continue;
        }
        out.extend(clients.into_iter().map(|client| Row::Client {
            client,
            depth: depth + 1,
        }));
        walk(snapshot, st, channel.id, depth + 1, out);
    }
}

/// Wer gerade spricht, 0 bis 1 fuer den Ring.
pub(crate) type Talking<'a> = &'a dyn Fn(u16) -> f32;

/// Zeichnet den Baum in `r`.
pub(crate) fn show(
    ui: &mut Ui,
    r: Rect,
    st: &mut TreeState,
    snapshot: &ServerSnapshot,
    talking: Talking<'_>,
) -> TreeResult {
    let mut res = TreeResult::default();
    let id = ui.id("servertree");
    let focused = ui.focusable(id, r, false);
    let show_focus = focused && ui.focus_visible();
    ui.push_id("servertree");
    let all = rows(snapshot, st);
    if focused {
        keyboard(ui, r, st, &all, &mut res);
    }
    let all = rows(snapshot, st);
    let area = ScrollArea::begin(ui, r, &mut st.scroll, "scroll");
    let content = area.content();
    if snapshot.version == 0 {
        empty(ui, content);
    }
    let mut toggled = None;
    for (i, row) in all.iter().enumerate() {
        let rr = Rect::new(
            content.x0,
            content.y0 + f64_of(i) * ROW_H,
            content.x1,
            content.y0 + f64_of(i + 1) * ROW_H,
        );
        if !visible(ui, rr.y0, rr.y1) {
            continue;
        }
        let look = RowState::of(ui, rr, st, row, show_focus);
        match *row {
            Row::Channel {
                channel,
                depth,
                clients,
                expandable,
                expanded,
            } => {
                let shape = ChannelShape {
                    depth,
                    clients,
                    expandable,
                    expanded,
                };
                if channel_row(ui, rr, channel, snapshot, shape, &look) {
                    toggled = Some(channel.id);
                }
            }
            Row::Client { client, depth } => {
                client_row(ui, rr, client, snapshot, depth, talking(client.id), &look);
            }
        }
        pointer(ui, rr, st, row, &look, toggled.is_some(), &mut res);
    }
    if let Some(channel) = toggled
        && !st.collapsed.remove(&channel)
    {
        st.collapsed.insert(channel);
    }
    let height = f64_of(all.len()) * ROW_H;
    area.end(ui, &mut st.scroll, height);
    ui.pop_id();
    if show_focus && st.selected.is_none() {
        ui.focus_ring(r, tok::R_MEDIUM);
    }
    res
}

/// Ohne Verbindung steht ein Hinweis, wo sonst die Kanaele stehen.
fn empty(ui: &mut Ui, content: Rect) {
    let fg = ui.theme.neutral_fg3;
    let text = "Nach dem Verbinden stehen hier die Kanäle.";
    let lines: Vec<String> = ui
        .wrap(text, tok::BODY1, content.width() - 2.0 * PAD_X)
        .into_iter()
        .map(str::to_owned)
        .collect();
    let mut y = content.y0 + tok::S;
    for line in lines {
        let row = Rect::new(content.x0, y, content.x1, y + tok::BODY1.line_height);
        ui.text_in(row, row.x0 + PAD_X, &line, tok::BODY1, fg, Align::Left);
        y += tok::BODY1.line_height;
    }
}

/// Pfeiltasten waehlen, Enter betritt oder schreibt.
fn keyboard(ui: &mut Ui, r: Rect, st: &mut TreeState, all: &[Row<'_>], res: &mut TreeResult) {
    if all.is_empty() {
        return;
    }
    let current = all
        .iter()
        .position(|row| Some(row.selection()) == st.selected);
    let last = all.len() - 1;
    let next = if ui.input.pressed_key(Key::Down) {
        Some(current.map_or(0, |i| (i + 1).min(last)))
    } else if ui.input.pressed_key(Key::Up) {
        Some(current.map_or(0, |i| i.saturating_sub(1)))
    } else if ui.input.pressed_key(Key::Home) {
        Some(0)
    } else if ui.input.pressed_key(Key::End) {
        Some(last)
    } else {
        if let Some(i) = current
            && ui.enter_pressed()
        {
            activate(&all[i], res);
        }
        None
    };
    if let Some(i) = next {
        st.selected = Some(all[i].selection());
        let top = f64_of(i) * ROW_H;
        st.scroll.scroll_into_view(top, top + ROW_H, r.height());
        ui.request_frame();
    }
}

fn activate(row: &Row<'_>, res: &mut TreeResult) {
    match row {
        Row::Channel { channel, .. } if !channel.is_spacer() => res.join = Some(channel.id),
        Row::Client { client, .. } if !client.is_self => res.open_chat = Some(client.id),
        _ => {}
    }
}

/// Wie eine Zeile gerade steht.
struct RowState {
    over: bool,
    hover: f32,
    selected: bool,
    show_focus: bool,
}

impl RowState {
    fn of(ui: &mut Ui, rr: Rect, st: &TreeState, row: &Row<'_>, show_focus: bool) -> Self {
        let selection = row.selection();
        let key = match selection {
            Selection::Channel(id) => id,
            Selection::Client(id) => u64::from(id) | (1 << 63),
        };
        let nid = Ui::hash_int(ui.current_id(), key);
        let selected = st.selected == Some(selection);
        let over = ui.hit(rr);
        let hover = ui.hover(nid, over && !selected);
        Self {
            over,
            hover,
            selected,
            show_focus: show_focus && selected,
        }
    }
}

/// Klicks auf eine Zeile: Druecken waehlt, Doppelklick handelt.
fn pointer(
    ui: &mut Ui,
    rr: Rect,
    st: &mut TreeState,
    row: &Row<'_>,
    look: &RowState,
    toggled: bool,
    res: &mut TreeResult,
) {
    if !look.over || toggled {
        return;
    }
    if matches!(row, Row::Channel { channel, .. } if channel.is_spacer()) {
        return;
    }
    ui.set_cursor(Cursor::Hand);
    if ui.input.pressed {
        st.selected = Some(row.selection());
    }
    if ui.input.double_clicked && ui.hit(rr) {
        activate(row, res);
    }
}

/// Die Form einer Kanalzeile im Baum.
#[derive(Clone, Copy)]
struct ChannelShape {
    depth: usize,
    clients: usize,
    expandable: bool,
    expanded: bool,
}

/// Liefert true, wenn der Pfeil angeklickt wurde.
fn channel_row(
    ui: &mut Ui,
    rr: Rect,
    channel: &ChannelInfo,
    snapshot: &ServerSnapshot,
    shape: ChannelShape,
    look: &RowState,
) -> bool {
    let t = ui.theme;
    let mut x = rr.x0 + PAD_X + f64_of(shape.depth) * INDENT;
    if channel.is_spacer() {
        spacer(ui, rr, x, channel);
        return false;
    }
    let own = snapshot.own_channel().is_some_and(|c| c.id == channel.id);
    if own {
        ui.fill(rr, t.brand_bg2, tok::R_MEDIUM);
    }
    chrome::row_background(
        ui,
        rr,
        look.hover,
        look.over && ui.input.left_down,
        look.selected,
    );
    let chevron = Rect::new(
        x,
        rr.center().y - CHEVRON / 2.0,
        x + CHEVRON,
        rr.center().y + CHEVRON / 2.0,
    );
    let mut toggled = false;
    if shape.expandable {
        let nid = Ui::hash_int(ui.current_id(), channel.id);
        ui.settle(nid, "exp", shape.expanded);
        let a = ui.transition_part(nid, "exp", shape.expanded, tok::DURATION_FAST);
        let turn =
            Affine::rotate_about(f64::from(a) * std::f64::consts::FRAC_PI_2, chevron.center());
        ui.draw.push_transform(turn);
        ui.icon_in(Icon::ChevronRight, chevron, CHEVRON, t.neutral_fg3);
        ui.draw.pop_transform();
        let hit = Rect::new(
            chevron.x0 - CHEVRON_SLOP,
            rr.y0,
            chevron.x1 + CHEVRON_SLOP,
            rr.y1,
        );
        toggled = ui.clicked(hit);
    }
    x = chevron.x1 + tok::S_NUDGE;

    // Rechts: Belegung, davor Schloss und laufende Streams. Der Name hat
    // Vorrang; fehlt der Platz, fallen die Zeichen weg, die Zahl bleibt.
    let mut right = rr.x1 - PAD_X;
    let detail = occupancy(channel, shape.clients);
    if !detail.is_empty() {
        let full = channel.max_clients >= 0
            && shape.clients >= usize::try_from(channel.max_clients).unwrap_or(0);
        let col = if full { t.danger_fg1 } else { t.neutral_fg3 };
        ui.text_in(rr, right, &detail, tok::CAPTION1, col, Align::Right);
        right -= ui.text_width(&detail, tok::CAPTION1) + tok::S_NUDGE;
    }
    let style = if own { tok::BODY1_STRONG } else { tok::BODY1 };
    let fg = if own { t.brand_fg2 } else { t.neutral_fg1 };
    let mut marks = Vec::new();
    if channel.has_password {
        marks.push((Icon::Lock, t.neutral_fg3));
    }
    if streams_in(snapshot, channel.id) {
        marks.push((Icon::Music, t.success));
    }
    let name = channel.display_name();
    right = marks_if_room(ui, &marks, x, right, rr.center().y, name, style);
    let shown = ui.ellipsize(name, style, right - x).into_owned();
    ui.text_in(rr, x, &shown, style, fg, Align::Left);
    if look.show_focus {
        ui.focus_ring(rr, tok::R_MEDIUM);
    }
    toggled
}

/// "3/25" mit Grenze, sonst die Zahl, leer ohne Leute.
fn occupancy(channel: &ChannelInfo, clients: usize) -> String {
    if channel.max_clients >= 0 {
        format!("{clients}/{}", channel.max_clients)
    } else if clients > 0 {
        clients.to_string()
    } else {
        String::new()
    }
}

/// Laeuft ein Stream von jemandem in diesem Kanal?
fn streams_in(snapshot: &ServerSnapshot, channel: u64) -> bool {
    snapshot.streams.iter().any(|s| {
        snapshot
            .client(s.owner)
            .is_some_and(|owner| owner.channel == channel)
    })
}

/// Spacer zeigen ihren Text wie im Originalclient; ohne Text sind sie eine
/// duenne Linie statt einer leeren Zeile.
fn spacer(ui: &mut Ui, rr: Rect, x: f64, channel: &ChannelInfo) {
    let t = ui.theme;
    let text = channel.display_name().trim();
    let cy = rr.center().y;
    if text.chars().all(|c| SPACER_LINE.contains(&c)) {
        ui.fill(Rect::new(x, cy, rr.x1 - PAD_X, cy + 1.0), t.stroke2, 0.0);
    } else if channel.is_centered_spacer() {
        ui.text_in(
            rr,
            rr.center().x,
            text,
            tok::CAPTION1,
            t.neutral_fg3,
            Align::Center,
        );
    } else {
        let shown = ui
            .ellipsize(text, tok::CAPTION1, rr.x1 - x - PAD_X)
            .into_owned();
        ui.text_in(rr, x, &shown, tok::CAPTION1, t.neutral_fg3, Align::Left);
    }
}

fn client_row(
    ui: &mut Ui,
    rr: Rect,
    client: &ClientInfo,
    snapshot: &ServerSnapshot,
    depth: usize,
    talking: f32,
    look: &RowState,
) {
    let t = ui.theme;
    if snapshot
        .own_channel()
        .is_some_and(|c| c.id == client.channel)
    {
        ui.fill(rr, t.brand_bg2, 0.0);
    }
    chrome::row_background(
        ui,
        rr,
        look.hover,
        look.over && ui.input.left_down,
        look.selected,
    );
    let x = rr.x0 + PAD_X + f64_of(depth) * INDENT + CHEVRON + tok::S_NUDGE;
    let center = Point::new(x + AVATAR_RADIUS, rr.center().y);
    let opacity = if client.is_away() { AWAY_OPACITY } else { 1.0 };
    let key = avatar_key(client);
    chrome::avatar(
        ui,
        center,
        AVATAR_RADIUS,
        key,
        &client.name,
        talking,
        opacity,
    );
    let x = center.x + AVATAR_RADIUS + tok::S;

    // Rechts: Zeichen fuer Rolle und Zustand, ganz rechts neutrale Pillen.
    let mut right = rr.x1 - PAD_X;
    let style = if client.is_self {
        tok::BODY1_STRONG
    } else {
        tok::BODY1
    };
    let marks = marks(client, snapshot, &t);
    let pills = pills(client);
    let pills_w: f64 = pills
        .iter()
        .map(|p| ui.text_width(p, tok::CAPTION2_STRONG) + 2.0 * PILL_PAD_X + tok::XS)
        .sum();
    let name_w = ui.text_width(&client.name, style);
    if x + name_w + MIN_NAME_GAP + pills_w + marks_width(&marks) <= right {
        for p in pills.iter().rev() {
            right = pill(ui, right, rr.center().y, p) - tok::XS;
        }
        right = draw_marks(ui, &marks, right, rr.center().y);
    }
    let fg = if client.is_away() {
        t.neutral_fg3
    } else {
        t.neutral_fg1
    };
    let name = ui.ellipsize(&client.name, style, right - x).into_owned();
    ui.text_in(rr, x, &name, style, fg, Align::Left);
    let suffix = if client.is_self {
        "  (du)".to_owned()
    } else {
        client
            .away_message
            .as_deref()
            .filter(|m| !m.is_empty())
            .map(|m| format!("  {m}"))
            .unwrap_or_default()
    };
    let end = x + ui.text_width(&name, style);
    if !suffix.is_empty() && end < right {
        let shown = ui
            .ellipsize(&suffix, tok::CAPTION1, right - end)
            .into_owned();
        ui.text_in(rr, end, &shown, tok::CAPTION1, t.neutral_fg3, Align::Left);
    }
    if look.show_focus {
        ui.focus_ring(rr, tok::R_MEDIUM);
    }
}

/// Woran die Farbe eines Kreises haengt: der Fingerabdruck, sonst der Name.
pub(crate) fn avatar_key(client: &ClientInfo) -> &str {
    if client.fingerprint.is_empty() {
        &client.name
    } else {
        &client.fingerprint
    }
}

/// Zeichen neben dem Namen: Krone fuer den Besitzer, laufende Streams,
/// stummes Mikro, stummer Ton, Abwesend. Rot ist nur das stumme Mikro: es
/// ist das Einzige, was man im Gespraech sofort wissen muss.
fn marks(client: &ClientInfo, snapshot: &ServerSnapshot, t: &Theme) -> Vec<(Icon, Color)> {
    let mut marks = Vec::new();
    if client.role == Role::Owner {
        marks.push((Icon::Crown, if t.dark { OWNER_DARK } else { OWNER_LIGHT }));
    }
    for (kind, icon) in [
        (StreamKind::Radio, Icon::Music),
        (StreamKind::Kino, Icon::Film),
        (StreamKind::Screen, Icon::Monitor),
    ] {
        if snapshot.stream_of(client.id, kind).is_some() {
            marks.push((icon, t.success));
        }
    }
    if client.input_muted {
        marks.push((Icon::MicOff, t.danger_fg1));
    }
    if client.output_muted {
        marks.push((Icon::HeadphonesOff, t.neutral_fg3));
    }
    if client.is_away() {
        marks.push((Icon::Moon, t.neutral_fg3));
    }
    marks
}

/// Kurze Schilder ganz rechts. Mitglied ist der Normalfall und bekommt
/// keins (echo-5); der Besitzer hat die Krone.
fn pills(client: &ClientInfo) -> Vec<&'static str> {
    match client.role {
        Role::Admin => vec!["Admin"],
        Role::Guest => vec!["Gast"],
        Role::Member | Role::Owner => Vec::new(),
    }
}

fn marks_width(marks: &[(Icon, Color)]) -> f64 {
    f64_of(marks.len()) * (MARK + tok::XS)
}

/// Zeichnet die Zeichen nur, wenn der Name daneben ganz passt; liefert die
/// rechte Kante fuer den Namen.
fn marks_if_room(
    ui: &mut Ui,
    marks: &[(Icon, Color)],
    x: f64,
    right: f64,
    cy: f64,
    name: &str,
    style: Style,
) -> f64 {
    if x + ui.text_width(name, style) + MIN_NAME_GAP + marks_width(marks) <= right {
        draw_marks(ui, marks, right, cy)
    } else {
        right
    }
}

/// Zeichen rechtsbuendig bis `right`; liefert die linke Kante.
fn draw_marks(ui: &mut Ui, marks: &[(Icon, Color)], mut right: f64, cy: f64) -> f64 {
    for (icon, color) in marks.iter().rev() {
        right -= MARK;
        ui.icon(*icon, Point::new(right, cy - MARK / 2.0), MARK, *color);
        right -= tok::XS;
    }
    right
}

/// Eine neutrale Pille, rechtsbuendig an `right`; liefert ihre linke Kante.
fn pill(ui: &mut Ui, right: f64, cy: f64, text: &str) -> f64 {
    let t = ui.theme;
    let w = ui.text_width(text, tok::CAPTION2_STRONG) + 2.0 * PILL_PAD_X;
    let r = Rect::new(right - w, cy - PILL_H / 2.0, right, cy + PILL_H / 2.0);
    ui.fill(r, t.neutral_bg6, PILL_H / 2.0);
    ui.text_in(
        r,
        r.center().x,
        text,
        tok::CAPTION2_STRONG,
        t.neutral_fg2,
        Align::Center,
    );
    r.x0
}

#[cfg(test)]
mod tests {
    use echo_core::StreamInfo;

    use super::*;
    use crate::demo;

    fn keys(rows: &[Row<'_>]) -> Vec<String> {
        rows.iter()
            .map(|r| match r {
                Row::Channel { channel, depth, .. } => format!("{depth}#{}", channel.id),
                Row::Client { client, depth } => format!("{depth}@{}", client.name),
            })
            .collect()
    }

    #[test]
    fn rows_follow_the_server_order_and_collapse() {
        // Kanaele in Serverreihenfolge, Leute nach Rederecht, dann Name.
        let snap = demo::snapshot();
        let mut st = TreeState::default();
        let all = keys(&rows(&snap, &st));
        assert_eq!(
            all[..8],
            [
                "0#1", "0#2", "1@Anduin", "0#3", "0#4", "1#5", "2@Arthas", "2@Jaina"
            ]
        );
        st.collapsed.insert(4);
        let folded = keys(&rows(&snap, &st));
        assert!(!folded.iter().any(|k| k == "1#5"), "{folded:?}");
        assert!(folded.contains(&"0#7".to_owned()));
    }

    #[test]
    fn enter_and_double_click_act_on_the_right_row() {
        let snap = demo::snapshot();
        let all = rows(&snap, &TreeState::default());
        let mut res = TreeResult::default();
        activate(&all[0], &mut res);
        assert_eq!(res, TreeResult::default(), "Spacer betritt man nicht");
        activate(&all[1], &mut res);
        assert_eq!(res.join, Some(2));
        let me = all
            .iter()
            .find(|r| matches!(r, Row::Client { client, .. } if client.is_self))
            .unwrap();
        activate(me, &mut res);
        assert_eq!(res.open_chat, None, "mit sich selbst schreibt man nicht");
        activate(&all[2], &mut res);
        assert_eq!(res.open_chat, Some(5));
    }

    #[test]
    fn marks_pills_and_occupancy() {
        let snap = demo::snapshot();
        let thrall = snap.client(1).unwrap();
        let t = Theme::LIGHT;
        let m: Vec<Icon> = marks(thrall, &snap, &t)
            .into_iter()
            .map(|(i, _)| i)
            .collect();
        assert_eq!(m, [Icon::Crown]);
        let jaina = snap.client(2).unwrap();
        let m: Vec<Icon> = marks(jaina, &snap, &t)
            .into_iter()
            .map(|(i, _)| i)
            .collect();
        assert_eq!(m, [Icon::Music]);
        let uther = snap.client(8).unwrap();
        assert!(
            marks(uther, &snap, &t)
                .iter()
                .any(|(i, _)| *i == Icon::Moon)
        );
        let mut admin = thrall.clone();
        admin.role = Role::Admin;
        assert_eq!(pills(&admin), ["Admin"]);
        admin.role = Role::Guest;
        assert_eq!(pills(&admin), ["Gast"]);
        let icc = snap.channel(5).unwrap();
        assert_eq!(occupancy(icc, 4), "4/25");
        let hall = snap.channel(2).unwrap();
        assert_eq!(occupancy(hall, 0), "");
        assert_eq!(occupancy(hall, 2), "2");
        assert!(streams_in(&snap, 5));
        let mut quiet = snap.clone();
        quiet.streams = vec![StreamInfo {
            owner: 99,
            ..snap.streams[0].clone()
        }];
        assert!(!streams_in(&quiet, 5));
    }

    #[test]
    fn the_avatar_colour_follows_the_fingerprint() {
        let snap = demo::snapshot();
        let mut c = snap.client(1).unwrap().clone();
        assert_eq!(avatar_key(&c), c.fingerprint);
        c.fingerprint.clear();
        assert_eq!(avatar_key(&c), "Thrall");
    }
}
