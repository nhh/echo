//! Was der Dateibereich weiss, ohne zu zeichnen (wie die Felder von
//! `FilesPane.cs`): welcher Kanal und Ordner offen ist, was darin liegt,
//! was ausgewaehlt ist, und die Uebertragungen mit ihrem Fortschritt. Der
//! Bereich zeigt immer den eigenen Kanal.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use crate::min_delay::{MinDelay, Start};

use echo_core::{FileListing, TransferProgress};
use echo_protocol::FileEntryDto;
use parking_lot::Mutex;
use rust_i18n::t;

/// Eine Stufe im Pfad ueber der Liste.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crumb {
    pub label: String,
    /// Der Ordner, "" fuer die Wurzel.
    pub path: String,
}

/// Was im offenen Ordner steht und was ausgewaehlt ist.
#[derive(Debug, Default)]
pub struct FilesModel {
    channel: u64,
    folder: String,
    listing: Option<FileListing>,
    /// Die laufende Anfrage; ihr Ergebnis steht erst nach der Mindestzeit
    /// (echo-290).
    pending: MinDelay<Result<FileListing, String>>,
    error: Option<String>,
    /// Eine eigene Aktion (Loeschen, Umbenennen, …) wartet auf die neue
    /// Liste; nur dann zeigt die Ansicht den Spinner ueber der alten.
    acting: bool,
    selected: BTreeSet<String>,
    /// Wo Umschalt+Klick die Spanne beginnt.
    anchor: Option<usize>,
}

impl FilesModel {
    #[must_use]
    pub fn channel(&self) -> u64 {
        self.channel
    }

    #[must_use]
    pub fn folder(&self) -> &str {
        &self.folder
    }

    #[must_use]
    pub fn entries(&self) -> &[FileEntryDto] {
        self.listing.as_ref().map_or(&[], |l| &l.entries)
    }

    /// Belegt und erlaubt auf dem ganzen Server, sobald eine Liste kam.
    #[must_use]
    pub fn quota(&self) -> Option<(u64, u64)> {
        self.listing.as_ref().map(|l| (l.used, l.limit))
    }

    #[must_use]
    pub fn is_loading(&self) -> bool {
        self.pending.is_loading()
    }

    /// Wartet eine Antwort auf das Ende der Mindestzeit? Dann fragt die UI
    /// im Takt mit [`FilesModel::release`] nach.
    #[must_use]
    pub fn is_holding(&self) -> bool {
        self.pending.is_parked()
    }

    /// Laeuft eine eigene Aktion, deren Ergebnis noch nicht in der Liste steht?
    #[must_use]
    pub fn is_acting(&self) -> bool {
        self.acting
    }

    /// Eine eigene Aktion ist unterwegs. Der Server meldet danach die
    /// Aenderung, die neue Liste beendet den Zustand; frueher als nach der
    /// Mindestzeit endet er nicht (echo-290).
    pub fn begin_action(&mut self, start: Start) {
        self.acting = true;
        self.pending.start(start);
    }

    #[must_use]
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Der eigene Kanal; ein anderer als bisher beginnt an der Wurzel.
    /// Liefert die Anfrage, wenn neu geladen werden muss.
    pub fn open(&mut self, channel: u64, start: Start) -> Option<(u64, String)> {
        // Der Aufrufer folgt dem Kanal in jedem Tick. Eine laufende Anfrage
        // neu zu starten verwuerfe ihre geparkte Antwort und finge die
        // Mindestzeit von vorn an: der Spinner stuende, bis zufaellig ein
        // Tick ausbleibt.
        if channel == self.channel && (self.listing.is_some() || self.pending.is_loading()) {
            return None;
        }
        if channel != self.channel {
            self.channel = channel;
            self.folder.clear();
            self.listing = None;
        }
        self.reload(start)
    }

    /// Steigt in `folder` ("" ist die Wurzel).
    pub fn enter(&mut self, folder: &str, start: Start) -> Option<(u64, String)> {
        folder.clone_into(&mut self.folder);
        self.listing = None;
        self.reload(start)
    }

    /// Fragt den offenen Ordner neu an.
    pub fn reload(&mut self, start: Start) -> Option<(u64, String)> {
        if self.channel == 0 {
            return None;
        }
        self.pending.start(start);
        Some((self.channel, self.folder.clone()))
    }

    /// Die Antwort; eine fuer einen anderen Ordner kam zu spaet und zaehlt
    /// nicht.
    pub fn received(&mut self, listing: FileListing, now: Instant) {
        if listing.channel != self.channel || listing.folder != self.folder {
            return;
        }
        if let Some(outcome) = self.pending.finish(Ok(listing), now) {
            self.apply(outcome);
        }
    }

    pub fn failed(&mut self, error: &str, now: Instant) {
        if let Some(outcome) = self.pending.finish(Err(error.to_owned()), now) {
            self.apply(outcome);
        }
    }

    /// Zeigt eine geparkte Antwort, sobald die Mindestzeit um ist; `true`,
    /// wenn sich damit etwas geaendert hat.
    pub fn release(&mut self, now: Instant) -> bool {
        let Some(outcome) = self.pending.poll(now) else {
            return false;
        };
        self.apply(outcome);
        true
    }

    fn apply(&mut self, outcome: Result<FileListing, String>) {
        self.acting = false;
        match outcome {
            Ok(listing) => self.show(listing),
            Err(error) => self.error = Some(error),
        }
    }

    fn show(&mut self, listing: FileListing) {
        let ids: BTreeSet<_> = listing.entries.iter().map(|e| e.id.clone()).collect();
        self.selected.retain(|id| ids.contains(id));
        self.error = None;
        self.listing = Some(listing);
    }

    /// Vergisst alles, etwa beim Trennen.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Ein Klick auf Zeile `index`: allein, mit Strg dazu oder weg, mit
    /// Umschalt die Spanne vom letzten Klick.
    pub fn click(&mut self, index: usize, ctrl: bool, shift: bool) {
        let ids: Vec<String> = self.entries().iter().map(|e| e.id.clone()).collect();
        let Some(id) = ids.get(index) else {
            return;
        };
        if shift && let Some(anchor) = self.anchor {
            let (from, to) = (anchor.min(index), anchor.max(index));
            if !ctrl {
                self.selected.clear();
            }
            self.selected.extend(ids[from..=to].iter().cloned());
            return;
        }
        if ctrl {
            if !self.selected.remove(id) {
                self.selected.insert(id.clone());
            }
        } else {
            self.selected.clear();
            self.selected.insert(id.clone());
        }
        self.anchor = Some(index);
    }

    /// Rechtsklick auf eine nicht ausgewaehlte Zeile waehlt nur sie.
    pub fn select_for_menu(&mut self, index: usize) {
        let id = self.entries().get(index).map(|e| e.id.clone());
        if let Some(id) = id
            && !self.selected.contains(&id)
        {
            self.click(index, false, false);
        }
    }

    #[must_use]
    pub fn is_selected(&self, id: &str) -> bool {
        self.selected.contains(id)
    }

    /// Die ausgewaehlten Eintraege in ihrer Reihenfolge.
    #[must_use]
    pub fn selection(&self) -> Vec<FileEntryDto> {
        self.entries()
            .iter()
            .filter(|e| self.selected.contains(&e.id))
            .cloned()
            .collect()
    }

    /// Der Pfad ueber der Liste; die Wurzel heisst neutral "Dateien", weil
    /// der Kanalname schon im Kanalkopf steht (echo-298).
    #[must_use]
    pub fn breadcrumb(&self) -> Vec<Crumb> {
        let mut crumbs = vec![Crumb {
            label: t!("files.root").into_owned(),
            path: String::new(),
        }];
        let mut path = String::new();
        for part in self.folder.split('/').filter(|p| !p.is_empty()) {
            path = join(&path, part);
            crumbs.push(Crumb {
                label: part.to_owned(),
                path: path.clone(),
            });
        }
        crumbs
    }
}

/// `folder/name`; an der Wurzel nur `name`.
#[must_use]
pub fn join(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_owned()
    } else {
        format!("{folder}/{name}")
    }
}

/// Ein freier Name in `dir`: "a.txt", sonst "a (2).txt", "a (3).txt" …
#[must_use]
pub fn free_name(dir: &Path, name: &str, exists: impl Fn(&Path) -> bool) -> PathBuf {
    let first = dir.join(name);
    if !exists(&first) {
        return first;
    }
    let (stem, ext) = match name.rfind('.') {
        Some(dot) if dot > 0 => (&name[..dot], &name[dot..]),
        _ => (name, ""),
    };
    (2..u32::MAX)
        .map(|n| dir.join(format!("{stem} ({n}){ext}")))
        .find(|p| !exists(p))
        .unwrap_or(first)
}

/// Was ein Ordner aus dem System auf dem Server wird: erst die Ordner
/// (Eltern vor Kindern, als Elternpfad und Name), dann jede Datei mit
/// ihrem Zielordner.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct UploadPlan {
    pub folders: Vec<(String, String)>,
    pub files: Vec<(String, PathBuf)>,
}

/// Plant `root` unter `base` ein, sortiert nach Namen. Liest die Platte;
/// Verknuepfungen werden nicht verfolgt.
pub fn plan_upload(base: &str, root: &Path) -> std::io::Result<UploadPlan> {
    let mut plan = UploadPlan::default();
    let name = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or_else(|| std::io::Error::other(t!("files.unnamed_folder").into_owned()))?;
    walk(base, &name, root, &mut plan)?;
    Ok(plan)
}

fn walk(parent: &str, name: &str, dir: &Path, plan: &mut UploadPlan) -> std::io::Result<()> {
    plan.folders.push((parent.to_owned(), name.to_owned()));
    let here = join(parent, name);
    let mut entries: Vec<_> = std::fs::read_dir(dir)?.collect::<Result<_, _>>()?;
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let kind = entry.file_type()?;
        let child = entry.file_name().to_string_lossy().into_owned();
        if kind.is_dir() {
            walk(&here, &child, &entry.path(), plan)?;
        } else if kind.is_file() {
            plan.files.push((here.clone(), entry.path()));
        }
    }
    Ok(())
}

/// "Heute, 19:04" und so weiter fuer einen Zeitpunkt in Unix-Millisekunden.
#[must_use]
pub fn uploaded_label(unix_ms: i64, offset: time::UtcOffset, now: time::OffsetDateTime) -> String {
    let at = time::OffsetDateTime::from_unix_timestamp_nanos(i128::from(unix_ms) * 1_000_000)
        .unwrap_or(time::OffsetDateTime::UNIX_EPOCH)
        .to_offset(offset);
    let now = now.to_offset(offset);
    crate::texts::file_time(echo_core::text::file_time(
        time::PrimitiveDateTime::new(at.date(), at.time()),
        time::PrimitiveDateTime::new(now.date(), now.time()),
    ))
}

// --- Uebertragungen ------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Up,
    Down,
}

/// Wo eine Uebertragung steht; geschrieben vom Netzwerk, gelesen je Frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransferState {
    /// Wartet auf einen freien Platz.
    Waiting,
    Running,
    Done,
    Failed(String),
}

/// Eine Uebertragung; Klone teilen Fortschritt und Zustand.
#[derive(Clone)]
pub struct Transfer {
    pub id: u64,
    pub direction: Direction,
    pub name: String,
    pub progress: Arc<TransferProgress>,
    state: Arc<Mutex<TransferState>>,
    started: Instant,
}

impl std::fmt::Debug for Transfer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Transfer")
            .field("id", &self.id)
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// Gleich ist, was dieselbe Uebertragung meint.
impl PartialEq for Transfer {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for Transfer {}

impl Transfer {
    #[must_use]
    pub fn state(&self) -> TransferState {
        self.state.lock().clone()
    }

    pub fn set_state(&self, state: TransferState) {
        *self.state.lock() = state;
    }

    /// Bytes je Sekunde seit dem Start.
    #[must_use]
    pub fn rate(&self) -> f64 {
        let seconds = self.started.elapsed().as_secs_f64();
        #[allow(clippy::cast_precision_loss)] // Fuer die Anzeige genau genug.
        let done = self.progress.done() as f64;
        if seconds > 0.0 { done / seconds } else { 0.0 }
    }

    /// Ganze Prozent, 0 solange die Groesse unbekannt ist.
    #[must_use]
    pub fn percent(&self) -> u32 {
        let total = self.progress.total();
        if total == 0 {
            return 0;
        }
        u32::try_from(self.progress.done().min(total) * 100 / total).unwrap_or(100)
    }
}

/// Alle laufenden und wartenden Uebertragungen.
#[derive(Debug, Default)]
pub struct Transfers {
    list: Vec<Transfer>,
    next: u64,
}

/// Was beim Aufraeumen herauskam.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Finished {
    /// Fertige Downloads mit ihrer Kennung.
    pub downloads: Vec<u64>,
    pub uploads: usize,
    /// Fertige Meldungen fuer gescheiterte.
    pub failures: Vec<String>,
}

impl Transfers {
    pub fn add(&mut self, direction: Direction, name: &str) -> Transfer {
        self.next += 1;
        let transfer = Transfer {
            id: self.next,
            direction,
            name: name.to_owned(),
            progress: Arc::new(TransferProgress::new()),
            state: Arc::new(Mutex::new(TransferState::Waiting)),
            started: Instant::now(),
        };
        self.list.push(transfer.clone());
        transfer
    }

    /// Die erste offene; die Leiste zeigt nur sie.
    #[must_use]
    pub fn shown(&self) -> Option<&Transfer> {
        self.list.first()
    }

    /// Wie viele hinter der gezeigten warten.
    #[must_use]
    pub fn behind(&self) -> usize {
        self.list.len().saturating_sub(1)
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.list.len()
    }

    /// Bricht ab, ohne Fehlermeldung.
    pub fn cancel(&mut self, id: u64) {
        if let Some(i) = self.list.iter().position(|t| t.id == id) {
            self.list[i].progress.cancel();
            self.list.remove(i);
        }
    }

    /// Nimmt Fertiges und Gescheitertes aus der Liste.
    pub fn sweep(&mut self) -> Finished {
        let mut finished = Finished::default();
        self.list.retain(|t| match t.state() {
            TransferState::Done => {
                match t.direction {
                    Direction::Up => finished.uploads += 1,
                    Direction::Down => finished.downloads.push(t.id),
                }
                false
            }
            TransferState::Failed(error) => {
                let line = match t.direction {
                    Direction::Up => t!("files.upload_failed", name = t.name, error = error),
                    Direction::Down => t!("files.download_failed", name = t.name, error = error),
                };
                finished.failures.push(line.into_owned());
                false
            }
            TransferState::Waiting | TransferState::Running => true,
        });
        finished
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// Ohne Mindestzeit, damit Antworten sofort zaehlen.
    fn at_once() -> Start {
        Start {
            now: Instant::now(),
            min: Duration::ZERO,
        }
    }

    fn entry(id: &str, folder: bool) -> FileEntryDto {
        FileEntryDto {
            id: id.into(),
            name: id.into(),
            is_folder: folder,
            size: 10,
            uploaded_by_name: "Jaina".into(),
            uploaded_at: 0,
        }
    }

    fn listing(channel: u64, folder: &str, ids: &[&str]) -> FileListing {
        FileListing {
            channel,
            folder: folder.into(),
            entries: ids.iter().map(|id| entry(id, false)).collect(),
            used: 5,
            limit: 100,
        }
    }

    #[test]
    fn following_the_same_channel_keeps_a_running_load() {
        let now = Instant::now();
        let start = Start {
            now,
            min: Duration::from_millis(500),
        };
        let mut files = FilesModel::default();
        assert!(files.open(1, start).is_some());
        // Die Antwort kommt vor der Mindestzeit und wird geparkt.
        files.received(listing(1, "", &["a"]), now + Duration::from_millis(5));
        // Jeder Tick folgt dem eigenen Kanal; das darf weder neu anfragen
        // noch die geparkte Antwort verwerfen.
        assert_eq!(files.open(1, start), None);
        assert!(files.release(now + Duration::from_millis(500)));
        assert_eq!(files.entries().len(), 1);
    }

    #[test]
    fn an_own_action_shows_busy_until_the_new_listing_after_the_minimum() {
        let now = Instant::now();
        let min = Duration::from_millis(500);
        let mut files = FilesModel::default();
        files.open(
            1,
            Start {
                now,
                min: Duration::ZERO,
            },
        );
        files.received(listing(1, "", &["a", "b"]), now);
        assert!(!files.is_acting());

        files.begin_action(Start { now, min });
        assert!(files.is_acting() && files.is_loading());
        // Der Server meldet die Aenderung, die neue Liste kommt zu frueh.
        files.received(listing(1, "", &["b"]), now + min / 2);
        assert!(files.is_acting(), "steht mindestens die Mindestzeit");
        assert_eq!(files.entries().len(), 2, "die alte Liste bleibt sichtbar");

        assert!(files.release(now + min));
        assert!(!files.is_acting());
        assert_eq!(files.entries().len(), 1);
    }

    #[test]
    fn a_failed_action_ends_busy_with_the_error() {
        let now = Instant::now();
        let mut files = FilesModel::default();
        let immediate = Start {
            now,
            min: Duration::ZERO,
        };
        files.open(1, immediate);
        files.received(listing(1, "", &["a"]), now);
        files.begin_action(immediate);
        files.failed("kein Recht", now);
        assert!(!files.is_acting());
        assert_eq!(files.error(), Some("kein Recht"));
    }

    #[test]
    fn a_new_channel_starts_at_the_root_and_late_answers_drop() {
        let mut files = FilesModel::default();
        assert_eq!(files.open(0, at_once()), None, "ohne Kanal nichts");
        assert_eq!(files.open(5, at_once()), Some((5, String::new())));
        assert_eq!(files.enter("Bilder", at_once()), Some((5, "Bilder".into())));
        files.received(listing(5, "", &["alt"]), Instant::now());
        assert!(files.entries().is_empty(), "zu spaet");
        files.received(listing(5, "Bilder", &["a", "b"]), Instant::now());
        assert_eq!(files.entries().len(), 2);
        assert_eq!(files.quota(), Some((5, 100)));
        assert_eq!(files.open(5, at_once()), None, "schon da");
        assert_eq!(files.open(6, at_once()), Some((6, String::new())));
        assert_eq!(files.folder(), "");
    }

    #[test]
    fn clicks_select_one_toggle_and_span() {
        let mut files = FilesModel::default();
        files.open(1, at_once());
        files.received(listing(1, "", &["a", "b", "c", "d"]), Instant::now());
        files.click(1, false, false);
        files.click(3, false, true);
        let ids = |f: &FilesModel| f.selection().into_iter().map(|e| e.id).collect::<Vec<_>>();
        assert_eq!(ids(&files), ["b", "c", "d"]);
        files.click(2, true, false);
        assert_eq!(ids(&files), ["b", "d"]);
        files.click(0, false, false);
        assert_eq!(ids(&files), ["a"]);
        files.select_for_menu(0);
        assert_eq!(ids(&files), ["a"]);
        files.select_for_menu(3);
        assert_eq!(ids(&files), ["d"]);
        // Was nach dem Neuladen fehlt, ist nicht mehr ausgewaehlt.
        files.reload(at_once());
        files.received(listing(1, "", &["a"]), Instant::now());
        assert!(ids(&files).is_empty());
        files.failed("weg", Instant::now());
        assert_eq!(files.error(), Some("weg"));
        assert!(!files.is_loading());
    }

    #[test]
    fn a_quick_listing_waits_for_the_minimum_loading_time() {
        let now = Instant::now();
        let min = Duration::from_millis(500);
        let mut files = FilesModel::default();
        files.open(1, Start { now, min });
        files.received(listing(1, "", &["a"]), now + Duration::from_millis(20));
        assert!(files.is_loading() && files.is_holding());
        assert!(files.entries().is_empty(), "noch nicht");
        assert!(!files.release(now + Duration::from_millis(100)));
        assert!(files.release(now + min));
        assert_eq!(files.entries().len(), 1);
        assert!(!files.is_loading());
        files.reload(Start { now, min });
        files.failed("weg", now);
        assert_eq!(files.error(), None, "auch Fehler warten");
        assert!(files.release(now + min));
        assert_eq!(files.error(), Some("weg"));
    }

    #[test]
    fn the_breadcrumb_walks_the_folder() {
        let mut files = FilesModel::default();
        files.open(1, at_once());
        files.enter("Raid/Logs", at_once());
        let crumbs = files.breadcrumb();
        let paths: Vec<_> = crumbs.iter().map(|c| c.path.as_str()).collect();
        assert_eq!(paths, ["", "Raid", "Raid/Logs"]);
        assert_eq!(crumbs[0].label, t!("files.root"));
        assert_eq!(join("", "a"), "a");
    }

    #[test]
    fn taken_names_get_a_number() {
        let dir = Path::new("dl");
        let taken = [
            dir.join("a.txt"),
            dir.join("a (2).txt"),
            dir.join("Makefile"),
        ];
        let exists = |p: &Path| taken.iter().any(|t| t == p);
        assert_eq!(free_name(dir, "b.txt", exists), dir.join("b.txt"));
        assert_eq!(free_name(dir, "a.txt", exists), dir.join("a (3).txt"));
        assert_eq!(free_name(dir, "Makefile", exists), dir.join("Makefile (2)"));
    }

    #[test]
    fn a_folder_upload_creates_parents_first() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Raid");
        std::fs::create_dir_all(root.join("Logs/Alt")).unwrap();
        std::fs::write(root.join("b.txt"), "b").unwrap();
        std::fs::write(root.join("Logs/a.txt"), "a").unwrap();
        let plan = plan_upload("Archiv", &root).unwrap();
        assert_eq!(
            plan.folders,
            [
                ("Archiv".into(), "Raid".into()),
                ("Archiv/Raid".into(), "Logs".into()),
                ("Archiv/Raid/Logs".into(), "Alt".into()),
            ]
        );
        let files: Vec<_> = plan.files.iter().map(|(f, _)| f.as_str()).collect();
        assert_eq!(files, ["Archiv/Raid/Logs", "Archiv/Raid"]);
        assert!(plan_upload("", &dir.path().join("fehlt")).is_err());
    }

    #[test]
    fn upload_times_follow_the_offset() {
        crate::locale::german_for_tests();
        let now = time::macros::datetime!(2026-12-12 20:00 UTC);
        let plus_one = time::UtcOffset::from_hms(1, 0, 0).unwrap();
        let today = now.unix_timestamp() * 1000 - 3_600_000;
        assert_eq!(uploaded_label(today, plus_one, now), "Heute, 20:00");
        assert_eq!(uploaded_label(0, time::UtcOffset::UTC, now), "01.01.70");
    }

    #[test]
    fn transfers_show_the_first_and_sweep_the_finished() {
        crate::locale::german_for_tests();
        let mut transfers = Transfers::default();
        let up = transfers.add(Direction::Up, "a.zip");
        let down = transfers.add(Direction::Down, "b.mp4");
        let gone = transfers.add(Direction::Down, "c.txt");
        assert_eq!(transfers.shown(), Some(&up));
        assert_eq!(transfers.behind(), 2);
        assert_eq!(up.percent(), 0);
        transfers.cancel(gone.id);
        assert!(gone.progress.is_cancelled());
        up.set_state(TransferState::Done);
        down.set_state(TransferState::Failed("voll".into()));
        let finished = transfers.sweep();
        assert_eq!(finished.uploads, 1);
        assert_eq!(
            finished.failures,
            ["Herunterladen von b.mp4 fehlgeschlagen: voll"]
        );
        assert!(transfers.is_empty());
        assert!(up.rate() >= 0.0);
    }
}
