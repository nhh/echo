//! Videos fuer Chat und Timeline pruefen, bevor sie hochgehen (echo-386):
//! hochgeladen wird nur, was echo auch abspielen kann. Dabei faellt gleich
//! das Standbild ab, das alle vor dem Abspielen sehen. Laeuft auf einem
//! Hintergrund-Thread.

use std::path::{Path, PathBuf};

use echo_media::cinema::still;
use echo_media::video::{VideoQuality, i420_to_bgra};
use image::codecs::jpeg::JpegEncoder;
use rust_i18n::t;

/// Endungen, die als Video gelten. Auch solche, die echo nicht abspielt:
/// dann nennt die Meldung den Grund, statt von einem kaputten Bild zu reden.
const EXTENSIONS: [&str; 8] = ["mp4", "m4v", "mov", "mkv", "webm", "avi", "wmv", "mpg"];

/// So scharf ist das Standbild; das reicht auch fuer die grosse Ansicht.
const POSTER_QUALITY: VideoQuality = VideoQuality::P720;
const POSTER_JPEG_QUALITY: u8 = 82;

/// Warum ein Video nicht hochgeht. Der Text steht so im Chat.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum VideoRefusal {
    #[error("{}", t!("chat_videos.unplayable"))]
    Unplayable,
    #[error("{}", t!("chat_videos.too_many", max = echo_protocol::Wire::MAX_VIDEOS))]
    TooMany,
    #[error("{0}")]
    Local(String),
}

/// Ob `path` als Video hochgehen soll, nach der Endung.
#[must_use]
pub fn is_video(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.iter().any(|known| e.eq_ignore_ascii_case(known)))
}

/// Ein geprueftes Video; das Standbild liegt als Datei bereit und
/// verschwindet mit diesem Wert.
#[derive(Debug)]
pub struct CheckedVideo {
    /// Masse, wie das Video gezeigt wird (schon aufrecht).
    pub size: (u32, u32),
    pub duration_ms: u64,
    poster: PathBuf,
}

impl CheckedVideo {
    #[must_use]
    pub fn poster(&self) -> &Path {
        &self.poster
    }
}

impl Drop for CheckedVideo {
    fn drop(&mut self) {
        // Liegen gebliebene Dateien raeumt sonst das System weg.
        let _ = std::fs::remove_file(&self.poster);
    }
}

/// Oeffnet das Video, dekodiert sein Standbild und schreibt es nach
/// `poster`.
pub fn check_video(path: &Path, poster: PathBuf) -> Result<CheckedVideo, VideoRefusal> {
    let (info, picture) = still(path, POSTER_QUALITY).map_err(|_| VideoRefusal::Unplayable)?;
    let local = |e: &dyn std::fmt::Display| VideoRefusal::Local(e.to_string());
    let rgb: Vec<u8> = i420_to_bgra(&picture)
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|[b, g, r, _]| [*r, *g, *b])
        .collect();
    if let Some(dir) = poster.parent() {
        std::fs::create_dir_all(dir).map_err(|e| local(&e))?;
    }
    let file = std::fs::File::create(&poster).map_err(|e| local(&e))?;
    let checked = CheckedVideo {
        size: (info.video.width, info.video.height),
        duration_ms: info.duration_ms,
        poster,
    };
    let side = |pixels: usize| u32::try_from(pixels).map_err(|e| local(&e));
    let (width, height) = (side(picture.width)?, side(picture.height)?);
    JpegEncoder::new_with_quality(std::io::BufWriter::new(file), POSTER_JPEG_QUALITY)
        .encode(&rgb, width, height, image::ExtendedColorType::Rgb8)
        .map_err(|e| local(&e))?;
    Ok(checked)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../echo-media/tests/fixtures/video")
            .join(name)
    }

    #[test]
    fn videos_are_told_by_their_ending() {
        for name in ["a.mp4", "b.MOV", "c.d.mkv", "e.webm"] {
            assert!(is_video(Path::new(name)), "{name}");
        }
        for name in ["a.png", "mp4", "b.gif", ""] {
            assert!(!is_video(Path::new(name)), "{name}");
        }
    }

    #[test]
    fn the_poster_stands_upright_and_goes_away() {
        let dir = tempfile::tempdir().unwrap();
        let poster = dir.path().join("neu").join("p.jpg");
        let video = check_video(&fixture("hochkant.mp4"), poster.clone()).unwrap();
        assert!(video.size.1 > video.size.0 && video.duration_ms > 0);
        let (w, h) = image::image_dimensions(video.poster()).unwrap();
        assert!(h > w, "{w}x{h}");
        drop(video);
        assert!(!poster.exists());
    }

    #[test]
    fn what_echo_cannot_play_is_refused_before_the_upload() {
        let dir = tempfile::tempdir().unwrap();
        let fake = dir.path().join("a.mp4");
        std::fs::write(&fake, "kein Video").unwrap();
        let refused = check_video(&fake, dir.path().join("p.jpg")).unwrap_err();
        assert_eq!(refused, VideoRefusal::Unplayable);
    }
}
