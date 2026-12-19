//! Bildschirm teilen und zuschauen (echo-264, wie `ScreenBroadcast.cs` und
//! `VideoReceiver.cs`). Die App kennt nur [`Screen`]; dahinter stehen im
//! Fenster Aufnahme, Encoder und Decoder ([`LiveScreen`]), in `--shot` und
//! Tests [`NoScreen`].

mod live;
mod sender;
mod viewer;

use std::sync::Arc;

pub use echo_devices::video::ScreenSource;
pub use echo_media::video::{DecodedPicture, VideoQuality};

pub use self::live::LiveScreen;

/// Was in der Auswahl "Bildschirm teilen" steht.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenChoice {
    pub label: String,
    pub source: ScreenSource,
}

/// Was die Oberflaeche vom Bildschirm will und liest. Nichts davon wartet
/// auf Netz oder Geraet.
pub trait Screen {
    /// Bildschirme und Fenster zur Wahl; leer, wo es keine Aufnahme gibt.
    fn sources(&self) -> Vec<ScreenChoice>;
    /// Beginnt zu teilen; ein laufendes Teilen endet vorher.
    fn share(&mut self, source: &ScreenSource);
    fn stop_sharing(&mut self);
    fn sharing(&self) -> bool;
    /// Ein Zuschauer braucht ein ganzes Bild vom eigenen Stream.
    fn keyframe_requested(&mut self, stream_id: u16);
    /// Gewaehlte Sendequalitaet fuer den eigenen Bildschirm.
    fn quality(&self) -> VideoQuality {
        VideoQuality::default()
    }
    /// Stellt die Sendequalitaet des eigenen Bildschirms um (gilt sofort).
    fn set_quality(&mut self, _quality: VideoQuality) {}
    /// Schaut diesem Bildschirm-Stream zu, `None` = keinem.
    fn watch(&mut self, stream: Option<u16>);
    fn watching(&self) -> Option<u16>;
    /// Schaltet die lokale Vorschau des eigenen geteilten Bildschirms um.
    fn set_preview_own(&mut self, on: bool);
    /// Ob die lokale Vorschau des eigenen geteilten Bildschirms laeuft.
    fn previewing_own(&self) -> bool;
    /// Das neueste Bild des Streams, dem man zuschaut, oder der eigenen Vorschau.
    fn picture(&self) -> Option<Arc<DecodedPicture>>;
    /// Der naechste Fehler fuer eine Meldung.
    fn poll(&mut self) -> Option<String>;
}

/// Ohne Bildschirm: nichts zu teilen, nichts zu sehen; gemerkt wird nur,
/// wem man zuschaut.
#[derive(Debug, Default)]
pub struct NoScreen {
    watching: Option<u16>,
    previewing_own: bool,
    quality: VideoQuality,
}

impl Screen for NoScreen {
    fn sources(&self) -> Vec<ScreenChoice> {
        Vec::new()
    }

    fn share(&mut self, _source: &ScreenSource) {}

    fn stop_sharing(&mut self) {}

    fn sharing(&self) -> bool {
        false
    }

    fn keyframe_requested(&mut self, _stream_id: u16) {}

    fn quality(&self) -> VideoQuality {
        self.quality
    }

    fn set_quality(&mut self, quality: VideoQuality) {
        self.quality = quality;
    }

    fn watch(&mut self, stream: Option<u16>) {
        self.watching = stream;
    }

    fn watching(&self) -> Option<u16> {
        self.watching
    }

    fn set_preview_own(&mut self, on: bool) {
        self.previewing_own = on;
    }

    fn previewing_own(&self) -> bool {
        self.previewing_own
    }

    fn picture(&self) -> Option<Arc<DecodedPicture>> {
        None
    }

    fn poll(&mut self) -> Option<String> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_screen_only_remembers_whom_it_watches() {
        let mut screen = NoScreen::default();
        screen.share(&ScreenSource::Primary);
        screen.keyframe_requested(3);
        assert!(!screen.sharing() && screen.sources().is_empty());
        screen.watch(Some(7));
        assert_eq!(screen.watching(), Some(7));
        screen.set_preview_own(true);
        assert!(screen.previewing_own());
        screen.set_preview_own(false);
        assert!(!screen.previewing_own());
        assert_eq!(screen.quality(), VideoQuality::P1080);
        screen.set_quality(VideoQuality::P720);
        assert_eq!(screen.quality(), VideoQuality::P720);
        screen.stop_sharing();
        assert!(screen.picture().is_none() && screen.poll().is_none());
    }
}
