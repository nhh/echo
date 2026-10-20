//! Der Kreis mit Initiale, der fuer einen Nutzer steht (echo-93). Die Farbe
//! haengt am Fingerabdruck, nicht am Namen: wer sich umbenennt, behaelt
//! seine Farbe, und zwei gleichnamige Nutzer sind trotzdem zu
//! unterscheiden. Die Farben selbst kennt nur die Oberflaeche.

use sha2::{Digest, Sha256};

/// So viele Farben hat die Palette der Oberflaeche.
pub const AVATAR_COLORS: u8 = 8;

/// Die Farbe in der Palette, 0 bis [`AVATAR_COLORS`] - 1.
#[must_use]
pub fn avatar_color(fingerprint: &str) -> u8 {
    Sha256::digest(fingerprint.as_bytes())[0] % AVATAR_COLORS
}

/// Der erste Buchstabe oder die erste Ziffer des Namens, gross; "?", wenn
/// der Name keinen hat (etwa nur Sonderzeichen).
#[must_use]
pub fn avatar_initial(name: &str) -> String {
    name.chars()
        .find(|c| c.is_alphanumeric())
        .map_or_else(|| "?".to_owned(), |c| c.to_uppercase().collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn the_same_fingerprint_always_gets_the_same_color() {
        assert_eq!(avatar_color("SHA256:abc"), avatar_color("SHA256:abc"));
    }

    #[test]
    fn colors_spread_over_the_whole_palette() {
        let used: HashSet<_> = (0..200).map(|i| avatar_color(&format!("uid{i}"))).collect();
        assert!(used.iter().all(|c| *c < AVATAR_COLORS));
        assert_eq!(used.len(), usize::from(AVATAR_COLORS));
    }

    #[test]
    fn the_initial_is_the_first_letter_or_digit() {
        for (name, initial) in [
            ("Thrall", "T"),
            ("jaina", "J"),
            ("[AFK] Uther", "A"),
            ("_42er", "4"),
            ("Ölfass", "Ö"),
            ("---", "?"),
            ("", "?"),
        ] {
            assert_eq!(avatar_initial(name), initial, "{name}");
        }
    }
}
