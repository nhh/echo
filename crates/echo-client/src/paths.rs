//! Wo der Client seine Dateien hat (wie `AppPaths.cs`): was zum Nutzer
//! gehoert und mitwandert (`%AppData%\echo`: Identitaet und
//! `client.sqlite`), und was nur Zwischenspeicher ist
//! (`%LocalAppData%\echo`: Spiegel der Chats, Chatbilder). Mit `--data`
//! liegt beides in einem Ordner, fuer Tests und mehrere Clients auf einem
//! Rechner.

use std::path::{Path, PathBuf};

const FOLDER_NAME: &str = "echo";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientPaths {
    roaming: PathBuf,
    local: PathBuf,
}

impl ClientPaths {
    /// Die Ordner im Profil; `None`, wenn das System keins nennt.
    #[must_use]
    pub fn from_profile() -> Option<Self> {
        Some(Self {
            roaming: dirs::config_dir()?.join(FOLDER_NAME),
            local: dirs::data_local_dir()?.join(FOLDER_NAME),
        })
    }

    /// Alles unter einem Ordner.
    #[must_use]
    pub fn in_folder(root: &Path) -> Self {
        Self {
            roaming: root.to_owned(),
            local: root.join("cache"),
        }
    }

    /// Legt beide Ordner an.
    pub fn create(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.roaming)?;
        std::fs::create_dir_all(&self.local)
    }

    /// Der Schluessel des Nutzers (PEM), Name wie bei SSH und im C#-Client.
    #[must_use]
    pub fn identity(&self) -> PathBuf {
        self.roaming.join("id_ecdsa")
    }

    #[must_use]
    pub fn database(&self) -> PathBuf {
        self.roaming.join("client.sqlite")
    }

    /// Die Spiegel der Verlaeufe, je Server ein Ordner.
    #[must_use]
    pub fn chats(&self) -> PathBuf {
        self.local.join("servers")
    }

    #[must_use]
    pub fn images(&self) -> PathBuf {
        self.local.join("images")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_holds_everything() {
        let dir = tempfile::tempdir().unwrap();
        let paths = ClientPaths::in_folder(dir.path());
        paths.create().unwrap();
        assert_eq!(paths.identity(), dir.path().join("id_ecdsa"));
        assert_eq!(paths.database(), dir.path().join("client.sqlite"));
        assert!(paths.chats().starts_with(dir.path().join("cache")));
        assert!(paths.images().starts_with(dir.path().join("cache")));
        assert!(dir.path().join("cache").is_dir());
    }

    #[test]
    fn the_profile_has_two_folders() {
        if let Some(paths) = ClientPaths::from_profile() {
            assert!(
                paths.identity().ends_with("echo/id_ecdsa")
                    || paths.identity().ends_with("echo\\id_ecdsa")
            );
        }
    }
}
