//! Download ueber das `curl` des Betriebssystems (echo-358). Es liegt seit
//! Windows 10 1803 unter `System32` und auf macOS und Linux ohnehin bereit,
//! nutzt den Zertifikatsspeicher des Systems und bringt keinen eigenen
//! TLS-Stack in den Client: der rustls-Provider von echo kann bewusst nur
//! das, was QUIC braucht, und Webserver verlangen mehr (RSA, P-384).

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::{Fetch, UpdateError};

/// Startet das Programm ohne Konsolenfenster (`CREATE_NO_WINDOW`).
#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Laedt mit `curl`; nur `https`, auch nach Weiterleitungen.
#[derive(Debug, Default)]
pub struct Curl;

/// Der feste Pfad unter Windows, damit kein anderes `curl.exe` aus dem
/// Suchpfad oder dem Arbeitsordner zum Zug kommt.
fn program() -> PathBuf {
    if cfg!(target_os = "windows") {
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        PathBuf::from(root).join("System32").join("curl.exe")
    } else {
        PathBuf::from("curl")
    }
}

fn arguments(url: &str, dest: &Path) -> Vec<std::ffi::OsString> {
    let mut args: Vec<std::ffi::OsString> = [
        "--fail",
        "--location",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--progress-bar",
        "--output",
    ]
    .into_iter()
    .map(Into::into)
    .collect();
    args.push(dest.as_os_str().to_owned());
    args.push(url.into());
    args
}

/// Liest den Prozentwert aus einer Zeile von `--progress-bar`
/// (`#####        42.3%`).
#[must_use]
pub fn parse_progress(segment: &str) -> Option<f32> {
    let number = segment.trim().rsplit(' ').next()?.strip_suffix('%')?;
    number
        .parse::<f32>()
        .ok()
        .filter(|p| (0.0..=100.0).contains(p))
}

impl Fetch for Curl {
    fn fetch(
        &self,
        url: &str,
        dest: &Path,
        progress: &mut dyn FnMut(f32),
    ) -> Result<(), UpdateError> {
        let mut command = Command::new(program());
        command
            .args(arguments(url, dest))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        #[cfg(target_os = "windows")]
        std::os::windows::process::CommandExt::creation_flags(&mut command, CREATE_NO_WINDOW);
        let mut child = command
            .spawn()
            .map_err(|e| UpdateError::Download(e.to_string()))?;
        let mut last_message = String::new();
        if let Some(mut stderr) = child.stderr.take() {
            let mut pending = Vec::new();
            let mut chunk = [0u8; 512];
            while let Ok(read) = stderr.read(&mut chunk) {
                if read == 0 {
                    break;
                }
                pending.extend_from_slice(&chunk[..read]);
                // curl schreibt den Balken mit '\r' immer wieder in dieselbe Zeile.
                while let Some(end) = pending.iter().position(|b| *b == b'\r' || *b == b'\n') {
                    let line: Vec<u8> = pending.drain(..=end).collect();
                    let line = String::from_utf8_lossy(&line);
                    match parse_progress(&line) {
                        Some(percent) => progress(percent),
                        None if !line.trim().is_empty() => {
                            line.trim().clone_into(&mut last_message);
                        }
                        None => {}
                    }
                }
            }
        }
        let status = child.wait()?;
        if status.success() {
            Ok(())
        } else if last_message.is_empty() {
            Err(UpdateError::Download(status.to_string()))
        } else {
            Err(UpdateError::Download(last_message))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_is_read_from_the_bar() {
        assert_eq!(parse_progress("######          42.3%"), Some(42.3));
        assert_eq!(parse_progress("  100.0%\n"), Some(100.0));
        assert_eq!(parse_progress("curl: (22) 404"), None);
        assert_eq!(parse_progress("150%"), None);
    }

    #[test]
    fn only_https_is_allowed() {
        let args = arguments("https://example.org/x", Path::new("out"));
        let args: Vec<_> = args.iter().map(|a| a.to_string_lossy()).collect();
        assert!(
            args.windows(2)
                .any(|w| w[0] == "--proto" && w[1] == "=https")
        );
        assert!(
            args.windows(2)
                .any(|w| w[0] == "--proto-redir" && w[1] == "=https")
        );
        assert_eq!(
            args.last().map(AsRef::as_ref),
            Some("https://example.org/x")
        );
    }

    #[test]
    fn windows_takes_curl_from_system32() {
        let program = program();
        if cfg!(target_os = "windows") {
            assert!(program.ends_with(r"System32\curl.exe"));
        } else {
            assert_eq!(program, PathBuf::from("curl"));
        }
    }

    #[test]
    fn a_refused_download_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        // Ohne Netz: `http` lehnt curl wegen `--proto` ab, bevor es verbindet.
        let result = Curl.fetch("http://localhost/x", &dir.path().join("x"), &mut |_| {});
        assert!(matches!(result, Err(UpdateError::Download(_))));
    }
}
