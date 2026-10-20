//! Dateityp und Beschriftung der Kachel im Reiter Dateien (echo-114): die
//! Endung in Grossbuchstaben, die Farbe nach Art. Nur nach dem Namen, der
//! Server kennt keine Inhaltstypen.

/// Wonach die Kachel vor einem Dateinamen gefaerbt ist.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FileKind {
    Folder,
    Pdf,
    Image,
    Video,
    Audio,
    Other,
}

/// Laenger passt nicht in die Kachel.
const MAX_TAG_CHARS: usize = 4;

const IMAGES: [&str; 10] = [
    "png", "jpg", "jpeg", "gif", "bmp", "webp", "svg", "tga", "tif", "tiff",
];
const VIDEOS: [&str; 7] = ["mp4", "mkv", "webm", "avi", "mov", "wmv", "m4v"];
const SOUNDS: [&str; 9] = [
    "mp3", "flac", "wav", "ogg", "opus", "m4a", "aac", "wma", "ac3",
];

impl FileKind {
    /// Die Art nach dem Namen; ein Ordner ist ein Ordner, egal wie er heisst.
    #[must_use]
    pub fn of(name: &str, is_folder: bool) -> Self {
        if is_folder {
            return Self::Folder;
        }
        let ext = extension(name);
        let known = |list: &[&str]| list.iter().any(|e| e.eq_ignore_ascii_case(ext));
        if ext.eq_ignore_ascii_case("pdf") {
            Self::Pdf
        } else if known(&IMAGES) {
            Self::Image
        } else if known(&VIDEOS) {
            Self::Video
        } else if known(&SOUNDS) {
            Self::Audio
        } else {
            Self::Other
        }
    }

    /// Laesst sich die Datei direkt vom Server oeffnen (echo-178): Bilder im
    /// Bildbetrachter, Filme im Kino. Musik spielte das Radio, das es nicht
    /// mehr gibt (echo-220).
    #[must_use]
    pub fn is_playable(self) -> bool {
        matches!(self, Self::Image | Self::Video)
    }
}

/// Die Beschriftung der Kachel: "PDF", "PNG"; leer ohne Endung oder wenn sie
/// nicht hineinpasst.
#[must_use]
pub fn file_tag(name: &str) -> String {
    let ext = extension(name);
    let chars = ext.chars().count();
    if (1..=MAX_TAG_CHARS).contains(&chars) {
        ext.to_uppercase()
    } else {
        String::new()
    }
}

/// Ohne Punkt; ".bashrc" hat keine Endung, sondern ist der Name.
fn extension(name: &str) -> &str {
    match name.rfind('.') {
        Some(dot) if dot > 0 => &name[dot + 1..],
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_follows_the_extension() {
        for (name, kind) in [
            ("lichkoenig-phasen.pdf", FileKind::Pdf),
            ("raidaufstellung.PNG", FileKind::Image),
            ("wipe-analyse.mp4", FileKind::Video),
            ("raidmusik.FLAC", FileKind::Audio),
            ("pull-timer.mp3", FileKind::Audio),
            ("addon-profile.zip", FileKind::Other),
            ("README", FileKind::Other),
        ] {
            assert_eq!(FileKind::of(name, false), kind, "{name}");
        }
    }

    #[test]
    fn pictures_and_films_play_from_the_server() {
        for (kind, playable) in [
            (FileKind::Image, true),
            (FileKind::Video, true),
            (FileKind::Audio, false),
            (FileKind::Pdf, false),
            (FileKind::Folder, false),
            (FileKind::Other, false),
        ] {
            assert_eq!(kind.is_playable(), playable);
        }
    }

    #[test]
    fn folders_are_folders_whatever_the_name() {
        assert_eq!(FileKind::of("bilder.png", true), FileKind::Folder);
    }

    #[test]
    fn tag_is_the_short_extension() {
        for (name, tag) in [
            ("a.pdf", "PDF"),
            ("a.tar.gz", "GZ"),
            ("a.jpeg", "JPEG"),
            ("a.torrent", ""),
            ("README", ""),
            (".bashrc", ""),
            ("punkt.", ""),
            ("bild.äöü", "ÄÖÜ"),
        ] {
            assert_eq!(file_tag(name), tag, "{name}");
        }
    }
}
