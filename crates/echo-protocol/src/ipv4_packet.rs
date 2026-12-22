//! Der Kopf eines IPv4-Pakets, soweit das private Netz ihn braucht
//! (echo-388): wer schickt, wohin, und ob es an alle geht. Beide Seiten
//! lesen ihn hier: der Server prueft damit den Absender und waehlt den
//! Empfaenger, der Client haelt alles fern, was kein IPv4 ist.

use std::net::Ipv4Addr;

const HEADER: usize = 20;
const VERSION: u8 = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ipv4Packet {
    pub source: Ipv4Addr,
    pub target: Ipv4Addr,
}

impl Ipv4Packet {
    /// `None`, wenn es kein IPv4 ist oder schon der Kopf nicht passt.
    #[must_use]
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let header = bytes.first_chunk::<HEADER>()?;
        if header[0] >> 4 != VERSION {
            return None;
        }
        Some(Self {
            source: Ipv4Addr::new(header[12], header[13], header[14], header[15]),
            target: Ipv4Addr::new(header[16], header[17], header[18], header[19]),
        })
    }

    /// Rundruf oder Multicast: damit suchen Spiele im lokalen Netz.
    /// `broadcast` ist die Rundrufadresse des Netzes.
    #[must_use]
    pub fn is_for_everyone(&self, broadcast: Ipv4Addr) -> bool {
        self.target.is_broadcast() || self.target.is_multicast() || self.target == broadcast
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    const BROADCAST: Ipv4Addr = Ipv4Addr::new(10, 77, 255, 255);

    fn packet(target: [u8; 4]) -> Vec<u8> {
        let mut bytes = vec![0u8; 28];
        bytes[0] = 0x45;
        bytes[12..16].copy_from_slice(&[10, 77, 0, 1]);
        bytes[16..20].copy_from_slice(&target);
        bytes
    }

    #[test]
    fn reads_source_and_target() {
        let parsed = Ipv4Packet::parse(&packet([10, 77, 0, 2])).unwrap();
        assert_eq!(parsed.source, Ipv4Addr::new(10, 77, 0, 1));
        assert_eq!(parsed.target, Ipv4Addr::new(10, 77, 0, 2));
        assert!(!parsed.is_for_everyone(BROADCAST));
    }

    #[test]
    fn knows_what_goes_to_everyone() {
        for target in [[255; 4], [10, 77, 255, 255], [224, 0, 0, 251]] {
            let parsed = Ipv4Packet::parse(&packet(target)).unwrap();
            assert!(parsed.is_for_everyone(BROADCAST), "{target:?}");
        }
    }

    #[test]
    fn rejects_ipv6_and_short_packets() {
        let mut ipv6 = packet([10, 77, 0, 2]);
        ipv6[0] = 0x60;
        assert_eq!(Ipv4Packet::parse(&ipv6), None);
        assert_eq!(Ipv4Packet::parse(&packet([0; 4])[..19]), None);
    }

    proptest! {
        #[test]
        fn parsing_never_panics(bytes in proptest::collection::vec(any::<u8>(), 0..64)) {
            let _ = Ipv4Packet::parse(&bytes);
        }
    }
}
