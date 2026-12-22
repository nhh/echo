//! Die offenen Eintrittskarten und laufenden Tunnel (echo-391). Die Registry
//! lebt unter der Sperre von `ServerState`; die Tabelle Adresse -> Tunnel
//! liegt zusaetzlich als Schnappschuss vor, den jedes Paket ohne Sperre liest.

use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use arc_swap::ArcSwap;
use bytes::Bytes;
use echo_protocol::{Ipv4Packet, Wire};
use echo_quic::PacketLink;
use tokio_util::sync::CancellationToken;

use super::VpnSubnet;
use crate::rate_limit::PacketLimiter;

/// So lange gilt eine Eintrittskarte, wie bei Dateien und Streams.
const LIFETIME: Duration = Duration::from_secs(60);

/// Rundrufe vervielfachen sich auf alle Tunnel; 100 je Sekunde reichen jeder
/// Suche im lokalen Netz.
const FLOOD_INTERVAL: Duration = Duration::from_millis(10);
const FLOOD_BURST: u32 = 100;

/// Der Client erfaehrt den Grund auf der Steuerverbindung.
const NO_REASON: u32 = 0;

/// Ein stehender Tunnel. Er gehoert einem Client und endet mit ihm.
#[derive(Debug)]
pub(crate) struct Tunnel {
    pub(crate) client: u16,
    address: Ipv4Addr,
    link: PacketLink,
    flood_limiter: PacketLimiter,
}

impl Tunnel {
    /// Legt auf; [`run`] endet dadurch.
    fn hang_up(&self, code: u32) {
        self.link.connection().close(code.into(), b"");
    }
}

/// Wer unter welcher Adresse zu erreichen ist, ohne Sperre zu lesen.
#[derive(Debug)]
pub(crate) struct VpnRoutes {
    broadcast: Ipv4Addr,
    tunnels: ArcSwap<HashMap<Ipv4Addr, Arc<Tunnel>>>,
}

impl VpnRoutes {
    #[must_use]
    pub(crate) fn new(subnet: Option<VpnSubnet>) -> Self {
        Self {
            broadcast: subnet.map_or(Ipv4Addr::BROADCAST, VpnSubnet::broadcast),
            tunnels: ArcSwap::default(),
        }
    }

    /// Reicht ein Paket weiter. Wer eine fremde Absenderadresse eintraegt,
    /// gaebe sich als ein anderer aus; das faellt weg.
    fn forward(&self, from: &Tunnel, bytes: &Bytes) {
        if bytes.len() > usize::from(Wire::VPN_MTU) {
            return;
        }
        let Some(packet) = Ipv4Packet::parse(bytes).filter(|p| p.source == from.address) else {
            return;
        };
        let tunnels = self.tunnels.load();
        if packet.is_for_everyone(self.broadcast) {
            if from.flood_limiter.allow() {
                for tunnel in tunnels.values().filter(|t| t.address != from.address) {
                    tunnel.link.send(bytes.clone());
                }
            }
        } else if let Some(tunnel) = tunnels.get(&packet.target) {
            tunnel.link.send(bytes.clone());
        }
    }
}

/// Fuehrt den Tunnel, bis er zugeht, geschlossen wird oder der Server stoppt.
pub(crate) async fn run(routes: &VpnRoutes, tunnel: &Tunnel, stopping: &CancellationToken) {
    tokio::select! {
        () = stopping.cancelled() => {}
        _ = tunnel.link.receive(|packet| routes.forward(tunnel, &packet)) => {}
    }
}

#[derive(Debug)]
struct PendingTunnel {
    client: u16,
    expires: Instant,
}

/// Eintrittskarten und laufende Tunnel.
#[derive(Debug)]
pub(crate) struct TunnelRegistry {
    pending: HashMap<String, PendingTunnel>,
    routes: Arc<VpnRoutes>,
}

impl TunnelRegistry {
    #[must_use]
    pub(crate) fn new(routes: Arc<VpnRoutes>) -> Self {
        Self {
            pending: HashMap::new(),
            routes,
        }
    }

    pub(crate) fn issue(&mut self, token: String, client: u16) {
        let now = Instant::now();
        self.pending.retain(|_, p| p.expires > now);
        let expires = now + LIFETIME;
        self.pending
            .insert(token, PendingTunnel { client, expires });
    }

    /// Loest ein Token ein; danach ist es verbraucht. Liefert den Client.
    pub(crate) fn redeem(&mut self, token: &str) -> Option<u16> {
        self.pending
            .remove(token)
            .filter(|p| p.expires > Instant::now())
            .map(|p| p.client)
    }

    /// Nimmt den Tunnel in Betrieb. Einen alten unter derselben Adresse loest
    /// er ab (derselbe Schluessel an zwei Rechnern) und liefert ihn.
    pub(crate) fn open(
        &mut self,
        client: u16,
        address: Ipv4Addr,
        connection: quinn::Connection,
    ) -> (Arc<Tunnel>, Option<Arc<Tunnel>>) {
        let tunnel = Arc::new(Tunnel {
            client,
            address,
            link: PacketLink::new(connection),
            flood_limiter: PacketLimiter::new(FLOOD_INTERVAL, FLOOD_BURST),
        });
        let mut tunnels = self.tunnels();
        let replaced = tunnels.insert(address, Arc::clone(&tunnel));
        self.routes.tunnels.store(Arc::new(tunnels));
        if let Some(old) = &replaced {
            old.hang_up(Wire::VPN_REPLACED);
        }
        (tunnel, replaced)
    }

    /// Nimmt genau diesen Tunnel heraus; `false`, wenn er schon abgeloest ist.
    pub(crate) fn remove(&mut self, tunnel: &Tunnel) -> bool {
        let mut tunnels = self.tunnels();
        let current = tunnels
            .get(&tunnel.address)
            .is_some_and(|t| std::ptr::eq(Arc::as_ptr(t), tunnel));
        if current {
            tunnels.remove(&tunnel.address);
            self.routes.tunnels.store(Arc::new(tunnels));
        }
        current
    }

    /// Schliesst den Tunnel eines Clients und verwirft seine offenen Karten;
    /// `true`, wenn einer stand.
    pub(crate) fn close(&mut self, client: u16) -> bool {
        self.pending.retain(|_, p| p.client != client);
        let mut tunnels = self.tunnels();
        let before = tunnels.len();
        tunnels.retain(|_, tunnel| {
            let keep = tunnel.client != client;
            if !keep {
                tunnel.hang_up(NO_REASON);
            }
            keep
        });
        let closed = tunnels.len() < before;
        if closed {
            self.routes.tunnels.store(Arc::new(tunnels));
        }
        closed
    }

    fn tunnels(&self) -> HashMap<Ipv4Addr, Arc<Tunnel>> {
        HashMap::clone(&self.routes.tunnels.load())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ticket_works_once_and_only_while_its_client_is_there() {
        let mut registry = TunnelRegistry::new(Arc::new(VpnRoutes::new(None)));
        registry.issue("a".into(), 1);
        registry.issue("b".into(), 2);
        assert_eq!(registry.redeem("a"), Some(1));
        assert_eq!(registry.redeem("a"), None);
        assert!(!registry.close(2), "ohne Tunnel gibt es nichts zu melden");
        assert_eq!(registry.redeem("b"), None);
    }

    #[test]
    fn an_old_ticket_is_void() {
        let mut registry = TunnelRegistry::new(Arc::new(VpnRoutes::new(None)));
        registry.issue("a".into(), 1);
        registry.pending.get_mut("a").unwrap().expires = Instant::now();
        assert_eq!(registry.redeem("a"), None);
    }
}
