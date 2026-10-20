//! Byte-Zahlen, wie der Explorer sie zeigt, mit deutschem Komma: "4,6 MB",
//! "12,4 von 20,0 MB", "4,1 MB/s" (echo-115).

const STEP: f64 = 1024.0;
const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];

/// "500 B", "3 KB", "4,6 MB": eine Stelle nach dem Komma, nur wenn sie
/// nicht 0 ist.
#[must_use]
pub fn format_bytes(bytes: u64) -> String {
    let (value, unit) = scale(bytes);
    if unit == 0 {
        return format!("{bytes} B");
    }
    let (whole, tenth) = tenths(value);
    if tenth == 0 {
        format!("{whole} {}", UNITS[unit])
    } else {
        format!("{whole},{tenth} {}", UNITS[unit])
    }
}

/// Fortschritt in der Einheit der Gesamtgroesse, beide mit einer Stelle,
/// damit die Zahl beim Zaehlen nicht springt.
#[must_use]
pub fn format_progress(done: u64, total: u64) -> String {
    let (value, unit) = scale(total);
    if unit == 0 {
        return format!("{done} von {total} B");
    }
    let part = to_f64(done) / STEP.powi(i32::try_from(unit).unwrap_or(0));
    format!(
        "{} von {} {}",
        one_place(part),
        one_place(value),
        UNITS[unit]
    )
}

/// "4,1 MB/s"; Bruchteile eines Bytes zaehlen nicht.
#[must_use]
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub fn format_rate(bytes_per_second: f64) -> String {
    // `as` saettigt: negativ und NaN werden 0, wie es eine Rate sein soll.
    format_bytes(bytes_per_second as u64) + "/s"
}

fn scale(bytes: u64) -> (f64, usize) {
    let mut value = to_f64(bytes);
    let mut unit = 0;
    while value >= STEP && unit < UNITS.len() - 1 {
        value /= STEP;
        unit += 1;
    }
    (value, unit)
}

fn one_place(value: f64) -> String {
    let (whole, tenth) = tenths(value);
    format!("{whole},{tenth}")
}

/// Auf eine Stelle gerundet, die Haelfte weg von 0 wie .NET; `format!`
/// rundete die Haelfte zur geraden Ziffer.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn tenths(value: f64) -> (u64, u64) {
    let tenths = (value * 10.0).round().max(0.0) as u64;
    (tenths / 10, tenths % 10)
}

#[allow(clippy::cast_precision_loss)]
fn to_f64(bytes: u64) -> f64 {
    // Bis 2^53 genau; darueber zaehlt die letzte Stelle in TB nicht mehr.
    bytes as f64
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const KB: u64 = 1024;
    const MB: u64 = 1024 * KB;
    const GB: u64 = 1024 * MB;

    #[test]
    fn formats_with_german_comma() {
        for (bytes, text) in [
            (500, "500 B"),
            (3 * KB, "3 KB"),
            (860 * KB, "860 KB"),
            (4 * MB + 630 * KB, "4,6 MB"),
            (5 * GB, "5 GB"),
        ] {
            assert_eq!(format_bytes(bytes), text);
        }
    }

    #[test]
    fn progress_uses_the_unit_of_the_total() {
        assert_eq!(
            format_progress(12 * MB + 410 * KB, 20 * MB),
            "12,4 von 20,0 MB"
        );
        assert_eq!(format_progress(512 * MB, 2 * GB), "0,5 von 2,0 GB");
        assert_eq!(format_progress(10, 700), "10 von 700 B");
    }

    #[test]
    #[allow(clippy::cast_precision_loss)]
    fn rate_is_per_second() {
        assert_eq!(format_rate(4.1 * MB as f64), "4,1 MB/s");
        assert_eq!(format_rate(-3.0), "0 B/s");
    }

    #[test]
    fn halves_round_away_from_zero() {
        // 1,25 KB liegt genau auf der Haelfte.
        assert_eq!(format_bytes(1280), "1,3 KB");
    }

    proptest! {
        #[test]
        fn every_size_has_a_number_and_a_known_unit(bytes in any::<u64>()) {
            let text = format_bytes(bytes);
            let (number, unit) = text.split_once(' ').unwrap();
            prop_assert!(UNITS.contains(&unit));
            prop_assert!(number.chars().all(|c| c.is_ascii_digit() || c == ','));
            prop_assert!(!number.ends_with(",0"));
        }

        #[test]
        fn progress_never_shows_more_digits_than_one(done in any::<u64>(), total in any::<u64>()) {
            let text = format_progress(done, total);
            prop_assert!(text.contains(" von "));
            if total >= KB {
                for number in text.split(' ').filter(|w| w.contains(',')) {
                    prop_assert_eq!(number.split_once(',').unwrap().1.len(), 1);
                }
            }
        }
    }
}
