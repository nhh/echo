//! COM fuer die Geraete-Threads. Jeder Strom hat seinen eigenen Thread im
//! Multithreaded Apartment; Abfragen (Geraeteliste, Programme) laufen auf
//! einem kurzen eigenen Thread, damit das Apartment des Aufrufers (der
//! UI-Thread ist STA) unberuehrt bleibt.

use std::thread;

use crate::DeviceError;

/// COM im MTA, solange der Wert lebt.
pub(super) struct Com;

impl Com {
    pub(super) fn mta() -> Result<Self, DeviceError> {
        wasapi::initialize_mta()
            .ok()
            .map_err(|e| DeviceError::os(crate::OsContext::Com, e))?;
        Ok(Self)
    }
}

impl Drop for Com {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: `Com` wird nur durch erfolgreiches `initialize_mta` auf demselben
        // Thread erzeugt; beim Verlassen dieses Threads endet COM genau einmal.
        unsafe { wasapi::deinitialize() };
    }
}

/// Fuehrt `query` auf einem eigenen Thread mit COM aus und wartet darauf.
pub(super) fn on_com_thread<T: Send + 'static>(
    query: impl FnOnce() -> Result<T, DeviceError> + Send + 'static,
) -> Result<T, DeviceError> {
    let handle = thread::Builder::new()
        .name("echo-audio-query".to_owned())
        .spawn(move || {
            let _com = Com::mta()?;
            query()
        })
        .map_err(|e| DeviceError::Thread(e.to_string()))?;
    handle
        .join()
        .map_err(|_| DeviceError::Thread("query aborted".to_owned()))?
}
