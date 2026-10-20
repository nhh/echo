//! Findet `http://`- und `https://`-Links in Chatnachrichten (echo-111).
//! Ein Link endet am Leerraum; Satzzeichen am Ende gehoeren zum Satz, eine
//! schliessende Klammer nur, wenn der Link selbst eine geoeffnet hat
//! (Wikipedia-Adressen wie `Foo_(Bar)`).

use std::ops::Range;

/// Ein Link in einem Text: Anfang und Laenge in Bytes, immer auf
/// Zeichengrenzen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinkSpan {
    pub start: usize,
    pub len: usize,
}

impl LinkSpan {
    #[must_use]
    pub fn end(&self) -> usize {
        self.start + self.len
    }

    #[must_use]
    pub fn range(&self) -> Range<usize> {
        self.start..self.end()
    }
}

const SCHEMES: [&str; 2] = ["https://", "http://"];

/// Zeichen, die am Ende eines Links zum umgebenden Satz gehoeren.
const TRAILING_PUNCTUATION: &str = ".,;:!?'\"“”’»›…>";

/// Alle Links in `text`, von vorn nach hinten.
#[must_use]
pub fn find_links(text: &str) -> Vec<LinkSpan> {
    // Die Schemata sind ASCII: klein geschrieben bleiben alle Bytes an ihrem Platz.
    let lower = text.to_ascii_lowercase();
    let mut found = Vec::new();
    let mut pos = 0;
    while let Some((start, scheme)) = next_scheme(text, &lower, pos) {
        let end = text[start..]
            .find(char::is_whitespace)
            .map_or(text.len(), |offset| start + offset);
        let end = trim_end(text, start, end);
        if end - start > scheme.len() {
            found.push(LinkSpan {
                start,
                len: end - start,
            });
        }
        pos = end.max(start + scheme.len());
    }
    found
}

/// Der naechste Anfang eines Links ab `from`, nicht mitten in einem Wort.
fn next_scheme(text: &str, lower: &str, from: usize) -> Option<(usize, &'static str)> {
    SCHEMES
        .iter()
        .filter_map(|scheme| {
            let mut at = from;
            loop {
                let found = at + lower.get(at..)?.find(scheme)?;
                if !text[..found]
                    .chars()
                    .next_back()
                    .is_some_and(char::is_alphanumeric)
                {
                    return Some((found, *scheme));
                }
                at = found + scheme.len();
            }
        })
        .min_by_key(|(start, _)| *start)
}

fn trim_end(text: &str, start: usize, mut end: usize) -> usize {
    while let Some(last) = text[start..end].chars().next_back() {
        let belongs_to_sentence = TRAILING_PUNCTUATION.contains(last)
            || (last == ')' && unbalanced(&text[start..end], '(', ')'))
            || (last == ']' && unbalanced(&text[start..end], '[', ']'));
        if !belongs_to_sentence {
            break;
        }
        end -= last.len_utf8();
    }
    end
}

/// Mehr schliessende als oeffnende Klammern: die letzte gehoert zum Satz.
fn unbalanced(link: &str, open: char, close: char) -> bool {
    let depth: i64 = link
        .chars()
        .map(|c| match c {
            c if c == open => 1,
            c if c == close => -1,
            _ => 0,
        })
        .sum();
    depth < 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn urls(text: &str) -> Vec<&str> {
        find_links(text).iter().map(|l| &text[l.range()]).collect()
    }

    #[test]
    fn finds_a_single_link() {
        assert_eq!(
            urls("Logs vom Raid liegen unter https://logs.example.org/icc-25"),
            ["https://logs.example.org/icc-25"]
        );
    }

    #[test]
    fn leaves_trailing_punctuation_to_the_sentence() {
        assert_eq!(urls("Siehe http://a.example/x."), ["http://a.example/x"]);
        assert_eq!(
            urls("https://a.example, dann weiter"),
            ["https://a.example"]
        );
        assert_eq!(
            urls("Kennst du https://a.example/?q=1?"),
            ["https://a.example/?q=1"]
        );
    }

    #[test]
    fn closing_parenthesis_belongs_to_the_sentence() {
        assert_eq!(urls("(siehe https://a.example/b)"), ["https://a.example/b"]);
    }

    #[test]
    fn balanced_parentheses_stay_in_the_link() {
        let wiki = "https://de.wikipedia.org/wiki/Foo_(Bar)";
        assert_eq!(urls(wiki), [wiki]);
        assert_eq!(urls("(https://de.wikipedia.org/wiki/Foo_(Bar))"), [wiki]);
        assert_eq!(urls("[https://a.example/x]"), ["https://a.example/x"]);
    }

    #[test]
    fn german_quotes_are_not_part_of_the_link() {
        assert_eq!(urls("„https://a.example“"), ["https://a.example"]);
    }

    #[test]
    fn finds_several_links_in_one_line() {
        assert_eq!(
            urls("https://a.example und HTTP://b.example/c"),
            ["https://a.example", "HTTP://b.example/c"]
        );
    }

    #[test]
    fn ignores_the_scheme_alone_and_schemes_inside_words() {
        assert!(urls("nur https:// ohne Ziel").is_empty());
        assert!(urls("xhttps://a.example").is_empty());
        assert!(urls("ftp://a.example").is_empty());
        assert_eq!(
            urls("xhttps://a.example http://b.example"),
            ["http://b.example"]
        );
    }

    proptest! {
        #[test]
        fn links_are_slices_without_space_in_order(text in "(\\PC| |https?://|HTTP://|[().,\\]\\[]){0,60}") {
            let mut previous_end = 0;
            for link in find_links(&text) {
                prop_assert!(link.start >= previous_end);
                let slice = &text[link.range()];
                prop_assert!(slice.to_ascii_lowercase().starts_with("http"));
                prop_assert!(!slice.contains(char::is_whitespace));
                previous_end = link.end();
            }
        }
    }
}
