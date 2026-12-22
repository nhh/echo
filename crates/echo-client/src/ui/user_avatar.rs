//! Nutzer als ihr Profilbild (echo-374) oder, solange keins da ist, als
//! einfarbiger Kreis ohne Buchstaben (echo-328). Avatar von gpui-kit zeigt
//! bei einem Namen immer Initialen; Server und Favoriten behalten ihn.

use std::hash::{DefaultHasher, Hash as _, Hasher as _};

use gpui_kit::component::{ActiveTheme as _, oklch};
use gpui_kit::{App, Div, Hsla, ParentElement as _, Pixels, Styled as _, div, px};

use super::portraits;

/// Wie `xsmall()` bei gpui-kit: Baum und Kopfzeile.
pub(super) const XSMALL: Pixels = px(16.);
/// Wie `small()` bei gpui-kit: Chat, Posts, eigener Bereich.
pub(super) const SMALL: Pixels = px(24.);

/// Zwoelf Farbtoene im gleichen Abstand, wie bei gpui-kit: genug, um
/// Nachbarn im Baum auseinanderzuhalten, ohne dass zwei fast gleich wirken.
const HUES: u16 = 12;
/// 360 Grad geteilt durch [`HUES`].
const HUE_STEP: f32 = 30.;

/// Helligkeit und Buntheit der Flaeche; OkLCH haelt alle Toene gleich
/// schwer, im Dunkeln etwas heller, damit der Kreis nicht versinkt.
const LIGHT: (f32, f32) = (0.68, 0.13);
const DARK: (f32, f32) = (0.72, 0.12);

/// So weit steht der Farbkreis unter einem Bild zurueck, damit er an
/// dessen weichem Rand nicht durchschimmert.
const UNDERLAY_INSET: Pixels = px(1.);

/// Das Bild zu `key` (dem Fingerabdruck) in `size`; der Kreis darunter in
/// der Farbe von `name` steht schon da, waehrend es laedt.
pub(super) fn user_avatar(key: &str, name: &str, size: Pixels, cx: &App) -> Div {
    let picture = portraits::path(key, cx);
    let inset = if picture.is_some() {
        UNDERLAY_INSET
    } else {
        px(0.)
    };
    circle(name, size, inset, cx)
        .children(picture.map(|path| portraits::round(path, size).absolute().inset_0()))
}

/// Nur der Farbkreis, auch wenn es ein Bild gibt.
pub(super) fn user_circle(name: &str, size: Pixels, cx: &App) -> Div {
    circle(name, size, px(0.), cx)
}

fn circle(name: &str, size: Pixels, inset: Pixels, cx: &App) -> Div {
    div().relative().size(size).flex_shrink_0().child(
        div()
            .absolute()
            .inset(inset)
            .rounded_full()
            .bg(color(name, cx.theme().is_dark())),
    )
}

/// Dieselbe Person hat immer dieselbe Farbe.
fn color(name: &str, dark: bool) -> Hsla {
    let (lightness, chroma) = if dark { DARK } else { LIGHT };
    oklch(lightness, chroma, hue(name))
}

fn hue(name: &str) -> f32 {
    f32::from(step(name)) * HUE_STEP
}

/// Der Platz auf dem Farbkreis, 0 bis `HUES - 1`.
fn step(name: &str) -> u16 {
    let mut hasher = DefaultHasher::new();
    name.hash(&mut hasher);
    // Der Rest ist kleiner als HUES und passt immer in u16.
    u16::try_from(hasher.finish() % u64::from(HUES)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_keeps_its_hue_and_hues_stay_on_the_ring() {
        assert_eq!(hue("Thrall"), hue("Thrall"));
        for name in ["Thrall", "Jaina", "Arthas", "", "Élodie"] {
            let h = hue(name);
            assert!((0.0..360.0).contains(&h), "{name}: {h}");
            assert!((h / HUE_STEP).fract() == 0.0, "{name}: {h}");
        }
    }

    #[test]
    fn names_spread_over_several_hues() {
        let names = [
            "Thrall", "Jaina", "Arthas", "Sylvanas", "Anduin", "Illidan", "Tyrande", "Grom",
            "Uther",
        ];
        let distinct: std::collections::BTreeSet<_> = names.iter().map(|n| step(n)).collect();
        assert!(distinct.len() >= 4, "{distinct:?}");
    }
}
