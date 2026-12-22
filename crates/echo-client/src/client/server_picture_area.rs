//! Das Bild des Servers (echo-379) im Client: setzen, entfernen und fuer
//! die Startseite merken. Steht neben `client.rs`; es sind dieselben Felder.

use std::path::PathBuf;
use std::time::Instant;

use echo_core::{AvatarChange, ChatArchive, ChatImage, ChatImageState, EventKind};
use rust_i18n::t;

use super::Client;
use crate::link::Action;

impl Client {
    /// Hat der verbundene Server ein Bild, auch wenn es noch laedt?
    #[must_use]
    pub fn has_server_picture(&self) -> bool {
        self.server_picture.current().is_some()
    }

    /// Die Datei zum Bild des verbundenen Servers; stoesst das Laden an.
    #[must_use]
    pub fn server_picture(&self) -> Option<PathBuf> {
        let image = self.server_picture.current()?;
        match self.image_state(&ChatArchive::server(), image) {
            ChatImageState::Ready(path) => Some(path),
            ChatImageState::Loading | ChatImageState::Failed(_) => None,
        }
    }

    /// Das zuletzt gesehene Bild des Servers unter `address`, ohne zu laden:
    /// auf der Startseite gibt es keine Verbindung.
    #[must_use]
    pub fn last_server_picture(&self, address: &str) -> Option<PathBuf> {
        let id = self.server_picture.last_of(address)?;
        self.images.as_ref()?.cached(id)
    }

    pub fn save_server_picture(&mut self, change: AvatarChange) {
        self.server_picture.begin_save(self.load_start());
        self.link.perform(Action::SaveServerPicture(change));
    }

    /// Wie das Speichern ausging, einmal; fuer den Dialog.
    pub fn take_server_picture_saved(&mut self) -> Option<Result<(), String>> {
        self.server_picture.take_saved()
    }

    pub(super) fn server_picture_changed(&mut self, event: EventKind) {
        match event {
            EventKind::ServerPicture(image) => self.remember_server_picture(image),
            EventKind::ServerPictureSaved(result) => {
                let result = result.map_err(|e| crate::texts::transfer_error(&e));
                self.server_picture.finish_save(result, Instant::now());
            }
            _ => {}
        }
    }

    fn remember_server_picture(&mut self, image: Option<ChatImage>) {
        let address = self.settings.last_address.clone();
        let id = image.as_ref().map(|i| i.id.clone());
        if !self.server_picture.received(&address, image) {
            return;
        }
        if let Some(db) = &self.store.db
            && let Err(e) = db.save_server_picture(&address, id.as_deref())
        {
            self.error(&t!("client.title_favorites"), &e.to_string());
        }
    }
}
