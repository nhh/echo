//! Der Prozess mit dem Adapter (echo-392): dieselbe Exe, mit
//! Administratorrechten gestartet. Er bekommt Eintrittskarten ueber eine
//! Pipe, haelt je eine Verbindung und einen Adapter und endet, sobald echo
//! die Pipe schliesst, auch durch einen Absturz.
//!
//! Den eigenen Schluessel, Einstellungen und Chats fasst er nie an.

use std::io;

use echo_core::{PacketDevice, TunnelEnd, VpnTicket, VpnTunnel};
use echo_devices::DeviceError;
use echo_devices::tunnel::{TunnelDevice, TunnelSettings};
use tokio::io::{AsyncRead, AsyncWrite};

use super::wire::{Command, Down, News, Reader, Report, write};

/// Der echte Adapter als [`PacketDevice`].
struct Adapter(TunnelDevice);

impl PacketDevice for Adapter {
    async fn receive(&self, buffer: &mut [u8]) -> io::Result<usize> {
        self.0.receive(buffer).await
    }

    async fn send(&self, packet: &[u8]) -> io::Result<()> {
        self.0.send(packet).await
    }
}

fn open_adapter(ticket: &VpnTicket) -> Result<Adapter, DeviceError> {
    TunnelDevice::open(TunnelSettings {
        address: ticket.address,
        prefix: ticket.prefix,
        mtu: ticket.mtu,
    })
    .map(Adapter)
}

/// Laeuft als Prozess mit dem Adapter, bis echo die Pipe `name` schliesst.
#[cfg(windows)]
pub fn run(name: &str) -> anyhow::Result<()> {
    let runtime = tokio::runtime::Runtime::new()?;
    runtime.block_on(async {
        let pipe = tokio::net::windows::named_pipe::ClientOptions::new().open(name)?;
        serve(pipe, open_adapter).await?;
        Ok(())
    })
}

/// Ausser unter Windows gibt es den Prozess nicht.
#[cfg(not(windows))]
pub fn run(_name: &str) -> anyhow::Result<()> {
    Err(DeviceError::Unsupported.into())
}

/// Erledigt einen Auftrag nach dem anderen; ein neuer beendet den alten.
/// Die Meldungen gehen ausserhalb der Wahl zwischen beiden hinaus, damit
/// nie eine halbe Zeile in der Pipe steht.
pub(super) async fn serve<S, D>(
    stream: S,
    open_device: impl Fn(&VpnTicket) -> Result<D, DeviceError>,
) -> io::Result<()>
where
    S: AsyncRead + AsyncWrite,
    D: PacketDevice,
{
    let (read, mut reports) = tokio::io::split(stream);
    let mut commands = Reader::new(read);
    let mut next = commands.next().await;
    while let Some(command) = next {
        let Command::Open { run, ticket } = command else {
            next = commands.next().await;
            continue;
        };
        let opened = tokio::select! {
            opened = open(&ticket, &open_device) => opened,
            newer = commands.next() => {
                next = newer;
                continue;
            }
        };
        let down = match opened {
            Err(down) => down,
            Ok((tunnel, device)) => {
                let news = News::Up;
                write(&mut reports, &Report { run, news }).await?;
                tokio::select! {
                    end = tunnel.run(&device) => reason(end),
                    newer = commands.next() => {
                        next = newer;
                        continue;
                    }
                }
            }
        };
        let news = News::Down(down);
        write(&mut reports, &Report { run, news }).await?;
        next = commands.next().await;
    }
    Ok(())
}

/// Erst die Verbindung, dann der Adapter: lehnt der Server ab, bleibt das
/// Netz des Rechners unberuehrt.
async fn open<D>(
    ticket: &VpnTicket,
    open_device: impl Fn(&VpnTicket) -> Result<D, DeviceError>,
) -> Result<(VpnTunnel, D), Down> {
    let tunnel = VpnTunnel::open(ticket)
        .await
        .map_err(|e| Down::Connection(e.to_string()))?;
    let device = open_device(ticket).map_err(|e| Down::Adapter(e.to_string()))?;
    Ok((tunnel, device))
}

fn reason(end: TunnelEnd) -> Down {
    match end {
        TunnelEnd::Replaced => Down::Replaced,
        TunnelEnd::Lost(detail) => Down::Connection(detail),
        TunnelEnd::Device(detail) => Down::Adapter(detail),
    }
}
