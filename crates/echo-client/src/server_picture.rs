//! Das Bild des Servers (echo-379): das aktuelle und, fuer die Startseite,
//! welches jeder Server zuletzt hatte. Kennt weder Netz noch Datenbank.

use std::collections::HashMap;
use std::time::Instant;

use echo_core::ChatImage;
use echo_storage::address_key;

use crate::min_delay::{MinDelay, Start};

#[derive(Debug, Default)]
pub struct ServerPictureModel {
    current: Option<ChatImage>,
    /// Kennung im Bildcache je Adresse.
    remembered: HashMap<String, String>,
    saving: MinDelay<Result<(), String>>,
    saved: Option<Result<(), String>>,
}

impl ServerPictureModel {
    /// Was frueher gespeichert wurde.
    pub fn restore(&mut self, remembered: Vec<(String, String)>) {
        self.remembered = remembered.into_iter().collect();
    }

    /// Das Bild des verbundenen Servers.
    #[must_use]
    pub fn current(&self) -> Option<&ChatImage> {
        self.current.as_ref()
    }

    /// Die Kennung des Bilds, das `address` zuletzt hatte.
    #[must_use]
    pub fn last_of(&self, address: &str) -> Option<&str> {
        self.remembered
            .get(&address_key(address))
            .map(String::as_str)
    }

    /// Der Server unter `address` nennt sein Bild. `true`, wenn sich das
    /// Gemerkte dadurch aendert.
    pub fn received(&mut self, address: &str, image: Option<ChatImage>) -> bool {
        let id = image.as_ref().map(|i| i.id.clone());
        self.current = image;
        if self.last_of(address) == id.as_deref() {
            return false;
        }
        let key = address_key(address);
        match id {
            Some(id) => self.remembered.insert(key, id),
            None => self.remembered.remove(&key),
        };
        true
    }

    /// Eine neue Verbindung: Gemerktes bleibt.
    pub fn reset(&mut self) {
        *self = Self {
            remembered: std::mem::take(&mut self.remembered),
            ..Self::default()
        };
    }

    pub fn begin_save(&mut self, start: Start) {
        self.saved = None;
        self.saving.start(start);
    }

    pub fn finish_save(&mut self, result: Result<(), String>, now: Instant) {
        if let Some(result) = self.saving.finish(result, now) {
            self.saved = Some(result);
        }
    }

    /// Wartet das Speichern auf seine Mindestladezeit?
    #[must_use]
    pub fn is_holding(&self) -> bool {
        self.saving.is_parked()
    }

    /// Je Takt: gibt das Ergebnis nach der Mindestladezeit frei.
    pub fn release(&mut self, now: Instant) {
        if let Some(result) = self.saving.poll(now) {
            self.saved = Some(result);
        }
    }

    /// Wie das Speichern ausging, einmal.
    pub fn take_saved(&mut self) -> Option<Result<(), String>> {
        self.saved.take()
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn image(id: &str) -> ChatImage {
        ChatImage {
            id: id.into(),
            width: 1,
            height: 1,
            size: 1,
        }
    }

    #[test]
    fn each_address_keeps_its_last_picture() {
        let mut model = ServerPictureModel::default();
        model.restore(vec![("a.example".into(), "1".into())]);
        assert!(
            !model.received("A.example", Some(image("1"))),
            "schon gemerkt"
        );
        assert!(model.received("b.example", Some(image("2"))));
        model.reset();
        assert_eq!(model.current(), None);
        assert_eq!(model.last_of("a.example"), Some("1"));
        assert_eq!(model.last_of("B.example"), Some("2"));
        assert!(model.received("b.example", None));
        assert_eq!(model.last_of("b.example"), None);
        assert!(!model.received("b.example", None));
    }

    #[test]
    fn saving_reports_once_after_the_minimum() {
        let min = Duration::from_millis(500);
        let now = Instant::now();
        let mut model = ServerPictureModel::default();
        model.begin_save(Start { now, min });
        model.finish_save(Ok(()), now);
        assert!(model.is_holding() && model.take_saved().is_none());
        model.release(now + min);
        assert_eq!(model.take_saved(), Some(Ok(())));
        assert_eq!(model.take_saved(), None);
    }
}
