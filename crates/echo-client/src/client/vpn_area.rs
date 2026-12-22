//! Das private Netz (echo-393) im Client: wer es darf, ob es steht und wer
//! sonst darin ist. Steht neben `client.rs`; es sind dieselben Felder.

use std::net::Ipv4Addr;

use echo_protocol::Rights;

use super::Client;
use crate::vpn::VpnState;

/// Warum sich das private Netz nicht einschalten laesst.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VpnObstacle {
    /// Auf diesem System gibt es den Adapter nicht.
    Unsupported,
    /// Gaeste bleiben draussen.
    Guest,
}

/// Jemand anderes, der gerade im privaten Netz ist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VpnPeer {
    pub key: String,
    pub name: String,
    pub address: Ipv4Addr,
}

impl Client {
    #[must_use]
    pub fn vpn_state(&self) -> VpnState {
        self.vpn.state()
    }

    /// Die eigene feste Adresse; `None`, wenn der Server kein Netz anbietet.
    #[must_use]
    pub fn vpn_address(&self) -> Option<Ipv4Addr> {
        let snapshot = self.link.snapshot();
        snapshot.me()?.vpn.map(|vpn| vpn.address)
    }

    #[must_use]
    pub fn vpn_obstacle(&self) -> Option<VpnObstacle> {
        if !self.vpn.supported() {
            return Some(VpnObstacle::Unsupported);
        }
        let snapshot = self.link.snapshot();
        let allowed = snapshot.me().is_some_and(|me| Rights::may_use_vpn(me.role));
        (!allowed).then_some(VpnObstacle::Guest)
    }

    /// Die anderen im Netz, nach Namen.
    #[must_use]
    pub fn vpn_peers(&self) -> Vec<VpnPeer> {
        let snapshot = self.link.snapshot();
        let mut peers: Vec<VpnPeer> = snapshot
            .clients
            .iter()
            .filter(|client| !client.is_self)
            .filter_map(|client| {
                let vpn = client.vpn.filter(|vpn| vpn.active)?;
                Some(VpnPeer {
                    key: client.fingerprint.clone(),
                    name: client.name.clone(),
                    address: vpn.address,
                })
            })
            .collect();
        peers.sort_by_key(|peer| peer.name.to_lowercase());
        peers
    }

    pub fn switch_vpn(&mut self, on: bool) {
        if !on {
            self.vpn.stop();
        } else if self.vpn_obstacle().is_none() {
            self.vpn.start(self.settings.min_loading());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::demo::DemoLink;
    use crate::voice::Silent;
    use crate::vpn::{NoVpn, Vpn};

    /// Steht sofort, wenn man ihn einschaltet.
    #[derive(Default)]
    struct InstantVpn(VpnState);

    impl Vpn for InstantVpn {
        fn supported(&self) -> bool {
            true
        }

        fn state(&self) -> VpnState {
            self.0
        }

        fn start(&mut self, _min: Duration) {
            self.0 = VpnState::On;
        }

        fn stop(&mut self) {
            self.0 = VpnState::Off;
        }
    }

    fn client(link: DemoLink, vpn: Box<dyn Vpn>) -> Client {
        Client::demo(Box::new(link), Box::new(Silent)).with_vpn(vpn)
    }

    #[test]
    fn members_switch_it_on_and_see_the_others() {
        let mut client = client(DemoLink::connected(), Box::<InstantVpn>::default());
        assert_eq!(client.vpn_address(), Some(Ipv4Addr::new(10, 77, 0, 1)));
        assert_eq!(client.vpn_obstacle(), None);
        client.switch_vpn(true);
        assert_eq!(client.vpn_state(), VpnState::On);
        client.switch_vpn(false);
        assert_eq!(client.vpn_state(), VpnState::Off);
        let names: Vec<String> = client.vpn_peers().into_iter().map(|p| p.name).collect();
        assert_eq!(names, ["Anduin", "Illidan", "Sylvanas"]);
    }

    #[test]
    fn it_stays_off_where_it_cannot_run() {
        let mut other_system = client(DemoLink::connected(), Box::<NoVpn>::default());
        assert_eq!(other_system.vpn_obstacle(), Some(VpnObstacle::Unsupported));
        other_system.switch_vpn(true);
        assert_eq!(other_system.vpn_state(), VpnState::Off);

        let offline = client(DemoLink::disconnected(), Box::<InstantVpn>::default());
        assert_eq!(offline.vpn_address(), None);
        assert_eq!(offline.vpn_obstacle(), Some(VpnObstacle::Guest));
    }
}
