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

    #[allow(clippy::unused_async)] // Dieselbe Signatur wie unter Windows.
    pub async fn receive(&self, _buffer: &mut [u8]) -> io::Result<usize> {
        Err(io::ErrorKind::Unsupported.into())
    }

    #[allow(clippy::unused_async)] // Dieselbe Signatur wie unter Windows.
    pub async fn send(&self, _packet: &[u8]) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

#[must_use]
pub fn local_networks() -> Vec<Network> {
    Vec::new()
}
