//! Eingabe und Ausgabe eines Frames als reine Daten (wie `Input.cs` in
//! skiasilk). Der Host im Client uebersetzt winit-Ereignisse hinein; Tests
//! bauen sie von Hand. Kein Fenster, keine Zwischenablage des Systems:
//! Einfuegen kommt als [`InputState::paste`] herein, Kopieren geht als
//! [`FrameOutput::copied`] hinaus. IME gibt es nicht; Text kommt fertig.

use std::time::Duration;

use kurbo::Point;

/// Tasten, die die Oberflaeche kennt. Der Host bildet seine Codes hierauf ab.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Backspace,
    Delete,
    Enter,
    Escape,
    Tab,
    Space,
    A,
    C,
    V,
    X,
    Y,
    Z,
}

/// Modifikatoren als Bitmenge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Mods(u8);

impl Mods {
    pub const NONE: Mods = Mods(0);
    pub const SHIFT: Mods = Mods(1);
    pub const CTRL: Mods = Mods(2);
    pub const ALT: Mods = Mods(4);

    /// Enthaelt alle Bits von `other` (und `other` ist nicht leer).
    #[must_use]
    pub const fn contains(self, other: Mods) -> bool {
        self.0 & other.0 == other.0 && other.0 != 0
    }

    #[must_use]
    pub const fn union(self, other: Mods) -> Mods {
        Mods(self.0 | other.0)
    }

    #[must_use]
    pub const fn shift(self) -> bool {
        self.contains(Mods::SHIFT)
    }

    #[must_use]
    pub const fn ctrl(self) -> bool {
        self.contains(Mods::CTRL)
    }

    #[must_use]
    pub const fn alt(self) -> bool {
        self.contains(Mods::ALT)
    }
}

impl std::ops::BitOr for Mods {
    type Output = Mods;
    fn bitor(self, rhs: Mods) -> Mods {
        self.union(rhs)
    }
}

/// Ein Tastendruck mit Modifikatoren; Wiederholungen schickt der Host
/// als weitere Ereignisse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyEvent {
    pub key: Key,
    pub mods: Mods,
}

impl KeyEvent {
    #[must_use]
    pub const fn new(key: Key, mods: Mods) -> Self {
        Self { key, mods }
    }
}

/// Gewuenschter Mauszeiger; der Host setzt ihn nach dem Frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Cursor {
    #[default]
    Arrow,
    Hand,
    IBeam,
    ResizeHorizontal,
    ResizeVertical,
}

/// Alles, was ein Frame an Eingabe bekommt. Positionen in logischen Pixeln
/// (die Skalierung des Bildschirms hat der Host herausgerechnet).
#[derive(Clone, Debug, Default, PartialEq)]
// Unabhaengige Ereignisse eines Frames, kein Zustandsautomat.
#[allow(clippy::struct_excessive_bools)]
pub struct InputState {
    pub mouse: Point,
    pub mouse_in_window: bool,
    pub left_down: bool,
    /// Linke Taste in diesem Frame gedrueckt (Fokus, Beginn eines Ziehens).
    pub pressed: bool,
    /// Linke Taste in diesem Frame losgelassen (ein Klick).
    pub clicked: bool,
    pub right_clicked: bool,
    pub double_clicked: bool,
    /// Radbewegung in Zeilen, positiv nach unten.
    pub wheel_y: f64,
    pub mods: Mods,
    pub keys: Vec<KeyEvent>,
    /// Getippter Text (schon zusammengesetzt, ohne IME).
    pub text: Vec<String>,
    /// Inhalt der Zwischenablage, wenn der Nutzer in diesem Frame einfuegt.
    pub paste: Option<String>,
    /// Das Fenster hat den Fokus verloren: Ziehen und Tastenzustand enden.
    pub focus_lost: bool,
}

impl InputState {
    /// Ohne Zeiger im Fenster.
    #[must_use]
    pub fn new() -> Self {
        Self {
            mouse: Point::new(-1.0, -1.0),
            ..Self::default()
        }
    }

    /// Einmal-Ereignisse loeschen; Zeiger, Tasten und Modifikatoren bleiben.
    pub fn end_frame(&mut self) {
        self.pressed = false;
        self.clicked = false;
        self.right_clicked = false;
        self.double_clicked = false;
        self.focus_lost = false;
        self.wheel_y = 0.0;
        self.keys.clear();
        self.text.clear();
        self.paste = None;
    }

    /// Wurde `key` mit genau diesen Modifikatoren gedrueckt?
    #[must_use]
    pub fn key(&self, key: Key, mods: Mods) -> bool {
        self.keys.iter().any(|e| e.key == key && e.mods == mods)
    }

    /// Wie [`Self::key`] ohne Modifikatoren.
    #[must_use]
    pub fn pressed_key(&self, key: Key) -> bool {
        self.key(key, Mods::NONE)
    }

    // --- Fuer Hosts und Tests ------------------------------------------------------

    pub fn move_mouse(&mut self, at: Point) {
        self.mouse = at;
        self.mouse_in_window = true;
    }

    pub fn press_left(&mut self) {
        self.left_down = true;
        self.pressed = true;
    }

    pub fn release_left(&mut self) {
        self.left_down = false;
        self.clicked = true;
    }

    pub fn push_key(&mut self, key: Key, mods: Mods) {
        self.keys.push(KeyEvent::new(key, mods));
    }

    pub fn push_text(&mut self, text: &str) {
        self.text.push(text.to_owned());
    }
}

/// Was ein Frame dem Host zurueckgibt.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FrameOutput {
    pub cursor: Cursor,
    /// Text fuer die Zwischenablage (Kopieren, Ausschneiden).
    pub copied: Option<String>,
    /// Ein Uebergang laeuft: sofort den naechsten Frame zeichnen.
    pub animating: bool,
    /// Spaetestens dann wieder zeichnen (Caret-Blinken, Toast-Ablauf),
    /// auch ohne Eingabe; `None` = erst bei der naechsten Eingabe.
    pub wake_in: Option<Duration>,
}

/// Wie schnell zwei Klicks fuer einen Doppelklick aufeinander folgen
/// muessen (Windows-Standard).
pub const DOUBLE_CLICK_TIME: Duration = Duration::from_millis(500);
/// Wie weit sich der Zeiger zwischen den Klicks bewegen darf (Pixel).
pub const DOUBLE_CLICK_SLOP: f64 = 4.0;

/// Erkennt Doppelklicks aus Druck-Zeitpunkten; winit meldet nur einzelne.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DoubleClick {
    last: Option<(Duration, Point)>,
}

impl DoubleClick {
    /// Meldet einen Druck zur Zeit `now` an `at`; true, wenn er der
    /// zweite eines Doppelklicks ist. Ein dritter Druck beginnt neu.
    pub fn press(&mut self, now: Duration, at: Point) -> bool {
        let double = self.last.is_some_and(|(t, p)| {
            now.saturating_sub(t) <= DOUBLE_CLICK_TIME && (at - p).hypot() <= DOUBLE_CLICK_SLOP
        });
        self.last = if double { None } else { Some((now, at)) };
        double
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mods_and_keys() {
        let m = Mods::CTRL | Mods::SHIFT;
        assert!(m.ctrl() && m.shift() && !m.alt());
        assert!(!m.contains(Mods::NONE));
        let mut i = InputState::new();
        assert!(!i.mouse_in_window);
        i.push_key(Key::A, Mods::CTRL);
        assert!(i.key(Key::A, Mods::CTRL));
        assert!(!i.pressed_key(Key::A));
        assert!((Mods::ALT | Mods::NONE).alt());
    }

    #[test]
    fn end_frame_clears_one_shot_events() {
        let mut i = InputState::new();
        i.move_mouse(Point::new(3.0, 4.0));
        i.press_left();
        i.release_left();
        i.push_text("ä");
        i.paste = Some("x".into());
        i.wheel_y = 1.0;
        i.end_frame();
        assert!(!i.clicked && !i.pressed && i.text.is_empty() && i.paste.is_none());
        assert!(i.wheel_y.abs() < f64::EPSILON);
        assert_eq!(i.mouse, Point::new(3.0, 4.0));
    }

    #[test]
    fn double_clicks_need_time_and_place() {
        let mut d = DoubleClick::default();
        let p = Point::new(10.0, 10.0);
        assert!(!d.press(Duration::from_millis(0), p));
        assert!(d.press(Duration::from_millis(300), p));
        assert!(
            !d.press(Duration::from_millis(400), p),
            "dritter beginnt neu"
        );
        assert!(!d.press(Duration::from_millis(1500), p), "zu spaet");
        assert!(
            !d.press(Duration::from_millis(1600), Point::new(30.0, 10.0)),
            "zu weit"
        );
    }
}
