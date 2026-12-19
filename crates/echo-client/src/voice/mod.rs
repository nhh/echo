//! Sprache im Client (wie `AudioEngine.cs`): was die Oberflaeche vom Ton
//! liest und schaltet. Die App kennt nur [`Voice`]; dahinter stehen im
//! Fenster Mikrofon und Lautsprecher ueber echo-devices ([`LiveVoice`]),
//! in `--shot` ein erfundener Pegel, in Tests eine Aufzeichnung.

mod channel_cues;
mod live;

use std::sync::{Arc, OnceLock};

pub use echo_devices::audio::{AudioDevice, Direction};
pub use echo_media::voice::Cue;

pub use self::channel_cues::ChannelCues;
pub use self::live::LiveVoice;
use crate::settings::Settings;

/// Was die Oberflaeche vom Ton will und liest. Nichts davon wartet auf ein
/// Geraet.
pub trait Voice {
    /// Uebernimmt Geraete, Sendemodus, Lautstaerken und Stummschaltung;
    /// Geraete werden nur neu geoeffnet, wenn sich ihre Wahl geaendert hat.
    fn apply(&mut self, settings: &Settings);
    /// Pegel des Mikrofons 0 bis 1.
    fn input_level(&self) -> f32;
    /// Gerade geht Sprache hinaus.
    fn transmitting(&self) -> bool;
    /// Spricht dieser Client gerade (Ring im Baum)?
    fn talking(&self, client: u16) -> bool;
    /// Spricht ueberhaupt jemand? Dann muss die Anzeige weiterlaufen.
    fn anyone_talking(&self) -> bool;
    /// Ein kurzer Ton zu einer Aktion (echo-65).
    fn play(&mut self, cue: Cue);
    /// Lautstaerke einer einzelnen Person (0..2, 0 = fuer mich stumm, echo-128/129).
    fn set_voice_volume(&mut self, _client: u16, _volume: f32) {}
    /// Lautstaerke einer Musik-/Radio-Quelle (0..1, echo-218).
    fn set_music_volume(&mut self, _stream_id: u16, _volume: f32) {}
    /// Vergisst eine Musik-/Radio-Quelle sofort (beim Aufhoeren des Zuhoerens).
    fn forget_music(&mut self, _stream_id: u16) {}
    /// Ein neuer Server oder keiner: Sprechanzeige und Musik fallen weg.
    fn reset(&mut self);
    /// Die Geraete fuer die Auswahl in den Einstellungen.
    fn devices(&self, direction: Direction) -> Vec<AudioDevice>;
    /// Haben sich Geraete geaendert, wird hier neu geoeffnet; liefert den
    /// naechsten Fehler fuer eine Meldung.
    fn poll(&mut self) -> Option<String>;
}

/// Ohne Ton: kein Geraet, nichts spricht. Fuer Tests und wo es kein
/// Audio gibt.
#[derive(Debug, Default)]
pub struct Silent;

impl Voice for Silent {
    fn apply(&mut self, _settings: &Settings) {}

    fn input_level(&self) -> f32 {
        0.0
    }

    fn transmitting(&self) -> bool {
        false
    }

    fn talking(&self, _client: u16) -> bool {
        false
    }

    fn anyone_talking(&self) -> bool {
        false
    }

    fn play(&mut self, _cue: Cue) {}

    fn reset(&mut self) {}

    fn devices(&self, _direction: Direction) -> Vec<AudioDevice> {
        Vec::new()
    }

    fn poll(&mut self) -> Option<String> {
        None
    }
}

/// Weckt die Frame-Schleife aus Netz-, Audio- und Tasten-Threads. Den
/// eigentlichen Wecker kennt erst das Fenster; bis dahin geht ein Wecken
/// ins Leere. Lesen ist ohne Lock, also auch auf dem Audio-Thread erlaubt.
#[derive(Default)]
pub struct WakeCell(OnceLock<Box<dyn Fn() + Send + Sync>>);

impl WakeCell {
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Setzt den Wecker; ein zweiter Aufruf aendert nichts.
    pub fn set(&self, wake: Box<dyn Fn() + Send + Sync>) {
        let _ = self.0.set(wake);
    }

    pub fn wake(&self) {
        if let Some(wake) = self.0.get() {
            wake();
        }
    }
}

impl std::fmt::Debug for WakeCell {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WakeCell")
            .field("set", &self.0.get().is_some())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[test]
    fn silent_is_quiet() {
        let mut v = Silent;
        v.apply(&Settings::default());
        v.play(Cue::Join);
        v.reset();
        assert!(!v.transmitting() && !v.talking(1) && !v.anyone_talking());
        assert!(v.input_level().abs() < f32::EPSILON);
        assert_eq!(v.poll(), None);
        assert_eq!(
            v.devices(Direction::Capture),
            [] as [echo_devices::audio::AudioDevice; 0]
        );
    }

    #[test]
    fn the_wake_cell_wakes_once_set() {
        let cell = WakeCell::new();
        cell.wake();
        let count = Arc::new(AtomicUsize::new(0));
        let c = Arc::clone(&count);
        cell.set(Box::new(move || {
            c.fetch_add(1, Ordering::Relaxed);
        }));
        cell.set(Box::new(|| panic!("zweiter Wecker")));
        cell.wake();
        assert_eq!(count.load(Ordering::Relaxed), 1);
        assert!(format!("{cell:?}").contains("true"));
    }
}
