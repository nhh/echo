//! Verkleinerte Kopien der Chatbilder (echo-306). Kacheln in Chat und
//! Timeline zeigen nur diese: ein Foto mit 4000×3000 Pixeln belegt
//! dekodiert 48 MB, seine Kopie mit hoechstens [`THUMB_SIDE`] Pixeln
//! Kantenlaenge rund 1 MB. Das volle Bild laedt nur der Betrachter.
//!
//! GIFs bleiben, wie sie sind: eine verkleinerte Kopie liefe nicht mehr.

use std::path::{Path, PathBuf};

/// Laengste Kante der Kopie in Pixeln; reicht fuer die groesste Kachel
/// (eine Karte der Timeline) bei doppelter Skalierung.
pub const THUMB_SIDE: u32 = 640;

/// Endung der Kopie neben dem Original im Cache.
const THUMB_SUFFIX: &str = ".klein.png";

/// Wo die Kopie zu `full` liegt oder liegen wird.
#[must_use]
pub fn thumbnail_path(full: &Path) -> PathBuf {
    let mut name = full.file_name().unwrap_or_default().to_os_string();
    name.push(THUMB_SUFFIX);
    full.with_file_name(name)
}

/// Das Original zu einer Kopie; alles andere ist schon das Original.
#[must_use]
pub fn full_path(shown: &Path) -> PathBuf {
    shown
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_suffix(THUMB_SUFFIX))
        .map_or_else(|| shown.to_owned(), |n| shown.with_file_name(n))
}

/// Ob die Datei ein GIF ist; der Cache speichert ohne Endung, also
/// entscheidet die Signatur.
#[must_use]
pub fn is_gif(path: &Path) -> bool {
    use std::io::Read as _;
    let mut head = [0u8; 6];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut head))
        .is_ok_and(|()| head.starts_with(b"GIF8"))
}

/// Legt die Kopie zu `full` an. Dekodiert das ganze Bild, also nur ausserhalb
/// des UI-Threads aufrufen.
pub fn make_thumbnail(full: &Path) -> Result<(), String> {
    let picture = image::ImageReader::open(full)
        .map_err(|e| e.to_string())?
        .with_guessed_format()
        .map_err(|e| e.to_string())?
        .decode()
        .map_err(|e| e.to_string())?;
    let small = if picture.width().max(picture.height()) > THUMB_SIDE {
        picture.thumbnail(THUMB_SIDE, THUMB_SIDE)
    } else {
        picture
    };
    small
        .to_rgba8()
        .save_with_format(thumbnail_path(full), image::ImageFormat::Png)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(path: &Path, w: u32, h: u32) {
        image::RgbaImage::from_pixel(w, h, image::Rgba([200, 80, 40, 255]))
            .save_with_format(path, image::ImageFormat::Png)
            .unwrap();
    }

    #[test]
    fn paths_go_back_and_forth() {
        let full = Path::new("bilder").join("ab12");
        let thumb = thumbnail_path(&full);
        assert_eq!(thumb, Path::new("bilder").join("ab12.klein.png"));
        assert_eq!(full_path(&thumb), full);
        assert_eq!(full_path(&full), full);
    }

    #[test]
    fn a_large_picture_shrinks_to_the_thumb_side() {
        let dir = tempfile::TempDir::new().unwrap();
        let full = dir.path().join("ab12");
        png(&full, 2000, 1000);
        make_thumbnail(&full).unwrap();
        let small = image::open(thumbnail_path(&full)).unwrap();
        assert_eq!(
            (small.width(), small.height()),
            (THUMB_SIDE, THUMB_SIDE / 2)
        );
    }

    #[test]
    fn a_small_picture_keeps_its_size_and_text_is_refused() {
        let dir = tempfile::TempDir::new().unwrap();
        let full = dir.path().join("cd34");
        png(&full, 30, 20);
        make_thumbnail(&full).unwrap();
        let small = image::open(thumbnail_path(&full)).unwrap();
        assert_eq!((small.width(), small.height()), (30, 20));
        assert!(!is_gif(&full));

        let text = dir.path().join("ef56");
        std::fs::write(&text, "kein Bild").unwrap();
        assert!(make_thumbnail(&text).is_err());
        std::fs::write(&text, "GIF89a").unwrap();
        assert!(is_gif(&text));
    }
}
