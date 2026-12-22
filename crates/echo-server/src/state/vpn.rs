//! Das private Netz unter der Sperre (echo-388): Adressen vergeben, Tunnel
//! anmelden, in Betrieb nehmen und schliessen. Die Pakete selbst gehen ueber
//! [`VpnRoutes`] daran vorbei.

use std::net::Ipv4Addr;
use std::sync::Arc;

use echo_protocol::{Message, Rights, Wire};

use super::{Inner, Refusal, ServerState, broadcast};
use crate::client::Client;
use crate::vpn::{Tunnel, VpnRoutes};

impl ServerState {
    /// Wer unter welcher Adresse zu erreichen ist — ohne Sperre.
    #[must_use]
    pub(crate) fn vpn_routes(&self) -> &VpnRoutes {
        &self.vpn_routes
    }

    /// Die feste Adresse eines Schluessels; `None`, wenn das Netz aus ist
    /// oder sich keine vergeben laesst. Beitreten geht auch ohne.
    pub(super) fn vpn_address(&self, inner: &mut Inner, fingerprint: &str) -> Option<Ipv4Addr> {
        let subnet = inner.settings.vpn_subnet.filter(|_| inner.settings.vpn)?;
        match inner.db.vpn_host(fingerprint) {
            Ok(host) => host.map(|host| subnet.address(host)),
            Err(error) => {
                self.log(&format!(
                    "Adresse im privaten Netz nicht gespeichert: {error}"
                ));
                None
            }
        }
    }

    /// Meldet einen Tunnel an und gibt die Eintrittskarte aus.
    pub(crate) fn request_vpn(&self, by: &Client) -> Result<Message, Refusal> {
        let mut inner = self.inner.lock();
        if !Rights::may_use_vpn(by.role()) {
            return Err("Keine Berechtigung.".into());
        }
        let address = by
            .vpn_address()
            .ok_or("Dieser Server bietet kein privates Netz an.")?;
        let token = echo_protocol::new_nonce().map_err(|e| e.to_string())?;
        inner.tunnels.issue(token.clone(), by.id());
        Ok(Message::VpnTicket {
            token,
            address,
            prefix: Wire::VPN_PREFIX,
            mtu: Wire::VPN_MTU,
        })
    }

    /// Loest das Token einer Tunnelverbindung ein; ab jetzt ist der Client
    /// unter seiner Adresse zu erreichen. `None`, wenn es nicht gilt.
    pub(crate) fn start_tunnel(
        &self,
        token: &str,
        connection: quinn::Connection,
    ) -> Option<Arc<Tunnel>> {
        let mut inner = self.inner.lock();
        let owner = inner.tunnels.redeem(token)?;
        let owner = inner.clients.get(owner)?;
        // Zwischen Karte und Tunnel kann jemand zum Gast geworden sein.
        if !Rights::may_use_vpn(owner.role()) {
            return None;
        }
        let address = owner.vpn_address()?;
        let (tunnel, replaced) = inner.tunnels.open(owner.id(), address, connection);
        if let Some(other) = replaced.and_then(|old| inner.clients.get(old.client))
            && other.id() != owner.id()
        {
            announce(&inner, &other, false);
        }
        announce(&inner, &owner, true);
        inner
            .db
            .log_event("vpn", &format!("{} ist als {address} da", owner.name()));
        Some(tunnel)
    }

    /// Die Tunnelverbindung ist zu.
    pub(crate) fn end_tunnel(&self, tunnel: &Tunnel) {
        let mut inner = self.inner.lock();
        if inner.tunnels.remove(tunnel)
            && let Some(owner) = inner.clients.get(tunnel.client)
        {
            announce(&inner, &owner, false);
        }
    }
}

/// Schliesst den Tunnel eines Clients, der ihn nicht mehr haben darf; das
/// Melden uebernimmt der Aufrufer mit der Aenderung, die dazu fuehrte.
pub(super) fn close_tunnel(inner: &mut Inner, client: &Client) {
    if inner.tunnels.close(client.id()) {
        client.set_vpn_active(false);
    }
}

fn announce(inner: &Inner, client: &Client, active: bool) {
    client.set_vpn_active(active);
    broadcast(
        inner,
        &Message::ClientChanged {
            client: client.to_dto(),
        },
        None,
    );
}
