//! Was sich aufnehmen laesst: Bildschirme und Fenster, und wie sie in der
//! Auswahl heissen.

/// Ein Rechteck in Bildschirmkoordinaten (Pixel des virtuellen Desktops).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    #[must_use]
    pub fn width(&self) -> u32 {
        u32::try_from(self.right.saturating_sub(self.left)).unwrap_or(0)
    }

    #[must_use]
    pub fn height(&self) -> u32 {
        u32::try_from(self.bottom.saturating_sub(self.top)).unwrap_or(0)
    }
}

/// Ein Bildschirm, wie Windows ihn gerade kennt (echo-180): Geraetename,
/// ganze Flaeche, Arbeitsbereich ohne Taskleiste und Skalierung.
#[derive(Debug, Clone, PartialEq)]
pub struct MonitorInfo {
    /// Geraetename von Windows (`\\.\DISPLAY1`); bleibt, solange der
    /// Bildschirm am selben Anschluss haengt.
    pub id: String,
    pub bounds: Rect,
    pub work: Rect,
    pub primary: bool,
    /// 1.0 bei 96 dpi.
    pub scale: f32,
}

/// Der Bildschirm mit dieser ID, sonst der Hauptbildschirm, sonst der erste.
#[must_use]
pub fn find_monitor<'a>(monitors: &'a [MonitorInfo], id: Option<&str>) -> Option<&'a MonitorInfo> {
    id.and_then(|id| monitors.iter().find(|m| m.id == id))
        .or_else(|| monitors.iter().find(|m| m.primary))
        .or_else(|| monitors.first())
}

/// Was der Nutzer in der Auswahl liest: "Bildschirm 2 · 2560 x 1440 (Haupt)".
/// `position` zaehlt ab 0.
#[must_use]
pub fn screen_label(position: usize, monitor: &MonitorInfo) -> String {
    let primary = if monitor.primary { " (Haupt)" } else { "" };
    format!(
        "Bildschirm {} · {} x {}{primary}",
        position + 1,
        monitor.bounds.width(),
        monitor.bounds.height()
    )
}

/// Ein Fenster, das sich aufnehmen laesst.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowInfo {
    /// Der HWND als Zahl; gilt, solange das Fenster offen ist.
    pub handle: isize,
    pub title: String,
    pub process_id: u32,
}

/// Die Fenster fuer die Auswahl: mit Titel und nicht von echo selbst (das
/// eigene Fenster zu teilen zeigt nur einen Spiegel im Spiegel).
#[must_use]
pub fn capturable_windows(candidates: Vec<WindowInfo>, own_process: u32) -> Vec<WindowInfo> {
    candidates
        .into_iter()
        .filter(|w| w.process_id != own_process && !w.title.trim().is_empty())
        .collect()
}

/// Was aufgenommen wird.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScreenSource {
    /// Der Hauptbildschirm.
    Primary,
    /// Ein Bildschirm nach `MonitorInfo::id`.
    Monitor(String),
    /// Ein Fenster nach `WindowInfo::handle`.
    Window(isize),
}

/// Wie aufgenommen wird.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaptureOptions {
    /// Den Mauszeiger ins Bild zeichnen.
    pub cursor: bool,
    /// Hoechstens so viele Bilder je Sekunde; 0 heisst jedes.
    pub max_fps: u32,
}

/// Bildschirmteilen laeuft mit 30 fps (echo-18).
const DEFAULT_FPS: u32 = 30;

impl Default for CaptureOptions {
    fn default() -> Self {
        Self {
            cursor: true,
            max_fps: DEFAULT_FPS,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(id: &str, primary: bool, width: i32) -> MonitorInfo {
        let bounds = Rect {
            left: 0,
            top: 0,
            right: width,
            bottom: 1080,
        };
        MonitorInfo {
            id: id.into(),
            bounds,
            work: bounds,
            primary,
            scale: 1.0,
        }
    }

    #[test]
    fn rectangles_measure_and_never_go_negative() {
        let r = Rect {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1080,
        };
        assert_eq!((r.width(), r.height()), (1920, 1080));
        let flipped = Rect {
            left: 10,
            right: 0,
            ..Rect::default()
        };
        assert_eq!(flipped.width(), 0);
    }

    #[test]
    fn the_monitor_falls_back_to_primary_then_first() {
        let list = vec![monitor("A", false, 1920), monitor("B", true, 2560)];
        assert_eq!(find_monitor(&list, Some("A")).unwrap().id, "A");
        assert_eq!(find_monitor(&list, Some("weg")).unwrap().id, "B");
        assert_eq!(find_monitor(&list, None).unwrap().id, "B");
        let no_primary = vec![monitor("A", false, 1920)];
        assert_eq!(find_monitor(&no_primary, None).unwrap().id, "A");
        assert!(find_monitor(&[], None).is_none());
    }

    #[test]
    fn screens_have_readable_labels() {
        assert_eq!(
            screen_label(1, &monitor("B", true, 2560)),
            "Bildschirm 2 · 2560 x 1080 (Haupt)"
        );
        assert_eq!(
            screen_label(0, &monitor("A", false, 1920)),
            "Bildschirm 1 · 1920 x 1080"
        );
    }

    #[test]
    fn own_and_untitled_windows_are_left_out() {
        let window = |handle, title: &str, process_id| WindowInfo {
            handle,
            title: title.into(),
            process_id,
        };
        let list = capturable_windows(
            vec![
                window(1, "echo", 5),
                window(2, " ", 6),
                window(3, "Editor", 6),
            ],
            5,
        );
        assert_eq!(list, vec![window(3, "Editor", 6)]);
    }

    #[test]
    fn sharing_defaults_to_thirty_fps_with_cursor() {
        let options = CaptureOptions::default();
        assert!(options.cursor);
        assert_eq!(options.max_fps, 30);
    }
}
