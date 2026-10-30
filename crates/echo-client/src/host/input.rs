//! Uebersetzt winit-Fensterereignisse in den [`InputState`] von echo-ui
//! (wie `winit_input.rs` in picasso-ui): Maus mit Doppelklick und Rad,
//! Tasten mit Modifikatoren, getippter Text, Fokusverlust. Positionen
//! werden mit dem DPI-Faktor in logische Pixel umgerechnet. Die
//! Zwischenablage kennt winit nicht; sie kommt ueber [`Clipboard`] dazu.

use std::time::Instant;

use echo_ui::input::{Cursor, DoubleClick, InputState, Key, Mods};
use kurbo::Point;
use winit::event::{ElementState, Ime, MouseButton, MouseScrollDelta, WindowEvent};
use winit::keyboard::{Key as WinitKey, ModifiersState, NamedKey};
use winit::window::CursorIcon;

/// Pixel je Radzeile bei Touchpads, die in Pixeln melden.
const PIXELS_PER_LINE: f64 = 48.0;

/// Text in die Ablage des Systems und heraus. Eine Attrappe in Tests.
pub(crate) trait Clipboard {
    /// Der Text in der Ablage; leer, wenn keiner da ist.
    fn get(&mut self) -> String;
    fn set(&mut self, text: &str);
}

/// Der Uebersetzer eines Fensters: DPI-Faktor, Modifikatoren, letzter Klick.
#[derive(Debug)]
pub(crate) struct WinitInput {
    scale: f64,
    modifiers: ModifiersState,
    clicks: DoubleClick,
    started: Instant,
}

impl Default for WinitInput {
    fn default() -> Self {
        Self {
            scale: 1.0,
            modifiers: ModifiersState::empty(),
            clicks: DoubleClick::default(),
            started: Instant::now(),
        }
    }
}

impl WinitInput {
    /// Neuer DPI-Faktor (`ScaleFactorChanged`); unsinnige Werte bleiben aussen vor.
    pub(crate) fn set_scale(&mut self, scale: f64) {
        if scale > 0.0 {
            self.scale = scale;
        }
    }

    /// Verarbeitet ein Ereignis; true, wenn es die Oberflaeche betrifft.
    pub(crate) fn handle(&mut self, input: &mut InputState, event: &WindowEvent) -> bool {
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                input.move_mouse(Point::new(position.x / self.scale, position.y / self.scale));
            }
            WindowEvent::CursorEntered { .. } => input.mouse_in_window = true,
            WindowEvent::CursorLeft { .. } => input.mouse_in_window = false,
            WindowEvent::MouseInput { state, button, .. } => {
                let now = self.started.elapsed();
                self.button(input, *button, *state == ElementState::Pressed, now);
            }
            WindowEvent::MouseWheel { delta, .. } => input.wheel_y += self.wheel_lines(*delta),
            WindowEvent::ModifiersChanged(m) => {
                self.modifiers = m.state();
                input.mods = map_mods(self.modifiers);
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                let mods = map_mods(self.modifiers);
                if let Some(key) = map_key(&event.logical_key) {
                    input.push_key(key, mods);
                }
                // Mit Strg ist es ein Kuerzel, kein Text; Steuerzeichen
                // (Enter, Tab, Ruecktaste) kommen schon als Taste.
                if let Some(text) = &event.text
                    && !mods.ctrl()
                    && !text.chars().any(char::is_control)
                {
                    input.push_text(text);
                }
            }
            WindowEvent::Ime(Ime::Commit(text)) => input.push_text(text),
            WindowEvent::Focused(false) => {
                input.focus_lost = true;
                input.left_down = false;
                self.modifiers = ModifiersState::empty();
                input.mods = Mods::NONE;
            }
            WindowEvent::Focused(true)
            | WindowEvent::Resized(_)
            | WindowEvent::ScaleFactorChanged { .. } => {}
            _ => return false,
        }
        true
    }

    /// Maustaste gedrueckt oder losgelassen, `now` seit Start des Fensters.
    pub(crate) fn button(
        &mut self,
        input: &mut InputState,
        button: MouseButton,
        pressed: bool,
        now: std::time::Duration,
    ) {
        match (button, pressed) {
            (MouseButton::Left, true) => {
                input.press_left();
                if self.clicks.press(now, input.mouse) {
                    input.double_clicked = true;
                }
            }
            (MouseButton::Left, false) => input.release_left(),
            (MouseButton::Right, false) => input.right_clicked = true,
            _ => {}
        }
    }

    /// Radbewegung in Zeilen, positiv nach unten.
    pub(crate) fn wheel_lines(&self, delta: MouseScrollDelta) -> f64 {
        match delta {
            MouseScrollDelta::LineDelta(_, y) => -f64::from(y),
            MouseScrollDelta::PixelDelta(p) => -p.y / (PIXELS_PER_LINE * self.scale),
        }
    }
}

/// Strg+V holt den Text der Ablage in den Frame; Umschalt+Einfg kennt
/// echo-ui nicht.
pub(crate) fn paste_if_requested(input: &mut InputState, clipboard: &mut dyn Clipboard) {
    if input.key(Key::V, Mods::CTRL) && input.paste.is_none() {
        let text = clipboard.get();
        if !text.is_empty() {
            input.paste = Some(text);
        }
    }
}

/// winit-Modifikatoren als [`Mods`]; die Windows-Taste zaehlt nicht.
pub(crate) fn map_mods(m: ModifiersState) -> Mods {
    let mut out = Mods::NONE;
    if m.shift_key() {
        out = out | Mods::SHIFT;
    }
    if m.control_key() {
        out = out | Mods::CTRL;
    }
    if m.alt_key() {
        out = out | Mods::ALT;
    }
    out
}

/// Logische Taste als [`Key`], Buchstaben unabhaengig von Gross und Klein.
pub(crate) fn map_key(key: &WinitKey) -> Option<Key> {
    match key {
        WinitKey::Named(n) => map_named(*n),
        WinitKey::Character(s) => map_char(s),
        _ => None,
    }
}

fn map_named(n: NamedKey) -> Option<Key> {
    Some(match n {
        NamedKey::ArrowLeft => Key::Left,
        NamedKey::ArrowRight => Key::Right,
        NamedKey::ArrowUp => Key::Up,
        NamedKey::ArrowDown => Key::Down,
        NamedKey::Home => Key::Home,
        NamedKey::End => Key::End,
        NamedKey::PageUp => Key::PageUp,
        NamedKey::PageDown => Key::PageDown,
        NamedKey::Backspace => Key::Backspace,
        NamedKey::Delete => Key::Delete,
        NamedKey::Enter => Key::Enter,
        NamedKey::Escape => Key::Escape,
        NamedKey::Tab => Key::Tab,
        NamedKey::Space => Key::Space,
        _ => return None,
    })
}

fn map_char(s: &str) -> Option<Key> {
    let mut chars = s.chars();
    let c = chars.next()?.to_ascii_lowercase();
    if chars.next().is_some() {
        return None;
    }
    Some(match c {
        'a' => Key::A,
        'c' => Key::C,
        'v' => Key::V,
        'x' => Key::X,
        'y' => Key::Y,
        'z' => Key::Z,
        ' ' => Key::Space,
        _ => return None,
    })
}

/// Der winit-Mauszeiger zu einem gewuenschten [`Cursor`].
pub(crate) fn cursor_icon(c: Cursor) -> CursorIcon {
    match c {
        Cursor::Arrow => CursorIcon::Default,
        Cursor::Hand => CursorIcon::Pointer,
        Cursor::IBeam => CursorIcon::Text,
        Cursor::ResizeHorizontal => CursorIcon::EwResize,
        Cursor::ResizeVertical => CursorIcon::NsResize,
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use winit::dpi::{PhysicalPosition, PhysicalSize};
    use winit::event::{DeviceId, Modifiers, TouchPhase};

    use super::*;

    fn dev() -> DeviceId {
        DeviceId::dummy()
    }

    struct FakeClipboard(String);

    impl Clipboard for FakeClipboard {
        fn get(&mut self) -> String {
            self.0.clone()
        }

        fn set(&mut self, text: &str) {
            text.clone_into(&mut self.0);
        }
    }

    #[test]
    fn maps_keys_mods_and_cursors() {
        assert_eq!(
            map_key(&WinitKey::Named(NamedKey::ArrowLeft)),
            Some(Key::Left)
        );
        assert_eq!(map_key(&WinitKey::Named(NamedKey::F1)), None);
        assert_eq!(map_key(&WinitKey::Character("V".into())), Some(Key::V));
        assert_eq!(map_key(&WinitKey::Character("q".into())), None);
        assert_eq!(map_key(&WinitKey::Character("ab".into())), None);
        assert_eq!(map_key(&WinitKey::Dead(None)), None);
        for (n, k) in [
            (NamedKey::ArrowRight, Key::Right),
            (NamedKey::ArrowUp, Key::Up),
            (NamedKey::ArrowDown, Key::Down),
            (NamedKey::Home, Key::Home),
            (NamedKey::End, Key::End),
            (NamedKey::PageUp, Key::PageUp),
            (NamedKey::PageDown, Key::PageDown),
            (NamedKey::Backspace, Key::Backspace),
            (NamedKey::Delete, Key::Delete),
            (NamedKey::Enter, Key::Enter),
            (NamedKey::Escape, Key::Escape),
            (NamedKey::Tab, Key::Tab),
            (NamedKey::Space, Key::Space),
        ] {
            assert_eq!(map_named(n), Some(k));
        }
        for (c, k) in [
            ("a", Key::A),
            ("c", Key::C),
            ("x", Key::X),
            ("y", Key::Y),
            ("z", Key::Z),
            (" ", Key::Space),
        ] {
            assert_eq!(map_char(c), Some(k));
        }
        let m = map_mods(ModifiersState::SHIFT | ModifiersState::CONTROL | ModifiersState::ALT);
        assert!(m.shift() && m.ctrl() && m.alt());
        assert_eq!(map_mods(ModifiersState::SUPER), Mods::NONE);
        assert_eq!(cursor_icon(Cursor::Arrow), CursorIcon::Default);
        assert_eq!(cursor_icon(Cursor::Hand), CursorIcon::Pointer);
        assert_eq!(cursor_icon(Cursor::IBeam), CursorIcon::Text);
        assert_eq!(cursor_icon(Cursor::ResizeHorizontal), CursorIcon::EwResize);
        assert_eq!(cursor_icon(Cursor::ResizeVertical), CursorIcon::NsResize);
    }

    #[test]
    fn mouse_with_hidpi_and_double_click() {
        let mut w = WinitInput::default();
        w.set_scale(0.0);
        w.set_scale(2.0);
        let mut i = InputState::new();
        assert!(w.handle(
            &mut i,
            &WindowEvent::CursorMoved {
                device_id: dev(),
                position: PhysicalPosition::new(200.0, 100.0),
            }
        ));
        assert_eq!(i.mouse, Point::new(100.0, 50.0));
        let t = Duration::from_secs(1);
        w.button(&mut i, MouseButton::Left, true, t);
        assert!(i.pressed && i.left_down && !i.double_clicked);
        w.button(&mut i, MouseButton::Left, false, t);
        assert!(i.clicked && !i.left_down);
        w.button(
            &mut i,
            MouseButton::Left,
            true,
            t + Duration::from_millis(200),
        );
        assert!(i.double_clicked);
        w.button(&mut i, MouseButton::Right, false, t);
        assert!(i.right_clicked);
        w.button(&mut i, MouseButton::Middle, true, t);
        assert!(w.handle(
            &mut i,
            &WindowEvent::MouseInput {
                device_id: dev(),
                state: ElementState::Released,
                button: MouseButton::Left,
            }
        ));
        w.handle(&mut i, &WindowEvent::CursorLeft { device_id: dev() });
        assert!(!i.mouse_in_window);
        w.handle(&mut i, &WindowEvent::CursorEntered { device_id: dev() });
        assert!(i.mouse_in_window);
    }

    #[test]
    fn wheel_text_and_focus() {
        let mut w = WinitInput::default();
        w.set_scale(2.0);
        let mut i = InputState::new();
        w.handle(
            &mut i,
            &WindowEvent::MouseWheel {
                device_id: dev(),
                delta: MouseScrollDelta::LineDelta(0.0, 1.0),
                phase: TouchPhase::Moved,
            },
        );
        assert!((i.wheel_y + 1.0).abs() < f64::EPSILON);
        let px = w.wheel_lines(MouseScrollDelta::PixelDelta(PhysicalPosition::new(
            0.0, -96.0,
        )));
        assert!((px - 1.0).abs() < f64::EPSILON);
        w.handle(&mut i, &WindowEvent::Ime(Ime::Commit("ä".into())));
        assert_eq!(i.text, vec!["ä".to_owned()]);
        w.handle(
            &mut i,
            &WindowEvent::ModifiersChanged(Modifiers::from(ModifiersState::SHIFT)),
        );
        assert!(i.mods.shift());
        i.left_down = true;
        w.handle(&mut i, &WindowEvent::Focused(false));
        assert!(i.focus_lost && !i.left_down && i.mods == Mods::NONE);
        assert!(w.handle(&mut i, &WindowEvent::Resized(PhysicalSize::new(10, 10))));
        assert!(!w.handle(&mut i, &WindowEvent::CloseRequested));
    }

    #[test]
    fn ctrl_v_pastes_from_the_clipboard() {
        let mut board = FakeClipboard(String::new());
        let mut i = InputState::new();
        i.push_key(Key::V, Mods::CTRL);
        paste_if_requested(&mut i, &mut board);
        assert_eq!(i.paste, None, "leere Ablage fuegt nichts ein");
        board.set("Hallo");
        paste_if_requested(&mut i, &mut board);
        assert_eq!(i.paste.as_deref(), Some("Hallo"));
        let mut plain = InputState::new();
        plain.push_key(Key::V, Mods::NONE);
        paste_if_requested(&mut plain, &mut board);
        assert_eq!(plain.paste, None);
    }
}
