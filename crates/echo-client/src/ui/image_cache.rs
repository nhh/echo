//! Ein Bild-Cache, der wieder hergibt (echo-306). Ohne eigenen Cache legt
//! GPUI jedes `img(pfad)` im globalen Asset-Cache ab und gibt es nie frei:
//! jedes je gesehene Chatbild blieb dekodiert im Speicher.
//!
//! Hier merkt sich der Cache, in welchem Frame ein Bild zuletzt gebraucht
//! wurde. [`FrameImageCache::sweep`] laeuft zu Beginn jedes Frames des
//! Hauptfensters und gibt frei, was [`KEEP_FRAMES`] Frames lang niemand
//! gezeichnet hat — etwa das Gespraech von vorhin oder Bilder, die aus dem
//! sichtbaren Bereich gescrollt sind.

use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::{
    App, AppContext as _, Context, Entity, ImageCache, ImageCacheError, RenderImage, Resource,
    RetainAllImageCache, Window,
};

/// So viele Frames ohne Zeichnen bleibt ein Bild, damit kurzes Umschalten
/// nicht neu dekodiert.
const KEEP_FRAMES: u64 = 120;

/// Was jeder Frame braucht, und seit wann nicht mehr.
pub(crate) struct FrameImageCache {
    images: Entity<RetainAllImageCache>,
    last_used: HashMap<Resource, u64>,
    frame: u64,
}

impl FrameImageCache {
    pub(crate) fn new(cx: &mut App) -> Entity<Self> {
        let images = RetainAllImageCache::new(cx);
        cx.new(|_| Self {
            images,
            last_used: HashMap::new(),
            frame: 0,
        })
    }

    /// Ein neuer Frame; was zu lange nicht gezeichnet wurde, wird frei.
    pub(crate) fn sweep(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.frame += 1;
        let stale = stale(&self.last_used, self.frame);
        for resource in stale {
            self.last_used.remove(&resource);
            self.images
                .update(cx, |images, cx| images.remove(&resource, window, cx));
        }
    }
}

/// Was seit mehr als [`KEEP_FRAMES`] Frames vor `frame` niemand brauchte.
fn stale(last_used: &HashMap<Resource, u64>, frame: u64) -> Vec<Resource> {
    last_used
        .iter()
        .filter(|(_, used)| frame.saturating_sub(**used) > KEEP_FRAMES)
        .map(|(resource, _)| resource.clone())
        .collect()
}

impl ImageCache for FrameImageCache {
    fn load(
        &mut self,
        resource: &Resource,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        self.last_used.insert(resource.clone(), self.frame);
        self.images
            .update(cx, |images, cx| images.load(resource, window, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_long_unused_images_are_stale() {
        let fresh = Resource::Path(std::path::Path::new("a").into());
        let old = Resource::Path(std::path::Path::new("b").into());
        let used = HashMap::from([(fresh.clone(), 200), (old.clone(), 10)]);
        assert_eq!(stale(&used, 200 + KEEP_FRAMES), vec![old]);
        assert!(stale(&used, KEEP_FRAMES).is_empty());
    }
}
