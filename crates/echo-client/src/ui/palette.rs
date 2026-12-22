//! Das dunkle Design in Dunkelgrau statt Fast-Schwarz (echo-305).
//!
//! gpui-kit zeichnet dunkel auf `neutral-950`; Hover, Auswahl und Raender
//! liegen dort nur wenige Prozent heller und gehen unter. Hier werden die
//! Flaechen des eingebauten dunklen Themes durch abgestufte Grautoene
//! ersetzt: Fenster < Seitenleiste < Inhalt < Popover < Hover < Auswahl.
//! Das helle Design bleibt unveraendert.
//!
//! Im Dunkeln trennen Flaechen statt Linien (echo-365): die Strukturlinien
//! (`sidebar.border`, `title_bar.border`) sind durchsichtig, und Nachrichten,
//! Karten und Eingabe liegen durchscheinend auf dem Hintergrund des Inhalts.
//! Die Ansichten fragen hier nach der Rolle ihrer Flaeche, nicht nach dem
//! Modus.

use std::rc::Rc;

use gpui_kit::component::{ActiveTheme as _, Theme, ThemeConfig, ThemeConfigColors, ThemeRegistry};
use gpui_kit::{App, Hsla, rgb, transparent_black, white};
use serde_json::{Map, Value};

use super::layout::{OWN_BORDER_TINT, OWN_TINT};

/// Schrift auf allen Flaechen.
const TEXT: &str = "#f2f3f5";
/// Gedaempfte Schrift (Zeiten, Hinweise).
const TEXT_MUTED: &str = "#b5b8bf";
/// Titelleiste und Reiterleiste, die dunkelste Flaeche.
const SURFACE_LOW: &str = "#17181b";
/// Seitenleiste und Kanalkopf.
const SURFACE_SIDE: &str = "#1b1c1f";
/// Dialoge, Listen, Reiter und Kino.
const SURFACE: &str = "#2b2d31";
/// Popover, Menues, Karten.
const SURFACE_RAISED: &str = "#34363c";
/// Hover auf Zeilen und Menueeintraegen.
const SURFACE_HOVER: &str = "#3e4147";
/// Gedrueckt und ausgewaehlt.
const SURFACE_ACTIVE: &str = "#4a4d55";
/// Gedaempfte Flaechen (Platzhalter, Chips).
const SURFACE_MUTED: &str = "#383a40";
/// Linien zwischen den grossen Flaechen: keine.
const STRUCTURE_LINE: &str = "#00000000";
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
    ("sidebar.border", STRUCTURE_LINE),
    ("sidebar.accent.background", SURFACE_HOVER),
    ("sidebar.accent.foreground", TEXT),
    ("tab_bar.background", SURFACE_LOW),
    ("tab_bar.segmented.background", SURFACE_LOW),
    ("tab.active.background", SURFACE),
    ("tab.active.foreground", TEXT),
    ("title_bar.background", SURFACE_LOW),
    ("title_bar.border", STRUCTURE_LINE),
];

/// Hintergrund des Inhalts (Chat, Timeline, Dateien) im Dunkeln: dunkler als
/// `SURFACE`, damit sich Nachrichten und Eingabe absetzen.
const CONTENT: u32 = {
    let [r, g, b] = crate::accent::NEUTRAL;
    u32::from_be_bytes([0, r, g, b])
};
/// Deckkraft des Weiss, mit dem Flaechen auf dem Inhalt liegen.
const VEIL_OTHER: f32 = 0.07;
const VEIL_OWN: f32 = 0.125;
const VEIL_INPUT: f32 = 0.08;
const VEIL_HOVER: f32 = 0.10;
const VEIL_ACTIVE: f32 = 0.16;
/// Eigene Reaktion: heller gefuellt statt umrandet.
const VEIL_OWN_REACTION: f32 = 0.26;

/// Hintergrund des Inhalts der Apps; das Kino legt seinen eigenen darueber.
/// Hell scheint wie bisher die Flaeche des Fensters durch.
pub(super) fn content(cx: &App) -> Hsla {
    if cx.theme().is_dark() {
        rgb(CONTENT).into()
    } else {
        transparent_black()
    }
}

/// Flaeche einer Nachricht; eigene sind staerker abgesetzt.
pub(super) fn bubble(own: bool, cx: &App) -> Hsla {
    match (cx.theme().is_dark(), own) {
        (true, true) => white().opacity(VEIL_OWN),
        (true, false) => white().opacity(VEIL_OTHER),
        (false, true) => cx.theme().primary.opacity(OWN_TINT),
        (false, false) => cx.theme().muted,
    }
}

/// Zeile einer Liste auf dem Inhalt unter dem Zeiger.
pub(super) fn row_hover(cx: &App) -> Hsla {
    if cx.theme().is_dark() {
        white().opacity(VEIL_HOVER)
    } else {
        cx.theme().list_hover
    }
}

/// Ausgewaehlte Zeile einer Liste auf dem Inhalt.
pub(super) fn row_active(cx: &App) -> Hsla {
    if cx.theme().is_dark() {
        white().opacity(VEIL_ACTIVE)
    } else {
        cx.theme().list_active
    }
}

/// Flaeche der Chat-Eingabe.
pub(super) fn input_bar(cx: &App) -> Hsla {
    if cx.theme().is_dark() {
        white().opacity(VEIL_INPUT)
    } else {
        cx.theme().background
    }
}

/// Rand und Flaeche einer Karte auf dem Inhalt (Posts und ihr Composer).
pub(super) fn card(cx: &App) -> (Hsla, Hsla) {
    if cx.theme().is_dark() {
        (transparent_black(), white().opacity(VEIL_OTHER))
    } else {
        (cx.theme().border, cx.theme().background)
    }
}

/// Rand und Flaeche einer Reaktion.
pub(super) fn reaction(mine: bool, cx: &App) -> (Hsla, Hsla) {
    match (cx.theme().is_dark(), mine) {
        (true, true) => (transparent_black(), white().opacity(VEIL_OWN_REACTION)),
        (true, false) => (transparent_black(), white().opacity(VEIL_OTHER)),
        (false, true) => (
            cx.theme().primary.opacity(OWN_BORDER_TINT),
            cx.theme().primary.opacity(OWN_TINT),
        ),
        (false, false) => (transparent_black(), cx.theme().muted),
    }
}

/// Flaeche einer Reaktion unter dem Zeiger.
pub(super) fn reaction_hover(cx: &App) -> Hsla {
    if cx.theme().is_dark() {
        white().opacity(VEIL_ACTIVE)
    } else {
        cx.theme().accent
    }
}

/// Erste und zweite Linie eines Diagramms. Beide heben sich hell wie dunkel
/// voneinander und vom Grund ab, auch bei Farbfehlsichtigkeit.
pub(super) fn chart_first() -> Hsla {
    rgb(0x0039_87e5).into()
}

pub(super) fn chart_second() -> Hsla {
    rgb(0x00d9_5926).into()
}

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

    /// `white` mit `veil` Deckkraft auf `surface`, als Helligkeit.
    fn veiled(surface: u32, veil: f32) -> f32 {
        let rgb = rgb(surface);
        let mix = |c: f32| c + (1.0 - c) * veil;
        relative_luminance(mix(rgb.r), mix(rgb.g), mix(rgb.b))
    }

    fn luminance(color: &str) -> f32 {
        let rgb = try_parse_color(color).expect("Farbe im Test").to_rgb();
        relative_luminance(rgb.r, rgb.g, rgb.b)
    }

    fn relative_luminance(r: f32, g: f32, b: f32) -> f32 {
        let channel = |c: f32| {
            if c <= 0.039_28 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b)
    }

    fn contrast(a: &str, b: &str) -> f32 {
        ratio(luminance(a), luminance(b))
    }

    fn ratio(a: f32, b: f32) -> f32 {
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn messages_are_readable_and_stand_out_from_the_content() {
        let content = veiled(CONTENT, 0.0);
        for veil in [VEIL_OTHER, VEIL_INPUT, VEIL_HOVER, VEIL_OWN, VEIL_ACTIVE] {
            let surface = veiled(CONTENT, veil);
            assert!(ratio(luminance(TEXT), surface) >= AA, "Text bei {veil}");
            assert!(
                ratio(luminance(TEXT_MUTED), surface) >= AA,
                "Hinweis bei {veil}"
            );
            assert!(ratio(surface, content) >= STEP, "Abstand bei {veil}");
        }
        assert!(ratio(luminance(TEXT), veiled(CONTENT, VEIL_OWN_REACTION)) >= AA);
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
        // Titelleiste und Seitenleiste duerfen fast eins sein: dort trennt
        // nichts, worauf man zeigt.
        let steps = [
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
