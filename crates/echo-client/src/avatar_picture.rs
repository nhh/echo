//! Macht aus einer beliebigen Bilddatei ein Profilbild (echo-373): mittig
//! quadratisch, klein und neu kodiert. Dabei fallen Bewegung und Metadaten
//! wie der Aufnahmeort weg; die Drehung daraus wird vorher angewendet.
//! Dekodieren dauert, also nur ausserhalb des UI-Threads aufrufen.

use std::hash::{DefaultHasher, Hasher as _};
use std::path::{Path, PathBuf};

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, ImageDecoder as _, ImageFormat, ImageReader};

use crate::chat_images::{ImageRefusal, check_image};

/// Kantenlaenge des fertigen Bilds: die groesste Anzeige (80 px) bleibt
/// auch bei dreifacher Skalierung scharf.
pub const AVATAR_SIDE: u32 = 256;
/// Ohne sichtbare Artefakte, aber ein Bruchteil eines PNG.
const JPEG_QUALITY: u8 = 90;

/// Legt das fertige Bild in `dir` ab und nennt seinen Pfad.
pub fn prepare_avatar(source: &Path, dir: &Path) -> Result<PathBuf, ImageRefusal> {
    check_image(source)?;
    let picture = square(&upright(source)?);
    let bytes = encode(&picture).map_err(|_| ImageRefusal::NotAnImage)?;
    // Der Inhalt gibt den Namen: ein neues Bild ist ein neuer Pfad, und
    // die Anzeige haelt nichts Altes fest.
    let mut hasher = DefaultHasher::new();
    hasher.write(&bytes);
    let target = dir.join(format!("{:016x}", hasher.finish()));
    std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(&target, bytes))
        .map_err(|_| ImageRefusal::Missing)?;
    Ok(target)
}

/// Dekodiert und so gedreht, wie die Kamera gehalten wurde.
fn upright(source: &Path) -> Result<DynamicImage, ImageRefusal> {
    let mut decoder = ImageReader::open(source)
        .map_err(|_| ImageRefusal::Missing)?
        .with_guessed_format()
        .map_err(|_| ImageRefusal::NotAnImage)?
        .into_decoder()
        .map_err(|_| ImageRefusal::NotAnImage)?;
    // Eine kaputte Angabe zur Drehung macht das Bild nicht unbrauchbar.
    let orientation = decoder.orientation().ok();
    let mut picture = DynamicImage::from_decoder(decoder).map_err(|_| ImageRefusal::NotAnImage)?;
    if let Some(orientation) = orientation {
        picture.apply_orientation(orientation);
    }
    Ok(picture)
}

fn square(picture: &DynamicImage) -> DynamicImage {
    picture.resize_to_fill(AVATAR_SIDE, AVATAR_SIDE, FilterType::Lanczos3)
}

/// PNG nur, wo wirklich etwas durchscheint.
fn encode(picture: &DynamicImage) -> image::ImageResult<Vec<u8>> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    let rgba = picture.to_rgba8();
    if rgba.pixels().any(|p| p.0[3] < u8::MAX) {
        rgba.write_to(&mut bytes, ImageFormat::Png)?;
    } else {
        JpegEncoder::new_with_quality(&mut bytes, JPEG_QUALITY).encode_image(&picture.to_rgb8())?;
    }
    Ok(bytes.into_inner())
}

#[cfg(test)]
mod tests {
    use image::{ImageEncoder as _, Rgb, RgbImage, Rgba, RgbaImage};

    use super::*;

    const RED: Rgb<u8> = Rgb([220, 20, 20]);
    const BLUE: Rgb<u8> = Rgb([20, 20, 220]);

    fn open(path: &Path) -> RgbImage {
        image::load_from_memory(&std::fs::read(path).unwrap())
            .unwrap()
            .to_rgb8()
    }

    fn is_red(p: Rgb<u8>) -> bool {
        p.0[0] > 150 && p.0[2] < 100
    }

    #[test]
    fn the_middle_becomes_a_small_square_jpeg() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("breit.png");
        // Rot in der Mitte, blau an den Seiten.
        RgbImage::from_fn(
            1200,
            400,
            |x, _| {
                if (400..800).contains(&x) { RED } else { BLUE }
            },
        )
        .save(&source)
        .unwrap();
        let ready = prepare_avatar(&source, &dir.path().join("fertig")).unwrap();
        assert_eq!(&std::fs::read(&ready).unwrap()[..2], [0xFF, 0xD8]);
        let picture = open(&ready);
        assert_eq!(picture.dimensions(), (AVATAR_SIDE, AVATAR_SIDE));
        assert!(is_red(*picture.get_pixel(4, 128)) && is_red(*picture.get_pixel(251, 128)));
    }

    #[test]
    fn transparency_survives_as_png() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("logo.png");
        RgbaImage::from_pixel(10, 10, Rgba([0, 0, 0, 0]))
            .save(&source)
            .unwrap();
        let ready = prepare_avatar(&source, dir.path()).unwrap();
        assert_eq!(&std::fs::read(ready).unwrap()[1..4], b"PNG");
    }

    /// EXIF mit nur einem Eintrag: Drehung 6, also 90 Grad im Uhrzeigersinn.
    fn turned_exif() -> Vec<u8> {
        let mut exif = b"II*\0\x08\0\0\0\x01\0".to_vec();
        exif.extend([0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0]);
        exif.extend([0; 4]);
        exif
    }

    #[test]
    fn the_turn_is_applied_and_metadata_is_gone() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("handy.jpg");
        // Links rot; nach der Drehung steht Rot oben.
        let photo = RgbImage::from_fn(400, 400, |x, _| if x < 200 { RED } else { BLUE });
        let mut bytes = Vec::new();
        let mut encoder = JpegEncoder::new(&mut bytes);
        encoder.set_exif_metadata(turned_exif()).unwrap();
        encoder.encode_image(&photo).unwrap();
        std::fs::write(&source, bytes).unwrap();

        let ready = prepare_avatar(&source, dir.path()).unwrap();
        let picture = open(&ready);
        assert!(is_red(*picture.get_pixel(20, 20)) && is_red(*picture.get_pixel(235, 20)));
        assert!(!is_red(*picture.get_pixel(20, 235)));
        let written = std::fs::read(ready).unwrap();
        assert!(!written.windows(4).any(|w| w == b"Exif"));
    }

    #[test]
    fn anything_else_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let text = dir.path().join("text.png");
        std::fs::write(&text, "kein Bild").unwrap();
        let refused = |path: &Path| prepare_avatar(path, dir.path()).unwrap_err();
        assert_eq!(refused(&text), ImageRefusal::NotAnImage);
        assert_eq!(refused(&dir.path().join("fehlt")), ImageRefusal::Missing);
        assert_eq!(refused(dir.path()), ImageRefusal::Folder);
        // Der Kopf stimmt, die Pixel fehlen.
        let cut = dir.path().join("halb.png");
        RgbImage::from_pixel(64, 64, RED).save(&cut).unwrap();
        let bytes = std::fs::read(&cut).unwrap();
        std::fs::write(&cut, &bytes[..40]).unwrap();
        assert_eq!(refused(&cut), ImageRefusal::NotAnImage);
    }
}
