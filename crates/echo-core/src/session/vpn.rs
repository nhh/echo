//! Der eigene Tunnel ins private Netz (echo-392): die Eintrittskarte ueber
//! den Steuerkanal, dann eine eigene Verbindung, die Pakete zwischen einem
//! Adapter und dem Server traegt.
//!
//! Der Adapter braucht Administratorrechte und lebt darum in einem eigenen
//! Prozess. Dorthin geht nur das [`VpnTicket`], nie der eigene Schluessel;
//! [`VpnTunnel`] kommt ohne [`Session`] aus.

use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;

use bytes::Bytes;
use echo_protocol::{Ipv4Packet, Message, Wire};
use echo_quic::PacketLink;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use super::Session;
use super::commands::refusal;
use super::data_connection::{DataLink, DataProfile, DataTarget, TransferError};
use crate::RequestError;
use crate::link_history::Traffic;

/// So viele Pakete warten auf den Adapter; darueber wird verworfen.
const DEVICE_QUEUE: usize = 1024;

/// Ein Adapter liefert nie mehr als ein IP-Paket am Stueck.
const READ_BUFFER: usize = 64 * 1024;

/// Alles, was ein Prozess ohne Sitzung zum Aufbau des Tunnels braucht.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VpnTicket {
    pub token: String,
    pub address: Ipv4Addr,
    pub prefix: u8,
    pub mtu: u16,
    pub server: SocketAddr,
    pub host: String,
    /// Der Host-Schluessel, den die Verbindung zeigen muss.
    pub fingerprint: String,
}

/// Ein Netzwerkadapter, der IP-Pakete hergibt und annimmt.
pub trait PacketDevice {
    /// Das naechste Paket, das der Rechner ins Netz schickt.
    fn receive(&self, buffer: &mut [u8]) -> impl Future<Output = io::Result<usize>> + Send;
    /// Ein Paket aus dem Netz an den Rechner.
    fn send(&self, packet: &[u8]) -> impl Future<Output = io::Result<()>> + Send;
}

/// Warum ein Tunnel endete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TunnelEnd {
    /// Derselbe Schluessel hat an einem anderen Rechner einen aufgebaut.
    Replaced,
    /// Die Verbindung ist weg, mit dem Text von QUIC.
    Lost(String),
    /// Der Adapter ist weg, mit dem Text des Systems.
    Device(String),
}

impl Session {
    /// Meldet den eigenen Tunnel an.
    pub async fn request_vpn(&self) -> Result<VpnTicket, RequestError> {
        let target = self.data_target().map_err(|_| RequestError::NotConnected)?;
        match self.ask(Message::RequestVpn).await? {
            Message::VpnTicket {
                token,
                address,
                prefix,
                mtu,
            } => Ok(VpnTicket {
                token,
                address,
                prefix,
                mtu,
                server: target.address,
                host: target.host,
                fingerprint: target.fingerprint,
            }),
            answer => Err(refusal(answer)),
        }
    }
}

/// Ein stehender Tunnel; ab jetzt ist die eigene Adresse zu erreichen.
#[derive(Debug)]
pub struct VpnTunnel {
    // Haelt Endpunkt und Anmelde-Stream am Leben.
    _link: DataLink,
    packets: PacketLink,
    address: Ipv4Addr,
}

impl VpnTunnel {
    pub async fn open(ticket: &VpnTicket) -> Result<Self, TransferError> {
        let target = DataTarget {
            address: ticket.server,
            host: ticket.host.clone(),
            fingerprint: ticket.fingerprint.clone(),
            traffic: Arc::new(Traffic::default()),
        };
        let hello = Message::VpnHello {
            token: ticket.token.clone(),
        };
        let link = DataLink::open_with(&target, hello, DataProfile::Tunnel).await?;
        Ok(Self {
            packets: PacketLink::new(link.connection.clone()),
            _link: link,
            address: ticket.address,
        })
    }

    /// Traegt Pakete in beide Richtungen, bis eine Seite endet. Faellt die
    /// Zukunft vorher weg, ist der Tunnel zu.
    pub async fn run(self, device: &impl PacketDevice) -> TunnelEnd {
        let (queue, waiting) = mpsc::channel(DEVICE_QUEUE);
        tokio::select! {
            end = self.device_to_server(device) => end,
            end = self.server_to_queue(queue) => end,
            end = queue_to_device(waiting, device) => end,
        }
    }

    async fn device_to_server(&self, device: &impl PacketDevice) -> TunnelEnd {
        let mut buffer = vec![0u8; READ_BUFFER];
        loop {
            let length = match device.receive(&mut buffer).await {
                Ok(length) => length,
                Err(error) => return TunnelEnd::Device(error.to_string()),
            };
            let packet = &buffer[..length.min(READ_BUFFER)];
            // Windows schickt auch IPv6 (Router-Suche); das Netz kann nur IPv4.
            if Ipv4Packet::parse(packet).is_some_and(|p| p.source == self.address) {
                self.packets.send(Bytes::copy_from_slice(packet));
            }
        }
    }

    async fn server_to_queue(&self, queue: mpsc::Sender<Bytes>) -> TunnelEnd {
        // Ist der Adapter zu langsam, faellt das Paket weg wie auf jeder Leitung.
        let error = self.packets.receive(|p| drop(queue.try_send(p))).await;
        match error {
            quinn::ConnectionError::ApplicationClosed(close)
                if close.error_code == Wire::VPN_REPLACED.into() =>
            {
                TunnelEnd::Replaced
            }
            error => TunnelEnd::Lost(error.to_string()),
        }
    }
}

impl Drop for VpnTunnel {
    fn drop(&mut self) {
        self.packets.connection().close(0u32.into(), b"");
    }
}

async fn queue_to_device(
    mut queue: mpsc::Receiver<Bytes>,
    device: &impl PacketDevice,
) -> TunnelEnd {
    while let Some(packet) = queue.recv().await {
        // Ein Paket, das der Adapter nicht nimmt, ist verloren, mehr nicht;
        // ist er ganz weg, merkt es das Lesen.
        let _ = device.send(&packet).await;
    }
    std::future::pending().await
}
