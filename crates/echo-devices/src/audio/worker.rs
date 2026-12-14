//! Ein Geraete-Thread mit Haltesignal und Startmeldung. Jeder Strom (cpal
//! wie Loopback) laeuft auf so einem Thread, damit Fehler beim Oeffnen als
//! `Err` zurueckkommen und das Fallenlassen den Strom sauber beendet.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::DeviceError;

/// So lange darf das Oeffnen dauern; sonst haengt der Treiber.
const OPEN_TIMEOUT: Duration = Duration::from_secs(5);

/// Startet einen benannten Thread.
pub(crate) fn spawn(
    name: &str,
    body: impl FnOnce() + Send + 'static,
) -> Result<JoinHandle<()>, DeviceError> {
    thread::Builder::new()
        .name(name.to_owned())
        .spawn(body)
        .map_err(|e| DeviceError::Thread(e.to_string()))
}

/// Ein Geraete-Thread mit Haltesignal. Beim Fallenlassen haelt er an und
/// wird eingesammelt.
#[derive(Debug)]
pub(crate) struct Worker {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    pub(crate) fn is_running(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            // Wartet er mit `park_timeout`, sieht er das Signal sofort.
            thread.thread().unpark();
            // Ein Thread, der in Panik endete, hat nichts mehr zu melden.
            let _ = thread.join();
        }
    }
}

/// Meldet dem Aufrufer von `launch` genau einmal, ob das Oeffnen ging.
pub(crate) struct Ready<T>(SyncSender<Result<T, DeviceError>>);

impl<T> Ready<T> {
    pub(crate) fn send(self, result: Result<T, DeviceError>) {
        // Der Aufrufer wartet nicht mehr (Zeit abgelaufen): dann eben nicht.
        let _ = self.0.send(result);
    }
}

/// Startet `body` auf einem eigenen Thread und wartet, bis er das Oeffnen
/// meldet. So kommen Geraetefehler beim Start als `Err` zurueck.
pub(crate) fn launch<T: Send + 'static>(
    name: &str,
    body: impl FnOnce(&AtomicBool, Ready<T>) + Send + 'static,
) -> Result<(T, Worker), DeviceError> {
    let stop = Arc::new(AtomicBool::new(false));
    let (sender, receiver) = mpsc::sync_channel(1);
    let thread_stop = Arc::clone(&stop);
    let thread = spawn(name, move || body(&thread_stop, Ready(sender)))?;
    let mut worker = Worker {
        stop,
        thread: Some(thread),
    };
    match receiver.recv_timeout(OPEN_TIMEOUT) {
        Ok(Ok(value)) => Ok((value, worker)),
        Ok(Err(error)) => Err(error),
        Err(RecvTimeoutError::Timeout) => {
            // Haengt der Treiber, haengt auch das Einsammeln: der Thread
            // bekommt das Haltesignal und wird sich selbst ueberlassen.
            worker.stop.store(true, Ordering::Release);
            worker.thread = None;
            Err(DeviceError::Timeout)
        }
        Err(RecvTimeoutError::Disconnected) => {
            Err(DeviceError::Thread("ended without a report".to_owned()))
        }
    }
}

/// Meldet Fehler eines laufenden Stroms, jeden Text nur einmal hintereinander:
/// sonst weckt ein wiederholter Geraetefehler die Oberflaeche je Block.
pub(crate) struct Reporter<E> {
    on_error: E,
    last: Option<DeviceError>,
}

impl<E: FnMut(DeviceError)> Reporter<E> {
    pub(crate) fn new(on_error: E) -> Self {
        Self {
            on_error,
            last: None,
        }
    }

    pub(crate) fn report(&mut self, error: DeviceError) {
        if self.last.as_ref() != Some(&error) {
            (self.on_error)(error.clone());
            self.last = Some(error);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::Direction;

    #[test]
    fn errors_are_reported_once_in_a_row() {
        let mut seen = Vec::new();
        let mut reporter = Reporter::new(|e: DeviceError| seen.push(e));
        reporter.report(DeviceError::Timeout);
        reporter.report(DeviceError::Timeout);
        reporter.report(DeviceError::NoScreen);
        reporter.report(DeviceError::Timeout);
        drop(reporter);
        assert_eq!(
            seen,
            vec![
                DeviceError::Timeout,
                DeviceError::NoScreen,
                DeviceError::Timeout
            ]
        );
    }

    #[test]
    fn a_failed_open_comes_back_as_an_error() {
        let result: Result<((), Worker), _> = launch("echo-test", |_, ready| {
            ready.send(Err(DeviceError::NoDevice(Direction::Capture)));
        });
        assert_eq!(
            result.unwrap_err(),
            DeviceError::NoDevice(Direction::Capture)
        );

        let silent: Result<((), Worker), _> = launch("echo-test", |_, ready| drop(ready));
        assert!(matches!(silent.unwrap_err(), DeviceError::Thread(_)));
    }

    #[test]
    fn a_worker_stops_when_dropped() {
        let (value, worker) = launch("echo-test", |stop, ready| {
            ready.send(Ok(7));
            while !stop.load(Ordering::Acquire) {
                std::thread::yield_now();
            }
        })
        .unwrap();
        assert_eq!(value, 7);
        assert!(format!("{worker:?}").contains("Worker"));
        drop(worker);
    }
}
