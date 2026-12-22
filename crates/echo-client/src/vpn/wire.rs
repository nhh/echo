//! Was echo und der Prozess mit dem Adapter einander sagen: je Zeile ein
//! JSON-Wert ueber eine Pipe. Beide sind dieselbe Exe, eine Version braucht
//! es darum nicht.

use std::io;

use echo_core::VpnTicket;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader, Lines};

/// An den Prozess mit dem Adapter. `run` zaehlt die Versuche.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Command {
    /// Den Tunnel aufbauen; ein stehender geht vorher zu.
    Open {
        run: u32,
        ticket: VpnTicket,
    },
    Close,
}

/// Zurueck an echo. `run` ist der des Auftrags: eine Meldung zu einem
/// frueheren kann noch unterwegs sein, wenn der naechste schon laeuft.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Report {
    pub(super) run: u32,
    pub(super) news: News,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum News {
    Up,
    Down(Down),
}

/// Warum der Tunnel nicht (mehr) steht. Die Texte kommen vom System oder
/// von QUIC; echo setzt den Rest in Worte.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Down {
    /// An einem anderen Rechner eingeschaltet.
    Replaced,
    Connection(String),
    Adapter(String),
}

pub(super) async fn write<T: Serialize>(
    stream: &mut (impl AsyncWrite + Unpin),
    value: &T,
) -> io::Result<()> {
    let mut line = serde_json::to_vec(value)?;
    line.push(b'\n');
    stream.write_all(&line).await?;
    stream.flush().await
}

/// Liest Zeile um Zeile; `next` darf man fallen lassen, ohne dass etwas
/// verloren geht.
pub(super) struct Reader<R>(Lines<BufReader<R>>);

impl<R: AsyncRead + Unpin> Reader<R> {
    pub(super) fn new(stream: R) -> Self {
        Self(BufReader::new(stream).lines())
    }

    /// `None`, wenn die Gegenseite weg ist oder Unsinn schickt.
    pub(super) async fn next<T: DeserializeOwned>(&mut self) -> Option<T> {
        let line = self.0.next_line().await.ok()??;
        serde_json::from_str(&line).ok()
    }
}
