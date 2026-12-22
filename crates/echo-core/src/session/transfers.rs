//! Dateien und Chatbilder ueber die Datenverbindung (echo-20, echo-166,
//! echo-178). Zuerst fragt der Steuerkanal nach einer Eintrittskarte, dann
//! traegt eine eigene Verbindung die Bytes. Fehler kommen als Wert zurueck;
//! den Toast zeigt die Oberflaeche, die weiss, wozu die Uebertragung war.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use echo_protocol::{ChatScope, ImageFormat, Message, ProfilePart};
use tokio::io::AsyncReadExt;

use super::Session;
use super::commands::refusal;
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
}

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
        channel: u64,
        folder: &str,
        path: &Path,
        progress: &TransferProgress,
    ) -> Result<(), TransferError> {
        let size = file_size(path).await.ok_or(TransferError::MissingFile)?;
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .ok_or(TransferError::MissingFile)?;
        let ticket = self
            .ticket(Message::RequestUpload {
                channel,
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
        .await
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
                AvatarChange::Set { path, side } => {
                    self.upload_portrait(&path, |size| Message::RequestAvatarUpload {
                        size,
                        width: side,
                        height: side,
                    })
                    .await
                }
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
            AvatarChange::Set { path, side } => {
                self.upload_portrait(&path, |size| Message::RequestServerPictureUpload {
                    size,
                    width: side,
                    height: side,
                })
                .await
            }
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

    /// `request` macht aus der Groesse der Datei die Anfrage.
    async fn upload_portrait(
        &self,
        path: &Path,
        request: impl FnOnce(u64) -> Message,
    ) -> Result<(), TransferError> {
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
        .await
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
            Message::TransferTicket { token, name, size } => Ok(Ticket { token, name, size }),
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
