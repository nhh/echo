//! Was beim Geraet schiefgehen kann. Der Text ist Englisch und fuer Logs;
//! der Client zeigt die Variante in der Sprache des Nutzers (echo-326).

use std::fmt;

use crate::audio::Direction;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DeviceError {
    /// Auf diesem Betriebssystem gibt es das Geraet in echo nicht.
    #[error("not available on this system")]
    Unsupported,

    #[error("no {0} device found")]
    NoDevice(Direction),

    /// Das Geraet bietet ein Format, mit dem echo nicht rechnen kann, und
    /// laesst sich auch nicht umstellen.
    #[error("the device delivers an unknown format ({0})")]
    UnsupportedFormat(String),

    /// Das Programm, dessen Ton geteilt wird, wurde beendet.
    #[error("the program has ended")]
    ProgramEnded,

    #[error("no screen or window to capture")]
    NoScreen,

    /// Die Frage von Windows nach Administratorrechten wurde abgelehnt.
    #[error("administrator rights were declined")]
    Declined,

    #[error("Windows did not answer in time")]
    Timeout,

    /// Ein eigener Thread liess sich nicht starten oder endete ohne Antwort.
    #[error("device thread: {0}")]
    Thread(String),

    /// Ein Fehler des Betriebssystems; `context` sagt, wobei, `message` ist
    /// der Text des Systems.
    #[error("{context}: {message}")]
    Os { context: OsContext, message: String },
}

/// Wobei das Betriebssystem einen Fehler meldete.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OsContext {
    /// Geraete aufzaehlen.
    Devices,
    Capture,
    Playback,
    Com,
    /// Programme mit Ton aufzaehlen.
    Programs,
    SystemSound,
    ScreenCapture,
    Window,
    /// Der Sprachcodec im Aufnahmepfad.
    Codec,
    /// Der Adapter des privaten Netzes.
    Tunnel,
}

impl fmt::Display for OsContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Devices => "devices",
            Self::Capture => "capture",
            Self::Playback => "playback",
            Self::Com => "COM",
            Self::Programs => "programs",
            Self::SystemSound => "system sound",
            Self::ScreenCapture => "screen capture",
            Self::Window => "window",
            Self::Codec => "codec",
            Self::Tunnel => "network adapter",
        })
    }
}

impl DeviceError {
    /// Ein Fehler des Betriebssystems mit seinem Text.
    pub fn os(context: OsContext, error: impl fmt::Display) -> Self {
        Self::Os {
            context,
            message: error.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_readable() {
        assert_eq!(
            DeviceError::NoDevice(Direction::Capture).to_string(),
            "no capture device found"
        );
        assert_eq!(
            DeviceError::os(OsContext::Capture, "broken").to_string(),
            "capture: broken"
        );
        for error in [
            DeviceError::Unsupported,
            DeviceError::NoDevice(Direction::Render),
            DeviceError::UnsupportedFormat("x".into()),
            DeviceError::ProgramEnded,
            DeviceError::NoScreen,
            DeviceError::Timeout,
            DeviceError::Declined,
            DeviceError::Thread("x".into()),
        ] {
            assert_ne!(error.to_string(), "");
        }
        for context in [
            OsContext::Devices,
            OsContext::Playback,
            OsContext::Com,
            OsContext::Programs,
            OsContext::SystemSound,
            OsContext::ScreenCapture,
            OsContext::Window,
            OsContext::Codec,
            OsContext::Tunnel,
        ] {
            assert_ne!(context.to_string(), "");
        }
    }
}
