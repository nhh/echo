//! Der Client von echo als Bibliothek: der Kern ohne Oberflaeche
//! (`client`), die Ansichten auf gpui-kit (`ui`), die Verbindung (`link`)
//! und `--shot`. Die Exe in `main.rs` liest nur die Kommandozeile.

#![forbid(unsafe_code)]

// Alle Texte der Oberflaeche stehen in `locales/*.yml` (echo-320). Deutsch
// ist die Referenz und der Rueckfall, wenn eine Sprache einen Schluessel nicht hat.
rust_i18n::i18n!("locales", fallback = "de");

pub mod accent;
pub mod app_status;
pub mod avatar_picture;
pub mod channels;
pub mod chat;
pub mod chat_images;
pub mod chat_videos;
pub mod cinema;
pub mod cli;
pub mod client;
pub mod clip;
pub mod demo;
pub mod dock;
pub mod emoji;
pub mod files;
pub mod link;
pub mod link_quality;
pub mod locale;
pub mod min_delay;
pub mod paths;
pub mod people;
pub mod profile_card;
pub mod profiles;
pub mod radio;
pub mod screen;
pub mod selftest;
pub mod server_picture;
pub mod settings;
pub mod shot;
pub mod start;
pub mod stream_stats;
pub mod stream_subscription;
pub mod texts;
pub mod timeline;
pub mod tree;
pub mod ui;
pub mod update;
pub mod upload_batch;
pub mod voice;
pub mod vpn;

#[cfg(test)]
mod locale_tests {
    use std::collections::BTreeSet;
    use std::path::Path;

    const CALL: &str = concat!("t", "!(");

    /// Liest die Schluessel aller Uebersetzungsaufrufe in den Quelldateien. Ein Schluessel
    /// ohne Eintrag in `de.yml` waere zur Laufzeit als roher Pfad sichtbar.
    fn used_keys() -> BTreeSet<String> {
        let mut keys = BTreeSet::new();
        collect_keys(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut keys,
        );
        keys
    }

    fn collect_keys(dir: &Path, keys: &mut BTreeSet<String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                collect_keys(&path, keys);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let source = std::fs::read_to_string(&path).unwrap();
                for (i, _) in source.match_indices(CALL) {
                    // `print!(` endet ebenfalls auf das Muster.
                    let part_of_word = source[..i]
                        .chars()
                        .next_back()
                        .is_some_and(|c| c.is_alphanumeric() || c == '_');
                    // rustfmt bricht lange Aufrufe um: der Schluessel steht
                    // dann erst in der naechsten Zeile.
                    let rest = source[i + CALL.len()..].trim_start();
                    if let (false, Some(rest)) = (part_of_word, rest.strip_prefix('"'))
                        && let Some(end) = rest.find('"')
                    {
                        keys.insert(rest[..end].to_owned());
                    }
                }
            }
        }
    }

    /// Die Blaetter von `de.yml` als Punkt-Pfade. Die Datei ist bewusst
    /// schlicht: verschachtelte Abschnitte mit zwei Leerzeichen, Werte in
    /// einer Zeile.
    fn defined_keys(locale: &str) -> BTreeSet<String> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("locales/{locale}.yml"));
        let text = std::fs::read_to_string(path).unwrap();
        let mut stack: Vec<String> = Vec::new();
        let mut keys = BTreeSet::new();
        for line in text.lines() {
            let trimmed = line.trim_start();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let depth = (line.len() - trimmed.len()) / 2;
            stack.truncate(depth);
            let (name, value) = trimmed.split_once(':').unwrap();
            if value.trim().is_empty() {
                stack.push(name.to_owned());
            } else {
                let mut key = stack.join(".");
                if !key.is_empty() {
                    key.push('.');
                }
                key.push_str(name);
                keys.insert(key);
            }
        }
        keys
    }

    #[test]
    fn every_used_key_is_translated() {
        let missing: Vec<_> = used_keys()
            .into_iter()
            .filter(|k| crate::_rust_i18n_try_translate("de", k).is_none())
            .collect();
        assert!(missing.is_empty(), "fehlt in de.yml: {missing:?}");
    }

    #[test]
    fn every_translation_is_used() {
        let used = used_keys();
        let unused: Vec<_> = defined_keys("de").difference(&used).cloned().collect();
        assert!(unused.is_empty(), "unbenutzt in de.yml: {unused:?}");
    }

    #[test]
    fn every_language_has_exactly_the_keys_of_de() {
        let reference = defined_keys("de");
        for locale in crate::locale::SUPPORTED {
            let keys = defined_keys(locale);
            let missing: Vec<_> = reference.difference(&keys).collect();
            let extra: Vec<_> = keys.difference(&reference).collect();
            assert!(
                missing.is_empty() && extra.is_empty(),
                "{locale}: fehlt {missing:?}, zu viel {extra:?}"
            );
        }
    }
}
