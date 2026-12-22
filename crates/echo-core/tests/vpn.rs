//! Der Tunnel ins private Netz gegen den echten Server, mit einem Adapter
//! aus zwei Kanaelen.

#![allow(clippy::unwrap_used, clippy::panic)]

mod common;

use std::io;
use std::net::Ipv4Addr;

use common::{TIMEOUT, TestClient, TestServer, settings, until};
use echo_core::{PacketDevice, RequestError, TransferError, TunnelEnd, VpnTicket, VpnTunnel};
use tokio::sync::{Mutex, mpsc};
use tokio::task::JoinHandle;

/// Was der Rechner schickt, kommt ueber `outgoing`; was ankommt, geht an
/// `incoming`.
struct FakeDevice {
    outgoing: Mutex<mpsc::UnboundedReceiver<Vec<u8>>>,
    incoming: mpsc::UnboundedSender<Vec<u8>>,
}

impl PacketDevice for FakeDevice {
    async fn receive(&self, buffer: &mut [u8]) -> io::Result<usize> {
        let packet = self.outgoing.lock().await.recv().await;
        let packet = packet.ok_or(io::ErrorKind::BrokenPipe)?;
        buffer[..packet.len()].copy_from_slice(&packet);
        Ok(packet.len())
    }

    fn send(&self, packet: &[u8]) -> impl Future<Output = io::Result<()>> + Send {
        let _ = self.incoming.send(packet.to_vec());
        std::future::ready(Ok(()))
    }
}

/// Der Rechner hinter dem Adapter.
struct Computer {
    sends: mpsc::UnboundedSender<Vec<u8>>,
    gets: mpsc::UnboundedReceiver<Vec<u8>>,
    tunnel: JoinHandle<TunnelEnd>,
}

impl Computer {
    async fn join(ticket: &VpnTicket) -> Self {
        let (sends, outgoing) = mpsc::unbounded_channel();
        let (incoming, gets) = mpsc::unbounded_channel();
        let device = FakeDevice {
            outgoing: Mutex::new(outgoing),
            incoming,
        };
        let tunnel = VpnTunnel::open(ticket).await.unwrap();
        let tunnel = tokio::spawn(async move { tunnel.run(&device).await });
        Self {
            sends,
            gets,
            tunnel,
        }
    }

    async fn end(self) -> TunnelEnd {
        tokio::time::timeout(TIMEOUT, self.tunnel)
            .await
            .unwrap()
            .unwrap()
    }
}

fn packet(source: Ipv4Addr, target: Ipv4Addr) -> Vec<u8> {
    let mut bytes = vec![0u8; 1280];
    bytes[0] = 0x45;
    bytes[12..16].copy_from_slice(&source.octets());
    bytes[16..20].copy_from_slice(&target.octets());
    bytes
}

fn vpn_active(client: &TestClient) -> bool {
    let snapshot = client.session.snapshot();
    snapshot
        .clients
        .iter()
        .any(|c| c.is_self && c.vpn.is_some_and(|v| v.active))
}

#[tokio::test]
async fn packets_travel_between_two_computers() {
    let server = TestServer::start(settings());
    let alice = TestClient::connect(&server, "Alice").await;
    let bob = TestClient::connect(&server, "Bob").await;
    let a = alice.session.request_vpn().await.unwrap();
    let b = bob.session.request_vpn().await.unwrap();
    assert_ne!(a.address, b.address);
    let alices = Computer::join(&a).await;
    let mut bobs = Computer::join(&b).await;
    until(&alice.session, |_| vpn_active(&alice)).await;

    // IPv6 bleibt daheim, das naechste Paket kommt trotzdem an.
    alices.sends.send(vec![0x60; 60]).unwrap();
    let hello = packet(a.address, b.address);
    alices.sends.send(hello.clone()).unwrap();
    let arrived = tokio::time::timeout(TIMEOUT, bobs.gets.recv()).await;
    assert_eq!(arrived.unwrap(), Some(hello));

    // Der Adapter faellt aus: der Tunnel endet und alle sehen es.
    let Computer { sends, tunnel, .. } = alices;
    drop(sends);
    assert!(matches!(tunnel.await.unwrap(), TunnelEnd::Device(_)));
    until(&alice.session, |_| !vpn_active(&alice)).await;
}

#[tokio::test]
async fn a_tunnel_says_why_it_ended() {
    let server = TestServer::start(settings());
    let alice = TestClient::connect(&server, "Alice").await;
    let ticket = alice.session.request_vpn().await.unwrap();
    let first = Computer::join(&ticket).await;
    let used = VpnTunnel::open(&ticket).await.unwrap_err();
    assert!(matches!(used, TransferError::Refused(Some(_))), "{used}");

    let second = Computer::join(&alice.session.request_vpn().await.unwrap()).await;
    assert_eq!(first.end().await, TunnelEnd::Replaced);

    let mut foreign = alice.session.request_vpn().await.unwrap();
    foreign.fingerprint = "SHA256:fremd".into();
    let refused = VpnTunnel::open(&foreign).await.unwrap_err();
    assert_eq!(refused, TransferError::WrongHost);

    alice.session.disconnect().await;
    assert!(matches!(second.end().await, TunnelEnd::Lost(_)));
    let error = alice.session.request_vpn().await.unwrap_err();
    assert_eq!(error, RequestError::NotConnected);
}
