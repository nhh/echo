//! Zeilenumbruch fuer Chatnachrichten (echo-111): an Leerzeichen und
//! Zeilenenden, aber ein Wort, das allein zu breit ist (lange Links), wird
//! an beliebiger Stelle geteilt statt ueber den Rand zu laufen. Wie breit
//! ein Text ist, weiss nur die Oberflaeche; hier steht sie als
//! [`TextMeasure`].

use std::ops::Range;

/// Misst die Breite eines Texts in derselben Einheit wie `max_width`.
pub trait TextMeasure {
    fn width(&self, text: &str) -> f32;
}

impl<F: Fn(&str) -> f32> TextMeasure for F {
    fn width(&self, text: &str) -> f32 {
        self(text)
    }
}

/// Eine umbrochene Zeile als Ausschnitt des Ausgangstexts (Bytes, auf
/// Zeichengrenzen), damit Links ueber den Umbruch hinweg wiedergefunden
/// werden.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextLine {
    pub start: usize,
    pub len: usize,
}

impl TextLine {
    #[must_use]
    pub fn end(&self) -> usize {
        self.start + self.len
    }

    #[must_use]
    pub fn range(&self) -> Range<usize> {
        self.start..self.end()
    }
}

/// Die Zeilen von `text`; leerer Text ist eine leere Zeile.
#[must_use]
pub fn wrap_lines(text: &str, measure: &impl TextMeasure, max_width: f32) -> Vec<TextLine> {
    let mut lines = Vec::new();
    let mut start = 0;
    loop {
        let end = text[start..].find('\n').map_or(text.len(), |i| start + i);
        paragraph(text, start..end, measure, max_width, &mut lines);
        if end == text.len() {
            return lines;
        }
        start = end + 1;
    }
}

fn paragraph(
    text: &str,
    range: Range<usize>,
    measure: &impl TextMeasure,
    max_width: f32,
    lines: &mut Vec<TextLine>,
) {
    let end = range.end;
    let mut line_start: Option<usize> = None;
    let mut line_end = range.start;
    let mut pos = range.start;
    while pos <= end {
        let word_end = text[pos..end].find(' ').map_or(end, |i| pos + i);
        match line_start {
            Some(start) if measure.width(&text[start..word_end]) <= max_width => {
                line_end = word_end;
            }
            _ => {
                if let Some(start) = line_start {
                    lines.push(line(start, line_end));
                }
                line_start = Some(split_long_word(
                    text,
                    pos..word_end,
                    measure,
                    max_width,
                    lines,
                ));
                line_end = word_end;
            }
        }
        pos = word_end + 1;
    }
    let start = line_start.unwrap_or(range.start);
    lines.push(line(start, line_end));
}

/// Gibt volle Zeilen eines zu breiten Worts aus; liefert, wo der Rest beginnt.
fn split_long_word(
    text: &str,
    word: Range<usize>,
    measure: &impl TextMeasure,
    max_width: f32,
    lines: &mut Vec<TextLine>,
) -> usize {
    let mut start = word.start;
    while text[start..word.end].chars().nth(1).is_some()
        && measure.width(&text[start..word.end]) > max_width
    {
        let cut = longest_fit(text, start..word.end, measure, max_width);
        lines.push(line(start, cut));
        start = cut;
    }
    start
}

/// Das weiteste Ende, bis zu dem der Text noch passt; mindestens ein
/// Zeichen und nie mitten in einem Zeichen. Der Bereich hat mindestens zwei.
fn longest_fit(
    text: &str,
    word: Range<usize>,
    measure: &impl TextMeasure,
    max_width: f32,
) -> usize {
    // Moegliche Schnitte: jede Zeichengrenze echt zwischen Anfang und Ende.
    let cuts: Vec<usize> = text[word.clone()]
        .char_indices()
        .skip(1)
        .map(|(i, _)| word.start + i)
        .collect();
    let Some(last) = cuts.len().checked_sub(1) else {
        return word.end;
    };
    let (mut lo, mut hi) = (0, last);
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if measure.width(&text[word.start..cuts[mid]]) <= max_width {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    cuts[lo]
}

fn line(start: usize, end: usize) -> TextLine {
    TextLine {
        start,
        len: end - start,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// Jedes Zeichen ist eine Einheit breit.
    #[allow(clippy::cast_precision_loss)]
    fn chars(text: &str) -> f32 {
        text.chars().count() as f32
    }

    fn wrap(text: &str, max: f32) -> Vec<&str> {
        wrap_lines(text, &chars, max)
            .iter()
            .map(|l| &text[l.range()])
            .collect()
    }

    #[test]
    fn breaks_at_spaces() {
        assert_eq!(wrap("aaa bbb ccc", 7.0), ["aaa bbb", "ccc"]);
    }

    #[test]
    fn splits_a_word_that_is_too_wide_alone() {
        assert_eq!(wrap("abcdefghij", 4.0), ["abcd", "efgh", "ij"]);
    }

    #[test]
    fn long_word_starts_on_its_own_line() {
        assert_eq!(wrap("ab cdefghij", 4.0), ["ab", "cdef", "ghij"]);
    }

    #[test]
    fn rest_of_a_long_word_shares_the_line_with_what_follows() {
        assert_eq!(wrap("abcdef g", 4.0), ["abcd", "ef g"]);
    }

    #[test]
    fn keeps_line_breaks() {
        assert_eq!(wrap("eins\n\nzwei", 10.0), ["eins", "", "zwei"]);
    }

    #[test]
    fn empty_text_is_one_empty_line() {
        assert_eq!(wrap("", 10.0), [""]);
    }

    #[test]
    fn never_splits_a_character() {
        assert_eq!(wrap("a\u{1F600}büß", 2.0), ["a\u{1F600}", "bü", "ß"]);
        // Breiter als erlaubt, aber ein Zeichen geht immer.
        assert_eq!(wrap("ab", 0.5), ["a", "b"]);
    }

    proptest! {
        #[test]
        fn lines_cover_the_text_in_order(text in "[a-zäö \u{1F600}\n]{0,40}", max in 1.0f32..12.0) {
            let lines = wrap_lines(&text, &chars, max);
            prop_assert!(!lines.is_empty());
            let mut previous = 0;
            for line in &lines {
                prop_assert!(line.start >= previous);
                let slice = &text[line.range()];
                prop_assert!(!slice.contains('\n'));
                // Zu breit ist eine Zeile nur, wenn sie ein einziges Zeichen ist.
                prop_assert!(chars(slice) <= max || slice.chars().count() <= 1);
                previous = line.end();
            }
            let kept: String = lines.iter().map(|l| &text[l.range()]).collect::<String>();
            let wanted: String = text.chars().filter(|c| *c != ' ' && *c != '\n').collect();
            prop_assert_eq!(kept.replace(' ', ""), wanted);
        }
    }
}
