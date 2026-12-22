//! Der Netzwerkadapter des privaten Netzes (echo-392) und was es braucht,
//! ihn anzulegen: einen Prozess mit Administratorrechten und die Gewissheit,
//! dass am anderen Ende der Pipe wirklich dieser Prozess sitzt.
//!
//! Der Adapter ist Wintun, eingebettet in die Exe und aus dem Speicher
//! geladen. Er verschwindet mit dem Prozess, der ihn haelt, auch bei einem
//! Absturz. Ausser unter Windows liefert alles `DeviceError::Unsupported`.

use std::net::Ipv4Addr;

#[cfg(not(windows))]
mod unsupported;
#[cfg(windows)]
mod win;

#[cfg(not(windows))]
pub use unsupported::{TunnelDevice, local_networks};
#[cfg(windows)]
pub use win::{TunnelDevice, local_networks, pipe_client_process, start_elevated};

/// Womit der Adapter eingerichtet wird.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TunnelSettings {
    pub address: Ipv4Addr,
    pub prefix: u8,
    pub mtu: u16,
}

/// Ein IPv4-Netz: eine Adresse darin und die Laenge des Praefixes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Network {
    pub address: Ipv4Addr,
    pub prefix: u8,
}

impl Network {
    #[must_use]
    pub fn new(address: Ipv4Addr, prefix: u8) -> Self {
        Self { address, prefix }
    }

    /// Haben beide Netze gemeinsame Adressen? Dann wuesste der Rechner
    /// nicht, in welches ein Paket gehoert.
    #[must_use]
    pub fn overlaps(self, other: Self) -> bool {
        let shared = mask(self.prefix.min(other.prefix));
        self.address.to_bits() & shared == other.address.to_bits() & shared
    }

    #[must_use]
    pub fn contains(self, address: Ipv4Addr) -> bool {
        self.overlaps(Self::new(address, FULL_PREFIX))
    }
}

/// Die Laenge eines Praefixes, das genau eine Adresse meint.
const FULL_PREFIX: u8 = 32;

fn mask(prefix: u8) -> u32 {
    u32::MAX
        .checked_shl(u32::from(FULL_PREFIX.saturating_sub(prefix)))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn network(text: &str) -> Network {
        let (address, prefix) = text.split_once('/').unwrap();
        Network::new(address.parse().unwrap(), prefix.parse().unwrap())
    }

    #[test]
    fn networks_overlap_when_one_lies_in_the_other() {
        let vpn = network("10.77.0.5/16");
        for other in ["10.77.3.1/24", "10.0.0.1/8", "10.77.0.5/32", "0.0.0.0/0"] {
            assert!(vpn.overlaps(network(other)), "{other}");
            assert!(network(other).overlaps(vpn), "{other}");
        }
        for other in ["10.78.0.1/16", "192.168.1.2/24", "172.16.0.1/12"] {
            assert!(!vpn.overlaps(network(other)), "{other}");
        }
        assert!(vpn.contains(Ipv4Addr::new(10, 77, 255, 1)));
        assert!(!vpn.contains(Ipv4Addr::new(10, 76, 0, 1)));
    }

    #[cfg(windows)]
    #[test]
    fn the_own_networks_are_readable() {
        // Ohne Netz bleibt zumindest die eigene Schleife.
        let loopback = Network::new(Ipv4Addr::LOCALHOST, 8);
        assert!(local_networks().contains(&loopback));
    }
}
