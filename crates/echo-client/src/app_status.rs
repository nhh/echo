//! Kurze Texte zum Zustand der App: Version, Ping, laufende Uebertragungen
//! und die Zahlen des Verbindungsdialogs (echo-368). Kein Zeichnen.

use std::time::Duration;

use rust_i18n::t;

use crate::client::ServerInfo;
use crate::upload_batch::BatchProgress;

/// Die Version dieses Clients.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Was gerade hochgeht oder herunterkommt.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Activity {
    /// Bilder einer Nachricht, eines Posts oder Kommentars, zusammengefasst.
    pub images: Option<BatchProgress>,
    /// Dateien des Dateibereichs.
    pub files: usize,
    /// Wie weit die erste davon ist, 0 bis 100.
    pub file_percent: u32,
}

impl Activity {
    /// Fortschritt fuer den Ring am Datei-Symbol, 0 bis 100; `None`, wenn
    /// nichts laeuft.
    #[must_use]
    pub fn percent(&self) -> Option<f32> {
        #[allow(clippy::cast_precision_loss)] // 0 bis 100.
        let file = self.file_percent as f32;
        if self.files > 0 {
            Some(file)
        } else {
            self.images.map(|images| images.fraction * 100.0)
        }
    }

    /// "Bilder 12/40 · 2 Übertragungen"; `None`, wenn nichts laeuft.
    #[must_use]
    pub fn label(&self) -> Option<String> {
        let images = self.images.map(|images| {
            t!(
                "ui_transfers.images",
                done = images.sent + images.failed,
                total = images.total
            )
            .into_owned()
        });
        let files = match self.files {
            0 => None,
            1 => Some(t!("ui_transfers.files_one").into_owned()),
            n => Some(t!("ui_transfers.files_many", n = n).into_owned()),
        };
        let parts: Vec<String> = images.into_iter().chain(files).collect();
        (!parts.is_empty()).then(|| parts.join(" · "))
    }
}

/// "Ping 24 ms", vor der ersten Messung ein Hinweis darauf.
#[must_use]
pub fn ping_label(info: &ServerInfo) -> String {
    match info.ping_ms() {
        Some(ms) => t!("ui_connection.ping_ms", ms = ms).into_owned(),
        None => t!("ui_connection.measuring").into_owned(),
    }
}

/// "45 s", "12 min", "1 h 12 min".
#[must_use]
pub fn duration_label(duration: Duration) -> String {
    let minutes = duration.as_secs() / 60;
    match (minutes / 60, minutes % 60) {
        (0, 0) => format!("{} s", duration.as_secs()),
        (0, minutes) => format!("{minutes} min"),
        (hours, minutes) => format!("{hours} h {minutes} min"),
    }
}

/// Eine Zahl mit Komma und hoechstens einer Stelle: "0,2", "50".
#[must_use]
pub fn number_label(value: f64) -> String {
    let text = format!("{value:.1}");
    text.strip_suffix(".0")
        .map_or_else(|| text.replace('.', ","), str::to_owned)
}

#[cfg(test)]
mod tests {
    use echo_core::ConnectionState;

    use super::*;

    #[test]
    fn activity_names_what_is_moving_and_how_far() {
        crate::locale::german_for_tests();
        let images = BatchProgress {
            sent: 11,
            failed: 1,
            total: 40,
            fraction: 0.5,
        };
        let mut activity = Activity {
            images: Some(images),
            files: 2,
            file_percent: 70,
        };
        assert_eq!(
            activity.label().as_deref(),
            Some("Bilder 12/40 · 2 Übertragungen")
        );
        assert_eq!(activity.percent(), Some(70.0));
        activity.files = 0;
        assert_eq!(activity.percent(), Some(50.0));
        activity.images = None;
        activity.files = 1;
        assert_eq!(activity.label().as_deref(), Some("1 Übertragung"));
        assert_eq!(Activity::default().label(), None);
        assert_eq!(Activity::default().percent(), None);
    }

    #[test]
    fn the_ping_is_named_once_it_is_known() {
        crate::locale::german_for_tests();
        let mut info = ServerInfo {
            state: ConnectionState::Connected,
            name: "Azeroth".into(),
            online: 3,
            round_trip: Some(Duration::from_millis(33)),
        };
        assert_eq!(ping_label(&info), "Ping 33 ms");
        info.round_trip = None;
        assert_eq!(ping_label(&info), "Ping wird gemessen");
    }

    #[test]
    fn numbers_are_short() {
        assert_eq!(duration_label(Duration::from_secs(45)), "45 s");
        assert_eq!(duration_label(Duration::from_mins(12)), "12 min");
        assert_eq!(duration_label(Duration::from_secs(4_350)), "1 h 12 min");
        assert_eq!(number_label(0.24), "0,2");
        assert_eq!(number_label(50.0), "50");
        assert!(!VERSION.is_empty());
    }
}
