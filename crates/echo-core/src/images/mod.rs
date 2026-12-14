//! Bilder im Chat beim Client (echo-166): die Kopien auf der Platte und der
//! Lader, der sie bei Bedarf ueber die Datenverbindung holt.

mod cache;
mod loader;
mod thumbnail;

pub(crate) use cache::PARTIAL_EXTENSION;
pub use cache::{CacheError, ChatImageCache};
pub use loader::{ChatImageLoader, ChatImageState, ImageFailure, RETRY_AFTER};
pub use thumbnail::{THUMB_SIDE, full_path, is_gif, make_thumbnail, thumbnail_path};
