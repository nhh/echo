//! Ohne Windows gibt es keine Geraete: dieselbe API, jeder Start liefert
//! `DeviceError::Unsupported`. So baut der Workspace unter Linux (Server,
//! CI), und der Client sagt dem Nutzer, warum es still bleibt.

use echo_media::dsp::DeviceFormat;

use super::{AudioDevice, AudioProgram, CaptureSink, DeviceEvent, Direction, LoopbackTarget};
use super::{OpenedDevice, RenderSource};
use crate::DeviceError;

/// Die Geraete einer Richtung; hier keine.
pub fn list_devices(_direction: Direction) -> Result<Vec<AudioDevice>, DeviceError> {
    Err(DeviceError::Unsupported)
}

/// Die Programme mit Ton; hier keine.
pub fn list_programs() -> Result<Vec<AudioProgram>, DeviceError> {
    Err(DeviceError::Unsupported)
}

/// Die Aufnahme vom Mikrofon.
#[derive(Debug)]
pub struct CaptureStream {
    device: OpenedDevice,
}

impl CaptureStream {
    pub fn start<S, F, E>(
        _wanted: Option<&str>,
        _make_sink: F,
        _on_error: E,
    ) -> Result<Self, DeviceError>
    where
        S: CaptureSink + 'static,
        F: FnOnce(DeviceFormat) -> Result<S, DeviceError> + Send + 'static,
        E: FnMut(DeviceError) + Send + 'static,
    {
        Err(DeviceError::Unsupported)
    }

    #[must_use]
    pub fn device(&self) -> &OpenedDevice {
        &self.device
    }

    #[must_use]
    pub fn is_running(&self) -> bool {
        false
    }
}

/// Die Wiedergabe am Lautsprecher.
#[derive(Debug)]
pub struct RenderStream {
    device: OpenedDevice,
}

impl RenderStream {
    pub fn start<R, F, E>(
        _wanted: Option<&str>,
        _make_source: F,
        _on_error: E,
    ) -> Result<Self, DeviceError>
    where
        R: RenderSource + 'static,
        F: FnOnce(DeviceFormat) -> Result<R, DeviceError> + Send + 'static,
        E: FnMut(DeviceError) + Send + 'static,
    {
        Err(DeviceError::Unsupported)
    }

    #[must_use]
    pub fn device(&self) -> &OpenedDevice {
        &self.device
    }

    #[must_use]
    pub fn is_running(&self) -> bool {
        false
    }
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

/// Meldet Wechsel der Geraete.
#[derive(Debug)]
pub struct DeviceWatcher;

impl DeviceWatcher {
    pub fn start(
        _on_event: impl Fn(DeviceEvent) + Send + Sync + 'static,
    ) -> Result<Self, DeviceError> {
        Err(DeviceError::Unsupported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Silence;

    impl RenderSource for Silence {
        fn render(&mut self, _output: &mut [u8]) -> usize {
            0
        }
    }

    struct Drop;

    impl CaptureSink for Drop {
        fn push(&mut self, _bytes: &[u8]) -> Result<(), DeviceError> {
            Ok(())
        }
    }

    #[test]
    fn everything_says_unsupported() {
        assert_eq!(
            list_devices(Direction::Capture),
            Err(DeviceError::Unsupported)
        );
        assert_eq!(list_programs(), Err(DeviceError::Unsupported));
        assert!(CaptureStream::start(None, |_| Ok(Drop), |_| {}).is_err());
        assert!(RenderStream::start(None, |_| Ok(Silence), |_| {}).is_err());
        assert!(LoopbackCapture::start(LoopbackTarget::SystemWithoutEcho, |_| {}, |_| {}).is_err());
        assert!(DeviceWatcher::start(|_| {}).is_err());
    }
}
