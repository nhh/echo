//! Ein Bild-Cache, der wieder hergibt (echo-306). Ohne eigenen Cache legt
//! GPUI jedes `img(pfad)` im globalen Asset-Cache ab und gibt es nie frei:
//! jedes je gesehene Chatbild blieb dekodiert im Speicher.
//!
//! Hier merkt sich der Cache, in welchem Frame ein Bild zuletzt gebraucht
//! wurde. [`FrameImageCache::sweep`] laeuft zu Beginn jedes Frames des
//! Hauptfensters und gibt frei, was [`KEEP_FRAMES`] Frames lang niemand
//! gezeichnet hat — etwa das Gespraech von vorhin oder Bilder, die aus dem
//! sichtbaren Bereich gescrollt sind. Animationen spielt [`Animation`] ab,
//! damit nie alle ihre Bilder zugleich im Speicher liegen (echo-380).
//!
//! Dateien zeichnet die Oberflaeche nur ueber [`picture`]. Ein Cache am
//! Elternelement reicht nicht: Drawer und Dialoge haengen nicht darunter, und
//! schwebende Ebenen zeichnet GPUI erst, wenn er schon wieder weg ist.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use gpui_kit::{
    App, AppContext as _, Context, Entity, Global, ImageCache, ImageCacheError, Img, RenderImage,
    Resource, RetainAllImageCache, WeakEntity, Window, img,
};

use super::animation::{Animation, is_animated};

/// So viele Frames ohne Zeichnen bleibt ein Bild, damit kurzes Umschalten
/// nicht neu dekodiert.
const KEEP_FRAMES: u64 = 120;

/// Was jeder Frame braucht, und seit wann nicht mehr.
pub(crate) struct FrameImageCache {
    this: WeakEntity<Self>,
    images: Entity<RetainAllImageCache>,
    /// Je Datei, die gerade gebraucht wird; `None` fuer Standbilder.
    animations: HashMap<Resource, Option<Animation>>,
    last_used: HashMap<Resource, u64>,
    frame: u64,
}

impl FrameImageCache {
    pub(crate) fn new(cx: &mut App) -> Entity<Self> {
        let images = RetainAllImageCache::new(cx);
        let cache = cx.new(|cx| Self {
            this: cx.weak_entity(),
            images,
            animations: HashMap::new(),
            last_used: HashMap::new(),
            frame: 0,
        });
        cx.set_global(SharedCache(cache.clone()));
        cache
    }

    /// Ein neuer Frame; was zu lange nicht gezeichnet wurde, wird frei.
    pub(crate) fn sweep(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.frame += 1;
        let stale = stale(&self.last_used, self.frame);
        for resource in stale {
            self.last_used.remove(&resource);
            if let Some(Some(mut animation)) = self.animations.remove(&resource) {
                animation.free(cx);
            } else {
                self.images
                    .update(cx, |images, cx| images.remove(&resource, window, cx));
            }
        }
    }

    /// Das aktuelle Bild einer Animation; stoesst das naechste an.
    fn play(
        &mut self,
        resource: &Resource,
        window: &Window,
        cx: &mut App,
    ) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        let animation = self.animations.get_mut(resource)?.as_mut()?;
        animation.watch(window.current_view());
        let current = animation.current();
        // Im Hintergrund, etwa waehrend eines Spiels, steht das Bild still.
        let running = window.is_window_active() && !cx.reduce_motion();
        if (current.is_none() || running)
            && let Some((mut steps, due)) = animation.take_steps()
        {
            let (this, resource) = (self.this.clone(), resource.clone());
            animation.wait_with(cx.spawn(async move |cx| {
                let next = steps.recv().await;
                let wait = due.saturating_duration_since(Instant::now());
                cx.background_executor().timer(wait).await;
                let _ = this.update(cx, |cache, cx| {
                    if let Some(Some(animation)) = cache.animations.get_mut(&resource) {
                        animation.advance(next, steps, cx);
                    }
                });
            }));
        }
        current
    }
}

/// Der eine Cache fuer alle Fenster und Ebenen.
struct SharedCache(Entity<FrameImageCache>);

impl Global for SharedCache {}

/// Eine Bilddatei, die nach Gebrauch wieder frei wird.
pub(super) fn picture(path: PathBuf, cx: &App) -> Img {
    match cx.try_global::<SharedCache>() {
        Some(SharedCache(cache)) => img(path).image_cache(cache),
        None => img(path),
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
        let animated = self
            .animations
            .entry(resource.clone())
            .or_insert_with(|| match resource {
                Resource::Path(path) if is_animated(path) => Some(Animation::open(path)),
                _ => None,
            })
            .is_some();
        if animated {
            return self.play(resource, window, cx);
        }
        self.images
            .update(cx, |images, cx| images.load(resource, window, cx))
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::Duration;

    use gpui_kit::{IntoElement, Render, Styled as _, TestAppContext, deferred, div, px};
    use gpui_kit::{ParentElement as _, prelude::FluentBuilder as _};
    use image::codecs::gif::GifEncoder;
    use image::{Delay, Frame, Rgba, RgbaImage};

    use super::*;

    /// Zeigt ein Bild in einer schwebenden Ebene, wie der Bildbetrachter.
    struct Floating {
        cache: Entity<FrameImageCache>,
        shown: Option<PathBuf>,
    }

    impl Render for Floating {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            self.cache.update(cx, |cache, cx| cache.sweep(window, cx));
            div().when_some(self.shown.clone(), |d, path| {
                d.child(deferred(picture(path, cx).size(px(20.0))))
            })
        }
    }

    fn blinking_gif(path: &Path) {
        let mut encoder = GifEncoder::new(std::fs::File::create(path).unwrap());
        for red in [0, 255] {
            let picture = RgbaImage::from_pixel(4, 4, Rgba([red, 0, 0, 255]));
            let delay = Delay::from_numer_denom_ms(20, 1);
            encoder
                .encode_frame(Frame::from_parts(picture, 0, 0, delay))
                .unwrap();
        }
    }

    impl FrameImageCache {
        /// Rotwert des gezeigten Bilds.
        fn red(&self) -> Option<u8> {
            let animation = self.animations.values().next()?.as_ref()?;
            let image = animation.current()?.unwrap();
            assert_eq!(image.frame_count(), 1, "nie die ganze Animation");
            image.as_bytes(0).map(|pixel| pixel[2])
        }
    }

    #[gpui_kit::test]
    fn a_floating_animation_plays_and_is_freed(cx: &mut TestAppContext) {
        const TRIES: usize = 500;
        // Der Dekoder ist ein echter Thread.
        cx.executor().allow_parking();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a");
        blinking_gif(&path);
        let (view, cx) = cx.add_window_view(|_, cx| Floating {
            cache: FrameImageCache::new(cx),
            shown: Some(path),
        });
        cx.update(|window, _| window.activate_window());
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..TRIES {
            cx.run_until_parked();
            seen.extend(view.read_with(cx, |v, cx| v.cache.read(cx).red()));
            if seen.len() == 2 {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
            cx.executor().advance_clock(Duration::from_millis(50));
        }
        assert_eq!(seen, [0, 255].into());

        view.update(cx, |v, _| v.shown = None);
        for _ in 0..=KEEP_FRAMES + 1 {
            view.update(cx, |_, cx| cx.notify());
            cx.run_until_parked();
        }
        view.read_with(cx, |v, cx| {
            let cache = v.cache.read(cx);
            assert!(cache.animations.is_empty() && cache.last_used.is_empty());
        });
    }

    #[test]
    fn only_long_unused_images_are_stale() {
        let fresh = Resource::Path(std::path::Path::new("a").into());
        let old = Resource::Path(std::path::Path::new("b").into());
        let used = HashMap::from([(fresh.clone(), 200), (old.clone(), 10)]);
        assert_eq!(stale(&used, 200 + KEEP_FRAMES), vec![old]);
        assert!(stale(&used, KEEP_FRAMES).is_empty());
    }
}
