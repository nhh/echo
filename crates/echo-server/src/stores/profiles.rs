//! Die Profile der Mitglieder (echo-372): Bild, Farbe, Text und seit wann
//! jemand dabei ist. Eine eigene Tabelle neben `members`, damit das
//! Speichern von Name und Rolle nichts davon anfasst.

use std::collections::HashMap;

use echo_storage::{Connection, StorageError, param};

use super::ServerDatabase;

pub(super) const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS profiles(
    fingerprint TEXT PRIMARY KEY,
    avatar TEXT NOT NULL,
    color INTEGER,
    bio TEXT NOT NULL,
    joined_at INTEGER NOT NULL)";

/// Das Profil eines Schluessels auf diesem Server.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Profile {
    /// Kennung des Bilds im Server-Archiv; leer ohne Bild.
    pub(crate) avatar: String,
    pub(crate) color: Option<[u8; 3]>,
    pub(crate) bio: String,
    /// Unix-Millisekunden; 0, wenn es niemand mehr weiss.
    pub(crate) joined_at: i64,
}

impl ServerDatabase {
    /// Das Profil, leer fuer Unbekannte.
    #[must_use]
    pub(crate) fn profile(&self, fingerprint: &str) -> Profile {
        self.profiles.get(fingerprint).cloned().unwrap_or_default()
    }

    /// Wer ein Bild hat, mit dessen Kennung.
    pub(crate) fn avatars(&self) -> impl Iterator<Item = (&str, &str)> {
        self.profiles
            .iter()
            .filter(|(_, p)| !p.avatar.is_empty())
            .map(|(fingerprint, p)| (fingerprint.as_str(), p.avatar.as_str()))
    }

    pub(crate) fn save_profile(
        &mut self,
        fingerprint: &str,
        profile: Profile,
    ) -> Result<(), StorageError> {
        self.db().write(|c| insert(c, fingerprint, &profile))?;
        self.profiles.insert(fingerprint.to_owned(), profile);
        Ok(())
    }

    /// Merkt sich beim ersten Besuch, seit wann jemand dabei ist.
    pub(crate) fn note_joined(&mut self, fingerprint: &str, now: i64) -> Result<(), StorageError> {
        if self.profiles.contains_key(fingerprint) {
            return Ok(());
        }
        let profile = Profile {
            joined_at: now,
            ..Profile::default()
        };
        self.save_profile(fingerprint, profile)
    }

    /// Gibt es Mitglieder aus der Zeit vor den Profilen?
    #[must_use]
    pub(crate) fn lacks_profiles(&self) -> bool {
        self.members
            .keys()
            .any(|fingerprint| !self.profiles.contains_key(fingerprint))
    }

    /// Legt die fehlenden Profile an. `first_seen` nennt das aelteste
    /// Lebenszeichen je Schluessel; ohne eins bleibt der Beitritt unbekannt,
    /// statt ein Datum zu erfinden.
    pub(crate) fn fill_profiles(
        &mut self,
        first_seen: &HashMap<String, i64>,
    ) -> Result<(), StorageError> {
        let missing: Vec<(String, Profile)> = self
            .members
            .keys()
            .filter(|fingerprint| !self.profiles.contains_key(*fingerprint))
            .map(|fingerprint| {
                let profile = Profile {
                    joined_at: first_seen.get(fingerprint).copied().unwrap_or(0),
                    ..Profile::default()
                };
                (fingerprint.clone(), profile)
            })
            .collect();
        self.db().write(|c| {
            missing
                .iter()
                .try_for_each(|(fingerprint, profile)| insert(c, fingerprint, profile))
        })?;
        self.profiles.extend(missing);
        Ok(())
    }

    pub(super) fn load_profiles(&mut self) -> Result<(), StorageError> {
        let rows = self.db().read(|c| {
            c.query(
                "SELECT fingerprint, avatar, bio, joined_at, coalesce(color, -1) FROM profiles",
                &[],
            )
        })?;
        for row in rows {
            let profile = Profile {
                avatar: row.text(1)?.to_owned(),
                color: unpack(row.int(4)?),
                bio: row.text(2)?.to_owned(),
                joined_at: row.int(3)?,
            };
            self.profiles.insert(row.text(0)?.to_owned(), profile);
        }
        Ok(())
    }
}

fn insert(c: &Connection, fingerprint: &str, profile: &Profile) -> Result<(), StorageError> {
    c.execute(
        // -1 steht nur auf dem Weg zur Datenbank fuer "keine Farbe".
        "INSERT OR REPLACE INTO profiles(fingerprint, avatar, color, bio, joined_at)
         VALUES(?1, ?2, nullif(?3, -1), ?4, ?5)",
        &[
            param::text(fingerprint),
            param::text(&profile.avatar),
            param::int(profile.color.map_or(-1, pack)),
            param::text(&profile.bio),
            param::int(profile.joined_at),
        ],
    )
}

fn pack([r, g, b]: [u8; 3]) -> i64 {
    i64::from(u32::from_be_bytes([0, r, g, b]))
}

fn unpack(value: i64) -> Option<[u8; 3]> {
    let [high, r, g, b] = u32::try_from(value).ok()?.to_be_bytes();
    (high == 0).then_some([r, g, b])
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use echo_protocol::Role;
    use echo_storage::ChannelArchive;

    use super::super::Member;
    use super::*;

    fn open(path: &std::path::Path) -> ServerDatabase {
        ServerDatabase::open(Arc::new(ChannelArchive::open(path).unwrap())).unwrap()
    }

    fn member(fingerprint: &str) -> Member {
        Member {
            fingerprint: fingerprint.into(),
            role: Role::Member,
            last_name: "Alice".into(),
            last_seen: 1,
        }
    }

    #[test]
    fn profiles_survive_a_reopen_and_a_new_name() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("server.sqlar");
        let full = Profile {
            avatar: "abc".into(),
            color: Some([0, 122, 128]),
            bio: "Hallo\nWelt".into(),
            joined_at: 42,
        };
        {
            let mut db = open(&path);
            db.save_profile("SHA256:a", full.clone()).unwrap();
            db.save_member(member("SHA256:a")).unwrap();
            db.note_joined("SHA256:b", 7).unwrap();
            db.note_joined("SHA256:b", 9).unwrap();
        }
        let db = open(&path);
        assert_eq!(db.profile("SHA256:a"), full);
        assert_eq!(db.profile("SHA256:b").joined_at, 7);
        assert_eq!(db.profile("SHA256:b").color, None);
        assert_eq!(db.profile("SHA256:fremd"), Profile::default());
        assert_eq!(db.avatars().collect::<Vec<_>>(), [("SHA256:a", "abc")]);
    }

    #[test]
    fn older_members_get_their_first_sign_of_life() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut db = open(&dir.path().join("server.sqlar"));
        db.save_member(member("SHA256:a")).unwrap();
        db.save_member(member("SHA256:b")).unwrap();
        assert!(db.lacks_profiles());
        db.fill_profiles(&HashMap::from([("SHA256:a".to_owned(), 5)]))
            .unwrap();
        assert!(!db.lacks_profiles());
        assert_eq!(db.profile("SHA256:a").joined_at, 5);
        assert_eq!(db.profile("SHA256:b").joined_at, 0);
    }

    #[test]
    fn colors_pack_and_unpack() {
        assert_eq!(unpack(pack([1, 2, 255])), Some([1, 2, 255]));
        assert_eq!(unpack(-1), None);
        assert_eq!(unpack(0x0100_0000), None);
    }
}
