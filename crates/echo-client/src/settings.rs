//! Die Einstellungen des Clients (wie `Settings.cs`), als JSON in
//! `client.sqlite` (camelCase wie alle JSON-Daten von echo). Nur was die
//! Oberflaeche heute braucht; Felder, die eine aeltere Datei nicht kennt,
//! bekommen ihren Standard, unbekannte werden ueberlesen.

use echo_media::dsp::{DEFAULT_ACTIVATION_DB, TransmitMode};
use echo_storage::{ClientDatabase, StorageError};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use rust_i18n::t;
use serde::{Deserialize, Serialize};

use crate::accent::Accent;
use crate::min_delay::MIN_LOADING;

use crate::dock::Edge;

/// Hell, dunkel oder wie Windows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

impl Appearance {
    /// Dunkel zeichnen? `system_dark` ist, was das System gerade will.
    #[must_use]
    pub fn is_dark(self, system_dark: bool) -> bool {
        match self {
            Appearance::System => system_dark,
            Appearance::Light => false,
            Appearance::Dark => true,
        }
    }
}

/// Wann gesendet wird; als eigener Typ, damit `echo-media` kein serde
/// braucht.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Transmit {
    #[default]
    VoiceActivation,
    PushToTalk,
    Continuous,
}

impl From<Transmit> for TransmitMode {
    fn from(t: Transmit) -> Self {
        match t {
            Transmit::VoiceActivation => TransmitMode::VoiceActivation,
            Transmit::PushToTalk => TransmitMode::PushToTalk,
            Transmit::Continuous => TransmitMode::Continuous,
        }
    }
}

impl Transmit {
    /// So steht der Modus in der Eigenleiste.
    #[must_use]
    pub fn label(self) -> Cow<'static, str> {
        match self {
            Transmit::VoiceActivation => t!("settings.voice_activation"),
            Transmit::PushToTalk => t!("settings.push_to_talk"),
            Transmit::Continuous => t!("settings.continuous"),
        }
    }
}

/// Feststelltaste, wie im C#-Client (`VK_CAPITAL`).
pub const DEFAULT_PUSH_TO_TALK_KEY: u16 = 0x14;

/// Anteil der Seitenleiste an der Fensterbreite.
pub const DEFAULT_TREE_SHARE: f64 = 0.24;

// Schalter einer Einstellungsdatei, kein Zustandsautomat.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub nickname: String,
    pub last_address: String,
    pub mic_muted: bool,
    pub speaker_muted: bool,
    pub tree_share: f64,
    pub appearance: Appearance,
    /// Toent den Hintergrund des Inhalts im Dunkeln (echo-366); `None` ist
    /// neutral.
    pub accent: Option<Accent>,
    /// Geraete-ID oder `None` fuer das Standardgeraet.
    pub input_device_id: Option<String>,
    pub output_device_id: Option<String>,
    pub transmit_mode: Transmit,
    pub voice_activation_db: f32,
    pub push_to_talk_key: u16,
    pub input_gain: f32,
    pub output_volume: f32,
    /// Wie laut man andere sprechen hoert, fuer sich allein, nach ihrem
    /// Schluessel (echo-129); 0..2, 1 ist unveraendert.
    pub voice_volumes: BTreeMap<String, f32>,
    /// Wen man fuer sich stummgeschaltet hat, nach dem Schluessel (echo-128).
    pub muted_voices: BTreeSet<String>,
    /// Gesamtlautstaerke fuer Systemton / Radio anderer (echo-218), 0..1.
    pub music_volume: f32,
    /// Lautstaerke einzelner Radio-/Systemton-Quellen nach Besitzer-Schluessel.
    pub music_volumes: BTreeMap<String, f32>,
    /// RNNoise vor dem Senden (echo-124).
    pub noise_suppression: bool,
    pub sounds: Sounds,
    /// Beim Schliessen des Fensters im Infobereich der Taskleiste bleiben.
    pub close_to_tray: bool,
    /// Die Leiste am Bildschirmrand (echo-267).
    pub docked: bool,
    /// Geraetename des Bildschirms (`\\.\DISPLAY2`), `None` fuer den Hauptbildschirm.
    pub dock_display: Option<String>,
    pub dock_edge: Edge,
    /// Wie lange jeder Ladezustand mindestens steht, in Millisekunden
    /// (echo-290); nur in der Datei einstellbar.
    pub min_loading_ms: u64,
}

/// Welche kurzen Toene spielen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Sounds {
    /// Beim Betreten und Verlassen (echo-65).
    pub join_leave: bool,
    /// Bei neuen Chatnachrichten (echo-171).
    pub chat: bool,
}

impl Default for Sounds {
    fn default() -> Self {
        Self {
            join_leave: true,
            chat: true,
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            nickname: String::new(),
            last_address: String::new(),
            mic_muted: false,
            speaker_muted: false,
            tree_share: DEFAULT_TREE_SHARE,
            appearance: Appearance::System,
            accent: None,
            input_device_id: None,
            output_device_id: None,
            transmit_mode: Transmit::VoiceActivation,
            voice_activation_db: DEFAULT_ACTIVATION_DB,
            push_to_talk_key: DEFAULT_PUSH_TO_TALK_KEY,
            input_gain: 1.0,
            output_volume: 1.0,
            voice_volumes: BTreeMap::new(),
            muted_voices: BTreeSet::new(),
            music_volume: 0.6,
            music_volumes: BTreeMap::new(),
            noise_suppression: true,
            sounds: Sounds::default(),
            close_to_tray: false,
            docked: false,
            dock_display: None,
            dock_edge: Edge::Right,
            min_loading_ms: duration_ms(MIN_LOADING),
        }
    }
}

impl Settings {
    /// Die Mindestzeit fuer Ladezustaende.
    #[must_use]
    pub fn min_loading(&self) -> Duration {
        Duration::from_millis(self.min_loading_ms)
    }
}

/// Eine Dauer in ganzen Millisekunden; was nicht in `u64` passt, ist
/// ohnehin keine sinnvolle Ladezeit.
fn duration_ms(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

/// Die Einstellungen liessen sich nicht lesen oder schreiben.
#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    #[error("{}", t!("settings.error", error = .0))]
    Storage(#[from] StorageError),
    #[error("{}", t!("settings.error", error = .0))]
    Json(#[from] serde_json::Error),
}

impl Settings {
    /// Was in der Datei steht, sonst der Standard. Ein unlesbarer Eintrag
    /// ist ein Fehler, damit er nicht beim naechsten Speichern verschwindet.
    pub fn load(db: &ClientDatabase) -> Result<Self, SettingsError> {
        match db.settings_json()? {
            Some(json) => Ok(serde_json::from_str(&json)?),
            None => Ok(Self::default()),
        }
    }

    pub fn save(&self, db: &ClientDatabase) -> Result<(), SettingsError> {
        db.save_settings_json(&serde_json::to_string(self)?)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_through_the_database() {
        let dir = tempfile::tempdir().unwrap();
        let db = ClientDatabase::open(&dir.path().join("client.sqlite")).unwrap();
        assert_eq!(Settings::load(&db).unwrap(), Settings::default());
        let settings = Settings {
            nickname: "Thrall".into(),
            mic_muted: true,
            appearance: Appearance::Dark,
            accent: Some(Accent([0x8b, 0x1a, 0x32])),
            close_to_tray: true,
            docked: true,
            dock_display: Some(r"\\.\DISPLAY2".into()),
            dock_edge: Edge::Left,
            ..Settings::default()
        };
        settings.save(&db).unwrap();
        assert_eq!(Settings::load(&db).unwrap(), settings);
        let json = db.settings_json().unwrap().unwrap();
        assert!(json.contains("\"micMuted\":true"), "{json}");
        assert!(json.contains("\"appearance\":\"Dark\""), "{json}");
        assert!(json.contains("\"accent\":\"#8b1a32\""), "{json}");
        assert!(json.contains("\"closeToTray\":true"), "{json}");
        assert!(json.contains("\"dockEdge\":\"Left\""), "{json}");
    }

    #[test]
    fn missing_fields_take_their_default_and_broken_json_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let db = ClientDatabase::open(&dir.path().join("client.sqlite")).unwrap();
        db.save_settings_json(r#"{"nickname":"Jaina","neu":1}"#)
            .unwrap();
        let s = Settings::load(&db).unwrap();
        assert_eq!(s.nickname, "Jaina");
        assert!((s.tree_share - DEFAULT_TREE_SHARE).abs() < f64::EPSILON);
        assert_eq!(s.accent, None);
        assert!(!s.close_to_tray);
        assert_eq!(s.min_loading(), MIN_LOADING);
        db.save_settings_json("{").unwrap();
        assert!(matches!(Settings::load(&db), Err(SettingsError::Json(_))));
    }

    #[test]
    fn transmit_modes_map_to_the_pipeline() {
        crate::locale::german_for_tests();
        assert_eq!(
            TransmitMode::from(Transmit::PushToTalk),
            TransmitMode::PushToTalk
        );
        assert_eq!(
            TransmitMode::from(Transmit::Continuous),
            TransmitMode::Continuous
        );
        assert_eq!(
            TransmitMode::from(Transmit::VoiceActivation),
            TransmitMode::VoiceActivation
        );
        assert_eq!(Transmit::Continuous.label(), "Dauersenden");
        assert_eq!(Transmit::PushToTalk.label(), "Push-to-Talk");
    }

    #[test]
    fn appearance_follows_the_system_only_when_asked() {
        assert!(Appearance::System.is_dark(true));
        assert!(!Appearance::System.is_dark(false));
        assert!(!Appearance::Light.is_dark(true));
        assert!(Appearance::Dark.is_dark(false));
    }
}
