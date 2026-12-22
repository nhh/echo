//! Der Stand der Timeline im Client (echo-285): die geladenen Posts,
//! neueste zuerst, und ob es aeltere gibt. Kennt kein Netz; der Client
//! fuettert es mit den Ereignissen der Session.

use std::sync::Arc;

use echo_core::timeline::Post;

/// So viele Kommentare zeigt die Timeline je Post; den Rest der Thread.
pub const SHOWN_COMMENTS: usize = 3;

/// Wonach die Liste filtert (echo-295): bestehende Kanaele nach ID, damit
/// ein Umbenennen die alten Posts nicht verliert; Tags geloeschter Kanaele
/// nach dem Namen, der von ihnen bleibt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PostFilter {
    Id(u64),
    Name(String),
    /// Alles von einer Person (echo-376); ihr Name nur fuer die Anzeige.
    Author {
        key: String,
        name: String,
    },
}

impl PostFilter {
    fn matches(&self, post: &Post) -> bool {
        match self {
            Self::Id(id) => post.channel == *id,
            Self::Name(name) => post.channel_name == *name,
            Self::Author { key, .. } => post.author_key == *key,
        }
    }
}

#[derive(Debug, Default)]
pub struct TimelineModel {
    posts: Vec<Arc<Post>>,
    more: bool,
    /// Eine Seite ist angefragt und noch nicht da.
    loading: bool,
    /// Die erste Seite kam an; vorher zeigt die Ansicht "laedt".
    loaded: bool,
    revision: u64,
}

impl TimelineModel {
    #[must_use]
    pub fn posts(&self) -> &[Arc<Post>] {
        &self.posts
    }

    /// Die Posts, die zu `filter` passen; `None` heisst alle (echo-295).
    pub fn filtered<'a>(
        &'a self,
        filter: Option<&'a PostFilter>,
    ) -> impl Iterator<Item = &'a Arc<Post>> {
        self.posts
            .iter()
            .filter(move |p| filter.is_none_or(|f| f.matches(p)))
    }

    /// Die Namen der Tags, deren Kanal es nicht mehr gibt, sortiert; die
    /// bestehenden Kanaele stehen mit ihrer ID schon im Filter.
    #[must_use]
    pub fn orphan_tags(&self, existing: &[u64]) -> Vec<String> {
        let mut tags: Vec<String> = self
            .posts
            .iter()
            .filter(|p| !p.channel_name.is_empty() && !existing.contains(&p.channel))
            .map(|p| p.channel_name.clone())
            .collect();
        tags.sort_unstable();
        tags.dedup();
        tags
    }

    #[must_use]
    pub fn post(&self, id: i64) -> Option<&Arc<Post>> {
        self.posts.iter().find(|p| p.id == id)
    }

    #[must_use]
    pub fn loaded(&self) -> bool {
        self.loaded
    }

    #[must_use]
    pub fn has_more(&self) -> bool {
        self.more
    }

    /// Steigt mit jeder Aenderung, die die Anzeige betrifft.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Die Seite, die als naechste kommen soll: die neuesten, solange
    /// nichts geladen ist, sonst die vor dem aeltesten. `None`, wenn schon
    /// eine unterwegs ist oder es nichts mehr gibt.
    pub fn want_page(&mut self) -> Option<i64> {
        if self.loading || (self.loaded && !self.more) {
            return None;
        }
        self.loading = true;
        Some(if self.loaded {
            self.posts.last().map_or(0, |p| p.id)
        } else {
            0
        })
    }

    /// Eine Seite kam an; die neuesten ersetzen alles.
    pub fn received(&mut self, before: i64, posts: Vec<Post>, more: bool) {
        if before == 0 {
            self.posts.clear();
        }
        for post in posts {
            self.upsert(post);
        }
        self.more = more;
        self.loading = false;
        self.loaded = true;
        self.revision += 1;
    }

    /// Ein Post ist neu oder geaendert. Neue stehen nach ihrer Nummer;
    /// aeltere als die geladenen bleiben weg, sie kommen mit ihrer Seite.
    pub fn changed(&mut self, post: Post) {
        let older_than_loaded =
            self.more && self.posts.last().is_some_and(|last| post.id < last.id);
        if older_than_loaded {
            return;
        }
        self.upsert(post);
        self.revision += 1;
    }

    pub fn deleted(&mut self, id: i64) {
        self.posts.retain(|p| p.id != id);
        self.revision += 1;
    }

    /// Nach dem Trennen: alles weg, beim naechsten Mal neu laden.
    pub fn clear(&mut self) {
        *self = Self {
            revision: self.revision + 1,
            ..Self::default()
        };
    }

    fn upsert(&mut self, post: Post) {
        let post = Arc::new(post);
        match self.posts.iter().position(|p| p.id <= post.id) {
            Some(at) if self.posts[at].id == post.id => self.posts[at] = post,
            Some(at) => self.posts.insert(at, post),
            None => self.posts.push(post),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use super::*;

    fn post(id: i64, text: &str) -> Post {
        Post {
            id,
            time: SystemTime::UNIX_EPOCH,
            author: "A".into(),
            author_key: String::new(),
            own: false,
            text: text.into(),
            images: Vec::new(),
            videos: Vec::new(),
            reactions: Vec::new(),
            comments: Vec::new(),
            channel: 0,
            channel_name: String::new(),
        }
    }

    #[test]
    fn filters_by_person_whatever_their_name() {
        let mut model = TimelineModel::default();
        let by = |id, key: &str, name: &str| Post {
            author_key: key.into(),
            author: name.into(),
            ..post(id, "t")
        };
        model.received(
            0,
            vec![by(3, "a", "Neu"), by(2, "b", "Alt"), by(1, "a", "Alt")],
            false,
        );
        let filter = PostFilter::Author {
            key: "a".into(),
            name: "Neu".into(),
        };
        let ids: Vec<i64> = model.filtered(Some(&filter)).map(|p| p.id).collect();
        assert_eq!(ids, [3, 1]);
    }

    #[test]
    fn filters_by_channel_tag_and_lists_tags() {
        let mut model = TimelineModel::default();
        let tagged = |id, channel, name: &str| Post {
            channel,
            channel_name: name.into(),
            ..post(id, "t")
        };
        model.received(
            0,
            vec![
                tagged(4, 1, "WoW Classic"),
                tagged(3, 1, "WoW"),
                post(2, "x"),
                tagged(1, 2, "Battlefield"),
            ],
            false,
        );
        let ids = |filter: &PostFilter| -> Vec<i64> {
            model.filtered(Some(filter)).map(|p| p.id).collect()
        };
        assert_eq!(model.filtered(None).count(), 4, "Standard: alle Posts");
        assert_eq!(ids(&PostFilter::Id(1)), [4, 3], "umbenannt bleibt drin");
        assert_eq!(ids(&PostFilter::Name("Battlefield".into())), [1]);
        assert_eq!(model.orphan_tags(&[1]), ["Battlefield"], "Kanal 2 ist weg");
    }

    fn ids(model: &TimelineModel) -> Vec<i64> {
        model.posts().iter().map(|p| p.id).collect()
    }

    #[test]
    fn pages_come_newest_first_and_continue_below() {
        let mut model = TimelineModel::default();
        assert_eq!(model.want_page(), Some(0));
        assert_eq!(model.want_page(), None, "schon unterwegs");
        model.received(0, vec![post(5, "e"), post(4, "d")], true);
        assert!(model.loaded() && model.has_more());
        assert_eq!(model.want_page(), Some(4));
        model.received(4, vec![post(3, "c")], false);
        assert_eq!(ids(&model), [5, 4, 3]);
        assert_eq!(model.want_page(), None, "nichts mehr");
    }

    #[test]
    fn changes_replace_insert_and_delete_in_place() {
        let mut model = TimelineModel::default();
        model.received(0, vec![post(5, "e"), post(3, "c")], true);
        let before = model.revision();
        model.changed(post(6, "neu"));
        model.changed(post(4, "dazwischen"));
        model.changed(post(3, "geändert"));
        model.changed(post(1, "zu alt"));
        assert_eq!(ids(&model), [6, 5, 4, 3]);
        assert_eq!(model.post(3).unwrap().text, "geändert");
        model.deleted(5);
        assert_eq!(ids(&model), [6, 4, 3]);
        assert!(model.revision() > before);
        model.clear();
        assert!(!model.loaded() && model.posts().is_empty());
    }
}
