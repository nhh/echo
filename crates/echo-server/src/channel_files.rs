//! Bis v0.11 hatte jeder Kanal seine eigenen Dateien; jetzt gibt es einen
//! Bereich fuer den ganzen Server (echo-384). Beim Start zieht hier um, was
//! noch in den Archiven der Kanaele steht. Danach findet sich dort nichts
//! mehr, und der Umzug kostet nur noch einen Blick je Kanal.

use std::collections::HashMap;

use echo_storage::{ArchivedFile, StorageError};

use crate::archives::ArchiveSet;

/// Holt die Dateien der Kanaele in den gemeinsamen Bereich. Bricht der
/// Umzug ab, macht der naechste Start da weiter: ein Kanal wird erst
/// geleert, wenn alles von ihm drueben ist.
pub(crate) fn adopt(
    archives: &ArchiveSet,
    channels: impl IntoIterator<Item = u64>,
) -> Result<(), StorageError> {
    let mut shared = None;
    for channel in channels {
        let Some(source) = archives.existing_channel(channel)? else {
            continue;
        };
        let entries = source.files()?;
        if entries.is_empty() {
            continue;
        }
        let shared = match &mut shared {
            Some(shared) => shared,
            none => none.insert(archives.files().files()?),
        };
        let roots = root_names(&entries, shared);
        for entry in &entries {
            if shared.iter().any(|known| known.id == entry.id) {
                continue;
            }
            copy_content(archives, entry)?;
            let moved = relocated(entry, &roots);
            archives.files().save_file(&moved)?;
            shared.push(moved);
        }
        for entry in &entries {
            drop_content(archives, entry)?;
            source.remove_file(&entry.id)?;
        }
    }
    Ok(())
}

/// Wie die Eintraege an der Wurzel eines Kanals im gemeinsamen Bereich
/// heissen, nach ihrer Kennung: ist der Name dort vergeben, mit einer Zahl.
fn root_names(entries: &[ArchivedFile], shared: &[ArchivedFile]) -> HashMap<String, RootName> {
    let mut taken: Vec<String> = shared
        .iter()
        .filter(|f| f.folder.is_empty())
        .map(|f| f.name.to_lowercase())
        .collect();
    let mut names = HashMap::new();
    for entry in entries.iter().filter(|e| e.folder.is_empty()) {
        // Nach einem abgebrochenen Umzug steht der Name schon fest.
        let known = shared.iter().find(|f| f.id == entry.id);
        let new = known.map_or_else(|| free_name(entry, &taken), |f| f.name.clone());
        taken.push(new.to_lowercase());
        names.insert(
            entry.id.clone(),
            RootName {
                old: entry.name.clone(),
                new,
                is_folder: entry.is_folder,
            },
        );
    }
    names
}

struct RootName {
    old: String,
    new: String,
    is_folder: bool,
}

/// "a.txt", sonst "a (2).txt", "a (3).txt" …
fn free_name(entry: &ArchivedFile, taken: &[String]) -> String {
    let (stem, extension) = match entry.name.rfind('.') {
        Some(dot) if dot > 0 && !entry.is_folder => entry.name.split_at(dot),
        _ => (entry.name.as_str(), ""),
    };
    let mut name = entry.name.clone();
    let mut number = 2;
    while taken.contains(&name.to_lowercase()) {
        name = format!("{stem} ({number}){extension}");
        number += 1;
    }
    name
}

/// Der Eintrag an seinem neuen Platz: an der Wurzel mit freiem Namen,
/// darunter im vielleicht umbenannten Ordner.
fn relocated(entry: &ArchivedFile, roots: &HashMap<String, RootName>) -> ArchivedFile {
    let mut moved = ArchivedFile {
        content_channel: 0,
        ..entry.clone()
    };
    if let Some(root) = roots.get(&entry.id) {
        moved.name.clone_from(&root.new);
        return moved;
    }
    let (first, rest) = match entry.folder.split_once('/') {
        Some((first, rest)) => (first, Some(rest)),
        None => (entry.folder.as_str(), None),
    };
    let folder = roots.values().find(|r| r.is_folder && r.old == first);
    if let Some(folder) = folder {
        moved.folder = match rest {
            Some(rest) => format!("{}/{rest}", folder.new),
            None => folder.new.clone(),
        };
    }
    moved
}

/// Der Inhalt liegt nach einem alten Verschieben vielleicht noch im Archiv
/// eines anderen Kanals. Fehlt er ganz, zieht nur der Eintrag um.
fn copy_content(archives: &ArchiveSet, entry: &ArchivedFile) -> Result<(), StorageError> {
    if entry.is_folder {
        return Ok(());
    }
    let Some(source) = archives.existing_channel(entry.content_channel)? else {
        return Ok(());
    };
    let Some(mut content) = source.open_file(&entry.id)? else {
        return Ok(());
    };
    let length = content.len();
    archives
        .files()
        .put_file_content(&entry.id, &mut content, length)
}

fn drop_content(archives: &ArchiveSet, entry: &ArchivedFile) -> Result<(), StorageError> {
    if !entry.is_folder
        && let Some(source) = archives.existing_channel(entry.content_channel)?
    {
        source.delete_file_content(&entry.id)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Read as _;
    use std::sync::Arc;

    use echo_storage::ChannelArchive;

    use super::*;
    use crate::paths::ServerPaths;

    fn archives() -> (tempfile::TempDir, ArchiveSet) {
        let dir = tempfile::TempDir::new().unwrap();
        let paths = ServerPaths::new(Some(dir.path().to_owned())).unwrap();
        let server = Arc::new(ChannelArchive::open(&paths.server_archive()).unwrap());
        (dir, ArchiveSet::new(paths, server).unwrap())
    }

    fn entry(id: &str, folder: &str, name: &str, is_folder: bool, content: u64) -> ArchivedFile {
        ArchivedFile {
            id: id.into(),
            folder: folder.into(),
            name: name.into(),
            is_folder,
            size: if is_folder { 0 } else { id.len() as u64 },
            uploaded_by: "SHA256:a".into(),
            uploaded_by_name: "Alice".into(),
            uploaded_at: 7,
            content_channel: content,
        }
    }

    /// Legt einen Eintrag in einen Kanal; der Inhalt einer Datei ist ihre
    /// Kennung und liegt in `content_channel`.
    fn put(archives: &ArchiveSet, channel: u64, file: &ArchivedFile) {
        if !file.is_folder {
            archives
                .channel(file.content_channel)
                .unwrap()
                .put_file_content(&file.id, &mut file.id.as_bytes(), file.id.len() as u64)
                .unwrap();
        }
        archives.channel(channel).unwrap().save_file(file).unwrap();
    }

    fn paths(archives: &ArchiveSet) -> Vec<(String, String)> {
        let mut paths: Vec<_> = archives
            .files()
            .files()
            .unwrap()
            .into_iter()
            .map(|f| (f.id, format!("{}/{}", f.folder, f.name)))
            .collect();
        paths.sort();
        paths
    }

    fn content(archive: &ChannelArchive, id: &str) -> Option<String> {
        let mut text = String::new();
        archive
            .open_file(id)
            .unwrap()?
            .read_to_string(&mut text)
            .unwrap();
        Some(text)
    }

    fn fill(archives: &ArchiveSet) {
        put(archives, 1, &entry("a1", "", "Docs", true, 0));
        put(archives, 1, &entry("a2", "Docs", "x.txt", false, 1));
        put(archives, 1, &entry("a3", "", "plan.txt", false, 1));
        put(archives, 2, &entry("b1", "", "docs", true, 0));
        put(archives, 2, &entry("b2", "docs", "Alt", true, 0));
        put(archives, 2, &entry("b3", "docs/Alt", "y.txt", false, 2));
        // Der Inhalt liegt noch im Kanal, aus dem die Datei einmal kam.
        put(archives, 2, &entry("b4", "", "Plan.txt", false, 1));
    }

    fn expected() -> Vec<(String, String)> {
        [
            ("a1", "/Docs"),
            ("a2", "Docs/x.txt"),
            ("a3", "/plan.txt"),
            ("b1", "/docs (2)"),
            ("b2", "docs (2)/Alt"),
            ("b3", "docs (2)/Alt/y.txt"),
            ("b4", "/Plan (2).txt"),
        ]
        .map(|(id, path)| (id.to_owned(), path.to_owned()))
        .into()
    }

    #[test]
    fn channel_files_move_into_one_area_without_overwriting_each_other() {
        let (_dir, archives) = archives();
        fill(&archives);
        adopt(&archives, [1, 2, 3]).unwrap();
        assert_eq!(paths(&archives), expected());
        for id in ["a2", "a3", "b3", "b4"] {
            assert_eq!(content(archives.files(), id).as_deref(), Some(id));
        }
        for channel in [1, 2] {
            let old = archives.channel(channel).unwrap();
            assert!(old.files().unwrap().is_empty());
            for id in ["a2", "a3", "b3", "b4"] {
                assert_eq!(content(&old, id), None);
            }
        }
        // Ein weiterer Start aendert nichts.
        adopt(&archives, [1, 2, 3]).unwrap();
        assert_eq!(paths(&archives), expected());
    }

    #[test]
    fn an_interrupted_move_continues_under_the_same_names() {
        let (_dir, archives) = archives();
        fill(&archives);
        adopt(&archives, [1]).unwrap();
        // Von Kanal 2 ist erst der umbenannte Ordner drueben.
        archives
            .files()
            .save_file(&entry("b1", "", "docs (2)", true, 0))
            .unwrap();
        adopt(&archives, [1, 2]).unwrap();
        assert_eq!(paths(&archives), expected());
    }

    #[test]
    fn an_entry_without_content_still_moves() {
        let (_dir, archives) = archives();
        archives
            .channel(1)
            .unwrap()
            .save_file(&entry("a1", "", "weg.txt", false, 99))
            .unwrap();
        adopt(&archives, [1]).unwrap();
        assert_eq!(paths(&archives), [("a1".into(), "/weg.txt".into())]);
    }
}
