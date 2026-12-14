//! Ausser Windows: kein Andocken.

use super::{NativeWindow, SavedFrame, TrayEvent};
use crate::DeviceError;
use crate::video::Rect;

pub fn make_overlay(_window: NativeWindow, _bounds: Rect) -> Result<(), DeviceError> {
    Err(DeviceError::Unsupported)
}

pub fn place_overlay(_window: NativeWindow, _bounds: Rect) -> Result<(), DeviceError> {
    Err(DeviceError::Unsupported)
}

pub fn set_click_through(_window: NativeWindow, _through: bool) -> Result<(), DeviceError> {
    Err(DeviceError::Unsupported)
}

#[must_use]
pub fn window_bounds(_window: NativeWindow) -> Option<Rect> {
    None
}

#[must_use]
pub fn cursor_position() -> Option<(i32, i32)> {
    None
}

pub fn make_panel(_window: NativeWindow, _bounds: Rect) -> Result<SavedFrame, DeviceError> {
    Err(DeviceError::Unsupported)
}

pub fn restore_frame(_window: NativeWindow, _saved: &SavedFrame) -> Result<(), DeviceError> {
    Err(DeviceError::Unsupported)
}

pub fn show(_window: NativeWindow, _visible: bool) {}

pub fn bring_to_front(_window: NativeWindow) {}

pub fn repaint(_window: NativeWindow) -> Result<(), DeviceError> {
    Ok(())
}

pub fn maximize(_window: NativeWindow) {}

/// Kein Tray ausser unter Windows.
#[derive(Debug)]
pub struct Tray;

impl Tray {
    pub fn new(_tooltip: &str, _menu: &super::TrayMenu) -> Result<Self, DeviceError> {
        Err(DeviceError::Unsupported)
    }

    #[must_use]
    pub fn poll(&self) -> Option<TrayEvent> {
        None
    }
}
