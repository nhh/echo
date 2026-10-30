//! Die Galerie: alle Widgets in festen Zustaenden auf drei Seiten, in Hell
//! und Dunkel, gerendert mit `vello_cpu`. Sie dient dem Blick auf das
//! Aussehen (`cargo run -p echo-ui --example gallery`) und als Rauchtest,
//! der jeden Zeichenweg einmal durchlaeuft. Sie ist kein Teil des Clients.

use std::time::Duration;

use kurbo::{Affine, Point, Rect, Size};
use vello_cpu::Pixmap;

use crate::gfx::cpu::CpuRenderer;
use crate::gfx::rgb;
use crate::icons::Icon;
use crate::layout::{Column, Row, inset, split_left, split_top};
use crate::tokens::{self as tok, Theme};
use crate::ui::{Align, Ui};
use crate::units::{f64_of, px_of};
use crate::widgets::badge::{Avatar, badge, live_dot, tile};
use crate::widgets::button::{Button, ButtonKind, ButtonSize, IconButton, Tone, button_row};
use crate::widgets::progress::{meter, progress_bar, spinner};
use crate::widgets::{
    Checkbox, Dialog, Dropdown, Intent, ListItem, ListState, ListView, MenuItem, MenuState, Radio,
    Segmented, Slider, SplitterState, Switch, Tab, TextField, TextState, Toast, ToastStack, Tree,
    TreeNode, TreeState, menu, splitter, tab_strip, tooltip,
};

/// Logische Groesse einer Seite.
pub const SIZE: Size = Size::new(1280.0, 1020.0);
/// Zeitpunkte der Frames: der letzte liegt hinter allen Uebergaengen und
/// hinter der Wartezeit der Tooltips.
const FRAMES: [Duration; 3] = [
    Duration::ZERO,
    Duration::from_millis(600),
    Duration::from_millis(1400),
];

const MARGIN: f64 = tok::XXL;
const COLUMNS: usize = 3;
const HEADER_H: f64 = 48.0;
const CARD_TITLE_H: f64 = 36.0;
const CARD_PAD: f64 = tok::L;
const BUTTONS_H: f64 = 228.0;
const INPUT_H: f64 = 228.0;
const TABS_H: f64 = 120.0;
const CHOICE_H: f64 = 300.0;
const PROGRESS_H: f64 = 290.0;
const LIST_H: f64 = 248.0;
const TREE_H: f64 = 356.0;
const SPLIT_H: f64 = 140.0;
const OPTIONS_H: f64 = 172.0;
const DROPDOWN_H: f64 = 136.0;
const DROPDOWN_W: f64 = 260.0;
const FIELD_LABEL_H: f64 = 20.0;
const SLIDER_W: f64 = 260.0;
/// Hoehe der dunklen Leiste, auf der ein Regler wie ueber einem Video liegt.
const DARK_BAR_H: f64 = 40.0;
/// Grund der dunklen Leiste (Kino, Bildschirmfreigabe).
const DARK_BAR: crate::gfx::Color = rgb(0x1F_1F1F);
const AVATAR_RADIUS: f64 = 16.0;
const TILE_SIZE: f64 = 40.0;
const SPINNER_SIZE: f64 = 24.0;
const METER_H: f64 = 6.0;
/// Mitte des Mikrofon-Knopfs in der Karte "Knoepfe".
const MIC_AT: Point = Point::new(56.0, 272.0);
/// Zeiger relativ zum Menue: auf dem zweiten Eintrag.
const MENU_POINTER: (f64, f64) = (80.0, 52.0);
/// Wo das Kontextmenue aufgeht (wie nach einem Rechtsklick auf Thrall).
const MENU_AT: (f64, f64) = (330.0, 250.0);
const DIALOG_W: f64 = 440.0;
const DIALOG_BODY_H: f64 = 196.0;

/// Eine Seite der Galerie.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    /// Knoepfe, Eingabe, Auswahl, Fortschritt, Reiter, Liste, Baum, Teiler.
    Controls,
    /// Kontextmenue, Tooltip und Meldungen ueber einem Serverbaum.
    Overlays,
    /// Ein modaler Dialog ueber den Bedienelementen.
    Dialog,
}

impl Page {
    pub const ALL: [Page; 3] = [Page::Controls, Page::Overlays, Page::Dialog];

    /// Kurzname fuer Dateinamen.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Page::Controls => "controls",
            Page::Overlays => "overlays",
            Page::Dialog => "dialog",
        }
    }
}

/// Der Zustand aller Widgets der Galerie, wie ihn ein Aufrufer hielte.
// Je Kaestchen und Schalter ein Wert, wie ihn ein Aufrufer hielte.
#[allow(clippy::struct_excessive_bools)]
struct State {
    name: TextState,
    search: TextState,
    password: TextState,
    locked: TextState,
    auto_connect: bool,
    minimize: bool,
    voice: bool,
    denoise: bool,
    volume: f64,
    video_volume: f64,
    list: ListState,
    tree: TreeState,
    split: SplitterState,
    menu: MenuState,
    toasts: ToastStack,
    dialog_name: TextState,
    dialog_pass: TextState,
    remember: bool,
    look: usize,
}

impl State {
    fn new() -> Self {
        let mut name = TextState::new("Azeroth Voice");
        // "Voice" markiert, damit Auswahl und Caret zu sehen sind.
        name.set_caret(8, false);
        name.set_caret(13, true);
        let mut tree = TreeState::default();
        for key in ["halle", "raids", "icc", "pvp"] {
            tree.toggle(key);
        }
        tree.selected = Some("thrall".to_owned());
        let mut menu = MenuState::open_at(Point::new(MENU_AT.0, MENU_AT.1));
        menu.cursor = Some(0);
        let mut toasts = ToastStack::new();
        toasts.push(Toast::new(
            Intent::Success,
            "Verbunden",
            "Azeroth Voice, 9 online",
        ));
        toasts.push(Toast::new(
            Intent::Warning,
            "Mikrofon fehlt",
            "Kein Eingabegerät gefunden",
        ));
        toasts.push(
            Toast::new(
                Intent::Error,
                "Verbindung verloren",
                "Neuer Versuch in 5 s …",
            )
            .sticky(),
        );
        Self {
            name,
            search: TextState::default(),
            password: TextState::new("geheim"),
            locked: TextState::new("Nur lesbar"),
            auto_connect: true,
            minimize: false,
            voice: true,
            denoise: false,
            volume: 0.8,
            video_volume: 0.45,
            list: ListState {
                selected: Some(1),
                ..ListState::default()
            },
            tree,
            split: SplitterState::new(170.0, 120.0, 300.0),
            menu,
            toasts,
            dialog_name: TextState::new("voice.example.org"),
            dialog_pass: TextState::default(),
            remember: true,
            look: 0,
        }
    }
}

/// Zeichnet `page` in `ui` (alle Frames); danach steht der letzte Frame in
/// `ui.draw`.
pub fn run(ui: &mut Ui, page: Page) {
    let mut st = State::new();
    ui.input.move_mouse(mouse_for(page));
    for now in FRAMES {
        ui.begin_frame(SIZE, now);
        if now == FRAMES[0] {
            let name = TextField::new("Servername").id(ui);
            ui.set_focus(name, false);
        }
        draw_page(ui, page, &mut st);
        let _ = ui.end_frame();
    }
}

/// Rendert eine Seite in `theme` mit dem Skalierungsfaktor `scale`.
#[must_use]
pub fn render(page: Page, theme: Theme, scale: f64) -> Pixmap {
    let mut ui = Ui::new();
    ui.theme = theme;
    run(&mut ui, page);
    let (w, h) = (px_of(SIZE.width * scale), px_of(SIZE.height * scale));
    CpuRenderer::new().render(&ui.draw, w, h, Affine::scale(scale), theme.neutral_bg2)
}

/// Wo der Zeiger ruht: ueber dem Mikrofon-Knopf (Hover und Tooltip), im
/// Kontextmenue oder unter dem Dialog.
fn mouse_for(page: Page) -> Point {
    match page {
        Page::Controls => MIC_AT,
        Page::Overlays => Point::new(MENU_AT.0 + MENU_POINTER.0, MENU_AT.1 + MENU_POINTER.1),
        Page::Dialog => Point::new(SIZE.width / 2.0, SIZE.height),
    }
}

fn draw_page(ui: &mut Ui, page: Page, st: &mut State) {
    let title = match page {
        Page::Controls => "Bedienelemente",
        Page::Overlays => "Menüs, Tooltips und Meldungen",
        Page::Dialog => "Dialog",
    };
    let mode = if ui.theme.dark { "Dunkel" } else { "Hell" };
    let (head, body) = split_top(inset(ui.bounds(), MARGIN), HEADER_H);
    let fg = ui.theme.neutral_fg1;
    ui.text_in(
        head,
        head.x0,
        &format!("echo · Fluent 2 · {title} · {mode}"),
        tok::TITLE3,
        fg,
        Align::Left,
    );
    match page {
        Page::Controls => controls(ui, body, st),
        Page::Overlays => overlays(ui, body, st),
        Page::Dialog => {
            controls(ui, body, st);
            dialog(ui, st);
        }
    }
    tooltip::draw(ui);
}

/// Drei gleich breite Spalten ueber `body`.
fn columns(body: Rect) -> [Column; COLUMNS] {
    let gap = tok::L;
    let w = (body.width() - gap * f64_of(COLUMNS - 1)) / f64_of(COLUMNS);
    std::array::from_fn(|i| {
        let x = body.x0 + f64_of(i) * (w + gap);
        Column::new(Rect::new(x, body.y0, x + w, body.y1), gap)
    })
}

/// Eine Karte mit Titel; liefert die Innenflaeche.
fn card(ui: &mut Ui, r: Rect, title: &str) -> Rect {
    let t = ui.theme;
    ui.shadow(r, tok::R_XLARGE);
    ui.fill(r, t.neutral_bg1, tok::R_XLARGE);
    ui.stroke(r, t.stroke2, tok::R_XLARGE, tok::STROKE_THIN);
    let (head, body) = split_top(inset(r, CARD_PAD), CARD_TITLE_H - CARD_PAD / 2.0);
    ui.text_in(
        head,
        head.x0,
        title,
        tok::SUBTITLE2,
        t.neutral_fg1,
        Align::Left,
    );
    body
}

fn controls(ui: &mut Ui, body: Rect, st: &mut State) {
    let [mut c1, mut c2, mut c3] = columns(body);
    buttons(ui, c1.next(BUTTONS_H));
    inputs(ui, c1.next(INPUT_H), st);
    tabs(ui, c1.next(TABS_H));
    choices(ui, c2.next(CHOICE_H), st);
    progress(ui, c2.next(PROGRESS_H));
    list(ui, c3.next(LIST_H), st);
    tree(ui, c3.next(TREE_H), st);
    split(ui, c2.next(SPLIT_H), st);
    options(ui, c1.next(OPTIONS_H), st);
    dropdowns(ui, c3.next(DROPDOWN_H));
}

fn options(ui: &mut Ui, r: Rect, st: &mut State) {
    let mut col = Column::new(card(ui, r, "Optionen"), tok::XS);
    for (label, on) in [("Sprachaktivierung", true), ("Push-to-Talk", false)] {
        Radio::new(label).show(ui, col.next(tok::CONTROL_MEDIUM).origin(), on);
    }
    col.next(tok::XS);
    let looks = ["Wie Windows", "Hell", "Dunkel"];
    Segmented::new("aussehen", &looks).show(
        ui,
        col.next(tok::CONTROL_MEDIUM).origin(),
        &mut st.look,
    );
}

fn dropdowns(ui: &mut Ui, r: Rect) {
    let mut col = Column::new(card(ui, r, "Auswahlfeld"), tok::S);
    let devices = ["Standard (Windows)", "Headset (USB)", "Lautsprecher"];
    let line = col.next(tok::CONTROL_MEDIUM);
    let open = Rect::new(line.x0, line.y0, line.x0 + DROPDOWN_W, line.y1);
    Dropdown::new("eingabe", &devices, 1).button(ui, open, false);
    let line = col.next(tok::CONTROL_MEDIUM);
    let off = Dropdown {
        disabled: true,
        ..Dropdown::new("ausgabe", &devices, 0)
    };
    off.button(
        ui,
        Rect::new(line.x0, line.y0, line.x0 + DROPDOWN_W, line.y1),
        false,
    );
}

/// Setzt Knoepfe in Eigengroesse nebeneinander.
fn button_line(ui: &mut Ui, r: Rect, buttons: &[Button<'_>]) {
    let mut row = Row::new(r, tok::S);
    for b in buttons {
        let size = b.measure(ui);
        let cell = row.next(size.width);
        let top = cell.center().y - size.height / 2.0;
        b.show(ui, Rect::new(cell.x0, top, cell.x1, top + size.height));
    }
}

fn buttons(ui: &mut Ui, r: Rect) {
    let mut col = Column::new(card(ui, r, "Knöpfe"), tok::M);
    button_line(
        ui,
        col.next(tok::CONTROL_MEDIUM),
        &[
            Button::primary("Verbinden"),
            Button::new("Einstellungen"),
            Button::subtle("Abbrechen"),
        ],
    );
    button_line(
        ui,
        col.next(tok::CONTROL_MEDIUM),
        &[
            Button::new("Trennen").with_icon(Icon::SignOut),
            Button {
                danger: true,
                ..Button::primary("Bannen")
            },
            Button {
                disabled: true,
                ..Button::new("Gesperrt")
            },
        ],
    );
    button_line(
        ui,
        col.next(tok::CONTROL_LARGE),
        &[
            Button {
                size: ButtonSize::Small,
                ..Button::new("Klein")
            },
            Button::new("Mittel"),
            Button {
                size: ButtonSize::Large,
                ..Button::primary("Groß")
            },
            Button {
                kind: ButtonKind::Transparent,
                ..Button::new("Transparent")
            },
        ],
    );
    let mut row = Row::new(col.next(tok::CONTROL_MEDIUM), tok::XS);
    let icons = [
        IconButton::new(Icon::Mic, "mic"),
        IconButton::new(Icon::Volume, "volume"),
        IconButton::new(Icon::Settings, "settings").tone(Tone::Brand),
        IconButton::new(Icon::Delete, "delete").tone(Tone::Danger),
        IconButton {
            disabled: true,
            ..IconButton::new(Icon::Upload, "upload")
        },
    ];
    for b in icons {
        let r = row.next(tok::CONTROL_MEDIUM);
        b.show(ui, r);
        if b.key == "mic" {
            tooltip::tip(ui, r, "mic", "Mikrofon stummschalten (Strg+M)");
        }
    }
}

/// Ein Textfeld mit Beschriftung darueber.
fn labelled(ui: &mut Ui, col: &mut Column, label: &str, field: &TextField<'_>, st: &mut TextState) {
    let l = col.next(FIELD_LABEL_H);
    let fg = ui.theme.neutral_fg1;
    ui.text_in(l, l.x0, label, tok::BODY1_STRONG, fg, Align::Left);
    field.show(ui, col.next(tok::CONTROL_MEDIUM), st);
}

fn inputs(ui: &mut Ui, r: Rect, st: &mut State) {
    let body = card(ui, r, "Eingabe");
    let (left, right) = split_left(body, (body.width() - tok::M) / 2.0);
    let right = Rect::new(right.x0 + tok::M, right.y0, right.x1, right.y1);
    let mut a = Column::new(left, tok::XS);
    let mut b = Column::new(right, tok::XS);
    labelled(
        ui,
        &mut a,
        "Server",
        &TextField::new("Servername"),
        &mut st.name,
    );
    labelled(
        ui,
        &mut b,
        "Passwort",
        &TextField::password("Passwort"),
        &mut st.password,
    );
    a.next(tok::S);
    b.next(tok::S);
    let search = TextField {
        icon: Some(Icon::Search),
        ..TextField::new("Suchen …")
    };
    labelled(ui, &mut a, "Suche", &search, &mut st.search);
    let locked = TextField {
        disabled: true,
        ..TextField::new("Gesperrt")
    };
    labelled(ui, &mut b, "Gesperrt", &locked, &mut st.locked);
}

fn tabs(ui: &mut Ui, r: Rect) {
    let body = card(ui, r, "Reiter");
    let all = [
        Tab::new("Server"),
        Tab::new("Kanal"),
        Tab {
            badge: 3,
            ..Tab::new("Jaina")
        },
        Tab {
            live: true,
            ..Tab::new("Kino")
        },
    ];
    tab_strip(
        ui,
        Rect::new(
            body.x0,
            body.y0,
            body.x1,
            body.y0 + crate::widgets::tabs::TAB_HEIGHT,
        ),
        &all,
        0,
    );
}

fn choices(ui: &mut Ui, r: Rect, st: &mut State) {
    let mut col = Column::new(card(ui, r, "Auswahl"), tok::XS);
    Checkbox::new("Automatisch verbinden").show(
        ui,
        col.next(tok::CONTROL_MEDIUM).origin(),
        &mut st.auto_connect,
    );
    Checkbox::new("Beim Start minimieren").show(
        ui,
        col.next(tok::CONTROL_MEDIUM).origin(),
        &mut st.minimize,
    );
    let mut on = true;
    Checkbox {
        disabled: true,
        ..Checkbox::new("Vom Server vorgegeben")
    }
    .show(ui, col.next(tok::CONTROL_MEDIUM).origin(), &mut on);
    Switch::new("Sprachaktivierung").show(
        ui,
        col.next(tok::CONTROL_MEDIUM).origin(),
        &mut st.voice,
    );
    Switch::new("Rauschunterdrückung").show(
        ui,
        col.next(tok::CONTROL_MEDIUM).origin(),
        &mut st.denoise,
    );
    let line = col.next(tok::CONTROL_MEDIUM);
    let text = format!("{:.0} %", st.volume * 100.0);
    Slider {
        value_text: Some(&text),
        ..Slider::new("lautstaerke", 0.0, 1.0)
    }
    .show(
        ui,
        Rect::new(line.x0, line.y0, line.x0 + SLIDER_W, line.y1),
        &mut st.volume,
    );
    let bar = col.next(DARK_BAR_H);
    ui.fill(bar, DARK_BAR, tok::R_MEDIUM);
    let inner = inset(bar, tok::S);
    let text = format!("{:.0} %", st.video_volume * 100.0);
    Slider {
        value_text: Some(&text),
        on_dark: true,
        ..Slider::new("kino", 0.0, 1.0)
    }
    .show(
        ui,
        Rect::new(inner.x0, inner.y0, inner.x0 + SLIDER_W, inner.y1),
        &mut st.video_volume,
    );
}

fn progress(ui: &mut Ui, r: Rect) {
    let mut col = Column::new(card(ui, r, "Fortschritt und Abzeichen"), tok::S);
    let fg = ui.theme.neutral_fg2;
    let l = col.next(FIELD_LABEL_H);
    ui.text_in(l, l.x0, "Upload 62 %", tok::CAPTION1, fg, Align::Left);
    progress_bar(
        ui,
        col.next(crate::widgets::progress::BAR_HEIGHT),
        Some(0.62),
    );
    let l = col.next(FIELD_LABEL_H);
    ui.text_in(l, l.x0, "Verbinde …", tok::CAPTION1, fg, Align::Left);
    progress_bar(ui, col.next(crate::widgets::progress::BAR_HEIGHT), None);
    let l = col.next(FIELD_LABEL_H);
    ui.text_in(l, l.x0, "Pegel", tok::CAPTION1, fg, Align::Left);
    let green = ui.theme.success;
    meter(ui, col.next(METER_H), 0.7, green);
    col.next(tok::XS);

    let line = col.next(TILE_SIZE);
    let cy = line.center().y;
    spinner(
        ui,
        Point::new(line.x0 + SPINNER_SIZE / 2.0, cy),
        SPINNER_SIZE,
    );
    let mut x = line.x0 + SPINNER_SIZE + tok::L;
    x += badge(ui, x, cy, 3) + tok::S;
    x += badge(ui, x, cy, 128) + tok::S;
    live_dot(ui, x, cy);

    let line = col.next(TILE_SIZE + tok::S);
    let cy = line.center().y;
    let mut x = line.x0 + AVATAR_RADIUS + tok::XS;
    for (i, (initial, talking)) in [("J", 1.0), ("T", 0.0), ("A", 0.0), ("S", 0.0)]
        .into_iter()
        .enumerate()
    {
        Avatar {
            talking,
            ..Avatar::new(initial, tok::AVATAR_COLORS[i])
        }
        .show(ui, Point::new(x, cy), AVATAR_RADIUS);
        x += 2.0 * AVATAR_RADIUS + tok::M;
    }
    let tile_r = Rect::new(x, cy - TILE_SIZE / 2.0, x + TILE_SIZE, cy + TILE_SIZE / 2.0);
    tile(ui, tile_r, "AV", tok::AVATAR_COLORS[4]);
}

fn list(ui: &mut Ui, r: Rect, st: &mut State) {
    let body = card(ui, r, "Liste");
    let items = [
        ("Screenshots", Icon::Folder, "12 Dateien"),
        ("Raid-Taktik.png", Icon::Image, "1,2 MB"),
        ("Kampfmusik.flac", Icon::Music, "31 MB"),
        ("Wipe-Analyse.mkv", Icon::Film, "1,4 GB"),
        ("Notizen", Icon::Note, "4 KB"),
        ("Archiv", Icon::Folder, "leer"),
        ("Gildenregeln.txt", Icon::Note, "2 KB"),
    ]
    .map(|(label, icon, detail)| ListItem {
        detail: Some(detail.to_owned()),
        icon: Some(icon),
        ..ListItem::new(label)
    });
    ListView::new("dateien").show(ui, body, &mut st.list, &items);
}

fn tree_nodes() -> Vec<TreeNode> {
    let n = |key: &str, label: &str, depth, kids, icon, detail: Option<&str>| TreeNode {
        icon: Some(icon),
        detail: detail.map(str::to_owned),
        ..TreeNode::new(key, label, depth, kids)
    };
    vec![
        n(
            "halle",
            "Eingangshalle",
            0,
            true,
            Icon::FolderOpen,
            Some("1"),
        ),
        n("anduin", "Anduin", 1, false, Icon::Person, None),
        n("raids", "Raids", 0, true, Icon::FolderOpen, None),
        n(
            "icc",
            "Eiskronenzitadelle 25",
            1,
            true,
            Icon::Lock,
            Some("4/25"),
        ),
        n("jaina", "Jaina", 2, false, Icon::Mic, Some("CC")),
        n("thrall", "Thrall", 2, false, Icon::Mic, None),
        n("arthas", "Arthas", 2, false, Icon::Moon, None),
        n("sylvanas", "Sylvanas", 2, false, Icon::MicOff, None),
        n("naxx", "Naxxramas 10", 1, true, Icon::Folder, Some("0/10")),
        n("kt", "Kel’Thuzad", 2, false, Icon::Person, None),
        n("pvp", "PvP", 0, true, Icon::FolderOpen, None),
        n("arena", "Arena 3v3", 1, false, Icon::Folder, Some("2/3")),
        n("afk", "AFK", 0, false, Icon::Moon, Some("AFK")),
    ]
}

fn tree(ui: &mut Ui, r: Rect, st: &mut State) {
    let body = card(ui, r, "Baum");
    Tree::new("server").show(ui, body, &mut st.tree, &tree_nodes());
}

fn split(ui: &mut Ui, r: Rect, st: &mut State) {
    let body = card(ui, r, "Teiler");
    let t = ui.theme;
    let pos = body.x0 + st.split.pos;
    let mut local = SplitterState::new(pos, body.x0 + st.split.min, body.x0 + st.split.max);
    let left = Rect::new(body.x0, body.y0, pos - tok::S, body.y1);
    let right = Rect::new(pos + tok::S, body.y0, body.x1, body.y1);
    ui.fill(left, t.neutral_bg3, tok::R_MEDIUM);
    ui.fill(right, t.neutral_bg3, tok::R_MEDIUM);
    ui.text_in(
        left,
        left.center().x,
        "Serverbaum",
        tok::CAPTION1,
        t.neutral_fg3,
        Align::Center,
    );
    ui.text_in(
        right,
        right.center().x,
        "Chat",
        tok::CAPTION1,
        t.neutral_fg3,
        Align::Center,
    );
    if splitter(ui, body.y0, body.y1, &mut local, "teiler") {
        st.split.pos = local.pos - body.x0;
    }
}

fn overlays(ui: &mut Ui, body: Rect, st: &mut State) {
    let [mut c1, mut c2, _] = columns(body);
    let side = c1.next(body.height());
    let inner = card(ui, side, "Azeroth Voice");
    let (bar, rest) = split_top(inner, tok::CONTROL_MEDIUM + tok::S);
    let mut row = Row::new(bar, tok::XS);
    IconButton::new(Icon::Mic, "mic").show(ui, row.next(tok::CONTROL_MEDIUM));
    IconButton::new(Icon::Headphones, "headphones").show(ui, row.next(tok::CONTROL_MEDIUM));
    IconButton::new(Icon::Clock, "away").show(ui, row.next(tok::CONTROL_MEDIUM));
    Tree::new("server").show(ui, rest, &mut st.tree, &tree_nodes());

    let chat = card(ui, c2.next(body.height()), "Chat");
    let fg = ui.theme.neutral_fg2;
    let mut lines = Column::new(chat, tok::XS);
    for line in [
        "[20:14] Verbunden mit Azeroth Voice.",
        "[20:17] Anduin: Ist noch ein Platz frei für Naxx?",
        "[20:17] Uther ist jetzt abwesend (Essen).",
    ] {
        let l = lines.next(tok::BODY1.line_height);
        ui.text_in(l, l.x0, line, tok::BODY1, fg, Align::Left);
    }

    let items = [
        MenuItem::icon("Kanal betreten", Icon::SignIn),
        MenuItem::icon("Nachricht senden", Icon::Message),
        MenuItem::Separator,
        MenuItem::Action {
            label: "Stummschalten",
            icon: Some(Icon::VolumeOff),
            shortcut: Some("Strg+M"),
            disabled: false,
            danger: false,
        },
        MenuItem::Action {
            label: "Verschieben",
            icon: None,
            shortcut: None,
            disabled: true,
            danger: false,
        },
        MenuItem::Separator,
        MenuItem::Action {
            label: "Vom Server werfen",
            icon: Some(Icon::Delete),
            shortcut: None,
            disabled: false,
            danger: true,
        },
    ];
    let _ = menu::show(ui, &mut st.menu, &items, "kontext");
    st.toasts.show(ui);
}

fn dialog(ui: &mut Ui, st: &mut State) {
    let d = Dialog::new("Server hinzufügen", DIALOG_W, DIALOG_BODY_H).open(ui);
    let mut col = Column::new(d.body, tok::XS);
    let fg = ui.theme.neutral_fg2;
    let hint = col.next(tok::BODY1.line_height);
    ui.text_in(
        hint,
        hint.x0,
        "Adresse und Passwort des Servers.",
        tok::BODY1,
        fg,
        Align::Left,
    );
    col.next(tok::XS);
    labelled(
        ui,
        &mut col,
        "Adresse",
        &TextField::new("Adresse"),
        &mut st.dialog_name,
    );
    labelled(
        ui,
        &mut col,
        "Passwort",
        &TextField::password("Passwort"),
        &mut st.dialog_pass,
    );
    col.next(tok::XS);
    Checkbox::new("Passwort merken").show(
        ui,
        col.next(tok::CONTROL_MEDIUM).origin(),
        &mut st.remember,
    );
    let _ = button_row(
        ui,
        d.footer,
        true,
        &[Button::new("Abbrechen"), Button::primary("Verbinden")],
    );
    d.close(ui);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gfx::cpu::pixel;

    #[test]
    fn every_page_renders_in_both_themes() {
        for page in Page::ALL {
            for theme in [Theme::LIGHT, Theme::DARK] {
                let shot = render(page, theme, 0.25);
                assert_eq!(shot.width(), px_of(SIZE.width * 0.25));
                let bg = pixel(&shot, 0, 0);
                let differs = (0..shot.height()).step_by(4).any(|y| {
                    (0..shot.width())
                        .step_by(4)
                        .any(|x| pixel(&shot, x, y) != bg)
                });
                assert!(differs, "{} ohne Inhalt", page.name());
            }
        }
    }

    #[test]
    fn overlays_page_shows_the_tooltip_and_keeps_toasts() {
        let mut ui = Ui::new();
        run(&mut ui, Page::Overlays);
        assert!(!ui.draw.is_empty());
        assert_eq!(ui.draw.open_layers(), 0);
    }
}
