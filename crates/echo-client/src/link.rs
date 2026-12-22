//! Die Verbindung der Oberflaeche zum Server: was sie liest (Zustand,
//! Schnappschuss, Ereignisse) und was sie will ([`Action`]). Die App kennt
//! nur [`Link`]; im Fenster steht dahinter die echte Session auf tokio
//! ([`LiveLink`]), in `--shot` der erfundene Server (`demo`), in Tests eine
//! Aufzeichnung. So blockiert der Frame nie auf dem Netz: Aktionen laufen
//! als Task, ihr Ergebnis kommt als Ereignis zurueck.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use echo_core::{
    AvatarChange, ChannelDraft, ChannelUpdate, ChatArchive, ChatLine, ConnectOptions,
    ConnectionState, EventKind, Failure, LinkSample, ServerSnapshot, Session,
};
use echo_protocol::{ChatScope, ProfilePart, Role};
use rust_i18n::t;

use crate::chat_images::check_image;
use crate::files::{Transfer, TransferState};

/// Wohin eine Chatnachricht geht.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatTarget {
    Channel,
    /// Ein Nutzer, solange er online ist.
    Client(u16),
}

/// Was die Oberflaeche vom Server will. Ergebnisse und Fehler kommen als
/// Ereignis zurueck (`EventKind::Error` mit dem Grund).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Connect(ConnectOptions),
    Disconnect,
    JoinChannel {
        channel: u64,
        password: Option<String>,
    },
    SendChat {
        target: ChatTarget,
        text: String,
    },
    /// Bilder als eine Nachricht in den Chat (echo-345); geprueft und
    /// hochgeladen wird im Hintergrund, eins nach dem anderen.
    SendImages {
        target: ChatTarget,
        /// Je Bild sein Upload, fertig erst mit der Nachricht, damit die
        /// Eingabe so lange "wird gesendet" zeigt.
        images: Vec<(PathBuf, Transfer)>,
    },
    /// Ein Ordner des Dateibereichs; kommt als `EventKind::Files`.
    LoadFiles {
        channel: u64,
        folder: String,
    },
    CreateFolder {
        channel: u64,
        folder: String,
        name: String,
    },
    RenameFile {
        file_id: String,
        name: String,
    },
    DeleteFile(String),
    MoveFile {
        file_id: String,
        channel: u64,
        folder: String,
    },
    /// Laedt `path` hoch; `transfer` zeigt den Fortschritt.
    Upload {
        channel: u64,
        folder: String,
        path: PathBuf,
        transfer: Transfer,
    },
    /// Ein Ordner aus dem System: fehlende Ordner anlegen (Eltern zuerst),
    /// dann die Dateien in ihren Zielordner.
    UploadTree {
        channel: u64,
        folders: Vec<(String, String)>,
        files: Vec<(String, PathBuf, Transfer)>,
    },
    Download {
        file_id: String,
        target: PathBuf,
        transfer: Transfer,
    },
    /// Die Seite vor `before`; kommt als `OlderHistory` zurueck.
    LoadOlder {
        archive: ChatArchive,
        before: i64,
    },
    /// Timeline (echo-285): eine Seite, ab `before` (0: die neuesten).
    LoadPosts {
        before: i64,
    },
    /// Ein Post mit Bildern; die Bilder gehen nach dem Text hoch.
    CreatePost {
        text: String,
        /// Der Kanal als Tag (echo-295), 0 ohne.
        channel: u64,
        images: Vec<(PathBuf, Transfer)>,
    },
    /// Ein Kommentar mit Bildern (echo-293); wie beim Post folgen sie dem Text.
    CommentPost {
        post: i64,
        text: String,
        images: Vec<(PathBuf, Transfer)>,
    },
    DeletePost(i64),
    DeleteComment(i64),
    ReactPost {
        post: i64,
        comment: i64,
        emoji: String,
        on: bool,
    },
    /// Ein eigenes Emoji anlegen (echo-284).
    UploadEmoji {
        name: String,
        path: PathBuf,
        transfer: Transfer,
    },
    DeleteEmoji(String),
    /// Ein Profil fuer die Karte holen (echo-373).
    LoadProfile(String),
    SaveProfile {
        color: Option<[u8; 3]>,
        bio: String,
        avatar: AvatarChange,
    },
    /// Das Bild des Servers setzen oder entfernen (echo-379).
    SaveServerPicture(AvatarChange),
    /// Bild oder Text eines anderen entfernen.
    ClearProfile {
        fingerprint: String,
        part: ProfilePart,
    },
    /// Emoji unter einer Nachricht setzen oder nehmen (echo-283).
    React {
        archive: ChatArchive,
        seq: i64,
        emoji: String,
        on: bool,
    },
    SetInputMuted(bool),
    SetOutputMuted(bool),
    SetAway {
        away: bool,
        message: String,
    },
    /// Legt einen Kanal an.
    CreateChannel(ChannelDraft),
    /// Aendert Name, Thema und Passwort; `password` `None` laesst es,
    /// `Some("")` entfernt es (echo-30).
    EditChannel {
        channel: u64,
        name: String,
        topic: Option<String>,
        password: Option<String>,
        needed_talk_power: i32,
        max_clients: i32,
        is_deep: bool,
    },
    DeleteChannel {
        channel: u64,
    },
    /// Unter `parent` hinter `after` (0 = an den Anfang).
    MoveChannel {
        channel: u64,
        parent: u64,
        after: u64,
    },
    Poke {
        client: u16,
        text: String,
    },
    Kick {
        client: u16,
        from_server: bool,
        reason: String,
    },
    /// `duration_seconds` 0 heisst fuer immer.
    Ban {
        client: u16,
        reason: String,
        duration_seconds: u32,
    },
    MoveClient {
        client: u16,
        channel: u64,
    },
    SetRole {
        fingerprint: String,
        role: Role,
    },
    /// Freigabeliste laden (echo-39).
    LoadApprovals,
    /// Anklopfenden Schluessel freischalten oder ablehnen (echo-39).
    DecideApproval {
        fingerprint: String,
        allow: bool,
    },
    /// Nimmt nach `HostKeyChanged` den gezeigten Schluessel an und
    /// verbindet neu (echo-2).
    TrustHostKey {
        host: String,
        offered: String,
        options: ConnectOptions,
    },
}

impl Action {
    /// Chatbilder, Reaktionen, Emojis, Verlauf und Dateibereich: was
    /// `perform_content` erledigt.
    fn is_content(&self) -> bool {
        matches!(
            self,
            Action::SendImages { .. }
                | Action::React { .. }
                | Action::LoadPosts { .. }
                | Action::CreatePost { .. }
                | Action::CommentPost { .. }
                | Action::DeletePost(_)
                | Action::DeleteComment(_)
                | Action::ReactPost { .. }
                | Action::UploadEmoji { .. }
                | Action::DeleteEmoji(_)
                | Action::LoadProfile(_)
                | Action::SaveProfile { .. }
                | Action::SaveServerPicture(_)
                | Action::ClearProfile { .. }
                | Action::LoadOlder { .. }
                | Action::LoadFiles { .. }
                | Action::CreateFolder { .. }
                | Action::RenameFile { .. }
                | Action::DeleteFile(_)
                | Action::MoveFile { .. }
                | Action::Upload { .. }
                | Action::UploadTree { .. }
                | Action::Download { .. }
        )
    }
}

/// Was die App vom Server liest und wohin sie ihre Absichten schickt.
pub trait Link {
    fn state(&self) -> ConnectionState;
    fn snapshot(&self) -> Arc<ServerSnapshot>;
    fn round_trip(&self) -> Option<Duration>;
    /// Die Messungen der letzten Minute (echo-367).
    fn link_samples(&self) -> Vec<LinkSample>;
    /// Wie lange die Verbindung steht.
    fn connected_for(&self) -> Option<Duration>;
    /// Das naechste Ereignis; die App leert die Queue je Frame.
    fn next_event(&mut self) -> Option<EventKind>;
    /// Der Verlauf, wie er beim Verbinden schon da ist.
    fn history(&self) -> Vec<ChatLine>;
    fn perform(&mut self, action: Action);
}

/// Die echte Session; Aktionen laufen auf der tokio-Laufzeit des Clients.
#[derive(Debug)]
pub struct LiveLink {
    session: Session,
    runtime: tokio::runtime::Handle,
    /// Fehler, die nicht aus der Session kommen (die Datei `known_hosts`).
    local: VecDeque<EventKind>,
    /// Fehler aus Hintergrund-Tasks des Clients (Bilder pruefen).
    failures: mpsc::Sender<EventKind>,
    failed: mpsc::Receiver<EventKind>,
    /// Hoechstens so viele Uebertragungen zugleich; die anderen warten.
    transfer_slots: Arc<tokio::sync::Semaphore>,
}

/// Zwei zugleich wie im C#-Client: die Leitung bleibt fuer Sprache frei.
const PARALLEL_TRANSFERS: usize = 2;

impl LiveLink {
    #[must_use]
    pub fn new(session: Session, runtime: tokio::runtime::Handle) -> Self {
        let (failures, failed) = mpsc::channel();
        Self {
            session,
            runtime,
            local: VecDeque::new(),
            failures,
            failed,
            transfer_slots: Arc::new(tokio::sync::Semaphore::new(PARALLEL_TRANSFERS)),
        }
    }

    /// Wartet auf einen freien Platz und faehrt dann die Uebertragung; wer
    /// vorher abbricht, belegt keinen.
    fn transfer<F>(
        &self,
        transfer: Transfer,
        run: impl FnOnce(Session, Transfer) -> F + Send + 'static,
    ) where
        F: Future<Output = Result<(), echo_core::TransferError>> + Send + 'static,
    {
        let (session, slots) = (self.session.clone(), Arc::clone(&self.transfer_slots));
        self.runtime.spawn(queued(session, slots, transfer, run));
    }

    /// Legt fehlende Ordner nacheinander an (Eltern zuerst) und reiht dann
    /// die Dateien ein.
    fn upload_tree(
        &self,
        channel: u64,
        folders: Vec<(String, String)>,
        files: Vec<(String, PathBuf, Transfer)>,
    ) {
        let (session, slots) = (self.session.clone(), Arc::clone(&self.transfer_slots));
        self.runtime.spawn(async move {
            for (parent, name) in folders {
                // Einen vorhandenen Ordner lehnt der Server ab; erst nachsehen.
                let exists = session
                    .list_files(channel, &parent)
                    .await
                    .is_ok_and(|l| l.entries.iter().any(|e| e.is_folder && e.name == name));
                if !exists {
                    let _ = session.create_folder(channel, &parent, &name).await;
                }
            }
            for (folder, path, transfer) in files {
                let upload = move |s: Session, t: Transfer| async move {
                    s.upload(channel, &folder, &path, &t.progress).await
                };
                tokio::spawn(queued(
                    session.clone(),
                    Arc::clone(&slots),
                    transfer,
                    upload,
                ));
            }
        });
    }

    /// Prueft die Bilder, legt den Post an und laedt sie danach hoch.
    fn create_post(&self, text: String, channel: u64, images: Vec<(PathBuf, Transfer)>) {
        let session = self.session.clone();
        let failures = self.failures.clone();
        self.runtime.spawn(async move {
            let images = check_post_images(&failures, images).await;
            match session.create_post(&text, channel).await {
                Ok(post) => upload_post_images(&session, &failures, (post, 0), images).await,
                Err(_) => fail_all(&images, &t!("link.post_failed")),
            }
        });
    }

    /// Prueft die Bilder vor dem Anlegen: ohne Text und ohne gueltiges Bild
    /// entstuende ein leerer Kommentar, der fuer alle stehen bliebe (echo-293).
    fn comment_post(&self, post: i64, text: String, images: Vec<(PathBuf, Transfer)>) {
        let session = self.session.clone();
        let failures = self.failures.clone();
        self.runtime.spawn(async move {
            let images = check_post_images(&failures, images).await;
            if text.trim().is_empty() && images.is_empty() {
                return;
            }
            match session.comment_post(post, &text).await {
                Ok(comment) => {
                    upload_post_images(&session, &failures, (post, comment), images).await;
                }
                Err(_) => fail_all(&images, &t!("link.comment_failed")),
            }
        });
    }

    /// Misst das Bild abseits der UI und laedt es als Emoji hoch.
    fn upload_emoji(&self, name: String, path: PathBuf, transfer: Transfer) {
        let session = self.session.clone();
        let failures = self.failures.clone();
        self.runtime.spawn(async move {
            let checked = {
                let path = path.clone();
                tokio::task::spawn_blocking(move || check_image(&path)).await
            };
            let outcome = match checked {
                Ok(Ok(size)) => {
                    transfer.set_state(TransferState::Running);
                    session
                        .upload_emoji(&name, &path, size, &transfer.progress)
                        .await
                        .map_err(|e| crate::texts::transfer_error(&e))
                }
                Ok(Err(refusal)) => Err(refusal.to_string()),
                Err(e) => Err(e.to_string()),
            };
            match outcome {
                Ok(()) => transfer.set_state(TransferState::Done),
                Err(e) => {
                    transfer.set_state(TransferState::Failed(e.clone()));
                    let _ = failures.send(EventKind::Error(Failure::Text(format!(":{name}: {e}"))));
                }
            }
        });
    }

    /// Laedt die Bilder einer Nachricht nacheinander hoch und schickt dann
    /// die eine Nachricht mit allen, die angekommen sind (echo-345). Erst
    /// danach gelten sie als fertig, damit "wird gesendet" so lange steht,
    /// bis die Nachricht im Verlauf erscheinen kann.
    fn send_images(&self, target: ChatTarget, images: Vec<(PathBuf, Transfer)>) {
        let session = self.session.clone();
        let failures = self.failures.clone();
        self.runtime.spawn(async move {
            let images = check_post_images(&failures, images).await;
            let (scope, to) = match target {
                ChatTarget::Channel => (ChatScope::Channel, 0),
                ChatTarget::Client(id) => (ChatScope::Private, id),
            };
            let mut uploaded = Vec::with_capacity(images.len());
            for (path, transfer, size) in images {
                transfer.set_state(TransferState::Running);
                match session
                    .send_image(scope, to, &path, size, &transfer.progress)
                    .await
                {
                    Ok(id) => uploaded.push((id, path, transfer)),
                    Err(e) => {
                        let reason = crate::texts::transfer_error(&e);
                        report_failure(&failures, &path, &transfer, &reason);
                    }
                }
            }
            if uploaded.is_empty() {
                return;
            }
            let ids: Vec<String> = uploaded.iter().map(|(id, _, _)| id.clone()).collect();
            let sent = match target {
                ChatTarget::Channel => session.send_channel_message("", &ids).await,
                ChatTarget::Client(id) => session.send_private_message(id, "", &ids).await,
            };
            for (_, path, transfer) in uploaded {
                match &sent {
                    Ok(()) => transfer.set_state(TransferState::Done),
                    Err(e) => report_failure(&failures, &path, &transfer, &e.to_string()),
                }
            }
        });
    }

    /// Faehrt eine Anfrage im Hintergrund. Ihr Fehler steht schon als
    /// `EventKind::Error` in der Queue der Session; das `Result` hier ist
    /// nur fuer Aufrufer, die warten.
    fn spawn<F, E>(&self, task: impl FnOnce(Session) -> F)
    where
        F: Future<Output = Result<(), E>> + Send + 'static,
    {
        let future = task(self.session.clone());
        self.runtime.spawn(async move {
            let _ = future.await;
        });
    }

    /// Profile und das Bild des Servers.
    fn perform_profile(&self, action: Action) {
        match action {
            Action::LoadProfile(fingerprint) => {
                let session = self.session.clone();
                self.runtime
                    .spawn(async move { session.load_profile(fingerprint).await });
            }
            Action::SaveProfile { color, bio, avatar } => {
                let session = self.session.clone();
                self.runtime
                    .spawn(async move { session.save_profile(color, bio, avatar).await });
            }
            Action::SaveServerPicture(change) => {
                let session = self.session.clone();
                self.runtime
                    .spawn(async move { session.save_server_picture(change).await });
            }
            Action::ClearProfile { fingerprint, part } => {
                self.spawn(move |s| async move { s.clear_profile(&fingerprint, part).await });
            }
            // Kommt nur mit den Aktionen oben herein.
            _ => {}
        }
    }

    /// Chatbilder, aelterer Verlauf und der Dateibereich.
    fn perform_content(&self, action: Action) {
        match action {
            Action::SendImages { target, images } => self.send_images(target, images),
            Action::React {
                archive,
                seq,
                emoji,
                on,
            } => self.spawn(move |s| async move { s.react(&archive, seq, &emoji, on).await }),
            Action::UploadEmoji {
                name,
                path,
                transfer,
            } => self.upload_emoji(name, path, transfer),
            Action::LoadPosts { before } => {
                self.spawn(move |s| async move { s.load_posts(before).await });
            }
            Action::CreatePost {
                text,
                channel,
                images,
            } => self.create_post(text, channel, images),
            Action::CommentPost { post, text, images } => self.comment_post(post, text, images),
            Action::DeletePost(post) => {
                self.spawn(move |s| async move { s.delete_post(post).await });
            }
            Action::DeleteComment(comment) => {
                self.spawn(move |s| async move { s.delete_comment(comment).await });
            }
            Action::ReactPost {
                post,
                comment,
                emoji,
                on,
            } => self.spawn(move |s| async move { s.react_post(post, comment, &emoji, on).await }),
            Action::DeleteEmoji(name) => {
                self.spawn(move |s| async move { s.delete_emoji(&name).await });
            }
            profile @ (Action::LoadProfile(_)
            | Action::SaveProfile { .. }
            | Action::SaveServerPicture(_)
            | Action::ClearProfile { .. }) => self.perform_profile(profile),
            Action::LoadOlder { archive, before } => {
                let session = self.session.clone();
                self.runtime
                    .spawn(async move { session.load_older(archive, before).await });
            }
            Action::LoadFiles { channel, folder } => {
                self.spawn(|s| async move { s.load_files(channel, &folder).await });
            }
            Action::CreateFolder {
                channel,
                folder,
                name,
            } => self.spawn(|s| async move { s.create_folder(channel, &folder, &name).await }),
            Action::RenameFile { file_id, name } => {
                self.spawn(|s| async move { s.rename_file(&file_id, &name).await });
            }
            Action::DeleteFile(file_id) => {
                self.spawn(|s| async move { s.delete_file(&file_id).await });
            }
            Action::MoveFile {
                file_id,
                channel,
                folder,
            } => self.spawn(|s| async move { s.move_file(&file_id, channel, &folder).await }),
            Action::Upload {
                channel,
                folder,
                path,
                transfer,
            } => self.transfer(transfer, move |s, t| async move {
                s.upload(channel, &folder, &path, &t.progress).await
            }),
            Action::UploadTree {
                channel,
                folders,
                files,
            } => self.upload_tree(channel, folders, files),
            Action::Download {
                file_id,
                target,
                transfer,
            } => self.transfer(transfer, move |s, t| async move {
                s.download(&file_id, &target, &t.progress).await
            }),
            // Kommt nur mit den Aktionen oben herein.
            _ => {}
        }
    }
}

impl Link for LiveLink {
    fn state(&self) -> ConnectionState {
        self.session.state()
    }

    fn snapshot(&self) -> Arc<ServerSnapshot> {
        self.session.snapshot()
    }

    fn round_trip(&self) -> Option<Duration> {
        self.session.round_trip()
    }

    fn link_samples(&self) -> Vec<LinkSample> {
        self.session.link_samples()
    }

    fn connected_for(&self) -> Option<Duration> {
        self.session.connected_for()
    }

    fn next_event(&mut self) -> Option<EventKind> {
        self.local
            .pop_front()
            .or_else(|| self.failed.try_recv().ok())
            .or_else(|| self.session.next_event().map(|e| e.kind))
    }

    fn history(&self) -> Vec<ChatLine> {
        self.session.history()
    }

    fn perform(&mut self, action: Action) {
        match action {
            Action::Connect(options) => self.spawn(|s| async move { s.connect(options).await }),
            Action::Disconnect => self.spawn(|s| async move {
                s.disconnect().await;
                Ok::<(), ()>(())
            }),
            Action::JoinChannel { channel, password } => {
                self.spawn(|s| async move { s.join_channel(channel, password).await });
            }
            Action::SendChat { target, text } => self.spawn(|s| async move {
                match target {
                    ChatTarget::Channel => s.send_channel_message(&text, &[]).await,
                    ChatTarget::Client(id) => s.send_private_message(id, &text, &[]).await,
                }
            }),
            Action::SetInputMuted(muted) => {
                self.spawn(|s| async move { s.set_input_muted(muted).await });
            }
            Action::SetOutputMuted(muted) => {
                self.spawn(|s| async move { s.set_output_muted(muted).await });
            }
            Action::SetAway { away, message } => {
                self.spawn(|s| async move { s.set_away(away, &message).await });
            }
            Action::CreateChannel(draft) => {
                self.spawn(|s| async move { s.create_channel(draft).await });
            }
            Action::EditChannel {
                channel,
                name,
                topic,
                password,
                needed_talk_power,
                max_clients,
                is_deep,
            } => self.spawn(|s| async move {
                s.edit_channel(ChannelUpdate {
                    channel_id: channel,
                    name,
                    topic,
                    password,
                    needed_talk_power,
                    max_clients,
                    is_deep,
                })
                .await
            }),
            Action::MoveChannel {
                channel,
                parent,
                after,
            } => self.spawn(|s| async move { s.move_channel(channel, parent, after).await }),
            Action::DeleteChannel { channel } => {
                self.spawn(|s| async move { s.delete_channel(channel).await });
            }
            Action::Poke { client, text } => {
                self.spawn(|s| async move { s.poke(client, &text).await });
            }
            Action::Kick {
                client,
                from_server,
                reason,
            } => self.spawn(|s| async move { s.kick(client, from_server, &reason).await }),
            Action::Ban {
                client,
                reason,
                duration_seconds,
            } => self.spawn(|s| async move { s.ban(client, &reason, duration_seconds).await }),
            Action::MoveClient { client, channel } => {
                self.spawn(|s| async move { s.move_client(client, channel).await });
            }
            Action::SetRole { fingerprint, role } => {
                self.spawn(|s| async move { s.set_role(&fingerprint, role).await });
            }
            Action::LoadApprovals => {
                self.spawn(|s| async move { s.load_approvals().await });
            }
            Action::DecideApproval { fingerprint, allow } => {
                self.spawn(|s| async move { s.decide_approval(&fingerprint, allow).await });
            }
            // Der Schluessel geht vor dem Verbinden in die eigene Datei; das
            // ist ein kurzer Schreibzugriff auf der Platte, kein Netz.
            Action::TrustHostKey {
                host,
                offered,
                options,
            } => match self.session.trust_host_key(&host, &offered) {
                Ok(()) => self.spawn(|s| async move { s.connect(options).await }),
                Err(e) => self.local.push_back(EventKind::Error(Failure::Text(
                    t!("link.remember_key_failed", error = e).into_owned(),
                ))),
            },
            // Alles Uebrige ist Inhalt; `is_content` haelt die Liste.
            content => {
                debug_assert!(content.is_content(), "{content:?}");
                self.perform_content(content);
            }
        }
    }
}

/// Wartet auf einen freien Platz und faehrt dann die Uebertragung; wer
/// vorher abbricht, belegt keinen.
async fn queued<F>(
    session: Session,
    slots: Arc<tokio::sync::Semaphore>,
    transfer: Transfer,
    run: impl FnOnce(Session, Transfer) -> F,
) where
    F: Future<Output = Result<(), echo_core::TransferError>>,
{
    let Ok(_slot) = slots.acquire_owned().await else {
        return;
    };
    if transfer.progress.is_cancelled() {
        return;
    }
    transfer.set_state(TransferState::Running);
    let outcome = run(session, transfer.clone()).await;
    transfer.set_state(match outcome {
        Ok(()) => TransferState::Done,
        Err(e) => TransferState::Failed(crate::texts::transfer_error(&e)),
    });
}

fn fail_all(images: &[CheckedImage], reason: &str) {
    for (_, transfer, _) in images {
        transfer.set_state(TransferState::Failed(reason.into()));
    }
}

/// Ein geprueftes Bild mit seinen Massen, bereit zum Hochladen.
type CheckedImage = (PathBuf, Transfer, (u32, u32));

/// Prueft jedes Bild abseits der UI; was kein Bild ist, wird als
/// gescheitert gemeldet und faellt heraus.
async fn check_post_images(
    failures: &mpsc::Sender<EventKind>,
    images: Vec<(PathBuf, Transfer)>,
) -> Vec<CheckedImage> {
    let mut checked = Vec::with_capacity(images.len());
    for (path, transfer) in images {
        let outcome = match tokio::task::spawn_blocking({
            let path = path.clone();
            move || check_image(&path)
        })
        .await
        {
            Ok(Ok(size)) => Ok(size),
            Ok(Err(refusal)) => Err(refusal.to_string()),
            Err(e) => Err(e.to_string()),
        };
        match outcome {
            Ok(size) => checked.push((path, transfer, size)),
            Err(e) => report_failure(failures, &path, &transfer, &e),
        }
    }
    checked
}

/// Laedt gepruefte Bilder eines Posts (`comment` 0) oder Kommentars der
/// Reihe nach hoch.
async fn upload_post_images(
    session: &Session,
    failures: &mpsc::Sender<EventKind>,
    target: (i64, i64),
    images: Vec<CheckedImage>,
) {
    for (path, transfer, size) in images {
        transfer.set_state(TransferState::Running);
        match session
            .upload_post_image(target, &path, size, &transfer.progress)
            .await
        {
            Ok(()) => transfer.set_state(TransferState::Done),
            Err(e) => report_failure(
                failures,
                &path,
                &transfer,
                &crate::texts::transfer_error(&e),
            ),
        }
    }
}

fn report_failure(failures: &mpsc::Sender<EventKind>, path: &Path, transfer: &Transfer, e: &str) {
    transfer.set_state(TransferState::Failed(e.to_owned()));
    let _ = failures.send(EventKind::Error(Failure::Text(format!(
        "„{}“: {e}",
        path.file_name().unwrap_or_default().to_string_lossy()
    ))));
}
