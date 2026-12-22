//! Startet den Prozess mit dem Adapter unter Windows. Er meldet sich ueber
//! eine Pipe mit zufaelligem Namen, die nur eine Verbindung vom selben
//! Rechner annimmt, und wird an seiner Prozessnummer erkannt: sonst koennte
//! sich ein anderes Programm dazwischenstellen und die Karte abgreifen.

use std::time::Duration;

use echo_devices::tunnel::{pipe_client_process, start_elevated};
use echo_devices::{DeviceError, OsContext};
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};

/// So lange darf der Prozess nach der Zustimmung zum Anmelden brauchen; ein
/// Virenscanner sieht sich die Exe beim ersten Mal in Ruhe an.
const START_TIMEOUT: Duration = Duration::from_secs(20);

fn os(error: impl std::fmt::Display) -> DeviceError {
    DeviceError::os(OsContext::Tunnel, error)
}

/// Fragt nach Administratorrechten und liefert die Pipe zum neuen Prozess.
pub(super) async fn launch() -> Result<NamedPipeServer, DeviceError> {
    let name = pipe_name()?;
    let pipe = ServerOptions::new()
        .first_pipe_instance(true)
        .max_instances(1)
        .create(&name)
        .map_err(os)?;
    let process = tokio::task::spawn_blocking(move || start(&name))
        .await
        .map_err(os)??;
    tokio::time::timeout(START_TIMEOUT, pipe.connect())
        .await
        .map_err(|_| DeviceError::Timeout)?
        .map_err(os)?;
    if pipe_client_process(&pipe)? != process {
        return Err(os("unknown process on the pipe"));
    }
    Ok(pipe)
}

fn start(pipe: &str) -> Result<u32, DeviceError> {
    let program = std::env::current_exe().map_err(os)?;
    start_elevated(&program, &format!("--vpn-helper {pipe}"))
}

fn pipe_name() -> Result<String, DeviceError> {
    let secret: String = echo_protocol::new_nonce()
        .map_err(os)?
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    Ok(format!(r"\\.\pipe\echo-vpn-{secret}"))
}
