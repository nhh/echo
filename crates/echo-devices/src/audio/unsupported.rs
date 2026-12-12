//! Den Ton eines Programms gibt es nur unter Windows (Process Loopback):
//! dieselbe API, jeder Start liefert `DeviceError::Unsupported`, und der
//! Client sagt dem Nutzer, warum.

use super::{AudioProgram, LoopbackTarget};
use crate::DeviceError;

/// Die Programme mit Ton; hier keine.
pub fn list_programs() -> Result<Vec<AudioProgram>, DeviceError> {
    Err(DeviceError::Unsupported)
}

/// Der Ton eines Programms oder des ganzen Systems.
#[derive(Debug)]
pub struct LoopbackCapture;

impl LoopbackCapture {
    pub fn start<F, E>(
        _target: LoopbackTarget,
        _on_frame: F,
        _on_end: E,
    ) -> Result<Self, DeviceError>
    where
        F: FnMut(&[f32]) + Send + 'static,
        E: FnOnce(Option<DeviceError>) + Send + 'static,
    {
        Err(DeviceError::Unsupported)
    }

    #[must_use]
    pub fn is_running(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_says_unsupported() {
        assert_eq!(list_programs(), Err(DeviceError::Unsupported));
        assert!(LoopbackCapture::start(LoopbackTarget::SystemWithoutEcho, |_| {}, |_| {}).is_err());
    }
}
