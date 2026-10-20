//! Symbole als Vektorpfade (`EchoIcons.cs` im C#-Client, echo-93): SVG-
//! Pfaddaten auf einem 24er-Raster, beim Zeichnen skaliert und mit runden
//! Enden gezogen. Die Pfade sind dieselben wie im Entwurf (docs/design);
//! dazu die Fluent-Grundsymbole, die skiasilk als `Glyph` mitbringt.

use kurbo::BezPath;

/// Kantenlaenge des Rasters, auf dem die Pfade stehen.
pub const GRID: f64 = 24.0;
/// Strichstaerke auf dem Raster; 1,8 wirkt bei 16 bis 20 px wie der
/// "regular"-Schnitt der Fluent-Symbole.
pub const STROKE_WIDTH: f64 = 1.8;

/// Alle Symbole der Oberflaeche.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Icon {
    Mic,
    MicOff,
    Headphones,
    HeadphonesOff,
    Moon,
    Sliders,
    Crown,
    Music,
    Lock,
    Shield,
    Send,
    Film,
    Monitor,
    Close,
    ChevronDown,
    ChevronRight,
    ChevronLeft,
    ChevronUp,
    ChevronsLeft,
    ChevronsRight,
    Pin,
    Undock,
    Pause,
    Back10,
    Forward10,
    Fullscreen,
    Volume,
    Server,
    Message,
    More,
    Play,
    VolumeOff,
    SignIn,
    SignOut,
    Bell,
    Info,
    Alert,
    ArrowDown,
    Download,
    Folder,
    FolderOpen,
    Upload,
    Clock,
    Shuffle,
    Repeat,
    RepeatOne,
    Image,
    Cursor,
    Hand,
    Pen,
    Highlighter,
    Square,
    Circle,
    Diamond,
    ArrowTool,
    TextTool,
    Note,
    Eraser,
    Laser,
    Undo,
    Redo,
    Plus,
    Minus,
    Home,
    Search,
    Checkmark,
    CheckmarkCircle,
    DismissCircle,
    Warning,
    Settings,
    Person,
    Eye,
    EyeOff,
    Copy,
    Edit,
    Delete,
}

impl Icon {
    /// Alle Symbole (Galerie, Tests).
    pub const ALL: [Icon; 76] = [
        Icon::Mic,
        Icon::MicOff,
        Icon::Headphones,
        Icon::HeadphonesOff,
        Icon::Moon,
        Icon::Sliders,
        Icon::Crown,
        Icon::Music,
        Icon::Lock,
        Icon::Shield,
        Icon::Send,
        Icon::Film,
        Icon::Monitor,
        Icon::Close,
        Icon::ChevronDown,
        Icon::ChevronRight,
        Icon::ChevronLeft,
        Icon::ChevronUp,
        Icon::ChevronsLeft,
        Icon::ChevronsRight,
        Icon::Pin,
        Icon::Undock,
        Icon::Pause,
        Icon::Back10,
        Icon::Forward10,
        Icon::Fullscreen,
        Icon::Volume,
        Icon::Server,
        Icon::Message,
        Icon::More,
        Icon::Play,
        Icon::VolumeOff,
        Icon::SignIn,
        Icon::SignOut,
        Icon::Bell,
        Icon::Info,
        Icon::Alert,
        Icon::ArrowDown,
        Icon::Download,
        Icon::Folder,
        Icon::FolderOpen,
        Icon::Upload,
        Icon::Clock,
        Icon::Shuffle,
        Icon::Repeat,
        Icon::RepeatOne,
        Icon::Image,
        Icon::Cursor,
        Icon::Hand,
        Icon::Pen,
        Icon::Highlighter,
        Icon::Square,
        Icon::Circle,
        Icon::Diamond,
        Icon::ArrowTool,
        Icon::TextTool,
        Icon::Note,
        Icon::Eraser,
        Icon::Laser,
        Icon::Undo,
        Icon::Redo,
        Icon::Plus,
        Icon::Minus,
        Icon::Home,
        Icon::Search,
        Icon::Checkmark,
        Icon::CheckmarkCircle,
        Icon::DismissCircle,
        Icon::Warning,
        Icon::Settings,
        Icon::Person,
        Icon::Eye,
        Icon::EyeOff,
        Icon::Copy,
        Icon::Edit,
        Icon::Delete,
    ];

    /// Die SVG-Pfaddaten auf dem 24er-Raster.
    #[must_use]
    // Eine Tabelle, kein Ablauf: je Symbol eine Zeile.
    #[allow(clippy::too_many_lines)]
    pub fn svg(self) -> &'static str {
        match self {
            Icon::Mic => {
                "M11 3h2a3 3 0 0 1 3 3v5a3 3 0 0 1-3 3h-2a3 3 0 0 1-3-3V6a3 3 0 0 1 3-3zM5 11a7 7 0 0 0 14 0M12 18v3"
            }
            Icon::MicOff => {
                "M11 3h2a3 3 0 0 1 3 3v5a3 3 0 0 1-3 3h-2a3 3 0 0 1-3-3V6a3 3 0 0 1 3-3zM5 11a7 7 0 0 0 14 0M12 18v3M3 3l18 18"
            }
            Icon::Headphones => {
                "M4 14v-2a8 8 0 0 1 16 0v2M4.5 14h1a1.5 1.5 0 0 1 1.5 1.5v3a1.5 1.5 0 0 1-1.5 1.5h-1A1.5 1.5 0 0 1 3 18.5v-3A1.5 1.5 0 0 1 4.5 14zM18.5 14h1a1.5 1.5 0 0 1 1.5 1.5v3a1.5 1.5 0 0 1-1.5 1.5h-1a1.5 1.5 0 0 1-1.5-1.5v-3a1.5 1.5 0 0 1 1.5-1.5z"
            }
            Icon::HeadphonesOff => {
                "M4 14v-2a8 8 0 0 1 16 0v2M4.5 14h1a1.5 1.5 0 0 1 1.5 1.5v3a1.5 1.5 0 0 1-1.5 1.5h-1A1.5 1.5 0 0 1 3 18.5v-3A1.5 1.5 0 0 1 4.5 14zM18.5 14h1a1.5 1.5 0 0 1 1.5 1.5v3a1.5 1.5 0 0 1-1.5 1.5h-1a1.5 1.5 0 0 1-1.5-1.5v-3a1.5 1.5 0 0 1 1.5-1.5zM3 3l18 18"
            }
            Icon::Moon => "M20 14.5A8 8 0 1 1 9.5 4a6.5 6.5 0 0 0 10.5 10.5z",
            Icon::Sliders => {
                "M4 6h9M17 6h3M4 12h3M11 12h9M4 18h11M19 18h1M17 6a2 2 0 1 1-4 0a2 2 0 1 1 4 0M11 12a2 2 0 1 1-4 0a2 2 0 1 1 4 0M19 18a2 2 0 1 1-4 0a2 2 0 1 1 4 0"
            }
            Icon::Crown => "M3 8l4 4 5-7 5 7 4-4-2 11H5z",
            Icon::Music => {
                "M9 18V5l11-2v13M9 18a3 3 0 1 1-6 0a3 3 0 1 1 6 0M20 16a3 3 0 1 1-6 0a3 3 0 1 1 6 0"
            }
            Icon::Lock => {
                "M7 11h10a2 2 0 0 1 2 2v6a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2v-6a2 2 0 0 1 2-2zM8 11V8a4 4 0 0 1 8 0v3"
            }
            Icon::Shield => "M12 3l8 3v6c0 5-3.5 8-8 9-4.5-1-8-4-8-9V6z",
            Icon::Send => "M4 12l16-8-6 16-3-7z",
            Icon::Film => {
                "M5 4h14a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2zM7 4v16M17 4v16M3 9h4M3 15h4M17 9h4M17 15h4"
            }
            Icon::Monitor => {
                "M5 4h14a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2zM8 20h8M12 16v4"
            }
            Icon::Close => "M6 6l12 12M18 6L6 18",
            Icon::ChevronDown => "M6 9l6 6 6-6",
            Icon::ChevronRight => "M9 6l6 6-6 6",
            Icon::ChevronLeft => "M15 6l-6 6 6 6",
            Icon::ChevronUp => "M6 15l6-6 6 6",
            Icon::ChevronsLeft => "M11 6l-6 6 6 6M18 6l-6 6 6 6",
            Icon::ChevronsRight => "M6 6l6 6-6 6M13 6l6 6-6 6",
            Icon::Pin => "M9 4h6l-1 6 3 3H7l3-3zM12 13v7",
            Icon::Undock => {
                "M14 4h6v6M20 4l-8 8M18 14v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1h5"
            }
            Icon::Pause => "M8 5v14M16 5v14",
            Icon::Back10 => "M3 12a9 9 0 1 0 3-6.7L3 8M3 3v5h5",
            Icon::Forward10 => "M21 12a9 9 0 1 1-3-6.7L21 8M21 3v5h-5",
            Icon::Fullscreen => "M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5",
            Icon::Volume => "M11 5L6 9H3v6h3l5 4zM15.5 8.5a5 5 0 0 1 0 7M18.5 5.5a9 9 0 0 1 0 13",
            Icon::Server => {
                "M5 4h14a2 2 0 0 1 2 2v3a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2zM5 13h14a2 2 0 0 1 2 2v3a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-3a2 2 0 0 1 2-2z"
            }
            Icon::Message => "M4 5h16v11H9l-5 4z",
            Icon::Play => "M7 4l13 8-13 8z",
            Icon::VolumeOff => "M11 5L6 9H3v6h3l5 4zM16 9l5 6M21 9l-5 6",
            Icon::More => {
                "M4 12a1 1 0 1 0 2 0a1 1 0 1 0-2 0M11 12a1 1 0 1 0 2 0a1 1 0 1 0-2 0M18 12a1 1 0 1 0 2 0a1 1 0 1 0-2 0"
            }
            Icon::SignIn => "M10 17l5-5-5-5M15 12H3M15 4h4a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2h-4",
            Icon::SignOut => "M14 17l5-5-5-5M19 12H7M9 4H5a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h4",
            Icon::Bell => "M6 16V11a6 6 0 0 1 12 0v5l2 2H4zM10 21h4",
            Icon::Info => "M3 12a9 9 0 1 0 18 0a9 9 0 1 0-18 0M12 11v5M12 8v.01",
            Icon::Alert => "M3 12a9 9 0 1 0 18 0a9 9 0 1 0-18 0M12 7v6M12 16v.01",
            Icon::ArrowDown => "M12 5v14M6 13l6 6 6-6",
            Icon::Download => "M12 4v12M6 10l6 6 6-6M4 20h16",
            Icon::Folder => {
                "M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"
            }
            Icon::FolderOpen => {
                "M3 17V7a2 2 0 0 1 2-2h4l2 2h6a2 2 0 0 1 2 2v1M3 17l3-7h15l-3 7a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"
            }
            Icon::Upload => "M12 16V4M6 10l6-6 6 6M4 20h16",
            Icon::Image => {
                "M5 4h14a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2zM9 11a2 2 0 1 0 0-4a2 2 0 0 0 0 4zM21 15l-5-5L5 20"
            }
            Icon::Clock => "M12 7v5l3 2M12 21a9 9 0 1 1 0-18a9 9 0 0 1 0 18z",
            Icon::Shuffle => {
                "M2 18h1.4c1.3 0 2.5-.6 3.3-1.7l6.1-8.6c.7-1.1 2-1.7 3.3-1.7H22M18 2l4 4-4 4M2 6h1.9c1.5 0 2.9.9 3.6 2.2M22 18h-5.9c-1.3 0-2.6-.7-3.3-1.8l-.5-.8M18 14l4 4-4 4"
            }
            Icon::Repeat => {
                "M17 2l4 4-4 4M3 11v-1a4 4 0 0 1 4-4h14M7 22l-4-4 4-4M21 13v1a4 4 0 0 1-4 4H3"
            }
            Icon::RepeatOne => {
                "M17 2l4 4-4 4M3 11v-1a4 4 0 0 1 4-4h14M7 22l-4-4 4-4M21 13v1a4 4 0 0 1-4 4H3M11 10h1v4"
            }
            Icon::Cursor => "M6 3l13 8-6 1.5L10 19z",
            Icon::Hand => {
                "M8 13V6a1.5 1.5 0 0 1 3 0v5M11 11V4.5a1.5 1.5 0 0 1 3 0V11M14 11V6a1.5 1.5 0 0 1 3 0v5M17 11V9a1.5 1.5 0 0 1 3 0v5a7 7 0 0 1-7 7h-1a7 7 0 0 1-5.5-2.7L4 15a1.5 1.5 0 0 1 2.4-1.8L8 15"
            }
            Icon::Pen => "M4 20l1-4L16 5l3 3L8 19zM14 7l3 3",
            Icon::Highlighter => "M4 20h7M9 17l-3 3M9 17l-2-2 9-11 4 3-9 11z",
            Icon::Square => "M5 5h14v14H5z",
            Icon::Circle => "M3 12a9 9 0 1 0 18 0a9 9 0 1 0-18 0",
            Icon::Diamond => "M12 3l9 9-9 9-9-9z",
            Icon::ArrowTool => "M5 19L19 5M10 5h9v9",
            Icon::TextTool => "M5 7V5h14v2M12 5v14M9 19h6",
            Icon::Note => "M5 4h14v10l-6 6H5zM13 20v-6h6",
            Icon::Eraser => "M9 20h11M4 15l9-10 7 6-8 9H9z",
            Icon::Laser => {
                "M12 3v3M12 18v3M3 12h3M18 12h3M5.6 5.6l2.1 2.1M16.3 16.3l2.1 2.1M5.6 18.4l2.1-2.1M16.3 7.7l2.1-2.1M10 12a2 2 0 1 0 4 0a2 2 0 1 0-4 0"
            }
            Icon::Undo => "M9 15L4 10l5-5M4 10h10a5 5 0 0 1 0 10h-3",
            Icon::Redo => "M15 15l5-5-5-5M20 10H10a5 5 0 0 0 0 10h3",
            Icon::Plus => "M12 5v14M5 12h14",
            Icon::Minus => "M5 12h14",
            Icon::Home => "M4 11l8-7 8 7M6 9.5V20h4v-5h4v5h4V9.5",
            Icon::Search => "M4 10a6 6 0 1 0 12 0a6 6 0 1 0-12 0M14.5 14.5L20 20",
            Icon::Checkmark => "M5 12.5l4.5 4.5L19 7",
            Icon::CheckmarkCircle => "M3 12a9 9 0 1 0 18 0a9 9 0 1 0-18 0M8 12.5l3 3 5-6",
            Icon::DismissCircle => "M3 12a9 9 0 1 0 18 0a9 9 0 1 0-18 0M9 9l6 6M15 9l-6 6",
            Icon::Warning => "M12 3.5l9.5 16.5h-19zM12 10v4.5M12 17.5v.01",
            Icon::Settings => {
                "M9 12a3 3 0 1 0 6 0a3 3 0 1 0-6 0M12 2.5v3M12 18.5v3M2.5 12h3M18.5 12h3M5.3 5.3l2.1 2.1M16.6 16.6l2.1 2.1M5.3 18.7l2.1-2.1M16.6 7.4l2.1-2.1"
            }
            Icon::Person => "M8 8a4 4 0 1 0 8 0a4 4 0 1 0-8 0M4 21a8 8 0 0 1 16 0",
            Icon::Eye => {
                "M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12zM9 12a3 3 0 1 0 6 0a3 3 0 1 0-6 0"
            }
            Icon::EyeOff => {
                "M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12zM9 12a3 3 0 1 0 6 0a3 3 0 1 0-6 0M3 3l18 18"
            }
            Icon::Copy => {
                "M9 9h10a1 1 0 0 1 1 1v10a1 1 0 0 1-1 1H9a1 1 0 0 1-1-1V10a1 1 0 0 1 1-1zM5 15H4V4h11v1"
            }
            Icon::Edit => "M4 20l1-4L16 5l3 3L8 19zM4 20h16",
            Icon::Delete => "M4 7h16M10 11v6M14 11v6M6 7l1 13h10l1-13M9 7V4h6v3",
        }
    }

    /// Der Pfad auf dem 24er-Raster. Fehlerhafte Pfaddaten ergeben einen
    /// leeren Pfad; der Test `every_icon_parses` haelt sie heil.
    #[must_use]
    pub fn path(self) -> BezPath {
        BezPath::from_svg(self.svg()).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use kurbo::Shape as _;

    use super::*;

    #[test]
    fn every_icon_parses_and_stays_on_the_grid() {
        for icon in Icon::ALL {
            let path = BezPath::from_svg(icon.svg()).unwrap_or_else(|e| panic!("{icon:?}: {e}"));
            assert!(!path.elements().is_empty(), "{icon:?}");
            let b = path.bounding_box();
            assert!(
                b.x0 >= 0.0 && b.y0 >= 0.0 && b.x1 <= GRID && b.y1 <= GRID,
                "{icon:?} {b:?}"
            );
            assert_eq!(icon.path().elements().len(), path.elements().len());
        }
        let unique: std::collections::HashSet<_> = Icon::ALL.iter().collect();
        assert_eq!(unique.len(), Icon::ALL.len());
    }
}
