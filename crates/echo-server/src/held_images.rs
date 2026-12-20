//! Hochgeladene Chatbilder, die noch auf ihre Nachricht warten (echo-345).
//! Ein Client laedt die Bilder einer Nachricht nacheinander hoch; erst sein
//! `SendChat` mit den Kennungen macht daraus eine Nachricht. Bis dahin liegen
//! die Bilder schon im Archiv ihres Ziels, aber noch in keiner Nachricht.
//! Die Registry lebt unter der Sperre von `ServerState`.

use std::collections::HashMap;

use echo_protocol::ChatScope;

/// Ein Bild im Archiv seines Ziels, noch ohne Nachricht. `channel` ist der
/// Kanal beim Hochladen: dort liegt das Bild, dort erscheint die Nachricht.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HeldImage {
    pub(crate) id: String,
    pub(crate) scope: ChatScope,
    pub(crate) channel: u64,
    pub(crate) target: u16,
}

/// Die wartenden Bilder je Absender.
#[derive(Debug, Default)]
pub(crate) struct HeldImages {
    by_client: HashMap<u16, Vec<HeldImage>>,
}

impl HeldImages {
    /// Wie viele Bilder dieses Absenders noch warten.
    #[must_use]
    pub(crate) fn count(&self, client: u16) -> usize {
        self.by_client.get(&client).map_or(0, Vec::len)
    }

    pub(crate) fn hold(&mut self, client: u16, image: HeldImage) {
        self.by_client.entry(client).or_default().push(image);
    }

    /// Nimmt die genannten Bilder fuer eine Nachricht an `scope`/`target`
    /// heraus, in der Reihenfolge von `ids` und hoechstens `limit` viele.
    /// Alle liegen im selben Kanal wie das erste: eine Nachricht hat ein
    /// Archiv. Fremde, unbekannte oder doppelte Kennungen fallen heraus.
    pub(crate) fn take(
        &mut self,
        client: u16,
        scope: ChatScope,
        target: u16,
        ids: &[String],
        limit: usize,
    ) -> Vec<HeldImage> {
        let Some(held) = self.by_client.get_mut(&client) else {
            return Vec::new();
        };
        let mut taken: Vec<HeldImage> = Vec::new();
        for id in ids {
            if taken.len() >= limit {
                break;
            }
            let channel = taken.first().map(|first| first.channel);
            let found = held.iter().position(|h| {
                h.id == *id
                    && h.scope == scope
                    && (scope != ChatScope::Private || h.target == target)
                    && channel.is_none_or(|c| h.channel == c)
            });
            if let Some(index) = found {
                taken.push(held.remove(index));
            }
        }
        if held.is_empty() {
            self.by_client.remove(&client);
        }
        taken
    }

    /// Der Absender ist weg: seine wartenden Bilder bekommen keine Nachricht.
    pub(crate) fn forget(&mut self, client: u16) {
        self.by_client.remove(&client);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(id: &str, scope: ChatScope, channel: u64, target: u16) -> HeldImage {
        HeldImage {
            id: id.into(),
            scope,
            channel,
            target,
        }
    }

    fn ids(images: &[HeldImage]) -> Vec<&str> {
        images.iter().map(|i| i.id.as_str()).collect()
    }

    #[test]
    fn take_follows_the_requested_order_and_only_own_images() {
        let mut held = HeldImages::default();
        for id in ["a", "b", "c"] {
            held.hold(1, image(id, ChatScope::Channel, 5, 0));
        }
        held.hold(2, image("fremd", ChatScope::Channel, 5, 0));
        assert_eq!(held.count(1), 3);

        let wanted = ["c", "fremd", "a", "a", "fehlt"].map(String::from);
        let taken = held.take(1, ChatScope::Channel, 0, &wanted, 50);
        assert_eq!(ids(&taken), ["c", "a"]);
        assert_eq!(held.count(1), 1);
        assert_eq!(held.count(2), 1, "fremde Bilder bleiben, wo sie sind");
    }

    #[test]
    fn take_keeps_one_archive_and_respects_scope_target_and_limit() {
        let mut held = HeldImages::default();
        held.hold(1, image("k5", ChatScope::Channel, 5, 0));
        held.hold(1, image("k6", ChatScope::Channel, 6, 0));
        held.hold(1, image("p9", ChatScope::Private, 5, 9));
        held.hold(1, image("p8", ChatScope::Private, 5, 8));

        let all = ["k5", "k6", "p9", "p8"].map(String::from);
        // Kanalwechsel mitten im Hochladen: nur der Kanal des ersten Bildes.
        assert_eq!(ids(&held.take(1, ChatScope::Channel, 0, &all, 50)), ["k5"]);
        assert_eq!(ids(&held.take(1, ChatScope::Private, 8, &all, 50)), ["p8"]);
        assert_eq!(
            ids(&held.take(1, ChatScope::Private, 9, &all, 0)),
            [] as [&str; 0]
        );
        assert_eq!(held.count(1), 2);

        held.forget(1);
        assert_eq!(held.count(1), 0);
        assert!(held.take(1, ChatScope::Channel, 0, &all, 50).is_empty());
    }
}
