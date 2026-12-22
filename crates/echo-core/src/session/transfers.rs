//! Dateien und Chatbilder ueber die Datenverbindung (echo-20, echo-166,
//! echo-178). Zuerst fragt der Steuerkanal nach einer Eintrittskarte, dann
//! traegt eine eigene Verbindung die Bytes. Fehler kommen als Wert zurueck;
//! den Toast zeigt die Oberflaeche, die weiss, wozu die Uebertragung war.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use echo_protocol::{ChatScope, ImageFormat, Message, ProfilePart};
use tokio::io::AsyncReadExt;

use super::Session;
use super::commands::{FileListing, refusal};
use super::data_connection::{self, DataTarget, RemoteRead, TransferError, TransferProgress};
use super::remote_file::RemoteFile;
use crate::AvatarChange;
use crate::chat::ChatArchive;
use crate::events::EventKind;

/// Was eine Eintrittskarte verspricht.
struct Ticket {
    token: String,
    name: String,
    size: u64,
    file_id: Option<String>,
}

/// Wohin Videos aus Chat und Timeline kommen (echo-386): ein gewoehnlicher
/// Ordner im Dateibereich, der bei Bedarf entsteht.
const VIDEO_FOLDER: &str = "Videos";

impl Session {
    /// Wie schnell Dateien hochgehen duerfen, in Bytes je Sekunde; 0 ist
    /// unbegrenzt (echo-132).
    #[must_use]
    pub fn upload_limit(&self) -> u64 {
        self.shared.upload_limit.load(Ordering::Relaxed)
    }

    /// Gilt auch fuer laufende Uebertragungen, ab dem naechsten Block.
    pub fn set_upload_limit(&self, bytes_per_second: u64) {
        self.shared
            .upload_limit
            .store(bytes_per_second, Ordering::Relaxed);
    }

    /// Laedt eine Datei in einen Ordner des Dateibereichs; der Name ist der
    /// der Datei. Fertig ist sie, wenn der Server sie uebernommen hat.
    pub async fn upload(
        &self,
        folder: &str,
        path: &Path,
        progress: &TransferProgress,
    ) -> Result<(), TransferError> {
        let name = file_name(path)?;
        self.upload_as(folder, name, path, progress).await.map(drop)
    }

    /// Laedt ein Video fuer Chat oder Timeline in den Ordner
    /// [`VIDEO_FOLDER`] und liefert seine Kennung (echo-386). Ist der Name
    /// dort vergeben, bekommt es eine Nummer.
    pub async fn upload_video(
        &self,
        path: &Path,
        progress: &TransferProgress,
    ) -> Result<String, TransferError> {
        let taken = self.video_names().await?;
        let name = free_name(&file_name(path)?, &taken);
        self.upload_as(VIDEO_FOLDER, name, path, progress).await
    }

    /// Laedt das Standbild eines Videos hoch und liefert seine Kennung.
    pub async fn upload_video_poster(
        &self,
        path: &Path,
        (width, height): (u32, u32),
    ) -> Result<String, TransferError> {
        self.upload_portrait(path, |size| Message::RequestVideoPoster {
            size,
            width,
            height,
        })
        .await
    }

    /// Was im Ordner der Videos liegt; legt ihn an, wenn er fehlt.
    async fn video_names(&self) -> Result<Vec<String>, TransferError> {
        let names = |listing: FileListing| listing.entries.into_iter().map(|e| e.name).collect();
        if let Ok(listing) = self.list_files(VIDEO_FOLDER).await {
            return Ok(names(listing));
        }
        let created = self
            .confirm(Message::CreateFolder {
                folder: String::new(),
                name: VIDEO_FOLDER.to_owned(),
            })
            .await;
        // Legt ihn gerade jemand anderes an, scheitert nur das Anlegen.
        match self.list_files(VIDEO_FOLDER).await {
            Ok(listing) => Ok(names(listing)),
            Err(error) => Err(created.err().unwrap_or(TransferError::Request(error))),
        }
    }

    async fn upload_as(
        &self,
        folder: &str,
        name: String,
        path: &Path,
        progress: &TransferProgress,
    ) -> Result<String, TransferError> {
        let size = file_size(path).await.ok_or(TransferError::MissingFile)?;
        let ticket = self
            .ticket(Message::RequestUpload {
                folder: folder.to_owned(),
                name,
                size,
            })
            .await?;
        data_connection::upload(
            &self.data_target()?,
            &ticket.token,
            path,
            progress,
            &self.shared.upload_limit,
        )
        .await?;
        Ok(ticket.file_id.unwrap_or_default())
    }

    /// Laedt eine Datei nach `target`; erst am Ende liegt sie dort.
    pub async fn download(
        &self,
        file_id: &str,
        target: &Path,
        progress: &TransferProgress,
    ) -> Result<(), TransferError> {
        let ticket = self.download_ticket(file_id, 0, false).await?;
        data_connection::download(
            &self.data_target()?,
            &ticket.token,
            target,
            ticket.size,
            progress,
        )
        .await
    }

    /// Oeffnet eine Datei zum direkten Lesen ab `offset` (echo-178), fuer
    /// Kino und Bildbetrachter. Wer vorher auflegt, bricht nichts ab.
    pub async fn open_file(&self, file_id: &str, offset: u64) -> Result<RemoteRead, TransferError> {
        let ticket = self.download_ticket(file_id, offset, true).await?;
        data_connection::open_read(
            &self.data_target()?,
            &ticket.token,
            ticket.size.saturating_sub(offset),
        )
        .await
    }

    /// Eine Datei des Servers als `Read + Seek` fuer Demuxer, die blockierend
    /// lesen; `size` steht im Eintrag der Dateiliste.
    pub fn remote_file(&self, file_id: &str, size: u64) -> Result<RemoteFile, TransferError> {
        let runtime = self
            .live()
            .ok_or(TransferError::NotConnected)?
            .runtime
            .clone();
        Ok(RemoteFile::new(self.clone(), runtime, file_id, size))
    }

    /// Laedt ein Bild fuer den Chat hoch und liefert seine Kennung; `target`
    /// ist bei privaten Nachrichten der Empfaenger. Die Masse misst der
    /// Aufrufer, der die Bilder kennt. Sichtbar wird es erst mit der
    /// Nachricht, die die Kennung nennt (echo-345).
    pub async fn send_image(
        &self,
        scope: ChatScope,
        target: u16,
        path: &Path,
        size: (u32, u32),
        progress: &TransferProgress,
    ) -> Result<String, TransferError> {
        let bytes = file_size(path).await.ok_or(TransferError::MissingImage)?;
        if sniff(path).await.is_none() {
            return Err(TransferError::NotAnImage);
        }
        let ticket = self
            .ticket(Message::RequestChatImage {
                scope,
                target,
                size: bytes,
                width: size.0,
                height: size.1,
            })
            .await?;
        // Vor dem Hochladen: die Nachricht kann schneller zurueck sein als
        // die Quittung der Datenverbindung, und das eigene Bild soll nicht
        // vom Server zurueckgeholt werden.
        if let Some(cache) = &self.shared.config.image_cache {
            // Ohne Kopie holt der Lader es spaeter vom Server.
            let _ = cache.adopt(&ticket.name, path);
        }
        data_connection::upload(
            &self.data_target()?,
            &ticket.token,
            path,
            progress,
            &self.shared.upload_limit,
        )
        .await?;
        Ok(ticket.name)
    }

    /// Legt ein eigenes Emoji an oder ersetzt sein Bild (echo-284); die neue
    /// Liste kommt als `Emojis`.
    pub async fn upload_emoji(
        &self,
        name: &str,
        path: &Path,
        size: (u32, u32),
        progress: &TransferProgress,
    ) -> Result<(), TransferError> {
        let bytes = file_size(path).await.ok_or(TransferError::MissingImage)?;
        if sniff(path).await.is_none() {
            return Err(TransferError::NotAnImage);
        }
        let ticket = self
            .ticket(Message::RequestEmojiUpload {
                name: name.to_owned(),
                size: bytes,
                width: size.0,
                height: size.1,
            })
            .await?;
        if let Some(cache) = &self.shared.config.image_cache {
            // Ohne Kopie holt der Lader es spaeter vom Server.
            let _ = cache.adopt(&ticket.name, path);
        }
        data_connection::upload(
            &self.data_target()?,
            &ticket.token,
            path,
            progress,
            &self.shared.upload_limit,
        )
        .await
    }

    /// Speichert das eigene Profil (echo-372): Farbe und Text, dann das
    /// Bild. Das Ergebnis kommt als `ProfileSaved`.
    pub async fn save_profile(&self, color: Option<[u8; 3]>, bio: String, avatar: AvatarChange) {
        let mut saved = self.confirm(Message::SetProfile { color, bio }).await;
        if saved.is_ok() {
            saved = match avatar {
                AvatarChange::Keep => Ok(()),
                AvatarChange::Remove => {
                    self.confirm(Message::RemoveProfilePart {
                        fingerprint: self.own_fingerprint().to_owned(),
                        part: ProfilePart::Avatar,
                    })
                    .await
                }
                AvatarChange::Set { path, side } => self
                    .upload_portrait(&path, |size| Message::RequestAvatarUpload {
                        size,
                        width: side,
                        height: side,
                    })
                    .await
                    .map(drop),
            };
        }
        self.publish(EventKind::ProfileSaved(saved));
    }

    /// Setzt oder entfernt das Bild des Servers (echo-379). Das Ergebnis
    /// kommt als `ServerPictureSaved`.
    pub async fn save_server_picture(&self, change: AvatarChange) {
        let saved = match change {
            AvatarChange::Keep => Ok(()),
            AvatarChange::Remove => self.confirm(Message::RemoveServerPicture).await,
            AvatarChange::Set { path, side } => self
                .upload_portrait(&path, |size| Message::RequestServerPictureUpload {
                    size,
                    width: side,
                    height: side,
                })
                .await
                .map(drop),
        };
        self.publish(EventKind::ServerPictureSaved(saved));
    }

    async fn confirm(&self, request: Message) -> Result<(), TransferError> {
        match self.ask(request).await {
            Ok(Message::Reply { ok: true, .. }) => Ok(()),
            Ok(other) => Err(TransferError::Request(refusal(other))),
            Err(error) => Err(TransferError::Request(error)),
        }
    }

    /// `request` macht aus der Groesse der Datei die Anfrage; zurueck kommt
    /// die Kennung des Bildes.
    async fn upload_portrait(
        &self,
        path: &Path,
        request: impl FnOnce(u64) -> Message,
    ) -> Result<String, TransferError> {
        let bytes = file_size(path).await.ok_or(TransferError::MissingImage)?;
        let ticket = self.ticket(request(bytes)).await?;
        if let Some(cache) = &self.shared.config.image_cache {
            // Ohne Kopie holt der Lader es spaeter vom Server.
            let _ = cache.adopt(&ticket.name, path);
        }
        data_connection::upload(
            &self.data_target()?,
            &ticket.token,
            path,
            &TransferProgress::default(),
            &self.shared.upload_limit,
        )
        .await?;
        Ok(ticket.name)
    }

    /// Ein Bild an einen eigenen Post (echo-285) oder, mit `comment`
    /// ungleich 0, an einen eigenen Kommentar (echo-293); der Post kommt
    /// danach als `PostChanged` mit dem Bild.
    pub async fn upload_post_image(
        &self,
        (post, comment): (i64, i64),
        path: &Path,
        size: (u32, u32),
        progress: &TransferProgress,
    ) -> Result<(), TransferError> {
        let bytes = file_size(path).await.ok_or(TransferError::MissingImage)?;
        if sniff(path).await.is_none() {
            return Err(TransferError::NotAnImage);
        }
        let ticket = self
            .ticket(Message::RequestPostImage {
                post,
                comment,
                size: bytes,
                width: size.0,
                height: size.1,
            })
            .await?;
        if let Some(cache) = &self.shared.config.image_cache {
            // Ohne Kopie holt der Lader es spaeter vom Server.
            let _ = cache.adopt(&ticket.name, path);
        }
        data_connection::upload(
            &self.data_target()?,
            &ticket.token,
            path,
            progress,
            &self.shared.upload_limit,
        )
        .await
    }

    /// Holt ein Chatbild aus seinem Archiv nach `target`.
    pub async fn download_image(
        &self,
        archive: &ChatArchive,
        image_id: &str,
        target: &Path,
    ) -> Result<(), TransferError> {
        let archive = archive.to_wire().ok_or(TransferError::NoArchive)?;
        let ticket = self
            .ticket(Message::RequestImageDownload {
                archive,
                image_id: image_id.to_owned(),
            })
            .await?;
        data_connection::download(
            &self.data_target()?,
            &ticket.token,
            target,
            ticket.size,
            &TransferProgress::new(),
        )
        .await
    }

    async fn download_ticket(
        &self,
        file_id: &str,
        offset: u64,
        stream: bool,
    ) -> Result<Ticket, TransferError> {
        self.ticket(Message::RequestDownload {
            file_id: file_id.to_owned(),
            offset,
            stream,
        })
        .await
    }

    async fn ticket(&self, request: Message) -> Result<Ticket, TransferError> {
        match self.ask(request).await.map_err(TransferError::Request)? {
            Message::TransferTicket {
                token,
                name,
                size,
                file_id,
            } => Ok(Ticket {
                token,
                name,
                size,
                file_id,
            }),
            answer => Err(TransferError::Request(refusal(answer))),
        }
    }

    pub(super) fn data_target(&self) -> Result<DataTarget, TransferError> {
        let live = self.live().ok_or(TransferError::NotConnected)?;
        Ok(DataTarget {
            address: live.connection.remote_address(),
            host: live.host.clone(),
            fingerprint: self.host_fingerprint(),
            traffic: Arc::clone(&live.traffic),
        })
    }
}

fn file_name(path: &Path) -> Result<String, TransferError> {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or(TransferError::MissingFile)
}

/// `clip.mp4`, sonst `clip (2).mp4` und so weiter; der Server vergleicht ohne
/// Gross und Klein.
fn free_name(name: &str, taken: &[String]) -> String {
    let taken: HashSet<String> = taken.iter().map(|n| n.to_lowercase()).collect();
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem, format!(".{extension}")),
        _ => (name, String::new()),
    };
    std::iter::once(name.to_owned())
        .chain((2..=u32::MAX).map(|n| format!("{stem} ({n}){extension}")))
        .find(|candidate| !taken.contains(&candidate.to_lowercase()))
        .unwrap_or_else(|| name.to_owned())
}

async fn file_size(path: &Path) -> Option<u64> {
    tokio::fs::metadata(path)
        .await
        .ok()
        .filter(std::fs::Metadata::is_file)
        .map(|m| m.len())
}

/// Erkennt das Bild an seinen ersten Bytes, wie der Server.
async fn sniff(path: &Path) -> Option<ImageFormat> {
    let mut file = tokio::fs::File::open(path).await.ok()?;
    let mut head = [0u8; ImageFormat::HEADER_BYTES];
    let mut filled = 0;
    while filled < head.len() {
        match file.read(&mut head[filled..]).await.ok()? {
            0 => break,
            read => filled += read,
        }
    }
    ImageFormat::sniff(&head[..filled])
}

#[cfg(test)]
mod tests {
    use super::free_name;

    #[test]
    fn taken_names_get_a_number() {
        let taken = ["Clip.mp4".to_owned(), "clip (2).MP4".to_owned()];
        assert_eq!(free_name("raid.mp4", &taken), "raid.mp4");
        assert_eq!(free_name("clip.mp4", &taken), "clip (3).mp4");
        assert_eq!(free_name("clip", &["clip".to_owned()]), "clip (2)");
        assert_eq!(free_name(".mp4", &[".mp4".to_owned()]), ".mp4 (2)");
    }
}
