//! Videos aus Chat und Timeline abspielen (echo-386): immer eins zugleich,
//! direkt aus dem Dateibereich des Servers, ohne es vorher zu laden.
//!
//! Die App kennt nur den Trait [`ClipPlayer`]; im echten Fenster steht
//! dahinter [`LiveClips`], in `--shot` [`DemoClips`], in Tests [`NoClips`].
//! Mit dem Kino hat das nur die Decoder gemeinsam: hier sieht jeder fuer
//! sich, nichts geht an andere.

mod live;
mod worker;

use std::sync::Arc;
use std::time::Duration;

use echo_core::ChatVideo;
use echo_media::voice::PictureClock;
use gpui_kit::RenderImage;

pub use self::live::LiveClips;
use crate::cinema::CinemaPictureClock;

/// Lautstaerke, solange niemand sie verstellt; wie im Kino.
const DEFAULT_VOLUME: f32 = 0.85;

/// Ein Video und die Stelle, an der es laeuft: derselbe Post steht in der
/// Timeline und daneben im Thread, spielen darf nur einer von beiden.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clip {
    pub place: String,
    pub video: ChatVideo,
}

/// Was der Zuschauer mit dem laufenden Video tut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipCommand {
    /// Spielen oder anhalten; am Ende von vorn.
    Toggle,
    Seek(u64),
    /// Gross gezeigt wird schaerfer dekodiert, klein sparsamer.
    Large(bool),
}

/// Wie es um das laufende Video steht.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ClipState {
    pub position_ms: u64,
    pub duration_ms: u64,
    pub paused: bool,
    /// Bis zum Schluss gelaufen; Abspielen beginnt von vorn.
    pub ended: bool,
    /// Oeffnet oder sammelt nach.
    pub loading: bool,
}

/// Was die Oberflaeche vom Player braucht. Nichts davon wartet auf Netz
/// oder Decoder.
pub trait ClipPlayer {
    /// Spielt `clip`; ein laufendes Video endet. `min_loading` ist die
    /// Zeit, die der Ladezustand mindestens steht (echo-290).
    fn open(&mut self, clip: Clip, min_loading: Duration);
    fn stop(&mut self);
    fn clip(&self) -> Option<&Clip>;
    fn state(&self) -> Option<ClipState>;
    /// Das aktuelle Bild; `None`, bis das erste da ist.
    fn picture(&self) -> Option<Arc<RenderImage>>;
    fn control(&mut self, command: ClipCommand);
    fn volume(&self) -> f32;
    fn set_volume(&mut self, volume: f32);
    fn muted(&self) -> bool;
    fn set_muted(&mut self, muted: bool);
    /// Der naechste Fehler fuer eine Meldung; das Video ist dann zu.
    fn poll(&mut self) -> Option<String>;
}

/// Persoenliche Lautstaerke, stumm oder nicht.
#[derive(Debug, Clone, Copy)]
struct Loudness {
    volume: f32,
    muted: bool,
}

impl Default for Loudness {
    fn default() -> Self {
        Self {
            volume: DEFAULT_VOLUME,
            muted: false,
        }
    }
}

impl Loudness {
    fn set_volume(&mut self, volume: f32) {
        self.volume = volume.clamp(0.0, 1.0);
        self.muted = self.muted && self.volume <= 0.0;
    }

    fn effective(self) -> f32 {
        if self.muted { 0.0 } else { self.volume }
    }
}

/// Zwei Bild-Uhren fuer einen Tonmischer: Film und Video im Chat duerfen
/// zugleich laufen, und keins haelt den Ton des anderen an.
#[derive(Debug)]
pub struct PictureClocks {
    pub film: Arc<CinemaPictureClock>,
    pub clip: Arc<CinemaPictureClock>,
}

impl PictureClock for PictureClocks {
    fn shows(&self, sender: u16) -> bool {
        self.film.shows(sender) || self.clip.shows(sender)
    }

    fn now(&self, sender: u16) -> Option<u32> {
        if self.clip.shows(sender) {
            self.clip.now(sender)
        } else {
            self.film.now(sender)
        }
    }
}

/// Spielt nichts (Standard in Tests).
#[derive(Debug, Default)]
pub struct NoClips {
    loudness: Loudness,
}

impl ClipPlayer for NoClips {
    fn open(&mut self, _clip: Clip, _min_loading: Duration) {}
    fn stop(&mut self) {}
    fn clip(&self) -> Option<&Clip> {
        None
    }
    fn state(&self) -> Option<ClipState> {
        None
    }
    fn picture(&self) -> Option<Arc<RenderImage>> {
        None
    }
    fn control(&mut self, _command: ClipCommand) {}
    fn volume(&self) -> f32 {
        self.loudness.volume
    }
    fn set_volume(&mut self, volume: f32) {
        self.loudness.set_volume(volume);
    }
    fn muted(&self) -> bool {
        self.loudness.muted
    }
    fn set_muted(&mut self, muted: bool) {
        self.loudness.muted = muted;
    }
    fn poll(&mut self) -> Option<String> {
        None
    }
}

/// Wo das Video in `--shot` gerade steht.
const DEMO_POSITION_MS: u64 = 11_400;

/// Ein stehendes Video fuer `--shot` und Tests der Bedienung: ein festes
/// Bild, sonst gehorcht es wie das echte.
#[derive(Debug, Default)]
pub struct DemoClips {
    picture: Option<Arc<RenderImage>>,
    open: Option<(Clip, ClipState)>,
    loudness: Loudness,
}

impl DemoClips {
    #[must_use]
    pub fn new(picture: Option<Arc<RenderImage>>) -> Self {
        Self {
            picture,
            ..Self::default()
        }
    }
}

impl ClipPlayer for DemoClips {
    fn open(&mut self, clip: Clip, _min_loading: Duration) {
        let duration_ms = clip.video.duration_ms;
        let state = ClipState {
            position_ms: DEMO_POSITION_MS.min(duration_ms),
            duration_ms,
            ..ClipState::default()
        };
        self.open = Some((clip, state));
    }
    fn stop(&mut self) {
        self.open = None;
    }
    fn clip(&self) -> Option<&Clip> {
        self.open.as_ref().map(|(clip, _)| clip)
    }
    fn state(&self) -> Option<ClipState> {
        self.open.as_ref().map(|(_, state)| *state)
    }
    fn picture(&self) -> Option<Arc<RenderImage>> {
        self.open.as_ref().and(self.picture.clone())
    }
    fn control(&mut self, command: ClipCommand) {
        let Some((_, state)) = &mut self.open else {
            return;
        };
        match command {
            ClipCommand::Toggle => state.paused = !state.paused,
            ClipCommand::Seek(ms) => state.position_ms = ms.min(state.duration_ms),
            ClipCommand::Large(_) => {}
        }
    }
    fn volume(&self) -> f32 {
        self.loudness.volume
    }
    fn set_volume(&mut self, volume: f32) {
        self.loudness.set_volume(volume);
    }
    fn muted(&self) -> bool {
        self.loudness.muted
    }
    fn set_muted(&mut self, muted: bool) {
        self.loudness.muted = muted;
    }
    fn poll(&mut self) -> Option<String> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn film_and_clip_keep_their_own_time() {
        let clocks = PictureClocks {
            film: CinemaPictureClock::new(),
            clip: CinemaPictureClock::new(),
        };
        clocks.film.activate(7);
        clocks.film.update(7, 5_000);
        clocks.clip.activate(900);
        assert!(clocks.shows(7) && clocks.shows(900) && !clocks.shows(3));
        assert_eq!(clocks.now(900), None, "das Video laedt noch");
        assert!(clocks.now(7).is_some_and(|ms| ms >= 5_000));
        clocks.clip.update(900, 40);
        clocks.film.pause(7);
        assert!(clocks.now(900).is_some());
        assert_eq!(clocks.now(7), None);
    }

    #[test]
    fn turning_it_up_ends_the_silence() {
        let mut loudness = Loudness {
            muted: true,
            ..Loudness::default()
        };
        assert!(loudness.effective().abs() < f32::EPSILON);
        loudness.set_volume(0.0);
        assert!(loudness.muted);
        loudness.set_volume(3.0);
        assert!((loudness.effective() - 1.0).abs() < f32::EPSILON);
    }
}
