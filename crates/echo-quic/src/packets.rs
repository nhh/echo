//! Lose Pakete ueber eine Verbindung (echo-388): je Paket ein Datagramm,
//! und was gerade nicht hineinpasst, als eigener unidirektionaler Stream.
//! Beide Seiten eines Tunnels nehmen denselben Weg, darum steht er hier.
//!
//! Zu gross ist ein Paket nur am Anfang, bis quinn die MTU der Leitung kennt,
//! oder auf Leitungen mit kleiner MTU. Verloren geht es so nicht: Programme
//! im Tunnel erfuehren sonst nie, warum nichts ankommt.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use bytes::Bytes;
use quinn::{Connection, ConnectionError, SendDatagramError};
use tokio::sync::mpsc;

/// Groesser ist kein Paket; laengere Streams fallen weg.
const MAX_PACKET: usize = 2048;

/// Mehr Pakete warten nicht zugleich auf einen Stream; darueber wird
/// verworfen wie auf jeder vollen Leitung.
const MAX_STREAMS_IN_FLIGHT: usize = 256;

/// Eine Verbindung, die nur Pakete traegt. Billig zu klonen.
#[derive(Debug, Clone)]
pub struct PacketLink {
    connection: Connection,
    streams_in_flight: Arc<AtomicUsize>,
}

impl PacketLink {
    #[must_use]
    pub fn new(connection: Connection) -> Self {
        Self {
            connection,
            streams_in_flight: Arc::default(),
        }
    }

    #[must_use]
    pub fn connection(&self) -> &Connection {
        &self.connection
    }

    /// Schickt ein Paket, ohne zu warten; ist die Leitung voll, weicht das
    /// aelteste wartende. Nur in der Laufzeit von tokio zu rufen.
    pub fn send(&self, packet: Bytes) {
        if matches!(
            self.connection.send_datagram(packet.clone()),
            Err(SendDatagramError::TooLarge)
        ) {
            self.send_as_stream(packet);
        }
    }

    fn send_as_stream(&self, packet: Bytes) {
        if self.streams_in_flight.fetch_add(1, Ordering::AcqRel) >= MAX_STREAMS_IN_FLIGHT {
            self.streams_in_flight.fetch_sub(1, Ordering::AcqRel);
            return;
        }
        let link = self.clone();
        tokio::spawn(async move {
            // Ein abgebrochener Stream ist ein verlorenes Paket, mehr nicht.
            if let Ok(mut stream) = link.connection.open_uni().await {
                let _ = stream.write_all(&packet).await;
                let _ = stream.finish();
            }
            link.streams_in_flight.fetch_sub(1, Ordering::AcqRel);
        });
    }

    /// Reicht jedes ankommende Paket an `deliver`, bis die Verbindung endet.
    pub async fn receive(&self, mut deliver: impl FnMut(Bytes)) -> ConnectionError {
        let (sender, mut from_streams) = mpsc::channel(MAX_STREAMS_IN_FLIGHT);
        loop {
            tokio::select! {
                datagram = self.connection.read_datagram() => match datagram {
                    Ok(packet) => deliver(packet),
                    Err(error) => return error,
                },
                stream = self.connection.accept_uni() => match stream {
                    Ok(stream) => read_stream(stream, sender.clone()),
                    Err(error) => return error,
                },
                Some(packet) = from_streams.recv() => deliver(packet),
            }
        }
    }
}

fn read_stream(mut stream: quinn::RecvStream, packets: mpsc::Sender<Bytes>) {
    tokio::spawn(async move {
        if let Ok(packet) = stream.read_to_end(MAX_PACKET).await {
            let _ = packets.send(packet.into()).await;
        }
    });
}
