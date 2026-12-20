//! Was der App-Footer zeigt (echo-348): Verbindung, Ping, laufende
//! Uebertragungen und die Version, als fertige Texte. Kein Zeichnen; die
//! Ansicht setzt nur noch Punkt und Abstaende.

use echo_core::ConnectionState;
use rust_i18n::t;

use crate::client::ServerInfo;
use crate::upload_batch::BatchProgress;

/// Die Version dieses Clients, wie sie im Footer steht.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Was gerade hochgeht oder herunterkommt.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Activity {
    /// Bilder einer Nachricht, eines Posts oder Kommentars, zusammengefasst.
    pub images: Option<BatchProgress>,
    /// Dateien des Dateibereichs.
    pub files: usize,
}

/// Die Teile des Footers von links nach rechts, ohne die Version. Schmal
/// bleibt nur das Wichtigste: der Ping, beim Verbinden der Zustand. Ohne
/// Verbindung steht dort nichts; das sagt schon die Startseite.
#[must_use]
pub fn footer_parts(info: &ServerInfo, activity: Activity, narrow: bool) -> Vec<String> {
    let state = match info.state {
        ConnectionState::Connected => t!("ui_footer.connected"),
        ConnectionState::Connecting => t!("client.connecting"),
        ConnectionState::Disconnected => return Vec::new(),
    }
    .into_owned();
    let ping = info
        .ping_ms()
        .map(|ms| t!("ui_footer.ping", ms = ms).into_owned());
    if narrow {
        return vec![ping.unwrap_or(state)];
    }
    let mut parts = vec![state];
    parts.extend(ping);
    if let Some(images) = activity.images {
        parts.push(
            t!(
                "ui_footer.images",
                done = images.sent + images.failed,
                total = images.total
            )
            .into_owned(),
        );
    }
    match activity.files {
        0 => {}
        1 => parts.push(t!("ui_footer.files_one").into_owned()),
        n => parts.push(t!("ui_footer.files_many", n = n).into_owned()),
    }
    parts
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn info(state: ConnectionState) -> ServerInfo {
        ServerInfo {
            state,
            name: "Azeroth".into(),
            online: 3,
            round_trip: Some(Duration::from_millis(33)),
        }
    }

    #[test]
    fn footer_names_connection_ping_and_what_is_moving() {
        crate::locale::german_for_tests();
        let busy = Activity {
            images: Some(BatchProgress {
                sent: 11,
                failed: 1,
                total: 40,
                fraction: 0.3,
            }),
            files: 2,
        };
        assert_eq!(
            footer_parts(&info(ConnectionState::Connected), busy, false),
            ["Verbunden", "Ping 33 ms", "Bilder 12/40", "2 Übertragungen"]
        );
        let one_file = Activity {
            images: None,
            files: 1,
        };
        assert_eq!(
            footer_parts(&info(ConnectionState::Connected), one_file, false)[2],
            "1 Übertragung"
        );
        assert_eq!(
            footer_parts(
                &info(ConnectionState::Disconnected),
                Activity::default(),
                false
            ),
            Vec::<String>::new()
        );
    }

    #[test]
    fn narrow_footer_keeps_only_the_ping_or_the_state() {
        crate::locale::german_for_tests();
        assert_eq!(
            footer_parts(&info(ConnectionState::Connected), Activity::default(), true),
            ["Ping 33 ms"]
        );
        assert_eq!(
            footer_parts(
                &info(ConnectionState::Connecting),
                Activity::default(),
                true
            ),
            ["Verbinde …"]
        );
        assert!(!VERSION.is_empty());
    }
}
