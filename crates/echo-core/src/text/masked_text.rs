//! Rechnet eine Aenderung an einer Maske auf den geheimen Text zurueck
//! (echo-100). Das Eingabefeld sieht nur Punkte; nach einem Frame kennt man
//! die neue Laenge der Maske, die neue Einfuegemarke und die Zeichen, die in
//! diesem Frame getippt oder eingefuegt wurden. Jede Aenderung eines Feldes
//! ohne Rueckgaengig ist ein Ersetzen eines zusammenhaengenden Bereichs, und
//! die Marke steht danach hinter dem Eingefuegten — daraus folgt der Bereich.
//!
//! Laengen und Marke zaehlen Zeichen, nicht Bytes.

/// Das Zeichen, das statt jedes geheimen Zeichens zu sehen ist.
pub const MASK: char = '•';

#[must_use]
pub fn mask_of(secret: &str) -> String {
    std::iter::repeat_n(MASK, secret.chars().count()).collect()
}

/// Der geheime Text nach der Aenderung; `None`, wenn Maske und Eingabe
/// nicht zueinander passen (dann besser neu anfangen als raten).
#[must_use]
pub fn apply_mask(secret: &str, mask_len: usize, caret: usize, inserted: &str) -> Option<String> {
    let secret: Vec<char> = secret.chars().collect();
    let inserted_len = inserted.chars().count();
    let start = caret.checked_sub(inserted_len)?;
    let removed = (secret.len() + inserted_len).checked_sub(mask_len)?;
    if start + removed > secret.len() {
        return None;
    }
    let mut result: String = secret[..start].iter().collect();
    result.push_str(inserted);
    result.extend(&secret[start + removed..]);
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mask_has_one_dot_per_character() {
        assert_eq!(mask_of("hallo"), "•••••");
        assert_eq!(mask_of("äö"), "••");
    }

    #[test]
    fn edits_land_in_the_secret() {
        // "geh|" -> tippt "eim", Marke steht danach bei 6.
        assert_eq!(apply_mask("geh", 6, 6, "eim").unwrap(), "geheim");
        // "gim" mit Marke nach "g" -> "eh" rein: Marke bei 3.
        assert_eq!(apply_mask("gim", 5, 3, "eh").unwrap(), "gehim");
        // Rueckschritt nach "gehe": Marke 3, Laenge 5.
        assert_eq!(apply_mask("geheim", 5, 3, "").unwrap(), "gehim");
        // Auswahl "hei" durch "X" ersetzt.
        assert_eq!(apply_mask("geheim", 4, 3, "X").unwrap(), "geXm");
        assert_eq!(apply_mask("", 7, 7, "hunter2").unwrap(), "hunter2");
        // Nur die Marke bewegt.
        assert_eq!(apply_mask("geheim", 6, 2, "").unwrap(), "geheim");
        assert_eq!(apply_mask("grün", 5, 4, "ß").unwrap(), "grüßn");
    }

    #[test]
    fn impossible_changes_are_rejected() {
        // Laenger ohne Eingabe.
        assert_eq!(apply_mask("abc", 5, 1, ""), None);
        // Marke vor dem Eingefuegten.
        assert_eq!(apply_mask("abc", 4, 0, "xy"), None);
        assert_eq!(apply_mask("abc", 1, 3, ""), None);
    }
}
