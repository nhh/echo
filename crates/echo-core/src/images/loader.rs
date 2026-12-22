//! Holt Chatbilder erst, wenn jemand nach ihnen fragt (echo-166). Der Chat
//! fragt nur nach den Bildern, die gerade im sichtbaren Bereich liegen — ein
//! langer Verlauf voller GIFs laedt so nur, was man sieht.
//!
//! Hoechstens [`MAX_PARALLEL`] Downloads laufen zugleich. Was scheitert
//! (etwa ohne Verbindung), wird erst nach [`RETRY_AFTER`] wieder versucht.
//! [`ChatImageLoader::request`] ist fuer den UI-Thread und blockiert nie;
//! der Rueckruf `on_change` kommt aus einem Task.
//!
//! Fertig ist ein Bild erst mit seiner verkleinerten Kopie (echo-306);
//! `Ready` nennt den Pfad, den Kacheln zeigen. Was fertig ist, merkt sich
//! der Lader, damit nicht jeder Frame die Platte fragt.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use tokio::sync::Semaphore;

use super::cache::ChatImageCache;
use super::thumbnail::{is_gif, make_thumbnail, thumbnail_path};
use crate::chat::{ChatArchive, ChatImage};
use crate::session::Session;

/// So lange gilt ein Fehlschlag, bevor das Bild neu versucht wird.
pub const RETRY_AFTER: Duration = Duration::from_secs(30);

/// So viele Bilder laden hoechstens zugleich.
const MAX_PARALLEL: usize = 3;

/// Wie es um ein Chatbild steht.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatImageState {
    /// Wird gerade geholt oder wartet darauf.
    Loading,
    /// Was eine Kachel zeigt: die verkleinerte Kopie, bei GIFs das
    /// Original. Das Original liefert [`super::full_path`].
    Ready(PathBuf),
    Failed(ImageFailure),
}

/// Warum ein Chatbild nicht da ist; in Worte setzt es die Oberflaeche
/// (echo-326).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ImageFailure {
    #[error("invalid image id")]
    InvalidId,
    #[error("loading was cancelled")]
    Cancelled,
    /// Ohne Session gibt es nichts zu laden.
    #[error("image not available")]
    Unavailable,
    #[error("{0}")]
    Transfer(crate::TransferError),
    /// Platte oder Dekoder, mit dem Text des Systems.
    #[error("{0}")]
    Local(String),
}

type DownloadFuture = Pin<Box<dyn Future<Output = Result<(), ImageFailure>> + Send>>;
/// Holt ein Bild aus seinem Archiv nach `target`.
type Download = Arc<dyn Fn(ChatArchive, ChatImage, PathBuf) -> DownloadFuture + Send + Sync>;
type Clock = Arc<dyn Fn() -> Instant + Send + Sync>;
type Callback = Arc<dyn Fn() + Send + Sync>;

struct Inner {
    cache: ChatImageCache,
    download: Download,
    runtime: tokio::runtime::Handle,
    slots: Arc<Semaphore>,
    loading: Mutex<HashSet<String>>,
    /// Kennung → gezeigter Pfad der fertigen Bilder.
    ready: Mutex<HashMap<String, PathBuf>>,
    failed: Mutex<HashMap<String, (ImageFailure, Instant)>>,
    now: Clock,
    on_change: Mutex<Option<Callback>>,
}

/// Billig zu klonen; alle Klone teilen Cache und Downloads.
#[derive(Clone)]
pub struct ChatImageLoader {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for ChatImageLoader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChatImageLoader")
            .field("loading", &self.inner.loading.lock().len())
            .finish_non_exhaustive()
    }
}

impl ChatImageLoader {
    /// `download(archive, image, target)` holt ein Bild; die Downloads laufen
    /// auf `runtime`.
    pub fn new<F, Fut>(cache: ChatImageCache, runtime: tokio::runtime::Handle, download: F) -> Self
    where
        F: Fn(ChatArchive, ChatImage, PathBuf) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), ImageFailure>> + Send + 'static,
    {
        Self::with_clock(cache, runtime, download, Instant::now)
    }

    /// Wie [`Self::new`], mit eigener Uhr fuer die Wartezeit nach Fehlern.
    pub fn with_clock<F, Fut>(
        cache: ChatImageCache,
        runtime: tokio::runtime::Handle,
        download: F,
        now: impl Fn() -> Instant + Send + Sync + 'static,
    ) -> Self
    where
        F: Fn(ChatArchive, ChatImage, PathBuf) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), ImageFailure>> + Send + 'static,
    {
        let download: Download = Arc::new(move |archive, image, target| {
            Box::pin(download(archive, image, target)) as DownloadFuture
        });
        Self {
            inner: Arc::new(Inner {
                cache,
                download,
                runtime,
                slots: Arc::new(Semaphore::new(MAX_PARALLEL)),
                loading: Mutex::new(HashSet::new()),
                ready: Mutex::new(HashMap::new()),
                failed: Mutex::new(HashMap::new()),
                now: Arc::new(now),
                on_change: Mutex::new(None),
            }),
        }
    }

    /// Holt die Bilder ueber die Datenverbindung der Session.
    #[must_use]
    pub fn for_session(
        session: &Session,
        cache: ChatImageCache,
        runtime: tokio::runtime::Handle,
    ) -> Self {
        let session = session.clone();
        Self::new(cache, runtime, move |archive, image, target| {
            let session = session.clone();
            async move {
                session
                    .download_image(&archive, &image.id, &target)
                    .await
                    .map_err(ImageFailure::Transfer)
            }
        })
    }

    /// Ein Bild ist fertig geladen oder gescheitert; die UI weckt damit ihre
    /// Frame-Schleife.
    pub fn on_change(&self, callback: impl Fn() + Send + Sync + 'static) {
        *self.inner.on_change.lock() = Some(Arc::new(callback));
    }

    /// Wie es um das Bild steht; stoesst das Laden an, wenn es noch fehlt.
    #[must_use]
    pub fn request(&self, archive: &ChatArchive, image: &ChatImage) -> ChatImageState {
        let inner = &self.inner;
        if let Some(shown) = inner.ready.lock().get(&image.id) {
            return ChatImageState::Ready(shown.clone());
        }
        let Ok(path) = inner.cache.path_of(&image.id) else {
            return ChatImageState::Failed(ImageFailure::InvalidId);
        };
        if let Some(shown) = self.already_shown(&image.id, &path) {
            return ChatImageState::Ready(shown);
        }
        if let Some(failed) = self.recent_failure(&image.id) {
            return ChatImageState::Failed(failed);
        }
        if inner.loading.lock().insert(image.id.clone()) {
            let loader = self.clone();
            let (archive, image) = (archive.clone(), image.clone());
            inner
                .runtime
                .spawn(async move { loader.load(archive, image, path).await });
        }
        ChatImageState::Loading
    }

    /// Das Bild, wenn es schon auf der Platte liegt; laedt nie. Fuer Bilder
    /// eines Servers, mit dem man gerade nicht verbunden ist (echo-379).
    #[must_use]
    pub fn cached(&self, id: &str) -> Option<PathBuf> {
        if let Some(shown) = self.inner.ready.lock().get(id) {
            return Some(shown.clone());
        }
        let path = self.inner.cache.path_of(id).ok()?;
        self.already_shown(id, &path)
    }

    /// Liegen Original und Kopie (oder ein GIF) schon auf der Platte, ist das
    /// Bild ohne Task fertig. Liest hoechstens die Signatur, einmal je Bild.
    fn already_shown(&self, id: &str, full: &Path) -> Option<PathBuf> {
        if !full.is_file() {
            return None;
        }
        let thumb = thumbnail_path(full);
        let shown = if is_gif(full) {
            full.to_owned()
        } else if thumb.is_file() {
            thumb
        } else {
            return None;
        };
        self.inner.ready.lock().insert(id.to_owned(), shown.clone());
        Some(shown)
    }

    /// Der Fehler, solange er juenger ist als [`RETRY_AFTER`]; danach ist er
    /// vergessen.
    fn recent_failure(&self, id: &str) -> Option<ImageFailure> {
        let mut failed = self.inner.failed.lock();
        let (error, at) = failed.get(id)?;
        if (self.inner.now)().saturating_duration_since(*at) < RETRY_AFTER {
            return Some(error.clone());
        }
        failed.remove(id);
        None
    }

    async fn load(&self, archive: ChatArchive, image: ChatImage, target: PathBuf) {
        let inner = &self.inner;
        let id = image.id.clone();
        let mut result = Ok(());
        if !target.is_file() {
            result = self.download(archive, image, &target).await;
        }
        if result.is_ok() {
            result = prepare(target).await.map(|shown| {
                inner.ready.lock().insert(id.clone(), shown);
            });
        }
        if let Err(error) = result {
            inner
                .failed
                .lock()
                .insert(id.clone(), (error, (inner.now)()));
        }
        inner.loading.lock().remove(&id);
        let callback = inner.on_change.lock().clone();
        if let Some(callback) = callback {
            callback();
        }
    }

    async fn download(
        &self,
        archive: ChatArchive,
        image: ChatImage,
        target: &Path,
    ) -> Result<(), ImageFailure> {
        let inner = &self.inner;
        // Die Semaphore wird nie geschlossen; ohne Platz gibt es nur kein Laden.
        let Ok(_slot) = inner.slots.acquire().await else {
            return Err(ImageFailure::Cancelled);
        };
        let Some(dir) = target.parent() else {
            return Err(ImageFailure::InvalidId);
        };
        tokio::fs::create_dir_all(dir)
            .await
            .map_err(|e| ImageFailure::Local(e.to_string()))?;
        (inner.download)(archive, image, target.to_owned()).await
    }
}

/// Legt die Kopie an, ausser bei GIFs, und nennt den Pfad, den Kacheln
/// zeigen. Dekodieren dauert; es laeuft neben der Laufzeit.
async fn prepare(full: PathBuf) -> Result<PathBuf, ImageFailure> {
    tokio::task::spawn_blocking(move || {
        if is_gif(&full) {
            return Ok(full);
        }
        make_thumbnail(&full).map_err(ImageFailure::Local)?;
        Ok(thumbnail_path(&full))
    })
    .await
    .map_err(|e| ImageFailure::Local(e.to_string()))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
    use tokio::sync::{Notify, mpsc};

    fn image(id: &str) -> ChatImage {
        ChatImage {
            id: id.into(),
            width: 10,
            height: 10,
            size: 100,
        }
    }

    fn changes(loader: &ChatImageLoader) -> mpsc::UnboundedReceiver<()> {
        let (tx, rx) = mpsc::unbounded_channel();
        loader.on_change(move || {
            let _ = tx.send(());
        });
        rx
    }

    #[tokio::test]
    async fn the_loader_fetches_each_image_once_and_only_when_asked() {
        let dir = tempfile::TempDir::new().unwrap();
        let cache = ChatImageCache::new(dir.path().join("bilder"));
        let started = Arc::new(AtomicU32::new(0));
        let release = Arc::new(Notify::new());
        let (count, gate) = (Arc::clone(&started), Arc::clone(&release));
        let loader = ChatImageLoader::new(
            cache.clone(),
            tokio::runtime::Handle::current(),
            move |_, _, target| {
                let (count, gate) = (Arc::clone(&count), Arc::clone(&gate));
                async move {
                    count.fetch_add(1, Ordering::SeqCst);
                    gate.notified().await;
                    tokio::fs::write(target, b"GIF89a")
                        .await
                        .map_err(|e| ImageFailure::Local(e.to_string()))
                }
            },
        );
        let mut changed = changes(&loader);
        let archive = ChatArchive::server();
        let picture = image("abc123");

        assert_eq!(loader.request(&archive, &picture), ChatImageState::Loading);
        assert_eq!(loader.request(&archive, &picture), ChatImageState::Loading);
        release.notify_one();
        changed.recv().await.unwrap();

        assert_eq!(
            loader.request(&archive, &picture),
            ChatImageState::Ready(cache.path_of("abc123").unwrap())
        );
        assert_eq!(started.load(Ordering::SeqCst), 1);
        assert!(format!("{loader:?}").contains("loading"));
        assert_eq!(
            loader.request(&archive, &image("../x")),
            ChatImageState::Failed(ImageFailure::InvalidId)
        );
    }

    #[tokio::test]
    async fn a_failed_image_is_tried_again_only_after_a_pause() {
        let dir = tempfile::TempDir::new().unwrap();
        let attempts = Arc::new(AtomicU32::new(0));
        let count = Arc::clone(&attempts);
        let clock = Arc::new(Mutex::new(Instant::now()));
        let now = Arc::clone(&clock);
        let loader = ChatImageLoader::with_clock(
            ChatImageCache::new(dir.path().to_owned()),
            tokio::runtime::Handle::current(),
            move |_, _, _| {
                count.fetch_add(1, Ordering::SeqCst);
                async { Err(ImageFailure::Transfer(crate::TransferError::NotConnected)) }
            },
            move || *now.lock(),
        );
        let mut changed = changes(&loader);
        let (archive, picture) = (ChatArchive::server(), image("dead"));

        let _ = loader.request(&archive, &picture);
        changed.recv().await.unwrap();
        assert_eq!(
            loader.request(&archive, &picture),
            ChatImageState::Failed(ImageFailure::Transfer(crate::TransferError::NotConnected))
        );
        assert_eq!(attempts.load(Ordering::SeqCst), 1);

        *clock.lock() += RETRY_AFTER;
        assert_eq!(loader.request(&archive, &picture), ChatImageState::Loading);
        changed.recv().await.unwrap();
        assert_eq!(attempts.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn no_more_than_three_images_load_at_once() {
        let dir = tempfile::TempDir::new().unwrap();
        let running = Arc::new(AtomicUsize::new(0));
        let most = Arc::new(AtomicUsize::new(0));
        let (now_running, peak) = (Arc::clone(&running), Arc::clone(&most));
        let loader = ChatImageLoader::new(
            ChatImageCache::new(dir.path().to_owned()),
            tokio::runtime::Handle::current(),
            move |_, _, target| {
                let (running, most) = (Arc::clone(&now_running), Arc::clone(&peak));
                async move {
                    let now = running.fetch_add(1, Ordering::SeqCst) + 1;
                    most.fetch_max(now, Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    let written = tokio::fs::write(target, b"GIF89a").await;
                    running.fetch_sub(1, Ordering::SeqCst);
                    written.map_err(|e| ImageFailure::Local(e.to_string()))
                }
            },
        );
        let mut changed = changes(&loader);
        for i in 0..8 {
            let _ = loader.request(&ChatArchive::server(), &image(&format!("a{i}")));
        }
        for _ in 0..8 {
            changed.recv().await.unwrap();
        }
        assert_eq!(most.load(Ordering::SeqCst), MAX_PARALLEL);
    }

    #[tokio::test]
    async fn a_photo_is_ready_with_its_small_copy_and_remembered() {
        let dir = tempfile::TempDir::new().unwrap();
        let cache = ChatImageCache::new(dir.path().join("bilder"));
        let loader = ChatImageLoader::new(
            cache.clone(),
            tokio::runtime::Handle::current(),
            |_, _, target| async move {
                image::RgbaImage::from_pixel(2000, 1000, image::Rgba([1, 2, 3, 255]))
                    .save_with_format(target, image::ImageFormat::Png)
                    .map_err(|e| ImageFailure::Local(e.to_string()))
            },
        );
        let mut changed = changes(&loader);
        let (archive, picture) = (ChatArchive::server(), image("f00d"));
        assert_eq!(loader.request(&archive, &picture), ChatImageState::Loading);
        changed.recv().await.unwrap();

        let thumb = thumbnail_path(&cache.path_of("f00d").unwrap());
        assert_eq!(
            loader.request(&archive, &picture),
            ChatImageState::Ready(thumb.clone())
        );
        // Gemerkt: auch ohne Datei bleibt es fertig, ohne die Platte zu fragen.
        std::fs::remove_file(&thumb).unwrap();
        assert_eq!(
            loader.request(&archive, &picture),
            ChatImageState::Ready(thumb)
        );
    }

    #[tokio::test]
    async fn a_cached_gif_stays_original_even_with_a_stale_thumbnail() {
        let dir = tempfile::TempDir::new().unwrap();
        let cache = ChatImageCache::new(dir.path().join("bilder"));
        let full = cache.path_of("cafe").unwrap();
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(&full, b"GIF89a").unwrap();
        std::fs::write(thumbnail_path(&full), b"stale").unwrap();
        let loader =
            ChatImageLoader::new(cache, tokio::runtime::Handle::current(), |_, _, _| async {
                unreachable!("GIF liegt schon im Cache")
            });
        assert_eq!(
            loader.request(&ChatArchive::server(), &image("cafe")),
            ChatImageState::Ready(full)
        );
    }
}
