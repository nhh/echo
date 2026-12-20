//! Der echte Updater: laedt auf einem eigenen Thread, tauscht die laufende
//! Datei per `self-replace` und startet sie neu.

use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use super::curl::Curl;
use super::{Swap, UpdateError, UpdateEvent, Updater, Version, install};
use crate::voice::WakeCell;

/// Mit diesem Schalter startet die neue Version und verbindet sich mit der
/// letzten Adresse.
const RECONNECT_FLAG: &str = "--reconnect";

/// Startet je Update einen Thread: `curl` ist ein Kindprozess, dessen
/// Ausgabe blockierend gelesen wird; tokio bleibt davon frei.
#[derive(Debug)]
pub struct LiveUpdater {
    events: Option<Receiver<UpdateEvent>>,
    wake: Arc<WakeCell>,
}

impl LiveUpdater {
    #[must_use]
    pub fn new(wake: Arc<WakeCell>) -> Self {
        Self { events: None, wake }
    }
}

/// Der Ordner fuer die geladenen Dateien einer Version.
fn download_dir(to: Version) -> PathBuf {
    std::env::temp_dir().join(format!("echo-update-{to}"))
}

struct SelfReplace;

impl Swap for SelfReplace {
    fn swap(&self, new_exe: &std::path::Path) -> Result<(), UpdateError> {
        self_replace::self_replace(new_exe).map_err(|e| UpdateError::Replace(e.to_string()))
    }
}

impl Updater for LiveUpdater {
    fn start(&mut self, to: Version) {
        let (send, receive) = channel();
        self.events = Some(receive);
        let wake = Arc::clone(&self.wake);
        std::thread::spawn(move || {
            let report = |event: UpdateEvent| {
                // Ist die UI schon weg, hoert niemand mehr zu.
                let _ = send.send(event);
                wake.wake();
            };
            let dir = download_dir(to);
            let result = std::fs::create_dir_all(&dir)
                .map_err(UpdateError::from)
                .and_then(|()| install(to, &dir, &Curl, &SelfReplace, &mut |e| report(e)));
            report(match result {
                Ok(()) => UpdateEvent::Ready,
                Err(error) => UpdateEvent::Failed(error.to_string()),
            });
            let _ = std::fs::remove_dir_all(&dir);
        });
    }

    fn poll(&mut self) -> Option<UpdateEvent> {
        self.events.as_ref()?.try_recv().ok()
    }

    fn restart(&self) -> Result<(), UpdateError> {
        let exe = std::env::current_exe()?;
        Command::new(exe)
            .args(restart_args(std::env::args().skip(1)))
            .spawn()?;
        Ok(())
    }
}

/// Die Argumente des laufenden Clients, dazu einmal [`RECONNECT_FLAG`].
fn restart_args(args: impl Iterator<Item = String>) -> Vec<String> {
    let mut args: Vec<String> = args.filter(|a| a != RECONNECT_FLAG).collect();
    args.push(RECONNECT_FLAG.to_owned());
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restart_keeps_arguments_and_reconnects_once() {
        let args = ["--data", "x", RECONNECT_FLAG].map(String::from);
        assert_eq!(
            restart_args(args.into_iter()),
            ["--data", "x", RECONNECT_FLAG]
        );
    }

    #[test]
    fn downloads_go_to_a_folder_per_version() {
        let dir = download_dir(Version::parse("0.7.0").unwrap());
        assert!(dir.ends_with("echo-update-0.7.0"));
    }

    #[test]
    fn nothing_to_poll_before_start() {
        let mut updater = LiveUpdater::new(WakeCell::new());
        assert!(updater.poll().is_none());
    }
}
