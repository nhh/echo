//! `--shot`: die Oberflaeche ohne Fenster und ohne GPU mit vello_cpu in ein
//! PNG, mit dem erfundenen Server aus `demo` (wie `UiHost.Shot`). Zwei
//! Frames, damit Uebergaenge am Ziel stehen.

use std::path::Path;
use std::time::Duration;

use echo_ui::gfx::cpu::{CpuRenderer, Pixmap, ShotError, write_png};
use kurbo::{Affine, Point, Size};

use crate::app::{ClientApp, Scene};
use crate::demo::{DemoLink, DemoVoice};
use crate::units::px_of;
use crate::voice::{Silent, Voice};

/// Standardgroesse wie im C#-Client.
pub const SIZE: Size = Size::new(1280.0, 800.0);
/// Der zweite Frame liegt hinter allen Uebergaengen.
const SETTLED: Duration = Duration::from_secs(1);

/// Welcher Zustand aufgenommen wird; die Namen wie `--tab` im C#-Client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    /// Verbunden, der Chat des Raids offen.
    Chat,
    /// Nicht verbunden: die Begruessung mit den Favoriten.
    Disconnected,
    /// Der Dialog "Mit Server verbinden".
    Connect,
    /// Ein Server zeigt einen anderen Schluessel.
    HostKey,
    /// Die Einstellungen ueber dem Chat.
    Settings,
}

impl View {
    pub const ALL: [View; 5] = [
        View::Chat,
        View::Disconnected,
        View::Connect,
        View::HostKey,
        View::Settings,
    ];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            View::Chat => "chat",
            View::Disconnected => "getrennt",
            View::Connect => "verbinden",
            View::HostKey => "hostschluessel",
            View::Settings => "einstellungen",
        }
    }

    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.name() == name)
    }

    fn app(self, dark: bool) -> ClientApp {
        let (link, scene) = match self {
            View::Chat => (DemoLink::connected(), Scene::Live),
            View::Disconnected => (DemoLink::disconnected(), Scene::Live),
            View::Connect => (DemoLink::disconnected(), Scene::Connect),
            View::HostKey => (DemoLink::disconnected(), Scene::HostKey),
            View::Settings => (DemoLink::connected(), Scene::Settings),
        };
        // Ohne Verbindung spricht niemand.
        let voice: Box<dyn Voice> = if matches!(self, View::Chat | View::Settings) {
            Box::new(DemoVoice)
        } else {
            Box::new(Silent)
        };
        ClientApp::demo(Box::new(link), voice, dark, scene)
    }
}

/// Zeichnet `view` hell oder dunkel, logisch `size` gross, mit Faktor `scale`;
/// `mouse` steht, wo der Zeiger ruht (Hover), sonst ausserhalb.
#[must_use]
pub fn render(view: View, dark: bool, size: Size, scale: f64, mouse: Option<Point>) -> Pixmap {
    let mut app = view.app(dark);
    for now in [Duration::ZERO, SETTLED] {
        if let Some(at) = mouse {
            app.ui.input.move_mouse(at);
        }
        let _ = app.frame(size, now);
    }
    let (w, h) = (px_of(size.width * scale), px_of(size.height * scale));
    CpuRenderer::new().render(
        &app.ui.draw,
        w,
        h,
        Affine::scale(scale),
        app.ui.theme.neutral_bg2,
    )
}

/// Wie [`render`], als PNG nach `path`.
pub fn write(
    path: &Path,
    view: View,
    dark: bool,
    size: Size,
    scale: f64,
    mouse: Option<Point>,
) -> Result<(), ShotError> {
    write_png(path, &render(view, dark, size, scale, mouse))
}

#[cfg(test)]
mod tests {
    use echo_ui::gfx::cpu::pixel;

    use super::*;

    #[test]
    fn views_have_names() {
        for v in View::ALL {
            assert_eq!(View::parse(v.name()), Some(v));
        }
        assert_eq!(View::parse("kino"), None);
    }

    #[test]
    fn every_view_renders_in_both_themes() {
        for view in View::ALL {
            for dark in [false, true] {
                let shot = render(view, dark, SIZE, 0.25, Some(Point::new(400.0, 300.0)));
                assert_eq!(shot.width(), px_of(SIZE.width * 0.25));
                let bg = pixel(&shot, 0, 0);
                let differs = (0..shot.height()).step_by(4).any(|y| {
                    (0..shot.width())
                        .step_by(4)
                        .any(|x| pixel(&shot, x, y) != bg)
                });
                assert!(differs, "{} ohne Inhalt", view.name());
            }
        }
    }

    #[test]
    fn writes_a_png() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("chat.png");
        write(&path, View::Chat, false, SIZE, 0.5, None).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[1..4], b"PNG");
    }
}
