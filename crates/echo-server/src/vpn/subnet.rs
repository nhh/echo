//! Das private Netz eines Servers: welche Adressen es gibt und welche zu
//! einer Hostnummer gehoert.

use std::fmt;
use std::net::Ipv4Addr;
use std::str::FromStr;

use echo_protocol::Wire;
use serde::{Deserialize, Serialize};

/// Zufaellige Netze liegen in `10.64.0.0` bis `10.254.0.0`: darunter
/// draengen sich Heimrouter, Firmennetze und andere VPNs.
const FIRST_RANDOM: u8 = 64;
const LAST_RANDOM: u8 = 254;

/// Ein privates `/16`; gespeichert und auf der Kommandozeile als
/// `10.77.0.0/16`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct VpnSubnet {
    network: [u8; 2],
}

/// Warum ein Text kein Netz fuer das VPN ist.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SubnetError {
    #[error("Netz wie 10.77.0.0/16 erwartet, nicht '{0}'")]
    Malformed(String),
    #[error("{0} ist kein privates Netz")]
    NotPrivate(Ipv4Addr),
}

impl VpnSubnet {
    pub(crate) fn random() -> Result<Self, getrandom::Error> {
        let span = u32::from(LAST_RANDOM - FIRST_RANDOM) + 1;
        let offset = u8::try_from(getrandom::u32()? % span).unwrap_or_default();
        Ok(Self {
            network: [10, FIRST_RANDOM + offset],
        })
    }

    #[must_use]
    pub(crate) fn address(self, host: u16) -> Ipv4Addr {
        let [a, b] = self.network;
        let [c, d] = host.to_be_bytes();
        Ipv4Addr::new(a, b, c, d)
    }

    #[must_use]
    pub(crate) fn broadcast(self) -> Ipv4Addr {
        self.address(u16::MAX)
    }
}

impl fmt::Display for VpnSubnet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.address(0), Wire::VPN_PREFIX)
    }
}

impl FromStr for VpnSubnet {
    type Err = SubnetError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let malformed = || SubnetError::Malformed(text.to_owned());
        let (address, prefix) = text.trim().split_once('/').ok_or_else(malformed)?;
        let address: Ipv4Addr = address.parse().map_err(|_| malformed())?;
        let [a, b, 0, 0] = address.octets() else {
            return Err(malformed());
        };
        if prefix.parse() != Ok(Wire::VPN_PREFIX) {
            return Err(malformed());
        }
        if !address.is_private() {
            return Err(SubnetError::NotPrivate(address));
        }
        Ok(Self { network: [a, b] })
    }
}

impl TryFrom<String> for VpnSubnet {
    type Error = SubnetError;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl From<VpnSubnet> for String {
    fn from(subnet: VpnSubnet) -> Self {
        subnet.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_round_trips_and_numbers_hosts() {
        let subnet: VpnSubnet = "10.77.0.0/16".parse().unwrap();
        assert_eq!(subnet.to_string(), "10.77.0.0/16");
        assert_eq!(subnet.address(1), Ipv4Addr::new(10, 77, 0, 1));
        assert_eq!(subnet.address(258), Ipv4Addr::new(10, 77, 1, 2));
        assert_eq!(subnet.broadcast(), Ipv4Addr::new(10, 77, 255, 255));
        let json = serde_json::to_string(&subnet).unwrap();
        assert_eq!(serde_json::from_str::<VpnSubnet>(&json).unwrap(), subnet);
    }

    #[test]
    fn rejects_what_is_no_private_sixteen() {
        for text in ["10.77.0.0", "10.77.0.0/24", "10.77.1.0/16", "netz/16", ""] {
            assert!(
                matches!(text.parse::<VpnSubnet>(), Err(SubnetError::Malformed(_))),
                "{text}"
            );
        }
        assert_eq!(
            "8.8.0.0/16".parse::<VpnSubnet>(),
            Err(SubnetError::NotPrivate(Ipv4Addr::new(8, 8, 0, 0)))
        );
    }

    #[test]
    fn random_networks_avoid_the_crowded_ones() {
        for _ in 0..200 {
            let [a, b, ..] = VpnSubnet::random().unwrap().address(0).octets();
            assert_eq!(a, 10);
            assert!((FIRST_RANDOM..=LAST_RANDOM).contains(&b));
        }
    }
}
