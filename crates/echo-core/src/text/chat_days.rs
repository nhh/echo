//! Die Tagestrenner im Chat (echo-109): heute, gestern, in dieser Woche
//! der Wochentag, sonst das Datum; im laufenden Jahr ohne Jahreszahl.
//!
//! Hier steht nur, welcher Fall gilt; die Worte setzt der Client in der
//! Sprache des Nutzers ein (echo-326).

use time::{Date, Month, Weekday};

/// So viele Tage zurueck steht noch der Wochentag statt des Datums.
const WEEKDAY_RANGE: i64 = 6;

/// Was der Trenner vor einem Tag sagt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DayLabel {
    Today,
    Yesterday,
    Weekday(Weekday),
    /// `year` nur, wenn der Tag nicht im laufenden Jahr liegt.
    Date {
        day: u8,
        month: Month,
        year: Option<i32>,
    },
}

/// Der Trenner vor `day`, von `today` aus gesehen; beide in der Ortszeit des
/// Nutzers. Ein Tag in der Zukunft (vorgestellte Uhr des Absenders) zeigt
/// sein Datum, statt "heute" zu luegen.
#[must_use]
pub fn day_label(day: Date, today: Date) -> DayLabel {
    match (today - day).whole_days() {
        0 => DayLabel::Today,
        1 => DayLabel::Yesterday,
        2..=WEEKDAY_RANGE => DayLabel::Weekday(day.weekday()),
        _ => DayLabel::Date {
            day: day.day(),
            month: day.month(),
            year: (day.year() != today.year()).then_some(day.year()),
        },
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
            (date!(2026 - 09 - 23), DayLabel::Today),
            (date!(2026 - 09 - 22), DayLabel::Yesterday),
            (date!(2026 - 09 - 21), DayLabel::Weekday(Weekday::Monday)),
            (date!(2026 - 09 - 17), DayLabel::Weekday(Weekday::Thursday)),
            (
                date!(2026 - 09 - 16),
                DayLabel::Date {
                    day: 16,
                    month: Month::September,
                    year: None,
                },
            ),
            (
                date!(2025 - 12 - 31),
                DayLabel::Date {
                    day: 31,
                    month: Month::December,
                    year: Some(2025),
                },
            ),
        ] {
            assert_eq!(day_label(day, today), expected);
        }
    }

    #[test]
    fn a_future_day_shows_its_date() {
        assert_eq!(
            day_label(date!(2026 - 09 - 25), date!(2026 - 09 - 23)),
            DayLabel::Date {
                day: 25,
                month: Month::September,
                year: None,
            }
        );
    }
}
