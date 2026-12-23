//! Wintun ueber `tun-rs`, der Start mit Administratorrechten und die
//! Gegenstelle einer Pipe.

use std::ffi::OsStr;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;

use getifaddrs::{Address, getifaddrs};
use windows::Win32::Foundation::{ERROR_CANCELLED, HANDLE};
use windows::Win32::System::Pipes::GetNamedPipeClientProcessId;
use windows::Win32::System::Threading::GetProcessId;
use windows::Win32::UI::Shell::{
    SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
use windows::core::{PCWSTR, w};

use super::{Network, TunnelSettings};
use crate::{DeviceError, OsContext};

const ADAPTER_NAME: &str = "echo VPN";

/// Immer dieselbe Kennung, damit Windows nicht bei jedem Einschalten ein
/// neues Netzwerk anlegt und dessen Firewall-Freigaben vergisst.
const ADAPTER_GUID: u128 = 0x6563_686f_2076_706e_2061_6461_7074_0001;

/// Vor WLAN und Kabel: Spiele suchen per Rundruf, und der geht nur in das
/// Netz mit der kleinsten Metrik.
const METRIC: u16 = 1;

fn os(error: impl std::fmt::Display) -> DeviceError {
    DeviceError::os(OsContext::Tunnel, error)
}

/// Der Adapter; mit dem Wert verschwindet er aus dem System. Braucht
/// Administratorrechte und die Laufzeit von tokio.
pub struct TunnelDevice(tun_rs::AsyncDevice);

impl std::fmt::Debug for TunnelDevice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TunnelDevice").finish_non_exhaustive()
    }
}

impl TunnelDevice {
    pub fn open(settings: TunnelSettings) -> Result<Self, DeviceError> {
        tun_rs::DeviceBuilder::new()
            .name(ADAPTER_NAME)
            .device_guid(ADAPTER_GUID)
            .ipv4(settings.address, settings.prefix, None)
            .mtu(settings.mtu)
            .metric(METRIC)
            .build_async()
            .map(Self)
            .map_err(os)
    }

    /// Schliesst einen abgezogenen Adapter wieder an, auch mit einer anderen
    /// Adresse. Ihn stattdessen neu anzulegen scheitert: Windows startet den
    /// Treiber kurz nach dem Entfernen nicht noch einmal (echo-397).
    pub fn plug_in(&self, settings: TunnelSettings) -> Result<(), DeviceError> {
        self.0.set_mtu(settings.mtu).map_err(os)?;
        self.0
            .set_network_address(settings.address, settings.prefix, None)
            .map_err(os)?;
        self.0.enabled(true).map_err(os)
    }

    /// Zieht das Kabel: der Adapter bleibt, traegt aber nichts mehr.
    pub fn unplug(&self) -> Result<(), DeviceError> {
        self.0.enabled(false).map_err(os)
    }

    pub async fn receive(&self, buffer: &mut [u8]) -> io::Result<usize> {
        self.0.recv(buffer).await
    }

    pub async fn send(&self, packet: &[u8]) -> io::Result<()> {
        self.0.send(packet).await.map(drop)
    }
}

/// Die IPv4-Netze, in denen der Rechner schon steckt, ohne den eigenen
/// Adapter. Leer, wenn Windows sie nicht verraet: dann wird nicht gewarnt.
#[must_use]
pub fn local_networks() -> Vec<Network> {
    let Ok(interfaces) = getifaddrs() else {
        return Vec::new();
    };
    interfaces
        .filter(|interface| interface.name != ADAPTER_NAME && interface.description != ADAPTER_NAME)
        .filter_map(|interface| match interface.address {
            Address::V4(network) => {
                let prefix = network.netmask?.to_bits().leading_ones();
                Some(Network::new(network.address, u8::try_from(prefix).ok()?))
            }
            _ => None,
        })
        .collect()
}

fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain(std::iter::once(0)).collect()
}

/// Startet `program` ohne Fenster mit Administratorrechten; Windows fragt
/// dazu nach. Liefert die Prozessnummer. Wartet, bis die Frage beantwortet
/// ist, gehoert also nicht auf den Thread der Oberflaeche.
#[allow(unsafe_code)]
pub fn start_elevated(program: &Path, arguments: &str) -> Result<u32, DeviceError> {
    let file = wide(program.as_os_str());
    let parameters = wide(OsStr::new(arguments));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: u32::try_from(size_of::<SHELLEXECUTEINFOW>()).map_err(os)?,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(parameters.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    // SAFETY: `info` ist vollstaendig, seine Texte enden auf 0 und leben bis
    // nach dem Aufruf.
    unsafe { ShellExecuteExW(&raw mut info) }.map_err(|error| {
        if error.code() == ERROR_CANCELLED.to_hresult() {
            DeviceError::Declined
        } else {
            os(error)
        }
    })?;
    if info.hProcess.is_invalid() {
        return Err(os("no process"));
    }
    // SAFETY: wegen SEE_MASK_NOCLOSEPROCESS gehoert der Handle uns; ab hier
    // schliesst ihn `process`.
    let process = unsafe { OwnedHandle::from_raw_handle(info.hProcess.0) };
    // SAFETY: `process` haelt den Handle offen.
    match unsafe { GetProcessId(HANDLE(process.as_raw_handle())) } {
        0 => Err(os(io::Error::last_os_error())),
        id => Ok(id),
    }
}

/// Die Nummer des Prozesses, der sich mit unserer Pipe verbunden hat.
#[allow(unsafe_code)]
pub fn pipe_client_process(pipe: &impl AsRawHandle) -> Result<u32, DeviceError> {
    let mut id = 0;
    // SAFETY: `pipe` haelt den Handle offen, `id` lebt bis nach dem Aufruf.
    unsafe { GetNamedPipeClientProcessId(HANDLE(pipe.as_raw_handle()), &raw mut id) }
        .map_err(os)?;
    Ok(id)
}
