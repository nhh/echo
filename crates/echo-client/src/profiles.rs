//! Was der Client ueber die Profile auf diesem Server weiss (echo-373):
//! wer welches Bild hat und die Karten, die schon einmal offen waren. Kennt
//! kein Netz; sagt nur, wann der Client etwas holen soll.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use echo_core::{ChatImage, Profile};

use crate::min_delay::{MinDelay, Start};

#[derive(Debug, Default)]
pub struct ProfilesModel {
    /// Geteilt mit der Oberflaeche, die daraus zeichnet.
    avatars: Arc<HashMap<String, ChatImage>>,
    cards: HashMap<String, Card>,
    /// Das Speichern des eigenen Profils.
    saving: MinDelay<Result<(), String>>,
    saved: Option<Result<(), String>>,
}

#[derive(Debug, Default)]
struct Card {
    profile: Option<Profile>,
    loading: MinDelay<Option<Profile>>,
}

impl ProfilesModel {
    #[must_use]
    pub fn avatar(&self, fingerprint: &str) -> Option<&ChatImage> {
        self.avatars.get(fingerprint)
    }

    #[must_use]
    pub fn avatars(&self) -> Arc<HashMap<String, ChatImage>> {
        Arc::clone(&self.avatars)
    }

    #[must_use]
    pub fn profile(&self, fingerprint: &str) -> Option<&Profile> {
        self.cards.get(fingerprint)?.profile.as_ref()
    }

    /// Nur, solange die Karte noch nichts zu zeigen hat; aufgefrischt wird
    /// still.
    #[must_use]
    pub fn is_loading(&self, fingerprint: &str) -> bool {
        self.cards
            .get(fingerprint)
            .is_some_and(|c| c.profile.is_none() && c.loading.is_loading())
    }

    /// Wartet etwas auf seine Mindestladezeit?
    #[must_use]
    pub fn is_holding(&self) -> bool {
        self.saving.is_parked() || self.cards.values().any(|c| c.loading.is_parked())
    }

    /// Eine Karte geht auf. `true`, wenn der Client das Profil holen soll.
    pub fn open(&mut self, fingerprint: &str, start: Start) -> bool {
        let card = self.cards.entry(fingerprint.to_owned()).or_default();
        if card.loading.is_loading() {
            return false;
        }
        let min = if card.profile.is_some() {
            Duration::ZERO
        } else {
            start.min
        };
        card.loading.start(Start { min, ..start });
        true
    }

    /// Hat schon einmal jemand diese Karte geoeffnet? Nur dann lohnt es,
    /// sie nach einer Aenderung aufzufrischen.
    #[must_use]
    pub fn is_known(&self, fingerprint: &str) -> bool {
        self.profile(fingerprint).is_some()
    }

    /// Wessen Karte den Post `id` zeigt.
    #[must_use]
    pub fn showing_post(&self, id: i64) -> Option<String> {
        self.cards
            .iter()
            .find(|(_, c)| {
                c.profile
                    .as_ref()
                    .is_some_and(|p| p.posts.iter().any(|p| p.id == id))
            })
            .map(|(fingerprint, _)| fingerprint.clone())
    }

    /// Karten, die jemanden online zeigen, der weg ist, oder umgekehrt.
    #[must_use]
    pub fn outdated(&self, online: impl Fn(&str) -> bool) -> Vec<String> {
        self.cards
            .iter()
            .filter(|(who, c)| {
                c.profile
                    .as_ref()
                    .is_some_and(|p| p.online_since.is_some() != online(who))
            })
            .map(|(who, _)| who.clone())
            .collect()
    }

    pub fn received(&mut self, fingerprint: &str, profile: Option<Profile>, now: Instant) {
        if let Some(card) = self.cards.get_mut(fingerprint)
            && let Some(profile) = card.loading.finish(profile, now)
        {
            card.show(profile);
        }
    }

    pub fn add_avatars(&mut self, avatars: Vec<(String, ChatImage)>) {
        Arc::make_mut(&mut self.avatars).extend(avatars);
    }

    pub fn set_avatar(&mut self, fingerprint: String, avatar: Option<ChatImage>) {
        let avatars = Arc::make_mut(&mut self.avatars);
        match avatar {
            Some(image) => avatars.insert(fingerprint, image),
            None => avatars.remove(&fingerprint),
        };
    }

    /// Das eigene Profil geht zum Server.
    pub fn begin_save(&mut self, start: Start) {
        self.saved = None;
        self.saving.start(start);
    }

    #[must_use]
    pub fn is_saving(&self) -> bool {
        self.saving.is_loading()
    }

    pub fn finish_save(&mut self, result: Result<(), String>, now: Instant) {
        if let Some(result) = self.saving.finish(result, now) {
            self.saved = Some(result);
        }
    }

    /// Wie das Speichern ausging, einmal.
    pub fn take_saved(&mut self) -> Option<Result<(), String>> {
        self.saved.take()
    }

    /// Je Takt: gibt frei, was seine Mindestladezeit hinter sich hat.
    pub fn release(&mut self, now: Instant) {
        for card in self.cards.values_mut() {
            if let Some(profile) = card.loading.poll(now) {
                card.show(profile);
            }
        }
        if let Some(result) = self.saving.poll(now) {
            self.saved = Some(result);
        }
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

impl Card {
    /// Ein Fehlschlag laesst stehen, was schon da war.
    fn show(&mut self, profile: Option<Profile>) {
        if profile.is_some() {
            self.profile = profile;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo;

    const MIN: Duration = Duration::from_millis(500);

    fn start(now: Instant) -> Start {
        Start { now, min: MIN }
    }

    #[test]
    fn a_first_card_loads_visibly_and_later_ones_quietly() {
        let mut model = ProfilesModel::default();
        let profile = demo::profile("SHA256:demo-jaina").unwrap();
        let who = profile.fingerprint.clone();
        let now = Instant::now();
        assert!(model.open(&who, start(now)));
        assert!(!model.open(&who, start(now)), "schon unterwegs");
        model.received(&who, Some(profile.clone()), now);
        assert!(model.is_loading(&who) && model.is_holding());
        model.release(now + MIN);
        assert_eq!(model.profile(&who), Some(&profile));
        assert!(!model.is_holding());

        assert!(model.open(&who, start(now)));
        assert!(!model.is_loading(&who), "die alte Karte bleibt stehen");
        model.received(&who, None, now);
        assert!(model.is_known(&who));
        let post = profile.posts[0].id;
        assert_eq!(model.showing_post(post), Some(who));
        assert_eq!(model.showing_post(-1), None);
        assert_eq!(model.outdated(|_| false).len(), 1);
        assert!(model.outdated(|_| true).is_empty());
    }

    #[test]
    fn avatars_come_and_go() {
        let image = |id: &str| ChatImage {
            id: id.into(),
            width: 1,
            height: 1,
            size: 1,
        };
        let mut model = ProfilesModel::default();
        model.add_avatars(vec![("a".into(), image("1"))]);
        model.add_avatars(vec![("b".into(), image("2"))]);
        model.set_avatar("a".into(), Some(image("3")));
        model.set_avatar("b".into(), None);
        assert_eq!(model.avatar("a"), Some(&image("3")));
        assert_eq!(model.avatar("b"), None);
        model.clear();
        assert_eq!(model.avatar("a"), None);
    }

    #[test]
    fn saving_reports_its_result_once_after_the_minimum() {
        let mut model = ProfilesModel::default();
        let now = Instant::now();
        model.begin_save(start(now));
        model.finish_save(Err("zu lang".into()), now);
        assert!(model.is_saving() && model.take_saved().is_none());
        model.release(now + MIN);
        assert_eq!(model.take_saved(), Some(Err("zu lang".into())));
        assert_eq!(model.take_saved(), None);
        assert!(!model.is_saving());
    }
}
