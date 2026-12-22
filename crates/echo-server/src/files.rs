//! Der Dateibereich des Servers (echo-20, echo-384). Die Eintraege stehen in
//! seinem Archiv (Tabelle `files`), die Inhalte dort als sqlar-Eintraege
//! (echo-182); hier liegt nur der Ueberblick im Speicher. Ordner gibt es nur
//! als Eintraege.
//!
//! Alles unter der Sperre von `ServerState`, ausser [`import`]: das bewegt
//! grosse Inhalte und laeuft ausserhalb, ueber eine eigene Verbindung.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use echo_storage::{ArchivedFile, ContentReader, StorageError};

use crate::archives::ArchiveSet;
use crate::ticks;

pub(crate) const MAX_NAME_LENGTH: usize = 120;
pub(crate) const MAX_DEPTH: usize = 8;
const PARTIAL_EXTENSION: &str = "part";
const ID_BYTES: usize = 16;

/// Ein Ordner oder eine Datei. `id` bleibt ueber Umbenennen und Verschieben
/// stabil.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileRecord {
    pub(crate) id: String,
    pub(crate) folder: String,
    pub(crate) name: String,
    pub(crate) is_folder: bool,
    pub(crate) size: u64,
    pub(crate) uploaded_by: String,
    pub(crate) uploaded_by_name: String,
    /// Unix-Millisekunden.
    pub(crate) uploaded_at: i64,
}

impl FileRecord {
    /// Der Pfad des Eintrags im Dateibereich.
    pub(crate) fn full_path(&self) -> String {
        if self.folder.is_empty() {
            self.name.clone()
        } else {
            format!("{}/{}", self.folder, self.name)
        }
    }
}

#[derive(Debug)]
pub(crate) struct FileStore {
    archives: Arc<ArchiveSet>,
    incoming: PathBuf,
    records: HashMap<String, FileRecord>,
}

impl FileStore {
    /// Liest die Eintraege und raeumt auf, was abgebrochene Uploads liegen
    /// liessen: das wird nie mehr fertig.
    pub(crate) fn load(archives: Arc<ArchiveSet>, incoming: PathBuf) -> Result<Self, StorageError> {
        std::fs::create_dir_all(&incoming)?;
        for entry in std::fs::read_dir(&incoming)?.filter_map(Result::ok) {
            if entry
                .path()
                .extension()
                .is_some_and(|e| e == PARTIAL_EXTENSION)
            {
                let _ = std::fs::remove_file(entry.path());
            }
        }

        let records = archives
            .files()
            .files()?
            .into_iter()
            .map(|file| (file.id.clone(), from_archived(file)))
            .collect();
        Ok(Self {
            archives,
            incoming,
            records,
        })
    }

    /// Ein frischer Pfad fuer einen laufenden Upload.
    pub(crate) fn new_temp_path(&self) -> PathBuf {
        self.incoming
            .join(format!("upload-{}.{PARTIAL_EXTENSION}", new_id()))
    }

    // --- Lesen ----------------------------------------------------------------

    /// Ordner zuerst, dann nach Namen ohne Gross- und Kleinschreibung.
    pub(crate) fn list(&self, folder: &str) -> Vec<&FileRecord> {
        let mut list: Vec<_> = self
            .records
            .values()
            .filter(|r| r.folder == folder)
            .collect();
        list.sort_by_key(|r| (!r.is_folder, r.name.to_lowercase()));
        list
    }

    pub(crate) fn find(&self, id: &str) -> Option<&FileRecord> {
        self.records.get(id)
    }

    /// Belegt auf dem ganzen Server; begrenzt wird nur serverweit.
    pub(crate) fn used_bytes(&self) -> u64 {
        self.records
            .values()
            .filter(|r| !r.is_folder)
            .map(|r| r.size)
            .sum()
    }

    pub(crate) fn has_room_for(&self, size: u64, limit: u64) -> bool {
        self.used_bytes().saturating_add(size) <= limit
    }

    pub(crate) fn exists(&self, folder: &str, name: &str) -> bool {
        self.records
            .values()
            .any(|r| r.folder == folder && r.name.to_lowercase() == name.to_lowercase())
    }

    /// Ein Ordner muss es geben, bevor etwas hineingelegt wird; die Wurzel
    /// gibt es immer.
    pub(crate) fn folder_exists(&self, folder: &str) -> bool {
        if folder.is_empty() {
            return true;
        }
        let (parent, name) = folder.rsplit_once('/').unwrap_or(("", folder));
        self.records.values().any(|r| {
            r.is_folder && r.folder == parent && r.name.to_lowercase() == name.to_lowercase()
        })
    }

    pub(crate) fn has_content(&self, record: &FileRecord) -> bool {
        !record.is_folder
            && self
                .archives
                .files()
                .file_length(&record.id)
                .is_ok_and(|length| length.is_some())
    }

    /// Ein Lesestrom auf den Inhalt, an jede Stelle setzbar; `None`, wenn er fehlt.
    pub(crate) fn open_content(
        &self,
        record: &FileRecord,
    ) -> Result<Option<ContentReader>, StorageError> {
        if record.is_folder {
            return Ok(None);
        }
        self.archives.files().open_file(&record.id)
    }

    // --- Schreiben ------------------------------------------------------------

    pub(crate) fn create_folder(
        &mut self,
        folder: &str,
        name: &str,
        by: &str,
        by_name: &str,
    ) -> Result<(), StorageError> {
        self.save(FileRecord {
            id: new_id(),
            folder: folder.to_owned(),
            name: name.to_owned(),
            is_folder: true,
            size: 0,
            uploaded_by: by.to_owned(),
            uploaded_by_name: by_name.to_owned(),
            uploaded_at: ticks::unix_millis_now(),
        })
    }

    /// Der Eintrag zu einem importierten Inhalt; erst jetzt ist die Datei zu sehen.
    pub(crate) fn add(&mut self, record: FileRecord) -> Result<(), StorageError> {
        self.save(record)
    }

    /// Wirft einen Inhalt weg, dessen Eintrag nicht zustande kam oder ging.
    pub(crate) fn drop_content(&self, id: &str) {
        let _ = self.archives.files().delete_file_content(id);
    }

    /// Verschiebt und benennt zugleich um (echo-130); ein Ordner nimmt seinen
    /// Inhalt mit.
    pub(crate) fn move_to(
        &mut self,
        record: &FileRecord,
        folder: &str,
        name: &str,
    ) -> Result<(), StorageError> {
        let renamed = FileRecord {
            folder: folder.to_owned(),
            name: name.to_owned(),
            ..record.clone()
        };
        if record.is_folder {
            let old = record.full_path();
            let new = renamed.full_path();
            for child in self.children_of(record) {
                let folder = format!("{new}{}", &child.folder[old.len()..]);
                self.save(FileRecord { folder, ..child })?;
            }
        }
        self.save(renamed)
    }

    /// Loescht den Eintrag samt Inhalt; Ordner mit allem, was darin liegt.
    pub(crate) fn delete(&mut self, record: &FileRecord) -> Result<(), StorageError> {
        if record.is_folder {
            for child in self.children_of(record) {
                self.delete(&child)?;
            }
        }
        self.records.remove(&record.id);
        self.archives.files().remove_file(&record.id)?;
        if !record.is_folder {
            self.drop_content(&record.id);
        }
        Ok(())
    }

    /// Wie tief der tiefste Ordner unter `record` laege, wenn `record` nach
    /// `folder` kaeme; gezaehlt in Pfadteilen wie [`is_valid_folder`].
    pub(crate) fn depth_after_move(&self, record: &FileRecord, folder: &str) -> usize {
        let below = if record.is_folder {
            let own = parts(&record.full_path());
            self.children_of(record)
                .iter()
                .filter(|r| r.is_folder)
                .map(|r| parts(&r.full_path()) - own)
                .max()
                .unwrap_or(0)
        } else {
            0
        };
        parts(folder) + usize::from(record.is_folder) + below
    }

    fn children_of(&self, folder: &FileRecord) -> Vec<FileRecord> {
        let path = folder.full_path();
        let prefix = format!("{path}/");
        self.records
            .values()
            .filter(|r| r.folder == path || r.folder.starts_with(&prefix))
            .cloned()
            .collect()
    }

    fn save(&mut self, record: FileRecord) -> Result<(), StorageError> {
        self.archives.files().save_file(&ArchivedFile {
            id: record.id.clone(),
            folder: record.folder.clone(),
            name: record.name.clone(),
            is_folder: record.is_folder,
            size: record.size,
            uploaded_by: record.uploaded_by.clone(),
            uploaded_by_name: record.uploaded_by_name.clone(),
            uploaded_at: record.uploaded_at,
            content_channel: 0,
        })?;
        self.records.insert(record.id.clone(), record);
        Ok(())
    }
}

/// Legt den Inhalt eines fertigen Uploads ins Archiv. Ausserhalb der Sperre:
/// bei grossen Dateien dauert das. Die Temp-Datei ist danach weg.
pub(crate) fn import(archives: &ArchiveSet, id: &str, temp: &Path) -> Result<u64, StorageError> {
    let size = std::fs::metadata(temp)?.len();
    archives.files().move_file_content(
        id,
        temp,
        size,
        |_| {},
        &std::sync::atomic::AtomicBool::new(false),
    )?;
    Ok(size)
}

fn from_archived(file: ArchivedFile) -> FileRecord {
    FileRecord {
        id: file.id,
        folder: file.folder,
        name: file.name,
        is_folder: file.is_folder,
        size: file.size,
        uploaded_by: file.uploaded_by,
        uploaded_by_name: file.uploaded_by_name,
        uploaded_at: file.uploaded_at,
    }
}

/// 32 Hexziffern, wie die Guids des C#-Vorgaengers.
pub(crate) fn new_id() -> String {
    let mut bytes = [0u8; ID_BYTES];
    // Ohne Zufall des Systems laeuft nichts; dann eben ein Zeitstempel.
    if getrandom::fill(&mut bytes).is_err() {
        bytes[..8].copy_from_slice(&ticks::now().to_le_bytes());
    }
    bytes
        .iter()
        .fold(String::with_capacity(2 * ID_BYTES), |mut hex, b| {
            let _ = write!(hex, "{b:02x}");
            hex
        })
}

/// Namen ohne Pfadtrenner, Steuerzeichen und die Sonderformen "." und ".."
/// — sonst koennte ein Eintrag aus dem Bereich herauszeigen.
pub(crate) fn is_valid_name(name: &str) -> bool {
    (1..=MAX_NAME_LENGTH).contains(&name.chars().count())
        && name.trim() == name
        && !matches!(name, "." | "..")
        && !name.chars().any(|c| {
            matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control()
        })
}

/// Leer (Wurzel) oder gueltige Namen, getrennt durch `/`, hoechstens
/// [`MAX_DEPTH`] tief.
pub(crate) fn is_valid_folder(folder: &str) -> bool {
    folder.is_empty() || {
        let parts: Vec<_> = folder.split('/').collect();
        parts.len() <= MAX_DEPTH && parts.iter().all(|p| is_valid_name(p))
    }
}

fn parts(path: &str) -> usize {
    if path.is_empty() {
        0
    } else {
        path.split('/').count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::ServerPaths;

    fn store() -> (tempfile::TempDir, FileStore) {
        let dir = tempfile::TempDir::new().unwrap();
        let paths = ServerPaths::new(Some(dir.path().to_owned())).unwrap();
        let server = Arc::new(echo_storage::ChannelArchive::open(&paths.server_archive()).unwrap());
        let archives = Arc::new(ArchiveSet::new(paths.clone(), server).unwrap());
        std::fs::create_dir_all(paths.incoming()).unwrap();
        std::fs::write(paths.incoming().join("alt.part"), b"rest").unwrap();
        let store = FileStore::load(archives, paths.incoming()).unwrap();
        assert!(!paths.incoming().join("alt.part").exists());
        (dir, store)
    }

    fn file(store: &mut FileStore, folder: &str, name: &str, content: &[u8]) -> FileRecord {
        let id = new_id();
        let temp = store.new_temp_path();
        std::fs::write(&temp, content).unwrap();
        let size = import(&store.archives, &id, &temp).unwrap();
        let record = FileRecord {
            id,
            folder: folder.into(),
            name: name.into(),
            is_folder: false,
            size,
            uploaded_by: "SHA256:a".into(),
            uploaded_by_name: "Alice".into(),
            uploaded_at: 0,
        };
        store.add(record.clone()).unwrap();
        record
    }

    #[test]
    fn names_and_folders_stay_inside_the_area() {
        for bad in ["", ".", "..", " x", "a/b", "a:b", "a\u{7}"] {
            assert!(!is_valid_name(bad), "{bad:?}");
        }
        assert!(is_valid_name("Bericht 2026.pdf"));
        assert!(is_valid_folder(""));
        assert!(is_valid_folder("a/b/c"));
        assert!(!is_valid_folder("a//b"));
        assert!(!is_valid_folder(&["x"; 9].join("/")));
        assert_eq!(new_id().len(), 32);
    }

    #[test]
    fn folders_move_with_their_content_and_count_depth() {
        let (_dir, mut store) = store();
        store.create_folder("", "Docs", "a", "Alice").unwrap();
        store.create_folder("Docs", "Alt", "a", "Alice").unwrap();
        let inner = file(&mut store, "Docs/Alt", "x.txt", b"inhalt");
        assert!(store.folder_exists("Docs/Alt"));
        assert!(!store.folder_exists("Fehlt"));
        assert!(store.exists("Docs", "ALT"));

        let docs = store.list("")[0].clone();
        assert!(docs.is_folder);
        assert_eq!(store.depth_after_move(&docs, "a/b"), 4);
        store.move_to(&docs, "", "Papiere").unwrap();
        assert_eq!(store.find(&inner.id).unwrap().folder, "Papiere/Alt");
        assert_eq!(store.used_bytes(), 6);
        assert!(store.has_room_for(10, 16));
        assert!(!store.has_room_for(11, 16));

        let mut content = String::new();
        std::io::Read::read_to_string(
            &mut store.open_content(&inner).unwrap().unwrap(),
            &mut content,
        )
        .unwrap();
        assert_eq!(content, "inhalt");

        let papers = store.find(&docs.id).unwrap().clone();
        store.delete(&papers).unwrap();
        assert!(store.find(&inner.id).is_none());
        assert!(!store.has_content(&inner));
    }
}
