//! Die Einstellungen des Clients (wie `Settings.cs`), als JSON in
//! `client.sqlite` (camelCase wie alle JSON-Daten von echo). Nur was die
//! Oberflaeche heute braucht; Felder, die eine aeltere Datei nicht kennt,
//! bekommen ihren Standard, unbekannte werden ueberlesen.

use echo_storage::{ClientDatabase, StorageError};
use serde::{Deserialize, Serialize};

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

/// Anteil der Seitenleiste an der Fensterbreite.
pub const DEFAULT_TREE_SHARE: f64 = 0.24;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub nickname: String,
    pub last_address: String,
    pub mic_muted: bool,
    pub speaker_muted: bool,
    pub tree_share: f64,
    pub appearance: Appearance,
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
        }
    }
}

/// Die Einstellungen liessen sich nicht lesen oder schreiben.
#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    #[error("Einstellungen: {0}")]
    Storage(#[from] StorageError),
    #[error("Einstellungen: {0}")]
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
            ..Settings::default()
        };
        settings.save(&db).unwrap();
        assert_eq!(Settings::load(&db).unwrap(), settings);
        let json = db.settings_json().unwrap().unwrap();
        assert!(json.contains("\"micMuted\":true"), "{json}");
        assert!(json.contains("\"appearance\":\"Dark\""), "{json}");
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
        db.save_settings_json("{").unwrap();
        assert!(matches!(Settings::load(&db), Err(SettingsError::Json(_))));
    }

    #[test]
    fn appearance_follows_the_system_only_when_asked() {
        assert!(Appearance::System.is_dark(true));
        assert!(!Appearance::System.is_dark(false));
        assert!(!Appearance::Light.is_dark(true));
        assert!(Appearance::Dark.is_dark(false));
    }
}
