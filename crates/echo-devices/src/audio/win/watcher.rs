//! Wechsel der Geraete: Standard gewechselt, Geraet angesteckt oder
//! abgezogen. Windows ruft die Rueckrufe auf einem eigenen Thread; die
//! Anmeldung lebt auf einem Thread mit COM, bis der Waechter faellt.

use std::sync::Arc;
use std::sync::mpsc;
use std::thread::JoinHandle;

use wasapi::{DeviceEnumerator, DeviceEventCallbacks};

use super::com::{Com, spawn};
use super::endpoints::DEFAULT_ROLE;
use crate::DeviceError;
use crate::audio::{DeviceEvent, Direction};

/// Meldet Wechsel der Geraete, bis er fallen gelassen wird. Danach fragt der
/// Client `should_reopen`.
#[derive(Debug)]
pub struct DeviceWatcher {
    quit: Option<mpsc::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl DeviceWatcher {
    /// `on_event` laeuft auf einem Thread von Windows; es soll nur einen
    /// Kanal fuellen und sofort zurueckkehren.
    pub fn start(
        on_event: impl Fn(DeviceEvent) + Send + Sync + 'static,
    ) -> Result<Self, DeviceError> {
        let (quit, wait) = mpsc::channel::<()>();
        let (ready, started) = mpsc::sync_channel(1);
        let thread = spawn("echo-device-watch", move || {
            let registered = register(Arc::new(on_event));
            match registered {
                Ok(keep) => {
                    let _ = ready.send(Ok(()));
                    // Wartet, bis der Waechter faellt; erst dann meldet sich
                    // die Anmeldung ab.
                    let _ = wait.recv();
                    drop(keep);
                }
                Err(error) => {
                    let _ = ready.send(Err(error));
                }
            }
        })?;
        let watcher = Self {
            quit: Some(quit),
            thread: Some(thread),
        };
        started
            .recv()
            .map_err(|_| DeviceError::Thread("Gerätewächter beendet".to_owned()))??;
        Ok(watcher)
    }
}

/// Was leben muss, solange die Anmeldung gilt; COM zuletzt.
struct Subscription {
    _registration: wasapi::DeviceEventRegistration,
    _enumerator: DeviceEnumerator,
    _com: Com,
}

fn register(on_event: Arc<dyn Fn(DeviceEvent) + Send + Sync>) -> Result<Subscription, DeviceError> {
    let com = Com::mta()?;
    let enumerator = DeviceEnumerator::new().map_err(|e| DeviceError::os("Geräte", e))?;
    let mut callbacks = DeviceEventCallbacks::new();
    let on_default = Arc::clone(&on_event);
    // Windows meldet einen Wechsel je Rolle; echo folgt nur der Rolle
    // "Kommunikation".
    callbacks.set_default_device_callback(move |flow, role, _id| {
        if role == DEFAULT_ROLE {
            let flow = match flow {
                wasapi::Direction::Capture => Direction::Capture,
                wasapi::Direction::Render => Direction::Render,
            };
            on_default(DeviceEvent::DefaultChanged(flow));
        }
    });
    let on_added = Arc::clone(&on_event);
    callbacks.set_device_added_callback(move |_| on_added(DeviceEvent::DevicesChanged));
    let on_removed = Arc::clone(&on_event);
    callbacks.set_device_removed_callback(move |_| on_removed(DeviceEvent::DevicesChanged));
    callbacks.set_device_state_callback(move |_, _| on_event(DeviceEvent::DevicesChanged));
    let registration = enumerator
        .register_notification_callback(callbacks)
        .map_err(|e| DeviceError::os("Geräte", e))?;
    Ok(Subscription {
        _registration: registration,
        _enumerator: enumerator,
        _com: com,
    })
}

impl Drop for DeviceWatcher {
    fn drop(&mut self) {
        self.quit.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
