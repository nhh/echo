//! Die Hostnummer jedes Schluessels im privaten Netz (echo-390). Gespeichert
//! wird die Nummer statt der Adresse, damit sie einen Wechsel des Netzes
//! uebersteht.

use std::collections::HashSet;

use echo_storage::{StorageError, param};

use super::ServerDatabase;

pub(super) const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS vpn_hosts(
        fingerprint TEXT PRIMARY KEY, host INTEGER NOT NULL UNIQUE)";

/// 0 ist das Netz selbst, 65535 der Rundruf.
const FIRST_HOST: u16 = 1;
const LAST_HOST: u16 = u16::MAX - 1;

impl ServerDatabase {
    pub(super) fn load_vpn_hosts(&mut self) -> Result<(), StorageError> {
        let rows = self
            .db()
            .read(|c| c.query("SELECT fingerprint, host FROM vpn_hosts", &[]))?;
        for row in rows {
            if let Ok(host) = u16::try_from(row.int(1)?) {
                self.vpn_hosts.insert(row.text(0)?.to_owned(), host);
            }
        }
        Ok(())
    }

    /// Die feste Nummer eines Schluessels, beim ersten Mal neu vergeben.
    /// `None`, wenn alle vergeben sind.
    pub(crate) fn vpn_host(&mut self, fingerprint: &str) -> Result<Option<u16>, StorageError> {
        if let Some(host) = self.vpn_hosts.get(fingerprint) {
            return Ok(Some(*host));
        }
        let taken: HashSet<u16> = self.vpn_hosts.values().copied().collect();
        let Some(host) = (FIRST_HOST..=LAST_HOST).find(|host| !taken.contains(host)) else {
            return Ok(None);
        };
        self.db().write(|c| {
            c.execute(
                "INSERT INTO vpn_hosts(fingerprint, host) VALUES(?1, ?2)",
                &[param::text(fingerprint), param::int(host.into())],
            )
        })?;
        self.vpn_hosts.insert(fingerprint.to_owned(), host);
        Ok(Some(host))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use echo_storage::ChannelArchive;

    use super::*;

    #[test]
    fn everyone_keeps_the_same_number_across_restarts() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("server.sqlar");
        let open = || ServerDatabase::open(Arc::new(ChannelArchive::open(&path).unwrap())).unwrap();
        {
            let mut db = open();
            assert_eq!(db.vpn_host("SHA256:a").unwrap(), Some(1));
            assert_eq!(db.vpn_host("SHA256:b").unwrap(), Some(2));
            assert_eq!(db.vpn_host("SHA256:a").unwrap(), Some(1));
        }
        let mut db = open();
        assert_eq!(db.vpn_host("SHA256:c").unwrap(), Some(3));
        assert_eq!(db.vpn_host("SHA256:b").unwrap(), Some(2));
    }
}
