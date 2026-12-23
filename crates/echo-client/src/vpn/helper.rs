//! Der Prozess mit dem Adapter (echo-392): dieselbe Exe, mit
//! Administratorrechten gestartet. Er bekommt Eintrittskarten ueber eine
//! Pipe, haelt je eine Verbindung und einen Adapter und endet, sobald echo
//! die Pipe schliesst, auch durch einen Absturz. Der Adapter bleibt bis
//! dahin derselbe und ist ohne Tunnel nur abgezogen (echo-397).
//!
//! Den eigenen Schluessel, Einstellungen und Chats fasst er nie an.

use std::io;

use echo_core::{PacketDevice, TunnelEnd, VpnTicket, VpnTunnel};
use echo_devices::DeviceError;
use echo_devices::tunnel::{TunnelDevice, TunnelSettings};
use tokio::io::{AsyncRead, AsyncWrite};

use super::wire::{Command, Down, News, Reader, Report, write};

/// Ein Adapter, der einen Tunnel nach dem anderen traegt.
pub(super) trait Pluggable: PacketDevice {
    /// Schliesst ihn nach [`Self::unplug`] fuer einen neuen Tunnel an.
    fn plug_in(&self, ticket: &VpnTicket) -> Result<(), DeviceError>;
    fn unplug(&self) -> Result<(), DeviceError>;
}

/// Der echte Adapter.
struct Adapter(TunnelDevice);

impl PacketDevice for Adapter {
    async fn receive(&self, buffer: &mut [u8]) -> io::Result<usize> {
        self.0.receive(buffer).await
    }

    async fn send(&self, packet: &[u8]) -> io::Result<()> {
        self.0.send(packet).await
    }
}

impl Pluggable for Adapter {
    fn plug_in(&self, ticket: &VpnTicket) -> Result<(), DeviceError> {
        self.0.plug_in(settings(ticket))
    }

    fn unplug(&self) -> Result<(), DeviceError> {
        self.0.unplug()
    }
}

fn settings(ticket: &VpnTicket) -> TunnelSettings {
    TunnelSettings {
        address: ticket.address,
        prefix: ticket.prefix,
        mtu: ticket.mtu,
    }
}

fn open_adapter(ticket: &VpnTicket) -> Result<Adapter, DeviceError> {
    TunnelDevice::open(settings(ticket)).map(Adapter)
}

/// Laeuft als Prozess mit dem Adapter, bis echo die Pipe `name` schliesst.
pub fn run(name: &str) -> anyhow::Result<()> {
    let runtime = tokio::runtime::Runtime::new()?;
    runtime.block_on(async {
        serve(connect(name)?, open_adapter).await?;
        Ok(())
    })
}

#[cfg(windows)]
fn connect(name: &str) -> io::Result<tokio::net::windows::named_pipe::NamedPipeClient> {
    tokio::net::windows::named_pipe::ClientOptions::new().open(name)
}

/// Ausser unter Windows startet echo den Prozess nie.
#[cfg(not(windows))]
fn connect(_name: &str) -> io::Result<tokio::io::DuplexStream> {
    Err(io::ErrorKind::Unsupported.into())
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
    D: Pluggable,
{
    let (read, mut reports) = tokio::io::split(stream);
    let mut commands = Reader::new(read);
    let mut unplugged = None;
    let mut next = commands.next().await;
    while let Some(command) = next {
        let Command::Open { run, ticket } = command else {
            next = commands.next().await;
            continue;
        };
        let opened = tokio::select! {
            opened = open(&ticket, &mut unplugged, &open_device) => opened,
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
                let ended = tokio::select! {
                    end = tunnel.run(&device) => Ok(reason(end)),
                    newer = commands.next() => Err(newer),
                };
                // Einen kaputten Adapter ersetzt der naechste Auftrag.
                if !matches!(ended, Ok(Down::Adapter(_))) && device.unplug().is_ok() {
                    unplugged = Some(device);
                }
                match ended {
                    Ok(down) => down,
                    Err(newer) => {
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
/// Netz des Rechners unberuehrt. Ein abgezogener Adapter wird wieder
/// angeschlossen; misslingt das, ist er weg und der naechste Auftrag legt
/// einen neuen an.
async fn open<D: Pluggable>(
    ticket: &VpnTicket,
    unplugged: &mut Option<D>,
    open_device: impl Fn(&VpnTicket) -> Result<D, DeviceError>,
) -> Result<(VpnTunnel, D), Down> {
    let tunnel = VpnTunnel::open(ticket)
        .await
        .map_err(|e| Down::Connection(e.to_string()))?;
    let device = match unplugged.take() {
        Some(device) => device.plug_in(ticket).map(|()| device),
        None => open_device(ticket),
    };
    let device = device.map_err(|e| Down::Adapter(e.to_string()))?;
    Ok((tunnel, device))
}

fn reason(end: TunnelEnd) -> Down {
    match end {
        TunnelEnd::Replaced => Down::Replaced,
        TunnelEnd::Lost(detail) => Down::Connection(detail),
        TunnelEnd::Device(detail) => Down::Adapter(detail),
    }
}
