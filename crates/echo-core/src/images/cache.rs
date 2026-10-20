//! Die Chatbilder auf der eigenen Platte (echo-166), eine Datei je
//! Kennung. Der Verlauf ueberlebt den Neustart, also auch seine Bilder —
//! und der Server raeumt alte Bilder weg, die Kopie hier bleibt.
//!
//! Ein Cache, kein Archiv: [`ChatImageCache::trim`] loescht die am
//! laengsten nicht gebrauchten Bilder, wenn es zu viele werden. Fehlt eins,
//! holt der Lader es erneut, solange der Server es noch hat.

use std::fs::{self, FileTimes};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Halbe Downloads; die Datenverbindung benennt erst am Ende um.
pub(crate) const PARTIAL_EXTENSION: &str = "part";

#[derive(Debug, thiserror::Error)]
pub enum CacheError {
    #[error("Ungültige Bildkennung.")]
    InvalidId,
    #[error("{0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone)]
pub struct ChatImageCache {
    dir: PathBuf,
}

impl ChatImageCache {
    #[must_use]
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// Die Kennung kommt vom Server; nur Hexziffern, damit sie nicht aus dem
    /// Ordner herauszeigt.
    #[must_use]
    pub fn is_valid_id(id: &str) -> bool {
        !id.is_empty() && id.bytes().all(|b| b.is_ascii_hexdigit())
    }

    /// Wo das Bild liegt oder liegen wird.
    pub fn path_of(&self, id: &str) -> Result<PathBuf, CacheError> {
        if Self::is_valid_id(id) {
            Ok(self.dir.join(id))
        } else {
            Err(CacheError::InvalidId)
        }
    }

    #[must_use]
    pub fn has(&self, id: &str) -> bool {
        self.path_of(id).is_ok_and(|path| path.is_file())
    }

    /// Legt eine Kopie eines eigenen Bildes unter seiner Kennung ab.
    pub fn adopt(&self, id: &str, source: &Path) -> Result<(), CacheError> {
        let target = self.path_of(id)?;
        fs::create_dir_all(&self.dir)?;
        fs::copy(source, target)?;
        Ok(())
    }

    /// Wird ein Bild benutzt, rueckt es beim Aufraeumen nach hinten.
    pub fn touch(&self, id: &str) {
        if let Ok(path) = self.path_of(id) {
            // Nur fuers Aufraeumen; ein Fehler hier stoert niemanden.
            let _ = set_accessed(&path, SystemTime::now());
        }
    }

    /// Loescht die am laengsten unbenutzten Bilder, bis alle zusammen
    /// hoechstens `limit` Byte belegen, und halbe Downloads von frueher.
    pub fn trim(&self, limit: u64) {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return;
        };
        let mut images = Vec::new();
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            if path.extension().is_some_and(|e| e == PARTIAL_EXTENSION) {
                // Liest gerade jemand: dann beim naechsten Mal.
                let _ = fs::remove_file(&path);
                continue;
            }
            images.push((last_use(&meta), meta.len(), path));
        }
        images.sort_by_key(|(used, _, _)| *used);
        let mut used: u64 = images.iter().map(|(_, size, _)| size).sum();
        for (_, size, path) in images {
            if used <= limit {
                return;
            }
            if fs::remove_file(&path).is_ok() {
                used -= size;
            }
        }
    }
}

/// Zuletzt gelesen oder geschrieben, was spaeter war.
fn last_use(meta: &fs::Metadata) -> SystemTime {
    let written = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
    let read = meta.accessed().unwrap_or(SystemTime::UNIX_EPOCH);
    written.max(read)
}

fn set_accessed(path: &Path, at: SystemTime) -> std::io::Result<()> {
    fs::File::options()
        .write(true)
        .open(path)?
        .set_times(FileTimes::new().set_accessed(at))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn age(path: &Path, hours: u64) {
        let at = SystemTime::now() - Duration::from_secs(hours * 3600);
        fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_times(FileTimes::new().set_accessed(at).set_modified(at))
            .unwrap();
    }

    #[test]
    fn the_cache_keeps_the_recently_used_images() {
        let dir = tempfile::TempDir::new().unwrap();
        let cache = ChatImageCache::new(dir.path().join("bilder"));
        cache.trim(0);
        let source = dir.path().join("quelle.gif");
        fs::write(&source, [b'G'; 1000]).unwrap();
        for (hours, id) in [(10, "aa"), (9, "bb"), (8, "cc")] {
            cache.adopt(id, &source).unwrap();
            age(&cache.path_of(id).unwrap(), hours);
        }
        // Das aelteste wurde eben noch angesehen und bleibt.
        cache.touch("aa");
        let partial = dir.path().join("bilder").join("dd.part");
        fs::write(&partial, "halb").unwrap();
        fs::create_dir(dir.path().join("bilder").join("ordner")).unwrap();

        cache.trim(2000);
        assert!(cache.has("aa"));
        assert!(!cache.has("bb"));
        assert!(cache.has("cc"));
        assert!(!partial.exists());
    }

    #[test]
    fn the_cache_refuses_ids_that_leave_its_folder() {
        let cache = ChatImageCache::new(PathBuf::from("bilder"));
        assert!(matches!(cache.path_of("..\\x"), Err(CacheError::InvalidId)));
        assert!(matches!(cache.path_of(""), Err(CacheError::InvalidId)));
        assert!(!cache.has("../x"));
        assert!(cache.adopt("../x", Path::new("egal")).is_err());
        cache.touch("../x");
    }
}
