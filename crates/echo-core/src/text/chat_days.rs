//! Die Tagestrenner im Chat (echo-109): "Heute", "Gestern", in dieser Woche
//! der Wochentag, sonst das Datum; im laufenden Jahr ohne Jahreszahl.
//!
//! Die Namen stehen hier fest, statt aus einer Locale zu kommen: die Exe
//! bringt keine mit.

use time::Date;

/// So viele Tage zurueck steht noch der Wochentag statt des Datums.
const WEEKDAY_RANGE: i64 = 6;

const WEEKDAYS: [&str; 7] = [
    "Sonntag",
    "Montag",
    "Dienstag",
    "Mittwoch",
    "Donnerstag",
    "Freitag",
    "Samstag",
];

const MONTHS: [&str; 12] = [
    "Januar",
    "Februar",
    "März",
    "April",
    "Mai",
    "Juni",
    "Juli",
    "August",
    "September",
    "Oktober",
    "November",
    "Dezember",
];

/// Die Beschriftung des Trenners vor `day`, von `today` aus gesehen; beide
/// in der Ortszeit des Nutzers. Ein Tag in der Zukunft (vorgestellte Uhr des
/// Absenders) zeigt sein Datum, statt "Heute" zu luegen.
#[must_use]
pub fn day_label(day: Date, today: Date) -> String {
    let ago = (today - day).whole_days();
    match ago {
        0 => "Heute".to_owned(),
        1 => "Gestern".to_owned(),
        2..=WEEKDAY_RANGE => {
            WEEKDAYS[usize::from(day.weekday().number_days_from_sunday())].to_owned()
        }
        _ => {
            let text = format!(
                "{}. {}",
                day.day(),
                MONTHS[usize::from(u8::from(day.month())) - 1]
            );
            if day.year() == today.year() {
                text
            } else {
                format!("{text} {}", day.year())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::date;

    #[test]
    fn labels_follow_the_distance_to_today() {
        let today = date!(2026 - 09 - 23);
        for (day, expected) in [
            (date!(2026 - 09 - 23), "Heute"),
            (date!(2026 - 09 - 22), "Gestern"),
            (date!(2026 - 09 - 21), "Montag"),
            (date!(2026 - 09 - 17), "Donnerstag"),
            (date!(2026 - 09 - 16), "16. September"),
            (date!(2025 - 12 - 31), "31. Dezember 2025"),
            (date!(2026 - 03 - 01), "1. März"),
        ] {
            assert_eq!(day_label(day, today), expected);
        }
    }

    #[test]
    fn a_future_day_shows_its_date() {
        assert_eq!(
            day_label(date!(2026 - 09 - 25), date!(2026 - 09 - 23)),
            "25. September"
        );
    }
}
