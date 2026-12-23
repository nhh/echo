//! Ausser Windows: kein privates Netz (echo-394).

use std::io;

use super::{Network, TunnelSettings};
use crate::DeviceError;

/// Laesst sich nicht anlegen.
#[derive(Debug)]
pub struct TunnelDevice(());

impl TunnelDevice {
    pub fn open(_settings: TunnelSettings) -> Result<Self, DeviceError> {
        Err(DeviceError::Unsupported)
    }

    pub fn plug_in(&self, _settings: TunnelSettings) -> Result<(), DeviceError> {
        Err(DeviceError::Unsupported)
    }

    pub fn unplug(&self) -> Result<(), DeviceError> {
        Err(DeviceError::Unsupported)
    }

    pub fn receive(&self, _buffer: &mut [u8]) -> impl Future<Output = io::Result<usize>> {
        std::future::ready(Err(io::ErrorKind::Unsupported.into()))
    }

    pub fn send(&self, _packet: &[u8]) -> impl Future<Output = io::Result<()>> {
        std::future::ready(Err(io::ErrorKind::Unsupported.into()))
    }
}

#[must_use]
pub fn local_networks() -> Vec<Network> {
    Vec::new()
}
