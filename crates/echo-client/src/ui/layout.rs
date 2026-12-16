//! Gemeinsame Masse, Abstaende und Rahmen der Oberflaeche: Kopf- und
//! Fussleisten teilen dieselbe Hoehe, damit Trennlinien quer ueber
//! Seitenleiste und Inhalt in einer Flucht liegen; Karten, Blasen und
//! Dialog-Fusszeilen folgen demselben Raster.

use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::{App, Div, Pixels, Styled as _, px};

/// Hoehe der oberen Leisten (Serverkopf und Kanalkopf), damit ihre
/// Trennlinien buendig durchlaufen.
pub(super) const BAR_HEADER_H: f32 = 64.0;
/// Hoehe der unteren Leisten (Eigenleiste, Chat-Eingabe, Dateifuss),
/// damit auch unten eine durchgehende Linie entsteht.
pub(super) const BAR_FOOTER_H: f32 = 64.0;

/// Breite der senkrechten App-Leiste.
pub(super) const APP_BAR_W: f32 = 52.0;
/// Hoehe der waagerechten App-Leiste im schmalen Fenster.
pub(super) const APP_BAR_NARROW_H: f32 = 44.0;
/// Kantenlaenge der App-Knoepfe und ihrer Symbole, breit und schmal.
pub(super) const APP_BUTTON: f32 = 36.0;
pub(super) const APP_BUTTON_NARROW: f32 = 32.0;
pub(super) const APP_ICON: f32 = 20.0;
pub(super) const APP_ICON_NARROW: f32 = 18.0;
/// Oberer Einzug der senkrechten App-Leiste: setzt den ersten Knopf mittig
/// auf die Hoehe von Server- und Kanalkopf.
pub(super) const APP_BAR_TOP_PAD: f32 = (BAR_HEADER_H - APP_BUTTON) / 2.0;

/// Seitlicher Rand des Inhalts aller Apps (Timeline, Chat, Dateien), damit
/// nichts am Fensterrand klebt (echo-300).
pub(super) const APP_INSET: f32 = 24.0;
/// Schmaler Rand bei schmalen Fenstern, wo jeder Pixel Breite zaehlt.
pub(super) const APP_INSET_NARROW: f32 = 12.0;

/// Innenabstand von Karten (Timeline-Composer und Post-Karten), damit
/// Eingabe und Beitraege auf derselben Kante sitzen.
pub(super) const CARD_PAD_X: f32 = 16.0;
pub(super) const CARD_PAD_Y: f32 = 14.0;

/// Innenabstand einer Sprechblase und Abstand zur vorigen Zeile.
pub(super) const BUBBLE_PAD_X: f32 = 12.0;
pub(super) const BUBBLE_PAD_Y: f32 = 8.0;
pub(super) const BUBBLE_GAP: f32 = 4.0;
/// Toenung und Rand eigener Nachrichten und Reaktionen.
pub(super) const OWN_TINT: f32 = 0.12;
pub(super) const OWN_BORDER_TINT: f32 = 0.28;

/// Reaktions-Pille und eigenes Emoji darin (Chat, Posts, Kommentare).
pub(super) const REACTION_H: f32 = 26.0;
pub(super) const REACTION_IMAGE: f32 = 18.0;

/// Der seitliche Rand fuer den Inhalt einer App.
pub(super) fn app_inset(narrow: bool) -> Pixels {
    px(if narrow { APP_INSET_NARROW } else { APP_INSET })
}

/// Einheitliche Fusszeile fuer Dialoge: feine Trennlinie oben, rechtsbuendige
/// Knoepfe mit festem Abstand.
pub(super) fn dialog_footer(cx: &App) -> Div {
    h_flex()
        .w_full()
        .pt_3()
        .gap_2()
        .justify_end()
        .border_t_1()
        .border_color(cx.theme().border)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_bar_first_button_centers_on_header() {
        const {
            assert!(APP_BAR_W > APP_BUTTON);
            assert!(APP_BAR_NARROW_H > APP_BUTTON_NARROW);
        }
        assert!((APP_BAR_TOP_PAD * 2.0 + APP_BUTTON - BAR_HEADER_H).abs() < f32::EPSILON);
    }

    #[test]
    fn header_and_footer_bars_match_in_height() {
        assert!((BAR_HEADER_H - BAR_FOOTER_H).abs() < f32::EPSILON);
    }

    #[test]
    fn app_inset_shrinks_for_narrow_windows() {
        assert_eq!(app_inset(false), px(APP_INSET));
        assert_eq!(app_inset(true), px(APP_INSET_NARROW));
        assert!(app_inset(true) < app_inset(false));
    }
}
