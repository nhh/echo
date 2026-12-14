//! Tagestrenner und Zeitangaben.

use echo_core::text::{DayLabel, FileTime};
use rust_i18n::t;
use time::{Month, Weekday};

/// Der Tagestrenner im Chat.
#[must_use]
pub fn day_label(label: DayLabel) -> String {
    match label {
        DayLabel::Today => t!("days.today").into_owned(),
        DayLabel::Yesterday => t!("days.yesterday").into_owned(),
        DayLabel::Weekday(day) => weekday(day),
        DayLabel::Date {
            day,
            month: m,
            year: None,
        } => t!("days.date", day = day, month = month(m)).into_owned(),
        DayLabel::Date {
            day,
            month: m,
            year: Some(year),
        } => t!("days.date_year", day = day, month = month(m), year = year).into_owned(),
    }
}

/// Die Spalte "Wann" im Dateibereich; Zahlen zweistellig wie auf Uhren.
#[must_use]
pub fn file_time(time: FileTime) -> String {
    let clock = |at: time::Time| format!("{:02}:{:02}", at.hour(), at.minute());
    match time {
        FileTime::Today(at) => t!("file_time.today", time = clock(at)).into_owned(),
        FileTime::Yesterday(at) => t!("file_time.yesterday", time = clock(at)).into_owned(),
        FileTime::Date(date) => t!(
            "file_time.date",
            day = format!("{:02}", date.day()),
            month = format!("{:02}", u8::from(date.month())),
            year = format!("{:02}", date.year().rem_euclid(100))
        )
        .into_owned(),
    }
}

fn weekday(day: Weekday) -> String {
    match day {
        Weekday::Monday => t!("days.monday"),
        Weekday::Tuesday => t!("days.tuesday"),
        Weekday::Wednesday => t!("days.wednesday"),
        Weekday::Thursday => t!("days.thursday"),
        Weekday::Friday => t!("days.friday"),
        Weekday::Saturday => t!("days.saturday"),
        Weekday::Sunday => t!("days.sunday"),
    }
    .into_owned()
}

fn month(month: Month) -> String {
    match month {
        Month::January => t!("months.january"),
        Month::February => t!("months.february"),
        Month::March => t!("months.march"),
        Month::April => t!("months.april"),
        Month::May => t!("months.may"),
        Month::June => t!("months.june"),
        Month::July => t!("months.july"),
        Month::August => t!("months.august"),
        Month::September => t!("months.september"),
        Month::October => t!("months.october"),
        Month::November => t!("months.november"),
        Month::December => t!("months.december"),
    }
    .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::{date, time};

    #[test]
    fn german_day_labels() {
        crate::locale::german_for_tests();
        assert_eq!(day_label(DayLabel::Today), "Heute");
        assert_eq!(day_label(DayLabel::Weekday(Weekday::Monday)), "Montag");
        let march = DayLabel::Date {
            day: 1,
            month: Month::March,
            year: None,
        };
        assert_eq!(day_label(march), "1. März");
        let old = DayLabel::Date {
            day: 31,
            month: Month::December,
            year: Some(2025),
        };
        assert_eq!(day_label(old), "31. Dezember 2025");
    }

    #[test]
    fn german_file_times() {
        crate::locale::german_for_tests();
        assert_eq!(file_time(FileTime::Today(time!(9:05))), "Heute, 09:05");
        assert_eq!(
            file_time(FileTime::Yesterday(time!(22:10))),
            "Gestern, 22:10"
        );
        assert_eq!(file_time(FileTime::Date(date!(2026 - 09 - 02))), "02.09.26");
    }
}
