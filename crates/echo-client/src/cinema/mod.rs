//! Gemeinsames Kino im Client (WatchTogether): Host transkodiert lokale
//! MKV/MP4-Dateien in reinem Rust (H.264/H.265 + AC-3/E-AC-3/DTS/AAC/FLAC/
//! MP3/Opus/Vorbis/ALAC/PCM) zu einheitlichem H.264 + 48-kHz-Stereo-Opus;
//! Zuschauer dekodieren lippensynchron ueber [`CinemaPictureClock`].
//!
//! Die App kennt nur den Trait [`Cinema`]; im echten Fenster steht dahinter
//! [`LiveCinema`], in `--shot` [`DemoCinema`], in Tests [`NoCinema`].

pub(crate) mod demux;
mod live;
mod pool;
mod sender;
mod viewer;

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering};
use std::time::Instant;

pub use echo_media::video::{DecodedPicture, VideoQuality};
pub use gpui_kit::RenderImage;

use crate::screen::into_render_image;
use crate::stream_stats::StreamStats;
use echo_media::voice::PictureClock;
pub use echo_protocol::{AudioTrackDto, CinemaActionDto, CinemaCommand, CinemaStateDto};

pub use self::live::LiveCinema;

/// Hoechste Extrapolation zwischen zwei Videobildern; haengt das Bild laenger,
/// bleibt die Uhr stehen, damit der Ton nicht davonlaeuft.
const MAX_CLOCK_EXTRAPOLATION_MS: u32 = 250;

/// Gemeinsame Bild-Uhr fuer lippensynchronen Filmton (Host-Vorschau und
/// Zuschauer). Lockfrei, damit der Audio-Render-Thread nie blockiert.
///
/// Zwischen zwei Videobildern (z. B. 41,7 ms bei 24 fps) laeuft die Uhr
/// stetig per Wanduhr weiter, sonst wuerde `MusicMixer` (20-ms-Opus-Rahmen,
/// 10 ms Toleranz) jeden zweiten Tonrahmen als "zu frueh" mit Stille ersetzen.
#[derive(Debug)]
pub struct CinemaPictureClock {
    origin: Instant,
    sender: AtomicU16,
    /// Gepackt: obere 32 Bit = `wall_ms` seit `origin`, untere 32 Bit = `stamp_ms`.
    anchor: AtomicU64,
    running: AtomicBool,
}

impl Default for CinemaPictureClock {
    fn default() -> Self {
        Self {
            origin: Instant::now(),
            sender: AtomicU16::new(0),
            anchor: AtomicU64::new(0),
            running: AtomicBool::new(false),
        }
    }
}

impl CinemaPictureClock {
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    #[allow(clippy::cast_possible_truncation)] // u32-Ueberlauf nach ~49 Tagen ist Protokolldesign.
    fn wall_ms(&self) -> u32 {
        self.origin.elapsed().as_millis() as u32
    }

    fn pack_anchor(stamp_ms: u32, wall_ms: u32) -> u64 {
        (u64::from(wall_ms) << 32) | u64::from(stamp_ms)
    }

    #[allow(clippy::cast_possible_truncation)]
    fn unpack_anchor(packed: u64) -> (u32, u32) {
        let stamp_ms = packed as u32;
        let wall_ms = (packed >> 32) as u32;
        (stamp_ms, wall_ms)
    }

    /// Aktiviert die Synchronisation fuer `stream_id`, zunaechst wartend.
    pub fn activate(&self, stream_id: u16) {
        self.running.store(false, Ordering::Release);
        self.sender.store(stream_id, Ordering::Release);
    }

    /// Aktiviert `stream_id` nur, wenn gerade kein anderer Film vorn ist:
    /// der eigene Film verdraengt nicht den, dem man zuschaut (echo-172).
    pub fn claim(&self, stream_id: u16) {
        if self
            .sender
            .compare_exchange(0, stream_id, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            self.running.store(false, Ordering::Release);
        }
    }

    /// Meldet den Zeitstempel des gerade angezeigten Filmbildes. Ein Film im
    /// Hintergrund verstellt die Uhr nicht.
    pub fn update(&self, stream_id: u16, stamp_ms: u32) {
        if !self.shows(stream_id) {
            return;
        }
        let packed = Self::pack_anchor(stamp_ms, self.wall_ms());
        self.anchor.store(packed, Ordering::Release);
        self.running.store(true, Ordering::Release);
    }

    /// Haelt den Ton an (z. B. Pause oder Puffer leer), waehrend der Stream
    /// aktiv bleibt.
    pub fn pause(&self, stream_id: u16) {
        if self.sender.load(Ordering::Acquire) == stream_id {
            self.running.store(false, Ordering::Release);
        }
    }

    /// Gibt die Uhr frei, falls `stream_id` sie gerade stellt.
    pub fn release(&self, stream_id: u16) {
        if self.shows(stream_id) {
            self.clear();
        }
    }

    /// Beendet die Synchronisation fuer den aktiven Stream.
    pub fn clear(&self) {
        self.running.store(false, Ordering::Release);
        self.sender.store(0, Ordering::Release);
    }
}

impl PictureClock for CinemaPictureClock {
    fn shows(&self, sender: u16) -> bool {
        sender != 0 && self.sender.load(Ordering::Acquire) == sender
    }

    fn now(&self, sender: u16) -> Option<u32> {
        if !self.shows(sender) || !self.running.load(Ordering::Acquire) {
            return None;
        }
        let (stamp_ms, anchor_wall) = Self::unpack_anchor(self.anchor.load(Ordering::Acquire));
        let elapsed = self
            .wall_ms()
            .wrapping_sub(anchor_wall)
            .min(MAX_CLOCK_EXTRAPOLATION_MS);
        Some(stamp_ms.wrapping_add(elapsed))
    }
}

/// Schnittstelle vom Kino zur lokalen Tonausgabe (`LiveVoice`), fuer
/// Host-Mithoeren und individuelle Lautstaerke je Zuschauer.
pub trait CinemaAudioOut: Send + Sync {
    /// Schiebt einen lokal erzeugten Opus-Tonrahmen (Host-Wiedergabe) direkt
    /// in den synchronisierten Musik-Mixer.
    fn push(&self, sender: u16, sequence: u16, stamp_ms: u32, opus: &[u8]);
    /// Stellt die individuelle Lautstaerke (0..1) fuer den Kinostream ein.
    fn set_volume(&self, sender: u16, volume: f32);
    /// Verwirft gepufferte Tonrahmen eines Streams (nach Seek/Stop/Spurwechsel).
    fn forget(&self, sender: u16);
}

/// Stumme Tonausgabe fuer Tests und `--shot`.
#[derive(Debug, Default)]
pub struct NoCinemaAudio;

impl CinemaAudioOut for NoCinemaAudio {
    fn push(&self, _sender: u16, _sequence: u16, _stamp_ms: u32, _opus: &[u8]) {}
    fn set_volume(&self, _sender: u16, _volume: f32) {}
    fn forget(&self, _sender: u16) {}
}

/// Was die Oberflaeche vom gemeinsamen Kino braucht.
pub trait Cinema {
    /// Oeffnet eine lokale MKV/MP4-Datei und startet das gemeinsame Kino.
    fn open_file(&mut self, path: &Path);
    /// Beendet das eigene Hosting.
    fn stop_hosting(&mut self);
    /// Hostet dieser Client gerade selbst einen Film?
    fn hosting(&self) -> bool;
    /// Stream-ID des eigenen Hostings, falls aktiv.
    fn hosted_stream(&self) -> Option<u16>;
    /// Schaut dem Kinostream im Kanal zu (`None` = keinem).
    fn watch(&mut self, stream: Option<u16>);
    /// Welchem fremden Kinostream gerade zugeschaut wird.
    fn watching(&self) -> Option<u16>;
    /// Das Bild fuer die Buehne: der Film, dem man zuschaut, sonst die
    /// Vorschau des eigenen.
    fn picture(&self) -> Option<Arc<RenderImage>>;
    /// Aktuelle Diagnosewerte des Kinostreams auf der Buehne.
    fn stats(&self) -> Option<StreamStats> {
        None
    }
    /// Zustand des Films auf der Buehne (Titel, Zeit, Pause, Tonspuren).
    fn state(&self) -> Option<CinemaStateDto>;
    /// Zustand irgendeines Films im Kanal, fuer die Uebersicht.
    fn state_of(&self, stream_id: u16) -> Option<CinemaStateDto>;
    /// Vergisst die Zustaende aller Filme, die nicht in `alive` stehen.
    fn retain_states(&mut self, alive: &[u16]);
    /// Uebernimmt einen vom Server empfangenen Filmzustand.
    fn apply_remote_state(&mut self, state: CinemaStateDto);
    /// Fuehrt einen WatchTogether-Befehl eines Kanalmitglieds aus (Host).
    fn apply_control(&mut self, stream_id: u16, by_name: String, command: CinemaCommand);
    /// Loest eine WatchTogether-Aktion des lokalen Nutzers aus.
    fn send_control(&mut self, actor_name: &str, command: CinemaCommand);
    /// Gibt die Steuerung des eigenen Films fuer alle frei oder nimmt sie
    /// zurueck (echo-383).
    fn share_control(&mut self, on: bool);
    /// Ein Zuschauer braucht ein frisches Keyframe vom eigenen Kinostream.
    fn keyframe_requested(&mut self, stream_id: u16);
    /// Gewaehlte Ausgabequalitaet fuer den Host-Stream (720p / 1080p).
    fn quality(&self) -> VideoQuality;
    fn set_quality(&mut self, quality: VideoQuality);
    /// Persoenliche Kino-Lautstaerke (0.0..=1.0).
    fn volume(&self) -> f32;
    fn set_volume(&mut self, volume: f32);
    fn muted(&self) -> bool;
    fn set_muted(&mut self, muted: bool);
    /// Leert den Zustand beim Kanalwechsel oder Trennen.
    fn clear_remote(&mut self);
    /// Naechster Fehler aus den Medien-Threads fuer eine Meldung.
    fn poll(&mut self) -> Option<String>;
}

/// Ohne Kino (Standard in Tests).
#[derive(Debug)]
pub struct NoCinema {
    quality: VideoQuality,
    volume: f32,
    muted: bool,
}

impl Default for NoCinema {
    fn default() -> Self {
        Self {
            quality: VideoQuality::P720,
            volume: 0.85,
            muted: false,
        }
    }
}

impl Cinema for NoCinema {
    fn open_file(&mut self, _path: &Path) {}
    fn stop_hosting(&mut self) {}
    fn hosting(&self) -> bool {
        false
    }
    fn hosted_stream(&self) -> Option<u16> {
        None
    }
    fn watch(&mut self, _stream: Option<u16>) {}
    fn watching(&self) -> Option<u16> {
        None
    }
    fn picture(&self) -> Option<Arc<RenderImage>> {
        None
    }
    fn state(&self) -> Option<CinemaStateDto> {
        None
    }
    fn state_of(&self, _stream_id: u16) -> Option<CinemaStateDto> {
        None
    }
    fn retain_states(&mut self, _alive: &[u16]) {}
    fn apply_remote_state(&mut self, _state: CinemaStateDto) {}
    fn apply_control(&mut self, _stream_id: u16, _by_name: String, _command: CinemaCommand) {}
    fn send_control(&mut self, _actor_name: &str, _command: CinemaCommand) {}
    fn share_control(&mut self, _on: bool) {}
    fn keyframe_requested(&mut self, _stream_id: u16) {}
    fn quality(&self) -> VideoQuality {
        self.quality
    }
    fn set_quality(&mut self, quality: VideoQuality) {
        self.quality = quality;
    }
    fn volume(&self) -> f32 {
        self.volume
    }
    fn set_volume(&mut self, volume: f32) {
        self.volume = volume.clamp(0.0, 1.0);
    }
    fn muted(&self) -> bool {
        self.muted
    }
    fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
    }
    fn clear_remote(&mut self) {}
    fn poll(&mut self) -> Option<String> {
        None
    }
}

/// Erfundener Kinofilm fuer `--shot --view kino`: ein gestochen scharfes
/// 16:9-Buehnenbild mit realistischem WatchTogether-Zustand und Tonspuren.
#[derive(Debug)]
pub struct DemoCinema {
    hosting: bool,
    watching: Option<u16>,
    state: Option<CinemaStateDto>,
    picture: Option<Arc<RenderImage>>,
    quality: VideoQuality,
    volume: f32,
    muted: bool,
}

impl DemoCinema {
    #[must_use]
    pub fn playing(stream_id: u16) -> Self {
        Self {
            hosting: false,
            watching: Some(stream_id),
            state: Some(CinemaStateDto {
                stream_id,
                title: "Interstellar (2014) · 1080p BluRay".into(),
                duration_ms: 10_142_000,
                position_ms: 3_864_000,
                paused: false,
                audio_tracks: vec![
                    AudioTrackDto {
                        id: 2,
                        label: "Deutsch · AC-3 5.1".into(),
                    },
                    AudioTrackDto {
                        id: 3,
                        label: "Englisch · DTS 5.1".into(),
                    },
                    AudioTrackDto {
                        id: 4,
                        label: "Kommentar · AAC Stereo".into(),
                    },
                ],
                active_audio: Some(2),
                last_action: Some(CinemaActionDto {
                    by_name: "Arthas".into(),
                    command: CinemaCommand::Play,
                }),
                shared_control: false,
            }),
            picture: demo_picture(),
            quality: VideoQuality::P1080,
            volume: 0.80,
            muted: false,
        }
    }

    /// Derselbe Film als eigener, die Steuerung fuer alle freigegeben.
    #[must_use]
    pub fn hosted(stream_id: u16) -> Self {
        let mut demo = Self {
            hosting: true,
            watching: None,
            ..Self::playing(stream_id)
        };
        demo.share_control(true);
        demo
    }

    /// Derselbe Film laeuft im Kanal, aber man schaut noch nicht zu.
    #[must_use]
    pub fn listed(stream_id: u16) -> Self {
        Self {
            watching: None,
            picture: None,
            ..Self::playing(stream_id)
        }
    }

    #[must_use]
    pub fn empty() -> Self {
        Self {
            hosting: false,
            watching: None,
            state: None,
            picture: None,
            quality: VideoQuality::P720,
            volume: 0.85,
            muted: false,
        }
    }
}

impl Cinema for DemoCinema {
    fn open_file(&mut self, _path: &Path) {}
    fn stop_hosting(&mut self) {
        self.hosting = false;
        self.state = None;
        self.picture = None;
    }
    fn hosting(&self) -> bool {
        self.hosting
    }
    fn hosted_stream(&self) -> Option<u16> {
        self.hosting
            .then(|| self.state.as_ref().map(|s| s.stream_id))?
    }
    fn watch(&mut self, stream: Option<u16>) {
        self.watching = stream;
    }
    fn watching(&self) -> Option<u16> {
        self.watching
    }
    fn picture(&self) -> Option<Arc<RenderImage>> {
        self.picture.clone()
    }
    fn state(&self) -> Option<CinemaStateDto> {
        self.state.clone()
    }
    fn state_of(&self, stream_id: u16) -> Option<CinemaStateDto> {
        self.state.clone().filter(|s| s.stream_id == stream_id)
    }
    fn retain_states(&mut self, alive: &[u16]) {
        self.state.take_if(|s| !alive.contains(&s.stream_id));
    }
    fn apply_remote_state(&mut self, state: CinemaStateDto) {
        self.state = Some(state);
    }
    fn apply_control(&mut self, _stream_id: u16, _by_name: String, _command: CinemaCommand) {}
    fn send_control(&mut self, actor_name: &str, command: CinemaCommand) {
        if let Some(state) = &mut self.state {
            match &command {
                CinemaCommand::Play => state.paused = false,
                CinemaCommand::Pause => state.paused = true,
                CinemaCommand::Seek { position_ms } => {
                    state.position_ms = (*position_ms).min(state.duration_ms);
                }
                CinemaCommand::SelectAudio { track_id } => {
                    state.active_audio = Some(*track_id);
                }
            }
            state.last_action = Some(CinemaActionDto {
                by_name: actor_name.to_owned(),
                command,
            });
        }
    }
    fn share_control(&mut self, on: bool) {
        if let Some(state) = &mut self.state {
            state.shared_control = on;
        }
    }
    fn keyframe_requested(&mut self, _stream_id: u16) {}
    fn quality(&self) -> VideoQuality {
        self.quality
    }
    fn set_quality(&mut self, quality: VideoQuality) {
        self.quality = quality;
    }
    fn volume(&self) -> f32 {
        self.volume
    }
    fn set_volume(&mut self, volume: f32) {
        self.volume = volume.clamp(0.0, 1.0);
    }
    fn muted(&self) -> bool {
        self.muted
    }
    fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
    }
    fn clear_remote(&mut self) {
        self.watching = None;
        self.state = None;
    }
    fn poll(&mut self) -> Option<String> {
        None
    }
}

/// Das Bild des Demofilms, auch fuer Videos im Chat.
pub(crate) fn demo_picture() -> Option<Arc<RenderImage>> {
    into_render_image(demo_cinema_frame())
}

/// Synthetisches 16:9-Weltraum-Kinobild (Gargantua-Horizont + Sternenfeld)
/// fuer `--shot --view kino`, ohne externe Bilddatei.
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
fn demo_cinema_frame() -> DecodedPicture {
    const W: u32 = 960;
    const H: u32 = 540;
    let mut bgra = vec![0u8; (W * H * 4) as usize];
    let cx = W as f32 * 0.50;
    let cy = H as f32 * 0.47;
    let radius = H as f32 * 0.22;

    for y in 0..H {
        let fy = y as f32;
        for x in 0..W {
            let fx = x as f32;
            let dx = fx - cx;
            let dy = fy - cy;
            let dist = dx.hypot(dy);

            // Tiefer Weltraum-Hintergrund mit warmem Horizontschimmer.
            let mut r = 8.0 + (1.0 - (fy / H as f32 - 0.5).abs() * 2.0).max(0.0) * 14.0;
            let mut g = 11.0 + (1.0 - (fy / H as f32 - 0.5).abs() * 2.0).max(0.0) * 10.0;
            let mut b = 22.0;

            // Akkretionsscheibe (flache gold-orange Ellipse)
            let disc_y = (dy / 16.0).powi(2);
            let disc_x = (dx / (W as f32 * 0.38)).powi(2);
            let glow = (-((disc_x + disc_y) * 2.6)).exp();
            r += glow * 235.0;
            g += glow * 150.0;
            b += glow * 58.0;

            // Gravitationslinsen-Halo um das Schwarze Loch
            let ring = (-((dist - radius * 1.07) / 14.0).powi(2)).exp();
            r += ring * 245.0;
            g += ring * 175.0;
            b += ring * 85.0;

            // Ereignishorizont (tiefschwarz innen, abgesehen vom vorderen Band)
            if dist < radius {
                let edge = ((radius - dist) / 10.0).clamp(0.0, 1.0);
                let front_band = (-((dy + 2.0) / 11.0).powi(2)).exp()
                    * (1.0 - (dx.abs() / (radius * 1.1)).min(1.0));
                r = r * (1.0 - edge) + front_band * 245.0;
                g = g * (1.0 - edge) + front_band * 165.0;
                b = b * (1.0 - edge) + front_band * 70.0;
            }

            // Dezente Sterne ueber deterministischen Hash
            let hash = x
                .wrapping_mul(374_761_393)
                .wrapping_add(y.wrapping_mul(668_265_263));
            let hash = (hash ^ (hash >> 13)).wrapping_mul(1_274_126_177);
            if dist > radius * 1.25 && hash.trailing_zeros() >= 10 {
                let star = 150.0 + (hash & 0x5f) as f32;
                r = r.max(star);
                g = g.max(star);
                b = b.max(star + 15.0);
            }

            // Kinobalken (2.39:1 Letterbox oben & unten)
            let bar = H / 10;
            if y < bar || y >= H - bar {
                r = 4.0;
                g = 4.0;
                b = 6.0;
            }

            let idx = ((y * W + x) * 4) as usize;
            bgra[idx] = b.clamp(0.0, 255.0) as u8;
            bgra[idx + 1] = g.clamp(0.0, 255.0) as u8;
            bgra[idx + 2] = r.clamp(0.0, 255.0) as u8;
            bgra[idx + 3] = 255;
        }
    }

    DecodedPicture {
        width: W,
        height: H,
        bgra,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picture_clock_tracks_active_stream_and_pause() {
        let clock = CinemaPictureClock::new();
        assert!(!clock.shows(5));
        assert_eq!(clock.now(5), None);

        clock.activate(5);
        assert!(clock.shows(5));
        assert_eq!(clock.now(5), None);

        clock.update(5, 1_240);
        let now = clock.now(5).unwrap();
        assert!(
            (1_240..=1_290).contains(&now),
            "stetige Uhr nahe Anker: {now}"
        );
        assert_eq!(clock.now(6), None);

        std::thread::sleep(std::time::Duration::from_millis(25));
        let later = clock.now(5).unwrap();
        assert!(
            later >= now + 15,
            "Uhr laeuft zwischen Videobildern weiter: {now} -> {later}"
        );

        clock.pause(5);
        assert!(clock.shows(5));
        assert_eq!(clock.now(5), None);

        clock.clear();
        assert!(!clock.shows(5));
    }

    #[test]
    fn a_film_in_the_background_leaves_the_clock_alone() {
        let clock = CinemaPictureClock::new();
        clock.claim(5);
        assert!(clock.shows(5));
        // Man schaut einem anderen Film zu, der eigene laeuft weiter.
        clock.activate(8);
        clock.update(8, 700);
        clock.claim(5);
        clock.update(5, 9_000);
        clock.release(5);
        assert_eq!(clock.now(8), Some(700));
        clock.release(8);
        assert!(!clock.shows(8));
    }

    #[test]
    fn demo_cinema_forgets_films_that_ended() {
        let mut demo = DemoCinema::listed(9);
        assert!(demo.state_of(9).is_some());
        assert!(demo.state_of(8).is_none());
        demo.retain_states(&[9]);
        assert!(demo.state_of(9).is_some());
        demo.retain_states(&[]);
        assert!(demo.state_of(9).is_none());
    }

    #[test]
    fn demo_cinema_applies_watch_together_controls() {
        let mut demo = DemoCinema::playing(9);
        assert!(demo.picture().is_some());
        demo.send_control("Thrall", CinemaCommand::Pause);
        let state = demo.state().unwrap();
        assert!(state.paused);
        assert_eq!(state.last_action.unwrap().by_name, "Thrall");

        demo.send_control(
            "Thrall",
            CinemaCommand::Seek {
                position_ms: 120_000,
            },
        );
        assert_eq!(demo.state().unwrap().position_ms, 120_000);
    }
}
