//! Die Profilbilder fuer alle Fenster (echo-374). [`Portraits`] ist der
//! gemeinsame Stand als GPUI-Global: so zeichnen auch die Chatspalte und
//! die Leiste am Bildschirmrand Bilder, ohne dass jemand sie durchreicht.
//!
//! GPUI verkleinert ohne Zwischenstufen; 256 Pixel auf 16 flimmern. Darum
//! entsteht je Groesse eine eigene, sauber gerechnete Kopie, genau so gross
//! wie auf dem Bildschirm. Sie bleibt bis zum Ende im Speicher: selbst die
//! groesste belegt nur rund 100 KB.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use echo_core::{ChatArchive, ChatImage, ChatImageLoader, ChatImageState};
use gpui_kit::{
    App, Asset, Global, ImageCacheError, Img, Pixels, RenderImage, Styled as _, Window, img,
};
use image::imageops::FilterType;

/// Wer welches Bild hat und wer es laedt.
#[derive(Default)]
pub(crate) struct Portraits {
    avatars: Arc<HashMap<String, ChatImage>>,
    loader: Option<ChatImageLoader>,
}

impl Global for Portraits {}

/// Uebernimmt den Stand des Clients.
pub(crate) fn install(
    avatars: Arc<HashMap<String, ChatImage>>,
    loader: Option<ChatImageLoader>,
    cx: &mut App,
) {
    cx.set_global(Portraits { avatars, loader });
}

/// Das Bild zu einem Fingerabdruck, sobald es da ist; stoesst das Laden an.
pub(super) fn path(key: &str, cx: &App) -> Option<PathBuf> {
    let portraits = cx.try_global::<Portraits>()?;
    let image = portraits.avatars.get(key)?;
    match portraits
        .loader
        .as_ref()?
        .request(&ChatArchive::server(), image)
    {
        ChatImageState::Ready(path) => Some(path),
        ChatImageState::Loading | ChatImageState::Failed(_) => None,
    }
}

/// Ein Bild aus dem Archiv des Servers; stoesst das Laden an. `None` ohne
/// Verbindung.
pub(super) fn server_image(image: &ChatImage, cx: &App) -> Option<ChatImageState> {
    let loader = cx.try_global::<Portraits>()?.loader.as_ref()?;
    Some(loader.request(&ChatArchive::server(), image))
}

/// Die Datei rund und scharf in `size`.
pub(super) fn round(path: PathBuf, size: Pixels) -> Img {
    img(move |window: &mut Window, cx: &mut App| {
        let pixels = device_side(f32::from(size), window.scale_factor());
        window.use_asset::<Portrait>(&(path.clone(), pixels), cx)
    })
    .size(size)
    .rounded_full()
}

/// Kantenlaenge in Pixeln des Bildschirms.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // Kleine, positive Zahlen.
fn device_side(size: f32, scale: f32) -> u32 {
    (size * scale).round().max(1.0) as u32
}

/// Rechnet eine Datei auf die gebrauchte Groesse, neben dem UI-Thread.
enum Portrait {}

impl Asset for Portrait {
    type Source = (PathBuf, u32);
    type Output = Result<Arc<RenderImage>, ImageCacheError>;

    // `async fn` hielte `App` im Future fest, und das waere nicht `Send`.
    #[allow(clippy::manual_async_fn)]
    fn load(
        (path, side): Self::Source,
        _: &mut App,
    ) -> impl Future<Output = Self::Output> + Send + 'static {
        async move { Ok(Arc::new(scaled(&path, side)?)) }
    }
}

fn scaled(path: &std::path::Path, side: u32) -> Result<RenderImage, ImageCacheError> {
    let bytes = std::fs::read(path)?;
    let picture = image::load_from_memory(&bytes).map_err(|e| ImageCacheError::Image(e.into()))?;
    let mut pixels = picture
        .resize_to_fill(side, side, FilterType::Lanczos3)
        .into_rgba8();
    // GPUI erwartet BGRA.
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Ok(RenderImage::new([image::Frame::new(pixels)]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_have_the_size_of_the_screen_and_swap_the_colors() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.png");
        image::RgbImage::from_pixel(256, 256, image::Rgb([10, 20, 30]))
            .save(&path)
            .unwrap();
        let picture = scaled(&path, device_side(24.0, 1.5)).unwrap();
        assert_eq!(picture.size(0).width.0, 36);
        assert_eq!(picture.as_bytes(0).unwrap()[..4], [30, 20, 10, 255]);
        assert!(scaled(&dir.path().join("fehlt"), 16).is_err());
    }
}
