//! Bilder fuer den Chat pruefen, bevor sie hochgehen (wie `SendImages` im
//! C#-Client): eine Datei, nicht zu gross, eins der erlaubten Formate, und
//! ihre Masse, damit der Verlauf beim Empfaenger Platz laesst. Laeuft auf
//! einem Hintergrund-Thread, weil Pfade auf einem NAS langsam sein koennen.

use std::io::Read as _;
use std::path::{Path, PathBuf};

use echo_protocol::{ImageFormat, Wire};
use rust_i18n::t;

/// Warum ein Bild nicht in den Chat darf. Der Text steht so im Chat.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ImageRefusal {
    #[error("{}", t!("chat_images.folder"))]
    Folder,
    #[error("{}", t!("chat_images.missing"))]
    Missing,
    #[error("{}", t!("chat_images.too_large"))]
    TooLarge,
    #[error("{}", t!("chat_images.not_an_image"))]
    NotAnImage,
}

/// Breite und Hoehe von `path`, wenn es als Chatbild taugt.
pub fn check_image(path: &Path) -> Result<(u32, u32), ImageRefusal> {
    let meta = std::fs::metadata(path).map_err(|_| ImageRefusal::Missing)?;
    if meta.is_dir() {
        return Err(ImageRefusal::Folder);
    }
    if meta.len() > Wire::MAX_CHAT_IMAGE_BYTES {
        return Err(ImageRefusal::TooLarge);
    }
    let (width, height) = image::ImageReader::open(path)
        .map_err(|_| ImageRefusal::Missing)?
        .with_guessed_format()
        .map_err(|_| ImageRefusal::NotAnImage)?
        .into_dimensions()
        .map_err(|_| ImageRefusal::NotAnImage)?;
    let fits = |side: u32| (1..=Wire::MAX_CHAT_IMAGE_SIDE).contains(&side);
    if !fits(width) || !fits(height) {
        return Err(ImageRefusal::NotAnImage);
    }
    Ok((width, height))
}

/// Eine Kopie mit passender Endung in `dir`: der Cache speichert ohne
/// Endung, der Bildbetrachter des Systems braucht eine.
pub fn viewable_copy(cached: &Path, dir: &Path) -> std::io::Result<PathBuf> {
    let mut head = [0u8; ImageFormat::HEADER_BYTES];
    let read = std::fs::File::open(cached)?.read(&mut head)?;
    let ext = match ImageFormat::sniff(&head[..read]) {
        Some(ImageFormat::Png) => "png",
        Some(ImageFormat::Jpeg) => "jpg",
        Some(ImageFormat::Gif) => "gif",
        Some(ImageFormat::WebP) => "webp",
        Some(ImageFormat::Bmp) => "bmp",
        None => {
            return Err(std::io::Error::other(
                t!("chat_images.not_an_image").into_owned(),
            ));
        }
    };
    let name = cached.file_name().unwrap_or_default().to_string_lossy();
    std::fs::create_dir_all(dir)?;
    let target = dir.join(format!("{name}.{ext}"));
    std::fs::copy(cached, &target)?;
    Ok(target)
}

/// So klein wird ein Bild vor dem Weichzeichnen; unscharf ist es ohnehin.
const BACKDROP_SIDE: u32 = 96;
/// Wie stark weichgezeichnet wird, in Pixeln des verkleinerten Bildes.
const BACKDROP_SIGMA: f32 = 8.0;

/// Ein stark weichgezeichnetes, kleines Abbild von `image` als PNG in
/// `dir`: der Hintergrund der Galerie. GPUI kennt keinen Filter hinter
/// Elementen, also wird das Bild selbst zum unscharfen Hintergrund.
pub fn backdrop(image: &Path, dir: &Path) -> Result<PathBuf, String> {
    let name = image.file_name().unwrap_or_default().to_string_lossy();
    let target = dir.join(format!("{name}-unscharf.png"));
    if target.is_file() {
        return Ok(target);
    }
    let picture = image::ImageReader::open(image)
        .map_err(|e| e.to_string())?
        .with_guessed_format()
        .map_err(|e| e.to_string())?
        .decode()
        .map_err(|e| e.to_string())?;
    let small = picture.thumbnail(BACKDROP_SIDE, BACKDROP_SIDE).to_rgba8();
    let blurred = image::imageops::blur(&small, BACKDROP_SIGMA);
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    blurred.save(&target).map_err(|e| e.to_string())?;
    Ok(target)
}

/// Die Meldung im Chat: "„bild.png“: Grund".
#[must_use]
pub fn refusal_line(path: &Path, refusal: &ImageRefusal) -> String {
    let name = path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
    t!("chat_images.refusal_line", name = name, refusal = refusal).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(dir: &Path, name: &str, w: u32, h: u32) -> std::path::PathBuf {
        let path = dir.join(name);
        let file = std::fs::File::create(&path).unwrap();
        let mut encoder = png::Encoder::new(file, w, h);
        encoder.set_color(png::ColorType::Rgba);
        let mut writer = encoder.write_header().unwrap();
        let pixels = vec![0u8; (w * h * 4) as usize];
        writer.write_image_data(&pixels).unwrap();
        path
    }

    #[test]
    fn a_png_reports_its_size() {
        let dir = tempfile::tempdir().unwrap();
        let path = png(dir.path(), "a.png", 7, 3);
        assert_eq!(check_image(&path), Ok((7, 3)));
    }

    #[test]
    fn folders_missing_files_and_text_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(check_image(dir.path()), Err(ImageRefusal::Folder));
        assert_eq!(
            check_image(&dir.path().join("weg.png")),
            Err(ImageRefusal::Missing)
        );
        let text = dir.path().join("notiz.png");
        std::fs::write(&text, "kein Bild").unwrap();
        assert_eq!(check_image(&text), Err(ImageRefusal::NotAnImage));
    }

    #[test]
    fn large_files_are_refused_before_reading() {
        let dir = tempfile::tempdir().unwrap();
        let big = dir.path().join("gross.png");
        let file = std::fs::File::create(&big).unwrap();
        file.set_len(Wire::MAX_CHAT_IMAGE_BYTES + 1).unwrap();
        assert_eq!(check_image(&big), Err(ImageRefusal::TooLarge));
    }

    #[test]
    fn the_viewer_gets_a_copy_with_extension() {
        let dir = tempfile::tempdir().unwrap();
        let cached = dir.path().join("ab12");
        std::fs::copy(png(dir.path(), "x.png", 2, 2), &cached).unwrap();
        let copy = viewable_copy(&cached, &dir.path().join("ansehen")).unwrap();
        assert_eq!(copy.file_name().unwrap(), "ab12.png");
        std::fs::write(&cached, "text").unwrap();
        assert!(viewable_copy(&cached, dir.path()).is_err());
    }

    #[test]
    fn the_backdrop_is_small_and_cached() {
        let dir = tempfile::tempdir().unwrap();
        let picture = png(dir.path(), "gross.png", 400, 200);
        let out = dir.path().join("hinten");
        let blurred = backdrop(&picture, &out).unwrap();
        let (w, h) = image::image_dimensions(&blurred).unwrap();
        assert_eq!((w, h), (96, 48));
        assert_eq!(backdrop(&picture, &out).unwrap(), blurred, "aus dem Cache");
        std::fs::write(dir.path().join("text"), "kein Bild").unwrap();
        assert!(backdrop(&dir.path().join("text"), &out).is_err());
    }

    #[test]
    fn the_line_names_the_file() {
        crate::locale::german_for_tests();
        let line = refusal_line(Path::new("x/bild.png"), &ImageRefusal::Folder);
        assert_eq!(
            line,
            "„bild.png“: Ordner lassen sich nicht in den Chat schicken."
        );
    }
}
