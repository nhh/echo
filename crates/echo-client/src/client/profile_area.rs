//! Profile (echo-42) im Client: Karten holen, das eigene Profil speichern,
//! fremde aufraeumen. Steht neben `client.rs`; es sind dieselben Felder.

use std::path::PathBuf;
use std::time::{Instant, SystemTime};

use echo_core::{AvatarChange, ChatImageLoader, EventKind};
use echo_protocol::ProfilePart;

use super::Client;
use crate::link::Action;
use crate::profile_card::{CardInfo, Clock};
use crate::profiles::ProfilesModel;

/// Wohin vorbereitete Profilbilder kommen, bis sie hochgeladen sind.
const AVATAR_FOLDER: &str = "echo-profilbild";

impl Client {
    #[must_use]
    pub fn profiles(&self) -> &ProfilesModel {
        &self.profiles
    }

    /// Laedt auch die Profilbilder; die Oberflaeche fragt ihn beim Zeichnen.
    #[must_use]
    pub fn image_loader(&self) -> Option<ChatImageLoader> {
        self.images.clone()
    }

    /// Eine Karte geht auf: holt das Profil oder frischt es auf.
    pub fn open_profile(&mut self, fingerprint: &str) {
        if self.connected() && self.profiles.open(fingerprint, self.load_start()) {
            self.link
                .perform(Action::LoadProfile(fingerprint.to_owned()));
        }
    }

    /// Was die Karte zu einer Person zeigt; `name` gilt nur fuer jemanden,
    /// den weder Baum noch Profil kennen.
    #[must_use]
    pub fn card_info(&self, key: &str, name: &str) -> CardInfo {
        let clock = Clock {
            now: SystemTime::now(),
            offset: self.offset,
        };
        CardInfo::new(
            (key, name),
            &self.link.snapshot(),
            self.profiles.profile(key),
            self.profiles.is_loading(key),
            clock,
        )
    }

    pub fn save_profile(&mut self, color: Option<[u8; 3]>, bio: String, avatar: AvatarChange) {
        self.profiles.begin_save(self.load_start());
        self.link
            .perform(Action::SaveProfile { color, bio, avatar });
    }

    /// Wie das Speichern ausging, einmal; fuer den Dialog.
    pub fn take_profile_saved(&mut self) -> Option<Result<(), String>> {
        self.profiles.take_saved()
    }

    /// Bild oder Text eines anderen entfernen.
    pub fn clear_profile(&mut self, fingerprint: String, part: ProfilePart) {
        self.link
            .perform(Action::ClearProfile { fingerprint, part });
    }

    #[must_use]
    pub fn avatar_folder() -> PathBuf {
        std::env::temp_dir().join(AVATAR_FOLDER)
    }

    /// Frischt eine schon einmal gezeigte Karte auf.
    pub(super) fn refresh_profile(&mut self, fingerprint: &str) {
        if self.profiles.is_known(fingerprint) {
            self.open_profile(fingerprint);
        }
    }

    /// Jemand kam oder ging: Karten, deren "Online seit" oder "Zuletzt
    /// online" nicht mehr stimmt, holen sich den neuen Stand.
    pub(super) fn refresh_presence(&mut self) {
        let snapshot = self.link.snapshot();
        let online = |who: &str| snapshot.clients.iter().any(|c| c.fingerprint == who);
        for fingerprint in self.profiles.outdated(online) {
            self.open_profile(&fingerprint);
        }
    }

    pub(super) fn profile_changed(&mut self, event: EventKind) {
        match event {
            EventKind::Avatars(avatars) => self.profiles.add_avatars(avatars),
            EventKind::ProfileChanged {
                fingerprint,
                avatar,
            } => {
                self.profiles.set_avatar(fingerprint.clone(), avatar);
                self.refresh_profile(&fingerprint);
            }
            EventKind::Profile {
                fingerprint,
                profile,
            } => self
                .profiles
                .received(&fingerprint, profile.map(|p| *p), Instant::now()),
            EventKind::ProfileSaved(result) => {
                let result = result.map_err(|e| crate::texts::transfer_error(&e));
                self.profiles.finish_save(result, Instant::now());
            }
            _ => {}
        }
    }
}
