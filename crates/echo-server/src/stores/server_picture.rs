//! Das Bild des Servers (echo-379). Nicht in `settings`: die gehoeren dem
//! Betreiber und werden beim Start aus der Befehlszeile neu geschrieben.

use echo_storage::{StorageError, param};

use super::ServerDatabase;

pub(super) const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS server_picture(
    id INTEGER PRIMARY KEY CHECK(id = 1),
    image TEXT NOT NULL)";

impl ServerDatabase {
    /// Kennung des Bilds im Server-Archiv; leer ohne Bild.
    #[must_use]
    pub(crate) fn server_picture(&self) -> &str {
        &self.server_picture
    }

    pub(crate) fn save_server_picture(&mut self, image: String) -> Result<(), StorageError> {
        self.db().write(|c| {
            c.execute(
                "INSERT OR REPLACE INTO server_picture(id, image) VALUES(1, ?1)",
                &[param::text(&image)],
            )
        })?;
        self.server_picture = image;
        Ok(())
    }

    pub(super) fn load_server_picture(&mut self) -> Result<(), StorageError> {
        let rows = self
            .db()
            .read(|c| c.query("SELECT image FROM server_picture", &[]))?;
        if let Some(row) = rows.first() {
            row.text(0)?.clone_into(&mut self.server_picture);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use echo_storage::ChannelArchive;

    use super::*;

    #[test]
    fn the_picture_survives_a_reopen_until_it_is_removed() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("server.sqlar");
        let open = || ServerDatabase::open(Arc::new(ChannelArchive::open(&path).unwrap())).unwrap();
        for image in ["", "abc", "def", ""] {
            {
                let mut db = open();
                db.save_server_picture(image.into()).unwrap();
            }
            assert_eq!(open().server_picture(), image);
        }
    }
}
