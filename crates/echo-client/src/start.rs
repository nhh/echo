//! Was beim Start des Fensters entsteht: Ordner, Identitaet, die Datei
//! `client.sqlite`, die Session auf tokio und die App darauf. Getrennt vom
//! Fenster, damit es sich ohne GPU pruefen laesst.

use std::sync::Arc;

use echo_core::{ChatImageCache, Session, SessionConfig};
use echo_protocol::{Identity, ProtocolError};
use echo_storage::{ClientDatabase, StorageError};
use echo_ui::tokens::Theme;
use time::UtcOffset;

use crate::app::{ClientApp, Store};
use crate::link::LiveLink;
use crate::paths::ClientPaths;
use crate::voice::Voice;

#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error("Datenordner: {0}")]
    Folder(#[from] std::io::Error),
    #[error("Identität: {0}")]
    Identity(#[from] ProtocolError),
    #[error("Einstellungen: {0}")]
    Database(#[from] StorageError),
}

/// Die Session und die App, die sie zeigt.
#[derive(Debug)]
pub struct Started {
    pub app: ClientApp,
    /// Dieselbe Session wie in der App; der Host haengt seinen Wecker an.
    pub session: Session,
}

/// Legt an, was fehlt, und baut die App. `runtime` faehrt die Anfragen,
/// `voice` baut den Ton zur Session (im Fenster die Geraete, in Tests
/// Stille).
pub fn open(
    paths: &ClientPaths,
    runtime: tokio::runtime::Handle,
    theme: Theme,
    voice: impl FnOnce(&Session) -> Box<dyn Voice>,
) -> Result<Started, StartError> {
    paths.create()?;
    let identity = Arc::new(Identity::load_or_create(&paths.identity())?);
    let db = Arc::new(ClientDatabase::open(&paths.database())?);
    let session = Session::new(SessionConfig {
        identity,
        client_db: db.clone(),
        mirror_root: Some(paths.chats()),
        image_cache: Some(ChatImageCache::new(paths.images())),
    });
    let voice = voice(&session);
    let link = LiveLink::new(session.clone(), runtime);
    // Ohne lesbare Zeitzone (manche Linux-Umgebungen) steht die Uhr in UTC.
    let offset = UtcOffset::current_local_offset().unwrap_or(UtcOffset::UTC);
    let app = ClientApp::new(Box::new(link), voice, Store::new(db), theme, offset);
    Ok(Started { app, session })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn silent(_: &Session) -> Box<dyn Voice> {
        Box::new(crate::voice::Silent)
    }

    #[test]
    fn creates_profile_and_database() {
        let dir = tempfile::tempdir().unwrap();
        let paths = ClientPaths::in_folder(dir.path());
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let started = open(&paths, runtime.handle().clone(), Theme::LIGHT, silent).unwrap();
        assert!(paths.identity().exists());
        assert!(paths.database().exists());
        assert_eq!(
            started.session.state(),
            echo_core::ConnectionState::Disconnected
        );
        drop(started);
        // Zweiter Start liest dieselbe Identitaet.
        let again = open(&paths, runtime.handle().clone(), Theme::DARK, silent);
        assert!(again.is_ok());
    }
}
