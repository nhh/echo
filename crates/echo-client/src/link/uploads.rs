//! Bilder und Videos an Nachrichten, Posts und Kommentaren hochladen.
//! Bilder liegen beim Archiv, Videos im Dateibereich (echo-386); beides
//! wird vorher abseits der UI geprueft.

use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

use echo_core::{Attachments, EventKind, Failure, Session, TransferError};
use echo_protocol::{ChatScope, VideoRefDto, Wire};
use rust_i18n::t;

use super::{ChatTarget, LiveLink};
use crate::chat_images::check_image;
use crate::chat_videos::{CheckedVideo, VideoRefusal, check_video, is_video};
use crate::files::{Transfer, TransferState};

/// Eine Datei auf dem Weg in den Chat oder die Timeline.
type Outgoing = (PathBuf, Transfer);
/// Ein geprueftes Bild mit seinen Massen.
type CheckedImage = (PathBuf, Transfer, (u32, u32));

/// Was die Aufgaben im Hintergrund brauchen.
#[derive(Clone)]
struct Uploader {
    session: Session,
    failures: mpsc::Sender<EventKind>,
    slots: Arc<tokio::sync::Semaphore>,
}

impl LiveLink {
    fn uploader(&self) -> Uploader {
        Uploader {
            session: self.session.clone(),
            failures: self.failures.clone(),
            slots: Arc::clone(&self.transfer_slots),
        }
    }

    /// Legt den Post an, sobald seine Videos oben sind; die Bilder folgen
    /// ihm.
    pub(super) fn create_post(&self, text: String, channel: u64, media: Vec<Outgoing>) {
        let up = self.uploader();
        self.runtime.spawn(async move {
            let Some((images, videos)) = up.prepare(&text, media).await else {
                return;
            };
            let refs = references(&videos);
            match up.session.create_post(&text, channel, refs).await {
                Ok(post) => {
                    finish(&videos);
                    up.post_images((post, 0), images).await;
                }
                Err(_) => fail_all(&images, &videos, &t!("link.post_failed")),
            }
        });
    }

    pub(super) fn comment_post(&self, post: i64, text: String, media: Vec<Outgoing>) {
        let up = self.uploader();
        self.runtime.spawn(async move {
            let Some((images, videos)) = up.prepare(&text, media).await else {
                return;
            };
            let refs = references(&videos);
            match up.session.comment_post(post, &text, refs).await {
                Ok(comment) => {
                    finish(&videos);
                    up.post_images((post, comment), images).await;
                }
                Err(_) => fail_all(&images, &videos, &t!("link.comment_failed")),
            }
        });
    }

    /// Laedt alles nacheinander hoch und schickt dann die eine Nachricht mit
    /// dem, was angekommen ist (echo-345). Erst danach gilt es als fertig,
    /// damit "wird gesendet" so lange steht, bis die Nachricht im Verlauf
    /// erscheinen kann.
    pub(super) fn send_media(&self, target: ChatTarget, media: Vec<Outgoing>) {
        let up = self.uploader();
        self.runtime.spawn(async move {
            let Some((images, videos)) = up.prepare("", media).await else {
                return;
            };
            let images = up.chat_images(&target, images).await;
            if cancelled(images.iter().map(|(_, _, t)| t))
                || (images.is_empty() && videos.is_empty())
            {
                return;
            }
            let attachments = Attachments {
                images: images.iter().map(|(id, _, _)| id.clone()).collect(),
                videos: references(&videos),
            };
            let sent = match target {
                ChatTarget::Channel => up.session.send_channel_message("", &attachments).await,
                ChatTarget::Client(id) => {
                    up.session.send_private_message(id, "", &attachments).await
                }
            };
            let images = images.iter().map(|(_, path, transfer)| (path, transfer));
            let videos = videos.iter().map(|v| (&v.path, &v.transfer));
            for (path, transfer) in images.chain(videos) {
                match &sent {
                    Ok(()) => transfer.set_state(TransferState::Done),
                    Err(e) => up.report(path, transfer, &e.to_string()),
                }
            }
        });
    }

    /// Misst das Bild abseits der UI und laedt es als Emoji hoch.
    pub(super) fn upload_emoji(&self, name: String, path: PathBuf, transfer: Transfer) {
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
}

/// Ein Video, das im Dateibereich angekommen ist, samt seinem Verweis.
struct SentVideo {
    path: PathBuf,
    transfer: Transfer,
    reference: VideoRefDto,
}

impl Uploader {
    /// Prueft alles und laedt die Videos hoch, denn sie muessen da sein,
    /// bevor eine Nachricht auf sie zeigt. `None`, wenn danach nichts zu
    /// senden bleibt: ein leerer Kommentar stuende sonst fuer alle da
    /// (echo-293).
    async fn prepare(
        &self,
        text: &str,
        media: Vec<Outgoing>,
    ) -> Option<(Vec<CheckedImage>, Vec<SentVideo>)> {
        let all: Vec<Transfer> = media.iter().map(|(_, t)| t.clone()).collect();
        let (videos, images): (Vec<_>, Vec<_>) =
            media.into_iter().partition(|(path, _)| is_video(path));
        let images = self.check_images(images).await;
        let videos = self.send_videos(videos).await;
        if cancelled(all.iter()) {
            for transfer in all {
                transfer.set_state(TransferState::Failed(t!("transfer.cancelled").into()));
            }
            return None;
        }
        let nothing = text.trim().is_empty() && images.is_empty() && videos.is_empty();
        (!nothing).then_some((images, videos))
    }

    async fn check_images(&self, images: Vec<Outgoing>) -> Vec<CheckedImage> {
        let mut checked = Vec::with_capacity(images.len());
        for (path, transfer) in images {
            let source = path.clone();
            match off_thread(move || check_image(&source)).await {
                Ok(size) => checked.push((path, transfer, size)),
                Err(e) => self.report(&path, &transfer, &e),
            }
        }
        checked
    }

    async fn send_videos(&self, videos: Vec<Outgoing>) -> Vec<SentVideo> {
        let mut sent = Vec::with_capacity(videos.len());
        for (path, transfer) in videos {
            if transfer.progress.is_cancelled() {
                continue;
            }
            if sent.len() >= Wire::MAX_VIDEOS {
                self.report(&path, &transfer, &VideoRefusal::TooMany.to_string());
                continue;
            }
            match self.send_video(&path, &transfer).await {
                Ok(reference) => sent.push(SentVideo {
                    path,
                    transfer,
                    reference,
                }),
                Err(e) => self.report(&path, &transfer, &e),
            }
        }
        sent
    }

    async fn send_video(&self, path: &Path, transfer: &Transfer) -> Result<VideoRefDto, String> {
        let source = path.to_owned();
        let poster = poster_path(transfer);
        let video: CheckedVideo = off_thread(move || check_video(&source, poster)).await?;
        // Wie jede Datei wartet ein Video auf einen freien Platz: die
        // Leitung bleibt fuer Sprache frei.
        let _slot = self.slots.acquire().await.map_err(|e| e.to_string())?;
        transfer.set_state(TransferState::Running);
        let readable = |e: TransferError| crate::texts::transfer_error(&e);
        let file_id = self
            .session
            .upload_video(path, &transfer.progress)
            .await
            .map_err(readable)?;
        let poster = self
            .session
            .upload_video_poster(video.poster(), video.size)
            .await
            .map_err(readable)?;
        Ok(VideoRefDto {
            file_id,
            width: video.size.0,
            height: video.size.1,
            duration_ms: video.duration_ms,
            poster,
        })
    }

    /// Laedt gepruefte Bilder fuer eine Chatnachricht hoch und liefert ihre
    /// Kennungen.
    async fn chat_images(
        &self,
        target: &ChatTarget,
        images: Vec<CheckedImage>,
    ) -> Vec<(String, PathBuf, Transfer)> {
        let (scope, to) = match target {
            ChatTarget::Channel => (ChatScope::Channel, 0),
            ChatTarget::Client(id) => (ChatScope::Private, *id),
        };
        let mut uploaded = Vec::with_capacity(images.len());
        for (path, transfer, size) in images {
            transfer.set_state(TransferState::Running);
            match self
                .session
                .send_image(scope, to, &path, size, &transfer.progress)
                .await
            {
                Ok(id) => uploaded.push((id, path, transfer)),
                Err(e) => self.report(&path, &transfer, &crate::texts::transfer_error(&e)),
            }
        }
        uploaded
    }

    /// Laedt gepruefte Bilder eines Posts (`comment` 0) oder Kommentars der
    /// Reihe nach hoch.
    async fn post_images(&self, target: (i64, i64), images: Vec<CheckedImage>) {
        for (path, transfer, size) in images {
            transfer.set_state(TransferState::Running);
            match self
                .session
                .upload_post_image(target, &path, size, &transfer.progress)
                .await
            {
                Ok(()) => transfer.set_state(TransferState::Done),
                Err(e) => self.report(&path, &transfer, &crate::texts::transfer_error(&e)),
            }
        }
    }

    /// Meldet einen Fehlschlag im Chat; wer selbst abbricht, weiss es schon.
    fn report(&self, path: &Path, transfer: &Transfer, reason: &str) {
        transfer.set_state(TransferState::Failed(reason.to_owned()));
        if transfer.progress.is_cancelled() {
            return;
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let _ = self.failures.send(EventKind::Error(Failure::Text(format!(
            "„{name}“: {reason}"
        ))));
    }
}

/// Faehrt eine Pruefung abseits von UI und Netz.
async fn off_thread<T: Send + 'static, E: std::fmt::Display + Send + 'static>(
    check: impl FnOnce() -> Result<T, E> + Send + 'static,
) -> Result<T, String> {
    match tokio::task::spawn_blocking(check).await {
        Ok(outcome) => outcome.map_err(|e| e.to_string()),
        Err(e) => Err(e.to_string()),
    }
}

/// Eigene Datei je Lauf und Upload.
fn poster_path(transfer: &Transfer) -> PathBuf {
    std::env::temp_dir().join(format!(
        "echo-standbild-{}-{}.jpg",
        std::process::id(),
        transfer.id
    ))
}

fn cancelled<'a>(mut transfers: impl Iterator<Item = &'a Transfer>) -> bool {
    transfers.any(|t| t.progress.is_cancelled())
}

fn references(videos: &[SentVideo]) -> Vec<VideoRefDto> {
    videos.iter().map(|v| v.reference.clone()).collect()
}

fn finish(videos: &[SentVideo]) {
    for video in videos {
        video.transfer.set_state(TransferState::Done);
    }
}

fn fail_all(images: &[CheckedImage], videos: &[SentVideo], reason: &str) {
    let images = images.iter().map(|(_, transfer, _)| transfer);
    for transfer in images.chain(videos.iter().map(|v| &v.transfer)) {
        transfer.set_state(TransferState::Failed(reason.into()));
    }
}
