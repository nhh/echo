//! Bilder im Chat beim Client (echo-166): die Kopien auf der Platte und der
//! Lader, der sie bei Bedarf ueber die Datenverbindung holt.

mod cache;
mod loader;

pub(crate) use cache::PARTIAL_EXTENSION;
pub use cache::{CacheError, ChatImageCache};
pub use loader::{ChatImageLoader, ChatImageState, RETRY_AFTER};
