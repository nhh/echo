//! Was GPUI an Fenstern nicht kann, fuer das Andocken (echo-267): eine
//! Leiste, die immer oben liegt, nie den Fokus nimmt und Klicks bis auf
//! ihre Knoepfe durchlaesst; das Hauptfenster als rahmenloses Panel an der
//! Kante und zurueck; der Mauszeiger; ein Symbol im Tray mit Menue.
//!
//! Die Fenster gehoeren GPUI. Hier wird nur ihr Stil umgestellt, ueber den
//! nativen Handle, den GPUI per `raw-window-handle` herausgibt. Was dabei
//! gerechnet wird (wo, wie gross), steht im Client (`dock`). Ausser unter
//! Windows liefert alles `DeviceError::Unsupported`.

#[cfg(not(windows))]
mod unsupported;
#[cfg(windows)]
mod win;

use crate::video::Rect;

/// Ein Fenster des Betriebssystems (unter Windows der HWND als Zahl).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NativeWindow(pub isize);

/// Rahmen, Stil und Lage eines Fensters, bevor es zum Panel wurde; damit
/// kommt es genau so zurueck.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SavedFrame {
    pub style: isize,
    pub ex_style: isize,
    pub bounds: Rect,
    /// War maximiert: kommt nach dem Panel wieder maximiert zurueck.
    pub maximized: bool,
}

/// Die Eintraege im Menue des Trays, in der Sprache des Nutzers; die
/// Bibliothek kennt keine Texte (echo-326).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayMenu {
    pub undock: String,
    pub quit: String,
}

/// Was im Tray geklickt wurde.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayEvent {
    /// Linksklick auf das Symbol.
    Open,
    /// "Leiste loesen" im Menue.
    Undock,
    /// "Beenden" im Menue.
    Quit,
}

#[cfg(not(windows))]
pub use unsupported::{
    Tray, bring_to_front, cursor_position, make_overlay, make_panel, maximize, place_overlay,
    repaint, restore_frame, set_click_through, show, window_bounds,
};
#[cfg(windows)]
pub use win::{
    Tray, bring_to_front, cursor_position, make_overlay, make_panel, maximize, place_overlay,
    repaint, restore_frame, set_click_through, show, window_bounds,
};
