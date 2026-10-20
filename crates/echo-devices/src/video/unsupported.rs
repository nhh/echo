//! Ohne Windows keine Bildschirmaufnahme (echo-230): dieselbe API, jeder
//! Start liefert `DeviceError::Unsupported`.

use super::{CaptureOptions, FrameSink, MonitorInfo, ScreenSource, WindowInfo};
use crate::DeviceError;

pub fn list_monitors() -> Result<Vec<MonitorInfo>, DeviceError> {
    Err(DeviceError::Unsupported)
}

pub fn list_windows() -> Result<Vec<WindowInfo>, DeviceError> {
    Err(DeviceError::Unsupported)
}

/// Eine laufende Aufnahme; hier keine.
#[derive(Debug)]
pub struct ScreenCapture;

impl ScreenCapture {
    pub fn start(
        _source: &ScreenSource,
        _options: CaptureOptions,
        _sink: impl FrameSink,
    ) -> Result<Self, DeviceError> {
        Err(DeviceError::Unsupported)
    }

    #[must_use]
    pub fn is_running(&self) -> bool {
        false
    }

    pub fn stop(self) -> Result<(), DeviceError> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::video::BgraFrame;

    #[test]
    fn everything_says_unsupported() {
        assert_eq!(list_monitors(), Err(DeviceError::Unsupported));
        assert_eq!(list_windows(), Err(DeviceError::Unsupported));
        let started = ScreenCapture::start(
            &ScreenSource::Primary,
            CaptureOptions::default(),
            |_: &BgraFrame<'_>| {},
        );
        assert!(started.is_err());
    }
}
