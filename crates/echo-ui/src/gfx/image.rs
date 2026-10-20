//! Bilder fuer die Zeichenliste: einmal angelegt, danach nur noch als
//! billiger Griff (geteilter Speicher plus Kennung) in Befehlen.

use std::sync::Arc;

use peniko::{Blob, ImageAlphaType, ImageData, ImageFormat};

/// Fehler beim Anlegen oder Dekodieren eines Bildes.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ImageError {
    /// Breite oder Hoehe ist 0 oder groesser als 65535 Pixel.
    #[error("Bildgroesse {width}x{height} wird nicht unterstuetzt")]
    Size { width: u32, height: u32 },
    /// Die Pixeldaten passen nicht zu Breite mal Hoehe mal 4.
    #[error("Pixeldaten haben {actual} Bytes, erwartet {expected}")]
    Length { expected: usize, actual: usize },
    /// Die PNG-Datei liess sich nicht lesen.
    #[error("Bild nicht lesbar: {0}")]
    Decode(String),
}

/// Ein Rasterbild in vormultipliziertem RGBA8. Klonen kopiert keine
/// Pixel; die Backends halten ihre Umwandlung je [`Image::id`] im Cache.
#[derive(Clone, Debug)]
pub struct Image {
    data: ImageData,
}

impl PartialEq for Image {
    fn eq(&self, other: &Self) -> bool {
        self.id() == other.id()
    }
}

impl Image {
    /// Aus geraden (nicht vormultiplizierten) RGBA8-Pixeln.
    pub fn from_rgba8(width: u32, height: u32, mut pixels: Vec<u8>) -> Result<Self, ImageError> {
        check(width, height, pixels.len())?;
        for px in pixels.as_chunks_mut::<4>().0 {
            let a = u16::from(px[3]);
            if a != 255 {
                for c in &mut px[..3] {
                    *c = premultiply(*c, a);
                }
            }
        }
        Ok(Self::wrap(width, height, pixels))
    }

    /// Dekodiert eine PNG-Datei (alle Farbtypen, 8 und 16 Bit).
    pub fn decode_png(bytes: &[u8]) -> Result<Self, ImageError> {
        let decode = |e: png::DecodingError| ImageError::Decode(e.to_string());
        let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        decoder.set_transformations(
            png::Transformations::normalize_to_color8() | png::Transformations::ALPHA,
        );
        let mut reader = decoder.read_info().map_err(decode)?;
        let size = reader
            .output_buffer_size()
            .ok_or_else(|| ImageError::Decode("zu gross".into()))?;
        let mut buf = vec![0; size];
        let info = reader.next_frame(&mut buf).map_err(decode)?;
        buf.truncate(info.buffer_size());
        let rgba = match info.color_type {
            png::ColorType::Rgba => buf,
            png::ColorType::GrayscaleAlpha => buf
                .as_chunks::<2>()
                .0
                .iter()
                .flat_map(|p| [p[0], p[0], p[0], p[1]])
                .collect(),
            other => return Err(ImageError::Decode(format!("Farbtyp {other:?}"))),
        };
        Self::from_rgba8(info.width, info.height, rgba)
    }

    fn wrap(width: u32, height: u32, pixels: Vec<u8>) -> Self {
        Self {
            data: ImageData {
                data: Blob::new(Arc::new(pixels)),
                format: ImageFormat::Rgba8,
                alpha_type: ImageAlphaType::AlphaPremultiplied,
                width,
                height,
            },
        }
    }

    #[must_use]
    pub fn width(&self) -> u32 {
        self.data.width
    }

    #[must_use]
    pub fn height(&self) -> u32 {
        self.data.height
    }

    /// Prozessweit eindeutige Kennung (die des Pixelspeichers).
    #[must_use]
    pub fn id(&self) -> u64 {
        self.data.data.id()
    }

    /// Vormultiplizierte RGBA8-Pixel, Zeile fuer Zeile.
    #[must_use]
    pub fn pixels(&self) -> &[u8] {
        self.data.data.data()
    }

    /// Pinsel mit Standard-Abtastung.
    #[must_use]
    pub fn brush(&self) -> super::ImageBrush {
        super::ImageBrush {
            image: self.clone(),
            sampler: peniko::ImageSampler::default(),
        }
    }

    /// Die peniko-Sicht (fuer das GPU-Backend).
    #[must_use]
    pub fn data(&self) -> &ImageData {
        &self.data
    }
}

/// Ein Kanal mal Alpha, gerundet; das Ergebnis passt immer in ein Byte.
fn premultiply(c: u8, a: u16) -> u8 {
    u8::try_from((u16::from(c) * a + 127) / 255).unwrap_or(u8::MAX)
}

fn check(width: u32, height: u32, len: usize) -> Result<(), ImageError> {
    let max = u32::from(u16::MAX);
    if width == 0 || height == 0 || width > max || height > max {
        return Err(ImageError::Size { width, height });
    }
    let expected = crate::units::usize_of(width) * crate::units::usize_of(height) * 4;
    if expected != len {
        return Err(ImageError::Length {
            expected,
            actual: len,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn premultiplies_straight_alpha() {
        let img = Image::from_rgba8(1, 1, vec![255, 128, 0, 128]).unwrap();
        assert_eq!(img.pixels(), &[128, 64, 0, 128]);
        assert_eq!((img.width(), img.height()), (1, 1));
    }

    #[test]
    fn rejects_wrong_sizes_and_bad_png() {
        assert!(matches!(
            Image::from_rgba8(0, 1, vec![]),
            Err(ImageError::Size { .. })
        ));
        assert!(matches!(
            Image::from_rgba8(2, 1, vec![0; 4]),
            Err(ImageError::Length {
                expected: 8,
                actual: 4
            })
        ));
        let err = Image::decode_png(b"nope").unwrap_err();
        assert!(err.to_string().contains("nicht lesbar"));
    }

    #[test]
    fn png_round_trip_through_the_cpu_backend() {
        let mut list = super::super::DrawList::new();
        list.fill(
            &kurbo::Rect::new(0.0, 0.0, 2.0, 2.0),
            super::super::rgb(0x0F_6CBD),
        );
        let pixmap = super::super::cpu::render(&list, 4, 4, super::super::Color::WHITE);
        let bytes = super::super::cpu::encode_png(&pixmap).unwrap();
        let img = Image::decode_png(&bytes).unwrap();
        assert_eq!((img.width(), img.height()), (4, 4));
        assert_eq!(&img.pixels()[..4], &[0x0F, 0x6C, 0xBD, 255]);
    }

    #[test]
    fn clones_share_the_id() {
        let a = Image::from_rgba8(1, 1, vec![0; 4]).unwrap();
        let b = a.clone();
        assert_eq!(a, b);
        let c = Image::from_rgba8(1, 1, vec![0; 4]).unwrap();
        assert_ne!(a, c);
    }
}
