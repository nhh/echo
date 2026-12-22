//! Was auf der Profilkarte steht (echo-42), ohne Fenster gerechnet: aus dem
//! Serverbaum, der sofort da ist, und dem Profil, das der Server nachliefert.

use std::time::{Duration, SystemTime};

use echo_core::{ClientInfo, Profile, ServerSnapshot};
use rust_i18n::t;
use time::{OffsetDateTime, UtcOffset};

use crate::client::Presence;

const MINUTE: u64 = 60;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;

/// Ein Wert, den die Oberflaeche nur noch zeichnet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardInfo {
    /// Der Fingerabdruck, an dem auch das Bild haengt.
    pub key: String,
    pub name: String,
    pub presence: Presence,
    /// "Online · seit 2 Stunden", "Abwesend · Essen", "Zuletzt online: …".
    pub status: String,
    pub color: Option<[u8; 3]>,
    pub bio: String,
    /// Der Rest kommt noch vom Server.
    pub loading: bool,
}

/// Uhr und Zeitzone, in der die Karte Zeiten nennt.
#[derive(Debug, Clone, Copy)]
pub struct Clock {
    pub now: SystemTime,
    pub offset: UtcOffset,
}

impl CardInfo {
    /// `name` gilt nur, solange weder Baum noch Profil einen kennen.
    #[must_use]
    pub fn new(
        (key, name): (&str, &str),
        snapshot: &ServerSnapshot,
        profile: Option<&Profile>,
        loading: bool,
        clock: Clock,
    ) -> Self {
        let client = online(snapshot, key);
        let name = client
            .map(|c| &c.name)
            .or(profile.map(|p| &p.name))
            .map_or_else(|| name.to_owned(), String::clone);
        Self {
            key: key.to_owned(),
            name,
            presence: match client {
                None => Presence::Offline,
                Some(c) if c.is_away() => Presence::Away,
                Some(_) => Presence::Online,
            },
            status: status(client, profile, clock),
            color: profile.and_then(|p| p.color),
            bio: profile.map_or_else(String::new, |p| p.bio.clone()),
            loading,
        }
    }
}

/// Die Verbindung zu einem Fingerabdruck, wenn es gerade eine gibt.
#[must_use]
pub fn online<'a>(snapshot: &'a ServerSnapshot, key: &str) -> Option<&'a ClientInfo> {
    snapshot
        .clients
        .iter()
        .find(|c| crate::tree::avatar_key(c) == key)
}

fn status(client: Option<&ClientInfo>, profile: Option<&Profile>, clock: Clock) -> String {
    match client {
        Some(c) if c.is_away() => match c.away_message.as_deref() {
            Some(message) if !message.is_empty() => {
                t!("profile.away_message", message = message).into_owned()
            }
            _ => t!("profile.away").into_owned(),
        },
        Some(_) => match profile.and_then(|p| p.online_since) {
            Some(since) => {
                let span = clock.now.duration_since(since).unwrap_or_default();
                t!("profile.online_since", span = span_label(span)).into_owned()
            }
            None => t!("profile.online").into_owned(),
        },
        None => profile.map_or_else(
            || t!("profile.offline").into_owned(),
            |p| t!("profile.last_seen", when = moment(p.last_seen, clock)).into_owned(),
        ),
    }
}

/// "Gestern, 23:10" wie in Timeline und Dateibereich.
#[must_use]
pub fn moment(time: SystemTime, clock: Clock) -> String {
    let ms = time
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
    crate::files::uploaded_label(ms, clock.offset, OffsetDateTime::from(clock.now))
}

/// Eine grobe Dauer in Worten; unter einer Minute gilt eine.
fn span_label(span: Duration) -> String {
    let seconds = span.as_secs();
    match seconds {
        DAY.. => match seconds / DAY {
            1 => t!("profile.day"),
            days => t!("profile.days", count = days),
        },
        HOUR.. => match seconds / HOUR {
            1 => t!("profile.hour"),
            hours => t!("profile.hours", count = hours),
        },
        _ => match seconds / MINUTE {
            0 | 1 => t!("profile.minute"),
            minutes => t!("profile.minutes", count = minutes),
        },
    }
    .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo;

    fn clock() -> Clock {
        Clock {
            now: SystemTime::now(),
            offset: UtcOffset::UTC,
        }
    }

    fn card(name: &str) -> CardInfo {
        crate::locale::german_for_tests();
        let key = format!("SHA256:demo-{}", name.to_lowercase());
        let profile = demo::profile(&key);
        CardInfo::new(
            (&key, name),
            &demo::snapshot(),
            profile.as_ref(),
            false,
            clock(),
        )
    }

    #[test]
    fn the_status_says_how_long_and_why() {
        let jaina = card("Jaina");
        assert_eq!(
            (jaina.presence, jaina.status.as_str()),
            (Presence::Online, "Online · seit 2 Stunden")
        );
        assert!(jaina.color.is_some() && !jaina.bio.is_empty());
        let uther = card("Uther");
        assert_eq!(
            (uther.presence, uther.status.as_str()),
            (Presence::Away, "Abwesend · Essen")
        );
        let gone = card("Kaelthas");
        assert_eq!(gone.presence, Presence::Offline);
        assert!(
            gone.status.starts_with("Zuletzt online: "),
            "{}",
            gone.status
        );
    }

    #[test]
    fn without_a_profile_the_tree_has_to_do() {
        crate::locale::german_for_tests();
        let bare = |key: &str| CardInfo::new((key, "Wer"), &demo::snapshot(), None, true, clock());
        let jaina = bare("SHA256:demo-jaina");
        assert_eq!(
            (jaina.name.as_str(), jaina.status.as_str()),
            ("Jaina", "Online")
        );
        assert!(jaina.loading);
        let unknown = bare("SHA256:fremd");
        assert_eq!(
            (unknown.name.as_str(), unknown.status.as_str()),
            ("Wer", "Offline")
        );
    }

    #[test]
    fn spans_are_rough_and_grammatical() {
        crate::locale::german_for_tests();
        for (seconds, label) in [
            (5, "einer Minute"),
            (3 * MINUTE, "3 Minuten"),
            (HOUR + 5, "einer Stunde"),
            (23 * HOUR, "23 Stunden"),
            (DAY, "einem Tag"),
            (12 * DAY, "12 Tagen"),
        ] {
            assert_eq!(span_label(Duration::from_secs(seconds)), label);
        }
    }
}
