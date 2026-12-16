//! Das dunkle Design in Dunkelgrau statt Fast-Schwarz (echo-305).
//!
//! gpui-kit zeichnet dunkel auf `neutral-950`; Hover, Auswahl und Raender
//! liegen dort nur wenige Prozent heller und gehen unter. Hier werden die
//! Flaechen des eingebauten dunklen Themes durch abgestufte Grautoene
//! ersetzt: Fenster < Seitenleiste < Inhalt < Popover < Hover < Auswahl.
//! Das helle Design bleibt unveraendert.

use std::rc::Rc;

use gpui_kit::component::{Theme, ThemeConfig, ThemeConfigColors, ThemeRegistry};
use gpui_kit::{App, px};
use serde_json::{Map, Value};

/// Schrift auf allen Flaechen.
const TEXT: &str = "#f2f3f5";
/// Gedaempfte Schrift (Zeiten, Hinweise).
const TEXT_MUTED: &str = "#b5b8bf";
/// Titelleiste und Reiterleiste, die dunkelste Flaeche.
const SURFACE_LOW: &str = "#17181b";
/// Seitenleiste.
const SURFACE_SIDE: &str = "#202125";
/// Inhalt der Apps.
const SURFACE: &str = "#2b2d31";
/// Popover, Menues, Karten.
const SURFACE_RAISED: &str = "#34363c";
/// Hover auf Zeilen und Menueeintraegen.
const SURFACE_HOVER: &str = "#3e4147";
/// Gedrueckt und ausgewaehlt.
const SURFACE_ACTIVE: &str = "#4a4d55";
/// Gedaempfte Flaechen (Platzhalter, Chips).
const SURFACE_MUTED: &str = "#383a40";
/// Raender.
const BORDER: &str = "#3f4147";
/// Rand der Eingabefelder, etwas kraeftiger als `BORDER`.
const BORDER_INPUT: &str = "#4e5058";
/// Ausgewaehlte Zeile in Listen.
const SELECTION: &str = "#3b82f640";

/// Was das eingebaute dunkle Theme ersetzt bekommt, als Schluessel des
/// Theme-Schemas von gpui-kit.
const DARK_GRAY: &[(&str, &str)] = &[
    ("foreground", TEXT),
    ("background", SURFACE),
    ("border", BORDER),
    ("input.border", BORDER_INPUT),
    ("muted.background", SURFACE_MUTED),
    ("muted.foreground", TEXT_MUTED),
    ("accent.background", SURFACE_HOVER),
    ("accent.foreground", TEXT),
    ("popover.background", SURFACE_RAISED),
    ("popover.foreground", TEXT),
    ("secondary.background", SURFACE_MUTED),
    ("secondary.hover.background", SURFACE_HOVER),
    ("secondary.active.background", SURFACE_ACTIVE),
    ("secondary.foreground", TEXT),
    ("list.background", SURFACE),
    ("list.even.background", SURFACE_RAISED),
    ("list.head.background", SURFACE_RAISED),
    ("list.hover.background", SURFACE_HOVER),
    ("list.active.background", SELECTION),
    ("sidebar.background", SURFACE_SIDE),
    ("sidebar.foreground", TEXT),
    ("sidebar.border", BORDER),
    ("sidebar.accent.background", SURFACE_HOVER),
    ("sidebar.accent.foreground", TEXT),
    ("tab_bar.background", SURFACE_LOW),
    ("tab_bar.segmented.background", SURFACE_LOW),
    ("tab.active.background", SURFACE),
    ("tab.active.foreground", TEXT),
    ("title_bar.background", SURFACE_LOW),
    ("title_bar.border", BORDER),
];

/// Ersetzt das dunkle Theme durch das dunkelgraue. Danach laedt
/// `Theme::change(ThemeMode::Dark, …)` es; das helle bleibt, wie es ist.
pub(crate) fn install(cx: &mut App) {
    let base = ThemeRegistry::global(cx)
        .default_dark_theme()
        .as_ref()
        .clone();
    let dark = Rc::new(dark_gray(base));
    Theme::update(cx, |theme| {
        theme.dark_theme = dark;
        // echo nutzt die native Titelleiste des Systems, nicht gpui-kits
        // eigene TitleBar: der Drawer reicht bis an den oberen Fensterrand.
        theme.sheet.margin_top = px(0.0);
    });
}

/// Das eingebaute dunkle Theme mit den Flaechen aus `DARK_GRAY`.
fn dark_gray(mut base: ThemeConfig) -> ThemeConfig {
    base.name = "echo Dunkelgrau".into();
    base.colors = overridden(&base.colors);
    base
}

/// `colors` mit den Werten aus `DARK_GRAY`. Ueber das Schema statt ueber
/// die Felder, damit die Tabelle dieselben Schluessel nutzt wie die
/// Theme-Dateien von gpui-kit.
fn overridden(colors: &ThemeConfigColors) -> ThemeConfigColors {
    let mut map = match serde_json::to_value(colors) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    };
    for (key, value) in DARK_GRAY {
        map.insert((*key).to_owned(), Value::String((*value).to_owned()));
    }
    // Scheitert nur, wenn ein Schluessel aus `DARK_GRAY` nicht im Schema
    // steht; das faengt der Test `every_key_is_in_the_schema` ab. Dann
    // bleibt das eingebaute Theme.
    serde_json::from_value(Value::Object(map)).unwrap_or_else(|_| colors.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::component::try_parse_color;

    /// WCAG-Mindestkontrast fuer Fliesstext (AA).
    const AA: f32 = 4.5;
    /// Mindestabstand der Helligkeit zwischen benachbarten Flaechen, damit
    /// Hover und Auswahl sichtbar sind.
    const STEP: f32 = 1.10;

    fn luminance(color: &str) -> f32 {
        let rgb = try_parse_color(color).expect("Farbe im Test").to_rgb();
        let channel = |c: f32| {
            if c <= 0.039_28 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(rgb.r) + 0.7152 * channel(rgb.g) + 0.0722 * channel(rgb.b)
    }

    fn contrast(a: &str, b: &str) -> f32 {
        let (la, lb) = (luminance(a), luminance(b));
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }

    #[test]
    fn text_is_readable_on_every_surface() {
        for surface in [
            SURFACE_LOW,
            SURFACE_SIDE,
            SURFACE,
            SURFACE_RAISED,
            SURFACE_HOVER,
            SURFACE_ACTIVE,
            SURFACE_MUTED,
        ] {
            assert!(contrast(TEXT, surface) >= AA, "Text auf {surface}");
        }
        for surface in [SURFACE_SIDE, SURFACE, SURFACE_RAISED] {
            assert!(contrast(TEXT_MUTED, surface) >= AA, "Hinweis auf {surface}");
        }
    }

    #[test]
    fn surfaces_step_up_visibly() {
        let steps = [
            SURFACE_LOW,
            SURFACE_SIDE,
            SURFACE,
            SURFACE_RAISED,
            SURFACE_HOVER,
            SURFACE_ACTIVE,
        ];
        for pair in steps.windows(2) {
            assert!(
                contrast(pair[0], pair[1]) >= STEP,
                "{} → {}",
                pair[0],
                pair[1]
            );
        }
    }

    #[test]
    fn dark_gray_is_not_near_black() {
        // neutral-950, der Hintergrund von gpui-kit, liegt bei 0.003.
        assert!(luminance(SURFACE) > 0.02);
    }

    #[test]
    fn every_key_is_in_the_schema() {
        let colors = overridden(&ThemeConfigColors::default());
        let json = serde_json::to_value(&colors).expect("Schema serialisiert");
        for (key, value) in DARK_GRAY {
            assert_eq!(json[*key], Value::String((*value).to_owned()), "{key}");
        }
    }
}
