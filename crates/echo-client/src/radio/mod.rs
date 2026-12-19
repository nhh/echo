//! Systemton / Radio teilen (echo-218, echo-220): den Ton eines Programms
//! oder den gesamten Systemton (ohne echo) als `StreamKind::Radio` in den
//! Kanal senden und bei anderen gezielt reinhoeren. Angezeigt und gesteuert
//! wird das direkt im gemeinsamen Kino-/Streams-Reiter, ohne eigenen Tab.

mod live;

pub use echo_devices::audio::LoopbackTarget;

pub use self::live::LiveRadio;

/// Eine waehlbare Audio-Quelle fuer den Radio-/Systemton-Stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RadioChoice {
    pub label: String,
    pub target: LoopbackTarget,
    /// Das Programm gibt gerade aktiv Ton aus.
    pub playing: bool,
}

/// Was der Client fuer Systemton-/Radio-Streams braucht.
pub trait Radio {
    /// Verfuegbare Programme mit Audio-Sitzung plus Gesamter Systemton.
    fn sources(&self) -> Vec<RadioChoice> {
        Vec::new()
    }
    /// Startet einen neuen Radio-Stream mit diesem Titel und Ziel.
    fn start(&mut self, _title: &str, _target: LoopbackTarget) {}
    /// Beendet den eigenen Radio-Stream.
    fn stop(&mut self) {}
    /// Sendet der Client gerade selbst Systemton?
    fn sharing(&self) -> bool {
        false
    }
    /// Titel des eigenen laufenden Radio-Streams.
    fn title(&self) -> Option<&str> {
        None
    }
    /// Meldet sich beim Server zum Zuhoeren eines fremden Radio-Streams an.
    fn watch(&mut self, _stream_id: u16) {}
    /// Meldet sich vom Zuhoeren eines fremden Radio-Streams ab.
    fn unwatch(&mut self, _stream_id: u16) {}
    /// Naechste Fehlermeldung aus Hintergrund-Threads.
    fn poll(&mut self) -> Option<String> {
        None
    }
}

/// Kein Radio-Geraet (Tests und Demo).
#[derive(Debug, Default)]
pub struct NoRadio;

impl Radio for NoRadio {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_radio_is_idle() {
        let mut radio = NoRadio;
        assert!(radio.sources().is_empty());
        assert!(!radio.sharing());
        assert_eq!(radio.title(), None);
        radio.start("Spotify", LoopbackTarget::SystemWithoutEcho);
        radio.watch(1);
        radio.unwatch(1);
        radio.stop();
        assert_eq!(radio.poll(), None);
    }
}
