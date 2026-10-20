//! Was beim Geraet schiefgehen kann. Die Texte sieht der Nutzer als Toast.

use crate::audio::Direction;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DeviceError {
    /// Auf diesem Betriebssystem gibt es das Geraet in echo nicht.
    #[error("Auf diesem System nicht verfügbar.")]
    Unsupported,

    #[error("{}", no_device_text(*.0))]
    NoDevice(Direction),

    /// Das Geraet bietet ein Format, mit dem echo nicht rechnen kann, und
    /// laesst sich auch nicht umstellen.
    #[error("Das Gerät liefert ein unbekanntes Format ({0}).")]
    UnsupportedFormat(String),

    /// Das Programm, dessen Ton geteilt wird, wurde beendet.
    #[error("Das Programm wurde beendet.")]
    ProgramEnded,

    #[error("Kein Bildschirm oder Fenster zum Aufnehmen gefunden.")]
    NoScreen,

    #[error("Windows hat nicht rechtzeitig geantwortet.")]
    Timeout,

    /// Ein eigener Thread liess sich nicht starten.
    #[error("Gerätethread: {0}")]
    Thread(String),

    /// Ein Fehler des Betriebssystems; `context` sagt, wobei.
    #[error("{context}: {message}")]
    Os {
        context: &'static str,
        message: String,
    },
}

impl DeviceError {
    /// Ein Fehler des Betriebssystems mit seinem Text.
    pub(crate) fn os(context: &'static str, error: impl std::fmt::Display) -> Self {
        Self::Os {
            context,
            message: error.to_string(),
        }
    }
}

fn no_device_text(direction: Direction) -> &'static str {
    match direction {
        Direction::Capture => "Kein Aufnahmegerät gefunden.",
        Direction::Render => "Kein Wiedergabegerät gefunden.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_readable() {
        assert_eq!(
            DeviceError::NoDevice(Direction::Capture).to_string(),
            "Kein Aufnahmegerät gefunden."
        );
        assert_eq!(
            DeviceError::NoDevice(Direction::Render).to_string(),
            "Kein Wiedergabegerät gefunden."
        );
        assert_eq!(
            DeviceError::os("Aufnahme", "kaputt").to_string(),
            "Aufnahme: kaputt"
        );
        for error in [
            DeviceError::Unsupported,
            DeviceError::UnsupportedFormat("x".into()),
            DeviceError::ProgramEnded,
            DeviceError::NoScreen,
            DeviceError::Timeout,
            DeviceError::Thread("x".into()),
        ] {
            assert!(!error.to_string().is_empty());
        }
    }
}
