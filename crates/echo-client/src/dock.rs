//! Das Andocken (echo-267, Vorbild echo-180 des C#-Clients) ohne Fenster:
//! die Masse der Leiste am Bildschirmrand, welche Stelle unter dem Zeiger
//! Klicks annimmt, wo Leiste und Panel auf dem Bildschirm liegen, der
//! Stummschalter und wann das Panel auf- und zugeht. Die Fenster selbst
//! (GPUI und die Stile von Windows) stehen in `ui::edge` und
//! `echo_devices::window`; hier ist nichts davon.

use std::borrow::Cow;
use std::time::{Duration, Instant};

use echo_devices::video::{MonitorInfo, Rect};
use rust_i18n::t;
use serde::{Deserialize, Serialize};

/// An welche Kante die Leiste kommt; oben und unten gibt es nicht, wie im
/// C#-Client.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Edge {
    #[default]
    Right,
    Left,
}

impl Edge {
    /// So steht die Kante in der Auswahl.
    #[must_use]
    pub fn label(self) -> Cow<'static, str> {
        match self {
            Edge::Right => t!("dock.right"),
            Edge::Left => t!("dock.left"),
        }
    }
}

/// Breite der sichtbaren Leiste.
pub const RAIL_W: f32 = 64.0;
/// Durchsichtiger Platz neben der Leiste fuer die Namen der Sprechenden.
pub const BUBBLE_SPACE: f32 = 176.0;
/// Breite des Leistenfensters.
pub const BAR_W: f32 = BUBBLE_SPACE + RAIL_W;
pub const PAD: f32 = 8.0;
/// Griff und Stummschalter sind gleich gross.
pub const BUTTON: f32 = 48.0;
pub const AVATAR_SLOT: f32 = 50.0;
pub const LABEL_H: f32 = 28.0;
pub const SECTION_GAP: f32 = 8.0;
pub const DIVIDER: f32 = 1.0;
/// Mehr Kreise passen auf niedrigen Bildschirmen nicht sicher; der Rest
/// steht als "+n" darunter.
pub const MAX_PEOPLE: usize = 10;
/// Breite des Panels in logischen Pixeln, vor Skalierung und Zoom.
pub const PANEL_W: f32 = 400.0;
/// Unter dieser Breite stehen Baum und Kanal untereinander.
pub const NARROW_BELOW: f32 = 720.0;

/// Abstand eines Dialogs zum Fensterrand, wenn das Fenster schmaler ist als
/// der Dialog.
pub const DIALOG_MARGIN: f32 = 12.0;

/// Die Breite eines Dialogs, der `want` breit sein moechte, in einem
/// `window` breiten Fenster: nie breiter als das Fenster.
#[must_use]
pub fn dialog_width(want: f32, window: f32) -> f32 {
    want.min(window - 2.0 * DIALOG_MARGIN).max(0.0)
}

/// Ob ein Fenster dieser Breite die schmale Ansicht zeigt.
#[must_use]
pub fn is_narrow(window: f32) -> bool {
    window < NARROW_BELOW
}
/// So lange nach dem Aufklappen zaehlt ein Fokusverlust nicht: der Klick
/// auf den Griff selbst kann ihn ausloesen.
pub const SETTLE: Duration = Duration::from_millis(500);

/// Ein Rechteck in logischen Pixeln der Leiste.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Area {
    #[must_use]
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

/// Die Stellen der Leiste, die Klicks annehmen; alles andere geht durch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hot {
    Grip,
    Mute,
}

/// Wie viele Zeilen die Leiste fuer `people` Personen braucht: hoechstens
/// [`MAX_PEOPLE`] Kreise und eine Zeile "+n".
#[must_use]
pub fn rows(people: usize) -> usize {
    people.min(MAX_PEOPLE) + usize::from(people > MAX_PEOPLE)
}

/// Wie viele Personen als "+n" zusammengefasst werden.
#[must_use]
pub fn overflow(people: usize) -> usize {
    people.saturating_sub(MAX_PEOPLE)
}

/// Hoehe der Leiste: Griff, Kanal, Trenner, Personen, Trenner, Stummschalter.
#[must_use]
pub fn bar_height(people: usize) -> f32 {
    let rows = rows(people);
    #[allow(clippy::cast_precision_loss)] // hoechstens elf Zeilen
    let people = if rows == 0 {
        0.0
    } else {
        rows as f32 * AVATAR_SLOT + DIVIDER + SECTION_GAP
    };
    PAD + BUTTON
        + SECTION_GAP
        + LABEL_H
        + SECTION_GAP
        + DIVIDER
        + SECTION_GAP
        + people
        + BUTTON
        + PAD
}

/// Wo die sichtbare Leiste im Fenster beginnt: an der Bildschirmkante.
#[must_use]
pub fn rail_left(edge: Edge) -> f32 {
    match edge {
        Edge::Left => 0.0,
        Edge::Right => BUBBLE_SPACE,
    }
}

/// Der Griff oben; ein Klick klappt das Panel auf.
#[must_use]
pub fn grip(edge: Edge) -> Area {
    Area {
        x: rail_left(edge) + (RAIL_W - BUTTON) / 2.0,
        y: PAD,
        w: BUTTON,
        h: BUTTON,
    }
}

/// Der Stummschalter unten.
#[must_use]
pub fn mute_button(edge: Edge, people: usize) -> Area {
    Area {
        x: rail_left(edge) + (RAIL_W - BUTTON) / 2.0,
        y: bar_height(people) - PAD - BUTTON,
        w: BUTTON,
        h: BUTTON,
    }
}

/// Was unter dem Punkt `(x, y)` (logisch, relativ zum Fenster) liegt.
#[must_use]
pub fn hit(edge: Edge, people: usize, x: f32, y: f32) -> Option<Hot> {
    if grip(edge).contains(x, y) {
        Some(Hot::Grip)
    } else if mute_button(edge, people).contains(x, y) {
        Some(Hot::Mute)
    } else {
        None
    }
}

/// Wo das Leistenfenster liegt, in Bildschirmpixeln: an der Kante des
/// Arbeitsbereichs, senkrecht mittig, nie hoeher als er.
#[must_use]
pub fn bar_bounds(monitor: &MonitorInfo, edge: Edge, people: usize) -> Rect {
    let work = monitor.work;
    let w = physical(BAR_W, monitor.scale);
    let h = physical(bar_height(people), monitor.scale).min(span(work.top, work.bottom));
    let top = work.top + (span(work.top, work.bottom) - h) / 2;
    let left = match edge {
        Edge::Left => work.left,
        Edge::Right => work.right - w,
    };
    Rect {
        left,
        top,
        right: left + w,
        bottom: top + h,
    }
}

/// Wo das aufgeklappte Panel liegt: an derselben Kante, so hoch wie der
/// Arbeitsbereich, [`PANEL_W`] breit nach Skalierung und Zoom.
#[must_use]
pub fn panel_bounds(monitor: &MonitorInfo, edge: Edge, zoom: f32) -> Rect {
    let work = monitor.work;
    let w = physical(PANEL_W * zoom, monitor.scale).min(span(work.left, work.right));
    let left = match edge {
        Edge::Left => work.left,
        Edge::Right => work.right - w,
    };
    Rect {
        left,
        top: work.top,
        right: left + w,
        bottom: work.bottom,
    }
}

/// Logische in Bildschirmpixel, aufgerundet: lieber ein Pixel Rand als ein
/// abgeschnittener.
#[must_use]
pub fn physical(logical: f32, scale: f32) -> i32 {
    #[allow(clippy::cast_possible_truncation)] // Bildschirmmasse
    let px = (logical * scale).ceil() as i32;
    px
}

fn span(from: i32, to: i32) -> i32 {
    (to - from).max(0)
}

/// Wie die Karte im Dialog die Bildschirme zeigt: alle zusammen in
/// `width` x `height` eingepasst, mit gleichem Massstab. Liefert je
/// Bildschirm sein Rechteck in der Karte.
#[must_use]
pub fn map(monitors: &[MonitorInfo], width: f32, height: f32) -> Vec<Area> {
    let Some(first) = monitors.first() else {
        return Vec::new();
    };
    let mut all = first.bounds;
    for m in &monitors[1..] {
        all.left = all.left.min(m.bounds.left);
        all.top = all.top.min(m.bounds.top);
        all.right = all.right.max(m.bounds.right);
        all.bottom = all.bottom.max(m.bounds.bottom);
    }
    #[allow(clippy::cast_precision_loss)] // Bildschirmmasse
    let (w, h) = (all.width().max(1) as f32, all.height().max(1) as f32);
    let scale = (width / w).min(height / h);
    let (dx, dy) = ((width - w * scale) / 2.0, (height - h * scale) / 2.0);
    monitors
        .iter()
        .map(|m| {
            #[allow(clippy::cast_precision_loss)]
            let area = Area {
                x: dx + (m.bounds.left - all.left) as f32 * scale,
                y: dy + (m.bounds.top - all.top) as f32 * scale,
                w: m.bounds.width() as f32 * scale,
                h: m.bounds.height() as f32 * scale,
            };
            area
        })
        .collect()
}

/// Die Bildschirme in der Reihenfolge der Karte: von links nach rechts,
/// dann von oben nach unten.
#[must_use]
pub fn ordered(mut monitors: Vec<MonitorInfo>) -> Vec<MonitorInfo> {
    monitors.sort_by_key(|m| (m.bounds.left, m.bounds.top));
    monitors
}

/// Die Stufen des Stummschalters, in der Reihenfolge der Klicks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MuteLevel {
    None,
    Mic,
    MicAndSpeaker,
    /// Dazu abwesend.
    All,
}

impl MuteLevel {
    /// Die Stufe aus dem, was gerade gilt.
    #[must_use]
    pub fn of(mic: bool, speaker: bool, away: bool) -> Self {
        match (mic, speaker, away) {
            (false, _, _) => MuteLevel::None,
            (true, false, _) => MuteLevel::Mic,
            (true, true, false) => MuteLevel::MicAndSpeaker,
            (true, true, true) => MuteLevel::All,
        }
    }

    /// Die naechste Stufe nach einem Klick.
    #[must_use]
    pub fn next(self) -> Self {
        match self {
            MuteLevel::None => MuteLevel::Mic,
            MuteLevel::Mic => MuteLevel::MicAndSpeaker,
            MuteLevel::MicAndSpeaker => MuteLevel::All,
            MuteLevel::All => MuteLevel::None,
        }
    }

    /// Mikrofon, Lautsprecher und abwesend auf dieser Stufe.
    #[must_use]
    pub fn flags(self) -> (bool, bool, bool) {
        match self {
            MuteLevel::None => (false, false, false),
            MuteLevel::Mic => (true, false, false),
            MuteLevel::MicAndSpeaker => (true, true, false),
            MuteLevel::All => (true, true, true),
        }
    }
}

/// Eine Person in der Leiste.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
    /// Woran das Profilbild haengt: der Fingerabdruck.
    pub key: String,
    pub name: String,
    pub talking: bool,
    pub muted: bool,
}

/// Was die Leiste zeigt; ein Wert, den die Leiste bei jeder Aenderung neu
/// bekommt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BarInfo {
    pub channel: String,
    pub occupancy: String,
    pub people: Vec<Person>,
    pub mute: MuteLevel,
}

impl BarInfo {
    /// Ohne Verbindung: kein Kanal, niemand darin.
    #[must_use]
    pub fn offline(mute: MuteLevel) -> Self {
        Self {
            channel: t!("dock.disconnected").into_owned(),
            occupancy: String::new(),
            people: Vec::new(),
            mute,
        }
    }
}

/// Was nach einer Aenderung mit dem Hauptfenster geschehen soll.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Main {
    /// Normal, mit Rahmen und Taskleiste.
    Normal,
    /// Als Panel an der Kante.
    Panel,
    /// Versteckt im Tray.
    Hidden,
}

/// Der Zustand von Leiste, Panel und Tray mit genau einem Eigentuemer, der
/// Ansicht. Jede Methode ist eine Handlung des Nutzers oder des Fensters;
/// was daraus fuer die Fenster folgt, liefern [`Self::main`],
/// [`Self::shows_bar`] und [`Self::shows_tray_icon`].
// Unabhaengige Schalter wie im C#-Client; ein Enum muesste jede Mischung
// (angeheftet und offen, im Tray und Dialog offen) einzeln aufzaehlen.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Default)]
pub struct DockState {
    docked: bool,
    open: bool,
    pinned: bool,
    /// Wann das Panel aufging; davor zaehlt kein Fokusverlust.
    opened_at: Option<Instant>,
    /// Ob das Panel seit dem Aufklappen den Fokus hatte.
    had_focus: bool,
    /// Ungedockt mit dem X geschlossen.
    closed_to_tray: bool,
    /// Der Dialog zum Andocken ist offen: das Fenster bleibt sichtbar.
    configuring: bool,
}

impl DockState {
    #[must_use]
    pub fn new(docked: bool) -> Self {
        Self {
            docked,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn docked(&self) -> bool {
        self.docked
    }

    #[must_use]
    pub fn open(&self) -> bool {
        self.open
    }

    #[must_use]
    pub fn pinned(&self) -> bool {
        self.pinned
    }

    /// Wie das Hauptfenster gerade sein soll.
    #[must_use]
    pub fn main(&self) -> Main {
        if self.docked && self.open {
            Main::Panel
        } else if self.configuring || !(self.docked || self.closed_to_tray) {
            Main::Normal
        } else {
            Main::Hidden
        }
    }

    /// Die Leiste steht, solange angedockt und das Panel zu ist.
    #[must_use]
    pub fn shows_bar(&self) -> bool {
        self.docked && !self.open
    }

    #[must_use]
    pub fn shows_tray_icon(&self) -> bool {
        self.docked || self.closed_to_tray
    }

    pub fn dock(&mut self, docked: bool) {
        self.docked = docked;
        if !docked {
            self.fold();
        }
    }

    /// Der Griff der Leiste: auf, oder wieder zu.
    pub fn toggle(&mut self, now: Instant) {
        if self.open {
            self.fold();
        } else if self.docked {
            self.open = true;
            self.opened_at = Some(now);
            self.had_focus = false;
        }
    }

    pub fn fold(&mut self) {
        self.open = false;
        self.pinned = false;
        self.opened_at = None;
    }

    pub fn toggle_pin(&mut self) {
        if self.open {
            self.pinned = !self.pinned;
        }
    }

    /// Das Panel hat den Fokus bekommen.
    pub fn focused(&mut self) {
        if self.open {
            self.had_focus = true;
        }
    }

    /// Das Panel hat den Fokus verloren: zuklappen, ausser es ist
    /// angeheftet, gerade erst aufgegangen oder hatte ihn nie.
    pub fn lost_focus(&mut self, now: Instant) {
        let settled = self
            .opened_at
            .is_some_and(|at| now.duration_since(at) >= SETTLE);
        if self.open && !self.pinned && self.had_focus && settled {
            self.fold();
        }
    }

    /// Das X des Fensters: angedockt klappt es das Panel ein; ungedockt
    /// versteckt es das Fenster nur dann im Tray, wenn `keep_in_tray` an
    /// ist. Liefert `true`, wenn die Anwendung wirklich schliessen soll.
    pub fn on_close(&mut self, keep_in_tray: bool) -> bool {
        if self.docked {
            self.fold();
            false
        } else if keep_in_tray {
            self.closed_to_tray = true;
            false
        } else {
            true
        }
    }

    /// Ein Klick auf das Tray-Symbol.
    pub fn open_from_tray(&mut self, now: Instant) {
        if self.docked {
            if !self.open {
                self.toggle(now);
            }
        } else {
            self.closed_to_tray = false;
        }
    }

    /// "Leiste loesen": zurueck zum normalen Fenster.
    pub fn undock(&mut self) {
        self.dock(false);
        self.closed_to_tray = false;
    }

    pub fn configuring(&mut self, open: bool) {
        self.configuring = open;
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn dialogs_fit_narrow_windows() {
        assert!((super::dialog_width(720.0, 1600.0) - 720.0).abs() < f32::EPSILON);
        assert!((super::dialog_width(720.0, 400.0) - 376.0).abs() < f32::EPSILON);
        assert!(super::dialog_width(720.0, 10.0).abs() < f32::EPSILON);
        assert!(super::is_narrow(400.0));
        assert!(!super::is_narrow(1200.0));
    }

    use super::*;

    fn monitor(left: i32, width: i32, scale: f32) -> MonitorInfo {
        MonitorInfo {
            id: format!("\\\\.\\DISPLAY{left}"),
            bounds: Rect {
                left,
                top: 0,
                right: left + width,
                bottom: 1440,
            },
            work: Rect {
                left,
                top: 0,
                right: left + width,
                bottom: 1400,
            },
            primary: left == 0,
            scale,
        }
    }

    #[test]
    fn the_bar_grows_with_people_up_to_ten_and_a_plus_row() {
        let empty = bar_height(0);
        assert!((empty - 165.0).abs() < f32::EPSILON, "{empty}");
        assert!((bar_height(1) - (empty + 59.0)).abs() < f32::EPSILON);
        assert!((bar_height(10) - bar_height(11)).abs() > 1.0);
        assert!((bar_height(11) - bar_height(30)).abs() < f32::EPSILON);
        assert_eq!(overflow(30), 20);
        assert_eq!(rows(30), 11);
    }

    #[test]
    fn grip_and_mute_take_clicks_and_the_rest_passes() {
        let g = grip(Edge::Right);
        assert_eq!(hit(Edge::Right, 3, g.x + 1.0, g.y + 1.0), Some(Hot::Grip));
        let m = mute_button(Edge::Right, 3);
        assert_eq!(hit(Edge::Right, 3, m.x + 1.0, m.y + 1.0), Some(Hot::Mute));
        assert_eq!(hit(Edge::Right, 3, 10.0, 20.0), None, "Platz der Blasen");
        let left = grip(Edge::Left);
        assert!(left.x < RAIL_W && left.x > 0.0);
        assert_eq!(hit(Edge::Left, 3, g.x + 1.0, g.y + 1.0), None);
    }

    #[test]
    fn the_bar_sits_at_the_edge_and_scales() {
        let m = monitor(2560, 2048, 1.5);
        let right = bar_bounds(&m, Edge::Right, 2);
        assert_eq!(right.right, m.work.right);
        assert_eq!(right.width(), 360);
        let h = i32::try_from(right.height()).unwrap();
        assert_eq!(right.top, (1400 - h) / 2);
        let left = bar_bounds(&m, Edge::Left, 2);
        assert_eq!(left.left, 2560);
        let tiny = MonitorInfo {
            work: Rect {
                bottom: 100,
                ..m.work
            },
            ..m
        };
        assert_eq!(bar_bounds(&tiny, Edge::Right, 30).height(), 100);
    }

    #[test]
    fn the_panel_fills_the_work_area_height() {
        let m = monitor(0, 2560, 1.25);
        let p = panel_bounds(&m, Edge::Right, 1.0);
        assert_eq!((p.width(), p.height()), (500, 1400));
        assert_eq!(p.right, 2560);
        let p = panel_bounds(&m, Edge::Left, 2.0);
        assert_eq!((p.left, p.width()), (0, 1000));
    }

    #[test]
    fn the_map_keeps_proportions_and_order() {
        let monitors = ordered(vec![
            monitor(2560, 2048, 1.0),
            monitor(-2560, 2048, 1.0),
            monitor(0, 2560, 1.0),
        ]);
        assert_eq!(monitors[0].bounds.left, -2560);
        let areas = map(&monitors, 400.0, 100.0);
        assert_eq!(areas.len(), 3);
        assert!(areas[0].x.abs() < 0.01);
        assert!((areas[2].x + areas[2].w - 400.0).abs() < 0.01);
        assert!(areas[1].w > areas[0].w);
        assert!(map(&[], 1.0, 1.0).is_empty());
    }

    #[test]
    fn the_mute_button_cycles_four_levels() {
        let mut level = MuteLevel::of(false, true, true);
        assert_eq!(level, MuteLevel::None);
        let mut seen = Vec::new();
        for _ in 0..4 {
            level = level.next();
            seen.push(level.flags());
        }
        assert_eq!(
            seen,
            [
                (true, false, false),
                (true, true, false),
                (true, true, true),
                (false, false, false)
            ]
        );
        assert_eq!(MuteLevel::of(true, true, false), MuteLevel::MicAndSpeaker);
    }

    #[test]
    fn the_panel_folds_on_focus_loss_only_when_settled() {
        let t0 = Instant::now();
        let mut s = DockState::new(true);
        assert!(s.shows_bar() && s.shows_tray_icon());
        assert_eq!(s.main(), Main::Hidden);
        s.toggle(t0);
        assert_eq!(s.main(), Main::Panel);
        assert!(!s.shows_bar());
        s.lost_focus(t0 + SETTLE * 2);
        assert!(s.open(), "hatte nie den Fokus");
        s.focused();
        s.lost_focus(t0 + SETTLE / 2);
        assert!(s.open(), "gerade erst aufgegangen");
        s.toggle_pin();
        s.lost_focus(t0 + SETTLE * 2);
        assert!(s.open(), "angeheftet");
        s.toggle_pin();
        s.lost_focus(t0 + SETTLE * 2);
        assert!(!s.open());
        assert!(!s.pinned());
    }

    #[test]
    fn tray_and_close_depend_on_docking() {
        crate::locale::german_for_tests();
        let now = Instant::now();
        let mut s = DockState::new(false);
        assert_eq!(s.main(), Main::Normal);
        assert!(!s.shows_tray_icon());
        s.toggle(now);
        assert!(!s.open(), "ohne Leiste kein Panel");
        assert!(s.on_close(false), "standardmaessig wirklich schliessen");
        assert_eq!(s.main(), Main::Normal);
        assert!(!s.shows_tray_icon());
        assert!(!s.on_close(true), "mit Option in den Tray");
        assert_eq!(s.main(), Main::Hidden);
        assert!(s.shows_tray_icon());
        s.open_from_tray(now);
        assert_eq!(s.main(), Main::Normal);

        s.dock(true);
        s.open_from_tray(now);
        assert_eq!(s.main(), Main::Panel);
        s.open_from_tray(now);
        assert!(s.open(), "zweiter Klick laesst es offen");
        assert!(!s.on_close(false), "angedockt klappt es nur das Panel ein");
        assert_eq!(s.main(), Main::Hidden);
        s.configuring(true);
        assert_eq!(s.main(), Main::Normal);
        s.configuring(false);
        s.toggle(now);
        s.undock();
        assert_eq!(s.main(), Main::Normal);
        assert!(!s.docked() && !s.shows_bar());
        assert_eq!(Edge::Left.label(), "Links");
        assert_eq!(BarInfo::offline(MuteLevel::Mic).people.len(), 0);
    }

    #[test]
    fn undocking_a_folded_dock_shows_the_normal_window() {
        let mut s = DockState::new(true);
        assert_eq!(s.main(), Main::Hidden);
        assert!(s.shows_bar());
        s.undock();
        assert_eq!(s.main(), Main::Normal);
        assert!(!s.shows_bar());
        assert!(!s.shows_tray_icon());
    }

    #[test]
    fn undocking_an_open_dock_shows_the_normal_window() {
        let mut s = DockState::new(true);
        s.toggle(Instant::now());
        assert_eq!(s.main(), Main::Panel);
        s.undock();
        assert_eq!(s.main(), Main::Normal);
        assert!(!s.open());
        assert!(!s.shows_bar());
    }
}
