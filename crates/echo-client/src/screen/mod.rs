//! Bildschirm teilen und zuschauen (echo-264, wie `ScreenBroadcast.cs` und
//! `VideoReceiver.cs`). Die App kennt nur [`Screen`]; dahinter stehen im
//! Fenster Aufnahme, Encoder und Decoder ([`LiveScreen`]), in `--shot` und
//! Tests [`NoScreen`].

mod live;
mod playout;
mod sender;
mod viewer;

use std::sync::Arc;

use crate::stream_stats::StreamStats;

pub use echo_devices::audio::LoopbackTarget;
pub use echo_devices::video::ScreenSource;
pub use echo_media::video::{DecodedPicture, STANDARD_FPS, VideoQuality};
pub use gpui_kit::RenderImage;

pub use self::live::LiveScreen;

/// Verpackt ein dekodiertes BGRA-Bild kopierfrei fuer GPUI. Der BGRA-Puffer
/// wird direkt verschoben, damit der UI-Thread je Bild nichts klonen muss.
#[must_use]
pub fn into_render_image(picture: DecodedPicture) -> Option<Arc<RenderImage>> {
    let buffer = image::RgbaImage::from_raw(picture.width, picture.height, picture.bgra)?;
    Some(Arc::new(RenderImage::new([image::Frame::new(buffer)])))
}

/// Was in der Auswahl "Bildschirm teilen" steht.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenChoice {
    pub label: String,
    pub source: ScreenSource,
    /// Welcher Ton beim Teilen mitgenommen wird (System ohne echo bei einem
    /// Monitor, Programm-Prozess bei einem Fenster).
    pub audio_target: Option<LoopbackTarget>,
}

/// Was die Oberflaeche vom Bildschirm will und liest. Nichts davon wartet
/// auf Netz oder Geraet.
pub trait Screen {
    /// Bildschirme und Fenster zur Wahl; leer, wo es keine Aufnahme gibt.
    fn sources(&self) -> Vec<ScreenChoice>;
    /// Beginnt zu teilen; ein laufendes Teilen endet vorher.
    fn share(&mut self, source: &ScreenSource, audio_target: Option<LoopbackTarget>);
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
    /// Gewaehlte Bildrate fuer den eigenen Bildschirm (`15`, `30` oder `60`).
    fn fps(&self) -> u32 {
        STANDARD_FPS
    }
    /// Stellt die Bildrate des eigenen Bildschirms um (gilt sofort).
    fn set_fps(&mut self, _fps: u32) {}
    /// Ob beim Teilen des eigenen Bildschirms Ton mitgesendet wird.
    fn share_audio(&self) -> bool {
        true
    }
    /// Schaltet den mitgeteilten Desktop-/Spielton im laufenden Stream um.
    fn set_share_audio(&mut self, _on: bool) {}
    /// Stellt die Wiedergabelautstaerke fuer einen beobachteten Bildschirm-Stream ein.
    fn set_playback_volume(&mut self, _volume: f32, _muted: bool) {}
    /// Schaut diesem Bildschirm-Stream zu, `None` = keinem.
    fn watch(&mut self, stream: Option<u16>);
    fn watching(&self) -> Option<u16>;
    /// Schaltet die lokale Vorschau des eigenen geteilten Bildschirms um.
    fn set_preview_own(&mut self, on: bool);
    /// Ob die lokale Vorschau des eigenen geteilten Bildschirms laeuft.
    fn previewing_own(&self) -> bool;
    /// Das neueste Bild des Streams, dem man zuschaut, oder der eigenen Vorschau.
    fn picture(&self) -> Option<Arc<RenderImage>>;
    /// Aktuelle Diagnosewerte des beobachteten Streams bzw. der eigenen Vorschau.
    fn stats(&self) -> Option<StreamStats> {
        None
    }
    /// Der naechste Fehler fuer eine Meldung.
    fn poll(&mut self) -> Option<String>;
}

/// Ohne Bildschirm: nichts zu teilen, nichts zu sehen; gemerkt wird nur,
/// wem man zuschaut.
#[derive(Debug)]
pub struct NoScreen {
    watching: Option<u16>,
    previewing_own: bool,
    quality: VideoQuality,
    fps: u32,
    share_audio: bool,
}

impl Default for NoScreen {
    fn default() -> Self {
        Self {
            watching: None,
            previewing_own: bool::default(),
            quality: VideoQuality::default(),
            fps: STANDARD_FPS,
            share_audio: true,
        }
    }
}

impl Screen for NoScreen {
    fn sources(&self) -> Vec<ScreenChoice> {
        Vec::new()
    }

    fn share(&mut self, _source: &ScreenSource, _audio_target: Option<LoopbackTarget>) {}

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

    fn fps(&self) -> u32 {
        self.fps
    }

    fn set_fps(&mut self, fps: u32) {
        self.fps = fps;
    }

    fn share_audio(&self) -> bool {
        self.share_audio
    }

    fn set_share_audio(&mut self, on: bool) {
        self.share_audio = on;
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

    fn picture(&self) -> Option<Arc<RenderImage>> {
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
        screen.share(
            &ScreenSource::Primary,
            Some(LoopbackTarget::SystemWithoutEcho),
        );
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
        assert_eq!(screen.fps(), STANDARD_FPS);
        screen.set_fps(60);
        assert_eq!(screen.fps(), 60);
        assert!(screen.share_audio());
        screen.set_share_audio(false);
        assert!(!screen.share_audio());
        screen.set_playback_volume(0.5, false);
        screen.stop_sharing();
        assert!(screen.picture().is_none() && screen.poll().is_none());
    }
}
