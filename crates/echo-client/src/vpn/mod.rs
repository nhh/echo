//! Das private Netz im Client (echo-392): einschalten, ausschalten und
//! sagen, wie es steht. Den Adapter haelt ein zweiter Prozess mit
//! Administratorrechten ([`helper`]), damit echo selbst keine braucht.

#[cfg(windows)]
mod elevated;
pub mod helper;
mod live;
mod wire;

use std::time::Duration;

pub use self::live::LiveVpn;

/// Wie es um den eigenen Tunnel steht.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VpnState {
    #[default]
    Off,
    /// Wird aufgebaut, auch nach einem Abbruch von selbst wieder.
    Starting,
    On,
}

/// Was der Client fuer das private Netz braucht.
pub trait Vpn {
    /// Gibt es das auf diesem System?
    fn supported(&self) -> bool {
        false
    }
    fn state(&self) -> VpnState {
        VpnState::Off
    }
    /// Baut den Tunnel auf; "wird verbunden" steht mindestens `min` lang.
    fn start(&mut self, _min: Duration) {}
    fn stop(&mut self) {}
    /// Die naechste Fehlermeldung aus dem Hintergrund.
    fn poll(&mut self) -> Option<String> {
        None
    }
}

/// Kein privates Netz (Tests); fuer `--shot` in einem festen Zustand.
#[derive(Debug, Default)]
pub struct NoVpn {
    pub supported: bool,
    pub state: VpnState,
}

impl Vpn for NoVpn {
    fn supported(&self) -> bool {
        self.supported
    }

    fn state(&self) -> VpnState {
        self.state
    }
}
