//! Das private Netz (echo-388): feste Adressen, Tunnel und Weiterleitung,
//! mit echten Verbindungen, aber ohne Adapter.

// Hilfsfunktionen ausserhalb von #[test] zaehlen fuer clippy nicht als Test.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::net::Ipv4Addr;
use std::time::Duration;

use bytes::Bytes;
use common::{
    Login, TIMEOUT, TestClient, TestServer, connect, connect_to, settings, side_connection,
};
use echo_protocol::{Identity, Message, Role, Wire};
use echo_quic::PacketLink;
use echo_server::ServerSettings;
use tokio::sync::mpsc;

/// So lange wird gewartet, um zu sehen, dass nichts kommt.
const QUIET: Duration = Duration::from_millis(300);

fn vpn_settings() -> ServerSettings {
    ServerSettings {
        vpn_subnet: Some("10.77.0.0/16".parse().unwrap()),
        ..settings()
    }
}

/// Die eigene Adresse, wie sie im `Welcome` steht.
fn own_address(client: &TestClient) -> Option<Ipv4Addr> {
    let Message::Welcome { clients, .. } = &client.welcome else {
        unreachable!()
    };
    clients
        .iter()
        .find(|c| c.id == client.id)
        .and_then(|c| c.vpn_address)
}

#[tokio::test]
async fn everyone_gets_a_fixed_address_that_survives_a_restart() {
    let mut server = TestServer::start(vpn_settings());
    let alice = Identity::generate().unwrap().to_pem().unwrap();
    let login = |pem: &str| Login {
        identity: Some(Identity::from_pem(pem).unwrap()),
        ..Login::named("Alice")
    };
    let first = connect(&server, login(&alice)).await.unwrap();
    let bob = connect(&server, Login::named("Bob")).await.unwrap();
    assert_eq!(own_address(&first), Some(Ipv4Addr::new(10, 77, 0, 1)));
    assert_eq!(own_address(&bob), Some(Ipv4Addr::new(10, 77, 0, 2)));

    // Ein anderes Netz behaelt die Nummer.
    server.server.stop().await;
    server.server = TestServer::start_in(
        server.dir.path(),
        Some(ServerSettings {
            vpn_subnet: Some("10.99.0.0/16".parse().unwrap()),
            ..settings()
        }),
    );
    let carol = connect(&server, Login::named("Carol")).await.unwrap();
    let again = connect(&server, login(&alice)).await.unwrap();
    assert_eq!(own_address(&carol), Some(Ipv4Addr::new(10, 99, 0, 3)));
    assert_eq!(own_address(&again), Some(Ipv4Addr::new(10, 99, 0, 1)));
}

#[tokio::test]
async fn a_fresh_server_draws_its_network_once() {
    let dir = tempfile::TempDir::new().unwrap();
    let first = TestServer::start_in(dir.path(), None);
    let drawn = first.settings().vpn_subnet;
    assert!(drawn.is_some());
    first.stop().await;
    let second = TestServer::start_in(dir.path(), None);
    assert_eq!(second.settings().vpn_subnet, drawn);
}

#[tokio::test]
async fn without_the_network_there_is_no_address() {
    let server = TestServer::start(ServerSettings {
        vpn: false,
        ..vpn_settings()
    });
    let alice = connect_to(server.address(), &server.host(), Login::named("Alice"))
        .await
        .unwrap();
    assert_eq!(own_address(&alice), None);
}

/// Ein stehender Tunnel ohne Adapter.
struct Tunnel {
    _endpoint: quinn::Endpoint,
    link: PacketLink,
    packets: mpsc::UnboundedReceiver<Bytes>,
}

impl Tunnel {
    async fn open(server: &TestServer, client: &mut TestClient) -> Result<Self, String> {
        let token = ticket(client).await?;
        Self::with_token(server, &token).await
    }

    async fn with_token(server: &TestServer, token: &str) -> Result<Self, String> {
        let hello = Message::VpnHello {
            token: token.to_owned(),
        };
        let (endpoint, connection, _send, _recv, answer) =
            side_connection(server.address(), hello).await;
        answer?;
        let link = PacketLink::new(connection);
        let (sender, packets) = mpsc::unbounded_channel();
        let receiver = link.clone();
        tokio::spawn(async move { receiver.receive(|p| drop(sender.send(p))).await });
        Ok(Self {
            _endpoint: endpoint,
            link,
            packets,
        })
    }

    async fn next(&mut self, within: Duration) -> Option<Bytes> {
        tokio::time::timeout(within, self.packets.recv())
            .await
            .ok()
            .flatten()
    }

    async fn closed(&self) {
        tokio::time::timeout(TIMEOUT, self.link.connection().closed())
            .await
            .expect("Tunnel blieb offen");
    }
}

async fn ticket(client: &mut TestClient) -> Result<String, String> {
    match client.request(Message::RequestVpn).await {
        Message::VpnTicket { token, .. } => Ok(token),
        Message::Reply { error, .. } => Err(error.unwrap_or_default()),
        other => panic!("VpnTicket erwartet: {other:?}"),
    }
}

fn packet(source: Ipv4Addr, target: Ipv4Addr, size: usize) -> Bytes {
    let mut bytes = vec![0u8; size];
    bytes[0] = 0x45;
    bytes[12..16].copy_from_slice(&source.octets());
    bytes[16..20].copy_from_slice(&target.octets());
    bytes.into()
}

fn host(number: u8) -> Ipv4Addr {
    Ipv4Addr::new(10, 77, 0, number)
}

async fn active(watcher: &mut TestClient, id: u16, expected: bool) {
    watcher
        .event(|m| {
            matches!(m, Message::ClientChanged { client }
                if client.id == id && client.vpn_active == expected)
        })
        .await;
}

#[tokio::test]
async fn packets_reach_the_right_member_and_nobody_else() {
    let server = TestServer::start(vpn_settings());
    let mut alice = connect(&server, Login::named("Alice")).await.unwrap();
    let mut bob = connect(&server, Login::named("Bob")).await.unwrap();
    let mut carol = connect(&server, Login::named("Carol")).await.unwrap();
    let mut a = Tunnel::open(&server, &mut alice).await.unwrap();
    active(&mut bob, alice.id, true).await;
    let mut b = Tunnel::open(&server, &mut bob).await.unwrap();
    let mut c = Tunnel::open(&server, &mut carol).await.unwrap();

    // Volle MTU gleich zu Beginn, bevor quinn die Leitung vermessen hat.
    let full = packet(host(1), host(2), Wire::VPN_MTU.into());
    a.link.send(full.clone());
    assert_eq!(b.next(TIMEOUT).await, Some(full));
    let answer = packet(host(2), host(1), 60);
    b.link.send(answer.clone());
    assert_eq!(a.next(TIMEOUT).await, Some(answer));

    // Ein Rundruf geht an alle anderen, so finden sich Spiele.
    for target in [Ipv4Addr::BROADCAST, Ipv4Addr::new(10, 77, 255, 255)] {
        let search = packet(host(1), target, 60);
        a.link.send(search.clone());
        assert_eq!(b.next(TIMEOUT).await.as_ref(), Some(&search));
        assert_eq!(c.next(TIMEOUT).await.as_ref(), Some(&search));
    }

    // Falscher Absender, unbekanntes Ziel und kein IPv4 fallen weg.
    a.link.send(packet(host(3), host(2), 60));
    a.link.send(packet(host(1), host(9), 60));
    a.link.send(Bytes::from_static(b"kein Paket"));
    assert_eq!(b.next(QUIET).await, None);
    assert_eq!(c.next(QUIET).await, None);
    assert_eq!(a.next(QUIET).await, None);
}

#[tokio::test]
async fn a_tunnel_ends_with_its_connection_or_its_client() {
    let server = TestServer::start(vpn_settings());
    let mut alice = connect(&server, Login::named("Alice")).await.unwrap();
    let mut bob = connect(&server, Login::named("Bob")).await.unwrap();

    let tunnel = Tunnel::open(&server, &mut alice).await.unwrap();
    active(&mut bob, alice.id, true).await;
    tunnel.link.connection().close(0u32.into(), b"");
    active(&mut bob, alice.id, false).await;

    let tunnel = Tunnel::open(&server, &mut alice).await.unwrap();
    active(&mut bob, alice.id, true).await;
    alice.connection.close(0u32.into(), b"");
    tunnel.closed().await;
}

#[tokio::test]
async fn guests_get_no_tunnel_and_lose_theirs() {
    let server = TestServer::start(vpn_settings());
    let mut owner = connect(&server, Login::named("Alice")).await.unwrap();
    let mut bob = connect(&server, Login::named("Bob")).await.unwrap();
    let tunnel = Tunnel::open(&server, &mut bob).await.unwrap();
    let unused = ticket(&mut bob).await.unwrap();
    owner
        .ask(Message::SetRole {
            fingerprint: bob.identity.fingerprint().to_owned(),
            role: Role::Guest,
        })
        .await
        .unwrap();
    active(&mut owner, bob.id, false).await;
    tunnel.closed().await;
    assert_eq!(ticket(&mut bob).await.unwrap_err(), "Keine Berechtigung.");
    assert!(Tunnel::with_token(&server, &unused).await.is_err());
}

#[tokio::test]
async fn a_second_tunnel_of_the_same_key_replaces_the_first() {
    let server = TestServer::start(vpn_settings());
    let mut alice = connect(&server, Login::named("Alice")).await.unwrap();
    let mut bob = connect(&server, Login::named("Bob")).await.unwrap();
    let old = Tunnel::open(&server, &mut alice).await.unwrap();
    let mut new = Tunnel::open(&server, &mut alice).await.unwrap();
    let reason = tokio::time::timeout(TIMEOUT, old.link.connection().closed());
    assert!(matches!(
        reason.await.unwrap(),
        quinn::ConnectionError::ApplicationClosed(close)
            if close.error_code == Wire::VPN_REPLACED.into()
    ));
    let b = Tunnel::open(&server, &mut bob).await.unwrap();
    let hello = packet(host(2), host(1), 60);
    b.link.send(hello.clone());
    assert_eq!(new.next(TIMEOUT).await, Some(hello));
    assert!(Tunnel::with_token(&server, "erfunden").await.is_err());
}
