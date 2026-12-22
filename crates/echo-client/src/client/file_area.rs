//! Der Dateibereich des Clients: Ordner laden, anlegen, umbenennen,
//! loeschen, verschieben, hoch- und herunterladen. Steht neben `client.rs`,
//! damit der Client selbst ueberschaubar bleibt; es sind dieselben Felder.

use std::path::PathBuf;
use std::time::Instant;

use echo_core::text::FileKind;
use echo_protocol::FileEntryDto;
use rust_i18n::t;

use super::{Client, ERROR_NOTICE, Intent, Notice};
use crate::files::{Direction, FilesModel, Transfers, free_name, join, plan_upload};
use crate::link::Action;
use crate::min_delay::Start;

/// Wohin Bilder zum Ansehen kommen; der Ordner wird wiederverwendet.
const VIEW_FOLDER: &str = "echo-dateien";

impl Client {
    #[must_use]
    pub fn files(&self) -> &FilesModel {
        &self.files
    }

    #[must_use]
    pub fn transfers(&self) -> &Transfers {
        &self.transfers
    }

    /// Laeuft etwas, dessen Fortschritt kein Ereignis meldet, oder wartet
    /// eine Dateiliste oder ein Profil auf die Mindestladezeit (echo-290)? Dann fragt
    /// die UI im Takt nach.
    #[must_use]
    pub fn transferring(&self) -> bool {
        !self.transfers.is_empty()
            || !self.image_sends.is_empty()
            || self.files.is_holding()
            || self.profiles.is_holding()
            || self.server_picture.is_holding()
    }

    /// Der Bereich ist offen und haelt sich aktuell.
    pub fn show_files(&mut self) {
        self.files_shown = true;
        self.open_files();
    }

    pub fn hide_files(&mut self) {
        self.files_shown = false;
    }

    /// Je Frame: die erste Liste nach dem Verbinden und fertige Uebertragungen.
    pub(super) fn tick_files(&mut self) {
        if self.files_shown {
            self.open_files();
        }
        let finished = self.transfers.sweep();
        for failure in finished.failures {
            self.notices.push(Notice::timed(
                Intent::Error,
                &t!("client_file_area.title"),
                &failure,
                ERROR_NOTICE,
            ));
        }
        for id in finished.downloads {
            if let Some(i) = self.to_view.iter().position(|(t, _)| *t == id) {
                let (_, path) = self.to_view.remove(i);
                self.opened.push(path);
            }
        }
    }

    fn open_files(&mut self) {
        if self.connected()
            && let Some(folder) = self.files.open(self.load_start())
        {
            self.load_files(folder);
        }
    }

    /// Jetzt, mit der eingestellten Mindestzeit fuer Ladezustaende.
    pub(super) fn load_start(&self) -> Start {
        Start {
            now: Instant::now(),
            min: self.settings.min_loading(),
        }
    }

    fn load_files(&mut self, folder: String) {
        self.link.perform(Action::LoadFiles { folder });
    }

    pub(super) fn files_changed(&mut self) {
        if self.files_shown {
            let folder = self.files.reload(self.load_start());
            self.load_files(folder);
        }
    }

    pub fn enter_folder(&mut self, folder: &str) {
        let folder = self.files.enter(folder, self.load_start());
        self.load_files(folder);
    }

    pub fn click_file(&mut self, index: usize, ctrl: bool, shift: bool) {
        self.files.click(index, ctrl, shift);
    }

    pub fn select_file_for_menu(&mut self, index: usize) {
        self.files.select_for_menu(index);
    }

    /// Doppelklick: Ordner oeffnen, Bilder ansehen, alles andere laden.
    pub fn open_file(&mut self, entry: &FileEntryDto) {
        if entry.is_folder {
            let folder = join(self.files.folder(), &entry.name);
            self.enter_folder(&folder);
        } else if FileKind::of(&entry.name, false) == FileKind::Image {
            self.view_file(entry);
        } else {
            self.download(std::slice::from_ref(entry));
        }
    }

    /// Laedt ein Bild in einen Ordner fuer Ansichten; ist es da, oeffnet
    /// die UI es im Bildbetrachter ([`Self::take_opened`]).
    pub fn view_file(&mut self, entry: &FileEntryDto) {
        let dir = std::env::temp_dir().join(VIEW_FOLDER);
        let target = dir.join(format!("{}-{}", entry.id, entry.name));
        if target.is_file() {
            self.opened.push(target);
            return;
        }
        if std::fs::create_dir_all(&dir).is_err() {
            self.error(
                &t!("client_file_area.title"),
                &t!("client_file_area.no_space"),
            );
            return;
        }
        let transfer = self.transfers.add(Direction::Down, &entry.name);
        self.to_view.push((transfer.id, target.clone()));
        self.link.perform(Action::Download {
            file_id: entry.id.clone(),
            target,
            transfer,
        });
    }

    /// Was die UI jetzt im System oeffnen soll.
    pub fn take_opened(&mut self) -> Vec<PathBuf> {
        std::mem::take(&mut self.opened)
    }

    /// Laedt Dateien nach "Downloads"; Ordner bleiben aussen vor.
    pub fn download(&mut self, entries: &[FileEntryDto]) {
        let dir = dirs::download_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_else(std::env::temp_dir);
        for entry in entries.iter().filter(|e| !e.is_folder) {
            let target = free_name(&dir, &entry.name, std::path::Path::exists);
            let transfer = self.transfers.add(Direction::Down, &entry.name);
            self.link.perform(Action::Download {
                file_id: entry.id.clone(),
                target,
                transfer,
            });
        }
    }

    /// Laedt Dateien und Ordner in den offenen Ordner hoch.
    pub fn upload(&mut self, paths: Vec<PathBuf>) {
        if !self.connected() {
            return;
        }
        for path in paths {
            if path.is_dir() {
                self.upload_folder(&path);
                continue;
            }
            let name = path
                .file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
            let transfer = self.transfers.add(Direction::Up, &name);
            self.link.perform(Action::Upload {
                folder: self.files.folder().to_owned(),
                path,
                transfer,
            });
        }
    }

    /// Ein Ordner mit allem darin in den offenen Ordner. Das Lesen der
    /// Platte geschieht hier; lokale Ordner sind schnell genug.
    fn upload_folder(&mut self, root: &std::path::Path) {
        let plan = match plan_upload(self.files.folder(), root) {
            Ok(plan) => plan,
            Err(e) => {
                self.error(
                    &t!("client_file_area.title"),
                    &t!("client_file_area.unreadable", error = e),
                );
                return;
            }
        };
        let files = plan
            .files
            .into_iter()
            .map(|(folder, path)| {
                let name = path
                    .file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                (folder, path, self.transfers.add(Direction::Up, &name))
            })
            .collect();
        self.link.perform(Action::UploadTree {
            folders: plan.folders,
            files,
        });
    }

    pub fn cancel_transfer(&mut self, id: u64) {
        self.transfers.cancel(id);
    }

    pub fn create_folder(&mut self, name: &str) {
        let name = name.trim();
        if name.is_empty() || !self.connected() {
            return;
        }
        self.link.perform(Action::CreateFolder {
            folder: self.files.folder().to_owned(),
            name: name.to_owned(),
        });
        self.files.begin_action(self.load_start());
    }

    pub fn rename_file(&mut self, file_id: &str, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        self.link.perform(Action::RenameFile {
            file_id: file_id.to_owned(),
            name: name.to_owned(),
        });
        self.files.begin_action(self.load_start());
    }

    pub fn delete_files(&mut self, ids: &[String]) {
        for id in ids {
            self.link.perform(Action::DeleteFile(id.clone()));
        }
        if !ids.is_empty() {
            self.files.begin_action(self.load_start());
        }
    }

    /// Verschiebt in einen Ordner; nie in sich selbst.
    pub fn move_files(&mut self, ids: &[String], folder: &str) {
        let mut moved = false;
        for id in ids {
            let target_is_self = self
                .files
                .entries()
                .iter()
                .any(|e| &e.id == id && join(self.files.folder(), &e.name) == folder);
            if target_is_self || folder == self.files.folder() {
                continue;
            }
            self.link.perform(Action::MoveFile {
                file_id: id.clone(),
                folder: folder.to_owned(),
            });
            moved = true;
        }
        if moved {
            self.files.begin_action(self.load_start());
        }
    }
}
