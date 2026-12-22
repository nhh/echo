//! Pruefen der Kommandozeile und ihre Meldungen. Liegt in der Bibliothek,
//! weil nur hier die Texte aus `locales/de.yml` erreichbar sind (`t!` ist
//! an das Crate mit `i18n!` gebunden).

use std::path::Path;

use rust_i18n::t;

use crate::accent::{Accent, AccentError};
use crate::shot::View;

/// Wert von `--view`.
pub fn parse_view(value: &str) -> Result<View, String> {
    View::parse(value).ok_or_else(|| {
        let names: Vec<_> = View::ALL.iter().map(|v| v.name()).collect();
        t!("cli.expected_one_of", names = names.join(", ")).into_owned()
    })
}

/// „1280x800“; beide Kanten zwischen 200 und 8000.
pub fn parse_size(value: &str) -> Result<(f32, f32), String> {
    let edge = |v: &str| {
        v.trim()
            .parse::<f32>()
            .ok()
            .filter(|v| (200.0..=8000.0).contains(v))
    };
    value
        .split_once(['x', '×'])
        .and_then(|(w, h)| Some((edge(w)?, edge(h)?)))
        .ok_or_else(|| t!("cli.expected_size", value = value).into_owned())
}

/// Wert von `--accent`.
pub fn parse_accent(value: &str) -> Result<Accent, String> {
    value.parse().map_err(|e: AccentError| e.to_string())
}

/// Wert von `--lang`.
pub fn parse_lang(value: &str) -> Result<&'static str, String> {
    crate::locale::supported(value).ok_or_else(|| {
        t!(
            "cli.expected_one_of",
            names = crate::locale::SUPPORTED.join(", ")
        )
        .into_owned()
    })
}

/// `--shot` konnte nicht geschrieben werden.
#[must_use]
pub fn not_writable(path: &Path) -> String {
    t!("cli.not_writable", path = path.display()).into_owned()
}

/// Es gibt keinen Profilordner und `--data` fehlt.
#[must_use]
pub fn no_profile() -> String {
    t!("cli.no_profile").into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_accepts_both_separators() {
        assert_eq!(parse_size("1280x800"), Ok((1280.0, 800.0)));
        assert_eq!(parse_size("400×800"), Ok((400.0, 800.0)));
    }

    #[test]
    fn size_rejects_out_of_range() {
        crate::locale::german_for_tests();
        assert_eq!(
            parse_size("100x800"),
            Err("BxH erwartet, nicht „100x800“".to_owned())
        );
    }

    #[test]
    fn view_lists_names_on_error() {
        crate::locale::german_for_tests();
        let error = parse_view("nichts").unwrap_err();
        assert!(error.starts_with("eins von chat, "), "{error}");
    }
}
