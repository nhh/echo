//! Fluent-2-Design-Tokens: Farben je [`Theme`] (hell und dunkel), dazu
//! Abstaende, Radien, die Typografie-Rampe und die Bewegungsdauern als
//! Konstanten. Hell ist Fluent web-light wie `Tokens.cs` in skiasilk,
//! dunkel ist `Themes.Dark` aus dem C#-Client (echo-125) mit dessen zwei
//! bewussten Abweichungen von web-dark.

use std::time::Duration;

use crate::gfx::{Color, rgb, rgba};
use crate::text::FontId;

/// Die Farben einer Oberflaeche. Dunkel ist ein zweiter Wert desselben
/// Typs, kein zweiter Satz Konstanten; Widgets lesen nur `ui.theme`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub dark: bool,

    pub neutral_bg1: Color,
    pub neutral_bg1_hover: Color,
    pub neutral_bg1_pressed: Color,
    pub neutral_bg2: Color,
    pub neutral_bg3: Color,
    pub neutral_bg4: Color,
    pub neutral_bg5: Color,
    pub neutral_bg6: Color,
    pub neutral_bg_disabled: Color,

    pub neutral_fg1: Color,
    pub neutral_fg2: Color,
    pub neutral_fg3: Color,
    pub neutral_fg4: Color,
    pub neutral_fg_disabled: Color,
    pub neutral_fg_on_brand: Color,

    pub stroke1: Color,
    pub stroke1_hover: Color,
    pub stroke2: Color,
    pub stroke_accessible: Color,
    pub stroke_accessible_hover: Color,

    pub brand_bg: Color,
    pub brand_bg_hover: Color,
    pub brand_bg_pressed: Color,
    pub brand_bg2: Color,
    pub brand_bg2_hover: Color,
    pub brand_fg1: Color,
    pub brand_fg2: Color,
    pub brand_stroke1: Color,
    pub brand_stroke2: Color,

    pub subtle_hover: Color,
    pub subtle_pressed: Color,

    pub danger: Color,
    pub danger_bg1: Color,
    pub danger_fg1: Color,
    pub danger_stroke1: Color,
    pub success: Color,
    pub success_bg1: Color,
    pub success_fg1: Color,
    pub success_stroke1: Color,
    pub warning: Color,
    pub warning_bg1: Color,
    pub warning_fg1: Color,
    pub warning_stroke1: Color,

    /// Gelb fuer Anstupsen und Ordner (Board "Zustaende"); Fluent hat nur
    /// das orange Warning, das neben Rot wie ein Fehler aussieht.
    pub notice_bg: Color,
    pub notice_fg: Color,

    /// Halbtransparente Abdunklung hinter modalen Dialogen.
    pub backdrop: Color,
    /// Schatten unter schwebenden Flaechen (Menue, Toast, Dialog).
    pub shadow_ambient: Color,
    pub shadow_key: Color,
}

impl Theme {
    /// Fluent 2 web-light.
    pub const LIGHT: Theme = Theme {
        dark: false,

        neutral_bg1: rgb(0xFF_FFFF),
        neutral_bg1_hover: rgb(0xF5_F5F5),
        neutral_bg1_pressed: rgb(0xE0_E0E0),
        neutral_bg2: rgb(0xFA_FAFA),
        neutral_bg3: rgb(0xF5_F5F5),
        neutral_bg4: rgb(0xF0_F0F0),
        neutral_bg5: rgb(0xEB_EBEB),
        neutral_bg6: rgb(0xE6_E6E6),
        neutral_bg_disabled: rgb(0xF0_F0F0),

        neutral_fg1: rgb(0x24_2424),
        neutral_fg2: rgb(0x42_4242),
        neutral_fg3: rgb(0x61_6161),
        neutral_fg4: rgb(0x70_7070),
        neutral_fg_disabled: rgb(0xBD_BDBD),
        neutral_fg_on_brand: rgb(0xFF_FFFF),

        stroke1: rgb(0xD1_D1D1),
        stroke1_hover: rgb(0xC7_C7C7),
        stroke2: rgb(0xE0_E0E0),
        stroke_accessible: rgb(0x61_6161),
        stroke_accessible_hover: rgb(0x57_5757),

        brand_bg: rgb(0x0F_6CBD),
        brand_bg_hover: rgb(0x11_5EA3),
        brand_bg_pressed: rgb(0x0C_3B5E),
        brand_bg2: rgb(0xEB_F3FC),
        brand_bg2_hover: rgb(0xCF_E4FA),
        brand_fg1: rgb(0x0F_6CBD),
        brand_fg2: rgb(0x11_5EA3),
        brand_stroke1: rgb(0x0F_6CBD),
        brand_stroke2: rgb(0xB4_D6FA),

        subtle_hover: rgb(0xF5_F5F5),
        subtle_pressed: rgb(0xE0_E0E0),

        danger: rgb(0xC5_0F1F),
        danger_bg1: rgb(0xFD_F3F4),
        danger_fg1: rgb(0xBC_2F32),
        danger_stroke1: rgb(0xC5_0F1F),
        success: rgb(0x10_7C10),
        success_bg1: rgb(0xF1_FAF1),
        success_fg1: rgb(0x0E_700E),
        success_stroke1: rgb(0x10_7C10),
        warning: rgb(0xDA_3B01),
        warning_bg1: rgb(0xFD_F6F3),
        warning_fg1: rgb(0xBC_4B09),
        warning_stroke1: rgb(0xDA_3B01),

        notice_bg: rgb(0xFF_F4CE),
        notice_fg: rgb(0x83_5C00),

        backdrop: rgba(0, 0, 0, 0x66),
        shadow_ambient: rgba(0, 0, 0, 0x1F),
        shadow_key: rgba(0, 0, 0, 0x24),
    };

    /// Fluent 2 web-dark wie `Themes.Dark` im C#-Client. Abweichend von
    /// web-dark: `stroke2` #3D3D3D, weil #525252 als Trennlinie zu hell
    /// ist, und `neutral_bg5` #1F1F1F, weil die Eigenleiste sonst schwarz waere.
    pub const DARK: Theme = Theme {
        dark: true,

        neutral_bg1: rgb(0x29_2929),
        neutral_bg1_hover: rgb(0x3D_3D3D),
        neutral_bg1_pressed: rgb(0x1F_1F1F),
        neutral_bg2: rgb(0x1F_1F1F),
        neutral_bg3: rgb(0x14_1414),
        neutral_bg4: rgb(0x0A_0A0A),
        neutral_bg5: rgb(0x1F_1F1F),
        neutral_bg6: rgb(0x33_3333),
        neutral_bg_disabled: rgb(0x14_1414),

        neutral_fg1: rgb(0xFF_FFFF),
        neutral_fg2: rgb(0xD6_D6D6),
        neutral_fg3: rgb(0xAD_ADAD),
        neutral_fg4: rgb(0x99_9999),
        neutral_fg_disabled: rgb(0x5C_5C5C),
        neutral_fg_on_brand: rgb(0xFF_FFFF),

        stroke1: rgb(0x66_6666),
        stroke1_hover: rgb(0x75_7575),
        stroke2: rgb(0x3D_3D3D),
        stroke_accessible: rgb(0xAD_ADAD),
        stroke_accessible_hover: rgb(0xBD_BDBD),

        brand_bg: rgb(0x11_5EA3),
        brand_bg_hover: rgb(0x0F_6CBD),
        brand_bg_pressed: rgb(0x0C_3B5E),
        brand_bg2: rgb(0x08_2338),
        brand_bg2_hover: rgb(0x0C_3B5E),
        brand_fg1: rgb(0x47_9EF5),
        brand_fg2: rgb(0x62_ABF5),
        brand_stroke1: rgb(0x47_9EF5),
        brand_stroke2: rgb(0x0E_4775),

        subtle_hover: rgb(0x38_3838),
        subtle_pressed: rgb(0x2E_2E2E),

        danger: rgb(0xC5_0F1F),
        danger_bg1: rgb(0x3B_0509),
        danger_fg1: rgb(0xDC_626D),
        danger_stroke1: rgb(0xDC_626D),
        success: rgb(0x54_B054),
        success_bg1: rgb(0x05_2505),
        success_fg1: rgb(0x54_B054),
        success_stroke1: rgb(0x54_B054),
        warning: rgb(0xF7_630C),
        warning_bg1: rgb(0x4A_1E04),
        warning_fg1: rgb(0xFA_A06B),
        warning_stroke1: rgb(0xFA_A06B),

        notice_bg: rgb(0x3D_3400),
        notice_fg: rgb(0xF2_D04A),

        backdrop: rgba(0, 0, 0, 0x99),
        shadow_ambient: rgba(0, 0, 0, 0x3D),
        shadow_key: rgba(0, 0, 0, 0x47),
    };

    /// Hell oder dunkel nach Wunsch (Einstellung oder System).
    #[must_use]
    pub const fn pick(dark: bool) -> Theme {
        if dark { Self::DARK } else { Self::LIGHT }
    }
}

impl Default for Theme {
    fn default() -> Self {
        Self::LIGHT
    }
}

/// Die acht Kreisfarben fuer Avatare und Kacheln (Board "Zustaende"); jede
/// traegt weisse Schrift mit mindestens 4,5 : 1, in beiden Themes gleich.
pub const AVATAR_COLORS: [Color; 8] = [
    rgb(0x3F_5F95),
    rgb(0x2E_6E61),
    rgb(0x6A_4F95),
    rgb(0x8A_6A22),
    rgb(0x4F_6A1A),
    rgb(0x83_435F),
    rgb(0x7E_3F1F),
    rgb(0x5E_5E5E),
];

// --- Abstaende ------------------------------------------------------------------
pub const XXS: f64 = 2.0;
pub const XS: f64 = 4.0;
pub const S_NUDGE: f64 = 6.0;
pub const S: f64 = 8.0;
pub const M_NUDGE: f64 = 10.0;
pub const M: f64 = 12.0;
pub const L: f64 = 16.0;
pub const XL: f64 = 20.0;
pub const XXL: f64 = 24.0;
pub const XXXL: f64 = 32.0;

// --- Radien -----------------------------------------------------------------------
pub const R_SMALL: f64 = 2.0;
pub const R_MEDIUM: f64 = 4.0;
pub const R_LARGE: f64 = 6.0;
pub const R_XLARGE: f64 = 8.0;

// --- Linien -------------------------------------------------------------------------
/// Rahmen und Trennlinien.
pub const STROKE_THIN: f64 = 1.0;
/// Fokusring, Auswahlrahmen.
pub const STROKE_THICK: f64 = 2.0;
/// Abstand des Fokusrings ausserhalb des Controls.
pub const FOCUS_OFFSET: f64 = 2.0;

// --- Hoehen der Controls -------------------------------------------------------------
pub const CONTROL_SMALL: f64 = 24.0;
pub const CONTROL_MEDIUM: f64 = 32.0;
pub const CONTROL_LARGE: f64 = 40.0;

// --- Symbole ---------------------------------------------------------------------------
pub const ICON_SMALL: f64 = 12.0;
pub const ICON_MEDIUM: f64 = 16.0;
pub const ICON_LARGE: f64 = 20.0;

// --- Bewegung ----------------------------------------------------------------------------
/// fluentwind `duration-fast`: Hover, Druck, Farbwechsel.
pub const DURATION_FAST: Duration = Duration::from_millis(150);
/// fluentwind `duration-normal`: Ein- und Ausblenden von Flaechen.
pub const DURATION_NORMAL: Duration = Duration::from_millis(200);
/// Menues erscheinen schneller als Dialoge.
pub const DURATION_FASTER: Duration = Duration::from_millis(100);

// --- Typografie --------------------------------------------------------------------------
pub const T100: f32 = 10.0;
pub const T200: f32 = 12.0;
pub const T300: f32 = 14.0;
pub const T400: f32 = 16.0;
pub const T500: f32 = 20.0;
pub const T600: f32 = 24.0;
pub const T700: f32 = 28.0;

/// Ein Stil der benannten Rampe aus @fluentui/tokens: Schrift, Groesse
/// und Zeilenhoehe als Einheit. Fluent zentriert vertikal an der Zeilenhoehe.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    pub font: FontId,
    pub size: f32,
    pub line_height: f64,
}

impl Style {
    #[must_use]
    pub const fn new(font: FontId, size: f32, line_height: f64) -> Self {
        Self {
            font,
            size,
            line_height,
        }
    }
}

const REG: FontId = FontId::REGULAR;
const SEMI: FontId = FontId::SEMIBOLD;

pub const CAPTION2: Style = Style::new(REG, T100, 14.0);
pub const CAPTION2_STRONG: Style = Style::new(SEMI, T100, 14.0);
pub const CAPTION1: Style = Style::new(REG, T200, 16.0);
pub const CAPTION1_STRONG: Style = Style::new(SEMI, T200, 16.0);
pub const BODY1: Style = Style::new(REG, T300, 20.0);
pub const BODY1_STRONG: Style = Style::new(SEMI, T300, 20.0);
pub const BODY2: Style = Style::new(REG, T400, 22.0);
pub const SUBTITLE2: Style = Style::new(SEMI, T400, 22.0);
pub const SUBTITLE1: Style = Style::new(SEMI, T500, 28.0);
pub const TITLE3: Style = Style::new(SEMI, T600, 32.0);
pub const TITLE2: Style = Style::new(SEMI, T700, 36.0);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn themes_are_distinct_values() {
        assert_eq!(Theme::default(), Theme::LIGHT);
        assert_eq!(Theme::pick(true), Theme::DARK);
        assert_eq!(Theme::pick(false), Theme::LIGHT);
        const { assert!(Theme::DARK.dark && !Theme::LIGHT.dark) };
        assert_ne!(Theme::DARK.neutral_bg1, Theme::LIGHT.neutral_bg1);
        // Die bewussten Abweichungen aus dem C#-Client.
        assert_eq!(Theme::DARK.stroke2, rgb(0x3D_3D3D));
        assert_eq!(Theme::DARK.neutral_bg5, rgb(0x1F_1F1F));
        assert!((BODY1.line_height - 20.0).abs() < f64::EPSILON);
        assert!(DURATION_FASTER < DURATION_FAST && DURATION_FAST < DURATION_NORMAL);
    }
}
