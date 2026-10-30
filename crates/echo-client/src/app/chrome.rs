//! Kleine Bausteine, die mehrere Screens teilen (aus `Chrome.cs`): der
//! Kreis einer Person in ihrer Farbe, der Grund einer Zeile, das Kuerzel
//! eines Servers.

use echo_core::{avatar_color, avatar_initial};
use echo_ui::Ui;
use echo_ui::gfx::{TRANSPARENT, lerp};
use echo_ui::tokens::{self as tok, AVATAR_COLORS};
use echo_ui::widgets::Avatar;
use kurbo::{Point, Rect};

/// Der Kreis fuer eine Person. `key` ist ihr Fingerabdruck, sonst der
/// Name: die Farbe haengt daran, nicht am angezeigten Namen (echo-93).
pub(crate) fn avatar(
    ui: &mut Ui,
    center: Point,
    radius: f64,
    key: &str,
    name: &str,
    talking: f32,
    opacity: f32,
) {
    let initial = avatar_initial(name);
    let color = AVATAR_COLORS[usize::from(avatar_color(key))];
    Avatar {
        talking,
        opacity,
        ..Avatar::new(&initial, color)
    }
    .show(ui, center, radius);
}

/// Der Grund einer Zeile in Baum und Liste (Board "Zustaende"): gedrueckt,
/// gewaehlt oder zur Haelfte des Zeigens eingeblendet.
pub(crate) fn row_background(ui: &mut Ui, r: Rect, hover: f32, pressed: bool, selected: bool) {
    let t = ui.theme;
    let bg = if pressed {
        t.subtle_pressed
    } else if selected {
        t.brand_bg2
    } else {
        lerp(TRANSPARENT, t.subtle_hover, hover)
    };
    ui.fill(r, bg, tok::R_MEDIUM);
}

/// Bis zu zwei Anfangsbuchstaben fuer Kacheln: "Azeroth Voice" -> "AV".
pub(crate) fn initials(name: &str) -> String {
    let mut out: String = name
        .split_whitespace()
        .filter_map(|w| w.chars().find(|c| c.is_alphanumeric()))
        .take(2)
        .flat_map(char::to_uppercase)
        .collect();
    if out.is_empty() {
        out.push('?');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initials_take_two_words() {
        assert_eq!(initials("Azeroth Voice"), "AV");
        assert_eq!(initials("gilde.example:9990"), "G");
        assert_eq!(initials("a b c"), "AB");
        assert_eq!(initials("  "), "?");
        assert_eq!(initials("-- ##"), "?");
    }
}
