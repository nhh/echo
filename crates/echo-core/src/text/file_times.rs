//! Die Spalte "Wann" im Reiter Dateien (echo-114): heute und gestern mit
//! Uhrzeit, aeltere nur mit Datum. Die Worte setzt der Client ein (echo-326).

use time::{Date, PrimitiveDateTime, Time};

/// Was die Spalte zu einem Zeitpunkt sagt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileTime {
    Today(Time),
    Yesterday(Time),
    Date(Date),
}

/// Beide Zeitpunkte in der Ortszeit des Nutzers.
#[must_use]
pub fn file_time(local: PrimitiveDateTime, now: PrimitiveDateTime) -> FileTime {
    match (now.date() - local.date()).whole_days() {
        0 => FileTime::Today(local.time()),
        1 => FileTime::Yesterday(local.time()),
        _ => FileTime::Date(local.date()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::{date, datetime, time};

    #[test]
    fn today_and_yesterday_keep_the_time() {
        let now = datetime!(2026-09-23 20:30);
        assert_eq!(
            file_time(datetime!(2026-09-23 19:58), now),
            FileTime::Today(time!(19:58))
        );
        assert_eq!(
            file_time(datetime!(2026-09-22 22:10), now),
            FileTime::Yesterday(time!(22:10))
        );
    }

    #[test]
    fn older_keeps_the_date() {
        let now = datetime!(2026-09-23 20:30);
        assert_eq!(
            file_time(datetime!(2025-12-31 23:00), now),
            FileTime::Date(date!(2025 - 12 - 31))
        );
    }
}
