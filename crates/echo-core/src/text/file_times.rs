//! Die Spalte "Wann" im Reiter Dateien (echo-114): heute und gestern mit
//! Uhrzeit, aeltere nur mit Datum.

use time::PrimitiveDateTime;

/// Beide Zeitpunkte in der Ortszeit des Nutzers.
#[must_use]
pub fn file_time_label(local: PrimitiveDateTime, now: PrimitiveDateTime) -> String {
    let ago = (now.date() - local.date()).whole_days();
    let clock = format!("{:02}:{:02}", local.hour(), local.minute());
    match ago {
        0 => format!("Heute, {clock}"),
        1 => format!("Gestern, {clock}"),
        _ => format!(
            "{:02}.{:02}.{:02}",
            local.day(),
            u8::from(local.month()),
            local.year().rem_euclid(100)
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::datetime;

    #[test]
    fn today_and_yesterday_show_the_time() {
        let now = datetime!(2026-09-23 20:30);
        assert_eq!(
            file_time_label(datetime!(2026-09-23 19:58), now),
            "Heute, 19:58"
        );
        assert_eq!(
            file_time_label(datetime!(2026-09-22 22:10), now),
            "Gestern, 22:10"
        );
    }

    #[test]
    fn older_shows_the_date() {
        let now = datetime!(2026-09-23 20:30);
        assert_eq!(file_time_label(datetime!(2026-09-20 9:00), now), "20.09.26");
        assert_eq!(
            file_time_label(datetime!(2025-12-31 23:00), now),
            "31.12.25"
        );
    }
}
