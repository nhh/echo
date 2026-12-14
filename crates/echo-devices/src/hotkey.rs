//! Push-to-Talk muss auch gehen, wenn das Fenster nicht den Fokus hat (man
//! spielt ja nebenbei). Darum kein Fenster-Ereignis, sondern der
//! Tastenzustand ueber GetAsyncKeyState: vom Aufnahme-Thread je Frame
//! gefragt (`KeyState::is_down`) oder von einem `HotkeyPoller` in festem
//! Takt, der Flanken meldet.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::DeviceError;

/// So oft fragt der Poller die Taste ab; kuerzer als ein Sprachframe, damit
/// der Anfang nicht abgeschnitten wird.
pub const POLL_INTERVAL: Duration = Duration::from_millis(10);

/// Eine Taste, wie der Einstellungsdialog sie anbietet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NamedKey {
    /// Virtual-Key-Code von Windows.
    pub virtual_key: u16,
    /// Welche Taste das ist; den Namen setzt der Client in der Sprache des
    /// Nutzers ein (echo-326).
    pub key: Key,
}

/// Die Tasten, die Push-to-Talk kennt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    CapsLock,
    LeftCtrl,
    RightCtrl,
    LeftAlt,
    RightAlt,
    LeftShift,
    RightShift,
    Mouse4,
    Mouse5,
    Numpad0,
    Insert,
    Home,
    PageUp,
    PageDown,
    F10,
    F12,
}

const fn key(virtual_key: u16, key: Key) -> NamedKey {
    NamedKey { virtual_key, key }
}

/// Die Tasten, die der Einstellungsdialog anbietet; wie im Originalclient.
pub const CHOICES: [NamedKey; 16] = [
    key(0x14, Key::CapsLock),
    key(0xA2, Key::LeftCtrl),
    key(0xA3, Key::RightCtrl),
    key(0xA4, Key::LeftAlt),
    key(0xA5, Key::RightAlt),
    key(0xA0, Key::LeftShift),
    key(0xA1, Key::RightShift),
    key(0x05, Key::Mouse4),
    key(0x06, Key::Mouse5),
    key(0x60, Key::Numpad0),
    key(0x2D, Key::Insert),
    key(0x24, Key::Home),
    key(0x21, Key::PageUp),
    key(0x22, Key::PageDown),
    key(0x79, Key::F10),
    key(0x7B, Key::F12),
];

/// Woher der Zustand einer Taste kommt; in Tests eine Attrappe.
pub trait KeyState: Send + Sync {
    fn is_down(&self, virtual_key: u16) -> bool;
}

/// Der echte Tastenzustand des Systems, auch ohne Fokus. Unter Linux immer
/// losgelassen.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemKeys;

impl KeyState for SystemKeys {
    fn is_down(&self, virtual_key: u16) -> bool {
        virtual_key != 0 && platform::is_down(virtual_key)
    }
}

/// Eine Flanke der Taste.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Pressed,
    Released,
}

/// Merkt sich den letzten Zustand und meldet Wechsel.
#[derive(Debug, Clone, Copy, Default)]
pub struct EdgeDetector {
    down: bool,
}

impl EdgeDetector {
    pub fn update(&mut self, down: bool) -> Option<Edge> {
        let edge = match (self.down, down) {
            (false, true) => Some(Edge::Pressed),
            (true, false) => Some(Edge::Released),
            _ => None,
        };
        self.down = down;
        edge
    }

    #[must_use]
    pub fn is_down(&self) -> bool {
        self.down
    }
}

/// Fragt eine Taste im Takt `POLL_INTERVAL` ab, haelt den Zustand fuer den
/// Aufnahme-Thread bereit (`is_down`, lockfrei) und meldet Flanken an
/// `on_edge`. Haelt an, wenn er fallen gelassen wird.
#[derive(Debug)]
pub struct HotkeyPoller {
    down: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl HotkeyPoller {
    pub fn start<K, E>(virtual_key: u16, keys: K, mut on_edge: E) -> Result<Self, DeviceError>
    where
        K: KeyState + 'static,
        E: FnMut(Edge) + Send + 'static,
    {
        let down = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let (thread_down, thread_stop) = (Arc::clone(&down), Arc::clone(&stop));
        let thread = thread::Builder::new()
            .name("echo-hotkey".to_owned())
            .spawn(move || {
                let mut edges = EdgeDetector::default();
                while !thread_stop.load(Ordering::Acquire) {
                    let now = keys.is_down(virtual_key);
                    thread_down.store(now, Ordering::Release);
                    if let Some(edge) = edges.update(now) {
                        on_edge(edge);
                    }
                    thread::sleep(POLL_INTERVAL);
                }
            })
            .map_err(|e| DeviceError::Thread(e.to_string()))?;
        Ok(Self {
            down,
            stop,
            thread: Some(thread),
        })
    }

    /// Der Zustand beim letzten Abfragen.
    #[must_use]
    pub fn is_down(&self) -> bool {
        self.down.load(Ordering::Acquire)
    }

    /// Ein lockfreier Blick auf den Zustand, etwa fuer den `CaptureHost`.
    #[must_use]
    pub fn state(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.down)
    }
}

impl Drop for HotkeyPoller {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(windows)]
mod platform {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;

    /// Das hoechste Bit sagt: jetzt gedrueckt.
    const DOWN_BIT: u16 = 0x8000;

    #[allow(unsafe_code)]
    pub(super) fn is_down(virtual_key: u16) -> bool {
        // SAFETY: GetAsyncKeyState liest nur den Zustand einer Taste und hat
        // keine Zeiger-Argumente.
        let state = unsafe { GetAsyncKeyState(i32::from(virtual_key)) };
        state.cast_unsigned() & DOWN_BIT != 0
    }
}

#[cfg(not(windows))]
mod platform {
    pub(super) fn is_down(_virtual_key: u16) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::mpsc;

    use super::*;

    #[test]
    fn every_key_is_offered_once() {
        let codes: std::collections::BTreeSet<_> = CHOICES.iter().map(|k| k.virtual_key).collect();
        assert_eq!(codes.len(), CHOICES.len());
        assert_eq!(CHOICES[1].key, Key::LeftCtrl);
    }

    #[test]
    fn edges_come_once_per_change() {
        let mut edges = EdgeDetector::default();
        let seen: Vec<_> = [false, true, true, false, false, true]
            .into_iter()
            .map(|d| edges.update(d))
            .collect();
        assert_eq!(
            seen,
            vec![
                None,
                Some(Edge::Pressed),
                None,
                Some(Edge::Released),
                None,
                Some(Edge::Pressed)
            ]
        );
        assert!(edges.is_down());
    }

    /// Eine Taste, die der Test drueckt.
    #[derive(Default)]
    struct FakeKeys(Mutex<bool>);

    impl KeyState for Arc<FakeKeys> {
        fn is_down(&self, virtual_key: u16) -> bool {
            virtual_key == 0xA2 && *self.0.lock().unwrap()
        }
    }

    #[test]
    fn the_poller_follows_the_key() {
        let keys = Arc::new(FakeKeys::default());
        let (sender, edges) = mpsc::channel();
        let poller = HotkeyPoller::start(0xA2, Arc::clone(&keys), move |e| {
            let _ = sender.send(e);
        })
        .unwrap();
        *keys.0.lock().unwrap() = true;
        assert_eq!(
            edges.recv_timeout(Duration::from_secs(5)),
            Ok(Edge::Pressed)
        );
        assert!(poller.is_down());
        assert!(poller.state().load(Ordering::Acquire));
        *keys.0.lock().unwrap() = false;
        assert_eq!(
            edges.recv_timeout(Duration::from_secs(5)),
            Ok(Edge::Released)
        );
        drop(poller);
    }

    #[test]
    fn no_key_is_never_down() {
        assert!(!SystemKeys.is_down(0));
        // Eine Taste, die in CI niemand drueckt; prueft nur, dass die
        // Abfrage laeuft.
        let _ = SystemKeys.is_down(0x7B);
    }
}
