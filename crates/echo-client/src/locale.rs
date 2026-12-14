//! Welche Sprache die Oberflaeche spricht (echo-320). Die Texte stehen in
//! `locales/<sprache>.yml`; hier wird nur gewaehlt, nicht uebersetzt.

/// Die Sprachen mit eigener Datei unter `locales/`.
/// Eine Variante je Sprache: `pt` meint hier immer Brasilien, die groessere
/// Gruppe.
pub const SUPPORTED: [&str; 7] = ["de", "en", "es", "fr", "it", "nl", "pt-BR"];

/// Fuer Systeme in einer Sprache, die echo nicht kennt: Englisch versteht
/// dort eher jemand als Deutsch.
pub const FALLBACK: &str = "en";

/// Die unterstuetzte Sprache zu einer Angabe wie `de-AT`, `fr_FR.UTF-8`
/// oder `EN`; `None`, wenn echo sie nicht kennt.
#[must_use]
pub fn supported(tag: &str) -> Option<&'static str> {
    let language = tag
        .split(['-', '_', '.'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    SUPPORTED
        .into_iter()
        .find(|l| l.split('-').next() == Some(language.as_str()))
}

/// Die Sprache fuer eine Angabe des Systems, sonst [`FALLBACK`].
#[must_use]
pub fn pick(system: Option<&str>) -> &'static str {
    system.and_then(supported).unwrap_or(FALLBACK)
}

/// Setzt die Sprache fuer echo und gpui-kit, vor dem ersten Fenster.
/// gpui-kit hat kein `de`; seine wenigen eigenen Texte bleiben dann Englisch.
pub fn set(locale: &str) {
    rust_i18n::set_locale(locale);
}

/// Die Sprache des Systems, wie [`pick`] sie waehlt.
#[must_use]
pub fn from_system() -> &'static str {
    pick(sys_locale::get_locale().as_deref())
}

/// Tests vergleichen mit den deutschen Texten; `rust-i18n` beginnt aber mit
/// `en`. Alle Tests setzen denselben Wert, parallele Tests stoeren sich nicht.
#[cfg(test)]
pub(crate) fn german_for_tests() {
    set("de");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn region_and_encoding_are_ignored() {
        assert_eq!(supported("de-AT"), Some("de"));
        assert_eq!(supported("fr_FR.UTF-8"), Some("fr"));
        assert_eq!(supported("ES"), Some("es"));
        assert_eq!(supported("en"), Some("en"));
        assert_eq!(supported("pt-PT"), Some("pt-BR"));
        assert_eq!(supported("pt_BR.UTF-8"), Some("pt-BR"));
        assert_eq!(supported("nl-BE"), Some("nl"));
    }

    #[test]
    fn unknown_languages_fall_back_to_english() {
        assert_eq!(supported("ja-JP"), None);
        assert_eq!(pick(Some("ja-JP")), "en");
        assert_eq!(pick(None), "en");
        assert_eq!(pick(Some("de-CH")), "de");
    }
}
