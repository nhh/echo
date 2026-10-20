//! Knoepfe: Fluent-`Button` (primaer, sekundaer, subtil, transparent) wie
//! skiasilk und der Symbolknopf aus `Chrome.IconButton` im C#-Client.

use kurbo::{Point, Rect, Size};

use crate::gfx::{Color, TRANSPARENT, lerp, with_alpha};
use crate::icons::Icon;
use crate::input::Cursor;
use crate::tokens::{self as tok, Style};
use crate::ui::{Align, Ui};

/// Wie ein Knopf aussieht.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonKind {
    /// Weiss mit Rahmen (Fluent "secondary", der Standard).
    #[default]
    Secondary,
    /// Markenblau gefuellt: die eine Hauptaktion.
    Primary,
    /// Ohne Grund, grau beim Zeigen.
    Subtle,
    /// Nur Text in Markenblau (Links, Aktionen in Toasts).
    Transparent,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonSize {
    Small,
    #[default]
    Medium,
    Large,
}

/// Masse einer Knopfgroesse (fluentwind: small text-200 px-s h-6 usw.).
struct Metrics {
    text: Style,
    gap: f64,
    pad_x: f64,
    height: f64,
    icon: f64,
    radius: f64,
}

impl ButtonSize {
    fn metrics(self) -> Metrics {
        match self {
            ButtonSize::Small => Metrics {
                text: tok::CAPTION1,
                gap: tok::XS,
                pad_x: tok::S,
                height: tok::CONTROL_SMALL,
                icon: tok::ICON_SMALL,
                radius: tok::R_MEDIUM,
            },
            ButtonSize::Medium => Metrics {
                text: tok::BODY1,
                gap: tok::S_NUDGE,
                pad_x: tok::M,
                height: tok::CONTROL_MEDIUM,
                icon: tok::ICON_MEDIUM,
                radius: tok::R_MEDIUM,
            },
            ButtonSize::Large => Metrics {
                text: tok::BODY2,
                gap: tok::S,
                pad_x: tok::L,
                height: tok::CONTROL_LARGE,
                icon: tok::ICON_LARGE,
                radius: tok::R_LARGE,
            },
        }
    }
}

/// Ein Fluent-Knopf. `show` liefert true bei Klick oder Enter/Leertaste
/// im Fokus.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Button<'a> {
    pub label: &'a str,
    pub kind: ButtonKind,
    pub size: ButtonSize,
    pub icon: Option<Icon>,
    pub disabled: bool,
    /// Gefaehrliche Aktion (Loeschen, Bannen): Rot statt Blau.
    pub danger: bool,
    /// Stabiler Schluessel, wenn `label` nicht eindeutig ist.
    pub key: Option<&'a str>,
}

/// Farben eines Knopfs in einem Zustand.
struct Paint {
    bg: Color,
    fg: Color,
    border: Color,
}

impl<'a> Button<'a> {
    #[must_use]
    pub fn new(label: &'a str) -> Self {
        Self {
            label,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn primary(label: &'a str) -> Self {
        Self {
            kind: ButtonKind::Primary,
            ..Self::new(label)
        }
    }

    #[must_use]
    pub fn subtle(label: &'a str) -> Self {
        Self {
            kind: ButtonKind::Subtle,
            ..Self::new(label)
        }
    }

    #[must_use]
    pub fn with_icon(self, icon: Icon) -> Self {
        Self {
            icon: Some(icon),
            ..self
        }
    }

    /// Masse der Groesse; die Hauptaktion steht halbfett wie im C#-Client.
    fn metrics(&self) -> Metrics {
        let mut m = self.size.metrics();
        if self.kind == ButtonKind::Primary {
            m.text.font = crate::text::FontId::SEMIBOLD;
        }
        m
    }

    /// Eigengroesse wie `inline-flex`: Innenabstand, Symbol, Text.
    pub fn measure(&self, ui: &mut Ui) -> Size {
        let m = self.metrics();
        let text = if self.label.is_empty() {
            0.0
        } else {
            ui.text_width(self.label, m.text)
        };
        let icon = self.icon.map_or(0.0, |_| m.icon);
        if text <= 0.0 {
            // Nur Symbol: quadratisch wie Fluent `icon-only`.
            return Size::new(m.height, m.height);
        }
        let gap = if icon > 0.0 { m.gap } else { 0.0 };
        Size::new((2.0 * m.pad_x + text + icon + gap).max(m.height), m.height)
    }

    /// Zeichnet in Eigengroesse ab `at`.
    pub fn show_at(&self, ui: &mut Ui, at: Point) -> bool {
        let size = self.measure(ui);
        self.show(ui, Rect::from_origin_size(at, size))
    }

    pub fn show(&self, ui: &mut Ui, r: Rect) -> bool {
        let m = self.metrics();
        let id = ui.id(self.key.unwrap_or(self.label));
        let over = !self.disabled && ui.hit(r);
        let down = over && ui.input.left_down;
        let focused = ui.focusable(id, r, self.disabled);
        let h = ui.hover(id, over);
        let paint = self.paint(ui, h, down);
        ui.fill(r, paint.bg, m.radius);
        ui.stroke(r, paint.border, m.radius, tok::STROKE_THIN);

        let text_w = if self.label.is_empty() {
            0.0
        } else {
            ui.text_width(self.label, m.text)
        };
        let icon_w = self.icon.map_or(0.0, |_| m.icon);
        let gap = if text_w > 0.0 && icon_w > 0.0 {
            m.gap
        } else {
            0.0
        };
        let mut x = r.center().x - (text_w + icon_w + gap) / 2.0;
        if let Some(icon) = self.icon {
            ui.icon(
                icon,
                Point::new(x, r.center().y - m.icon / 2.0),
                m.icon,
                paint.fg,
            );
            x += icon_w + gap;
        }
        if text_w > 0.0 {
            ui.text_in(r, x, self.label, m.text, paint.fg, Align::Left);
        }
        if focused && ui.focus_visible() {
            ui.focus_ring(r, m.radius);
        }
        if over {
            ui.set_cursor(Cursor::Hand);
        }
        (over && ui.input.clicked) || (!self.disabled && ui.activated(id))
    }

    fn paint(&self, ui: &Ui, h: f32, down: bool) -> Paint {
        let t = ui.theme;
        if self.disabled {
            let flat = matches!(self.kind, ButtonKind::Subtle | ButtonKind::Transparent);
            let bg = if flat {
                TRANSPARENT
            } else {
                t.neutral_bg_disabled
            };
            return Paint {
                bg,
                fg: t.neutral_fg_disabled,
                border: if flat { TRANSPARENT } else { t.stroke2 },
            };
        }
        let fg_plain = if self.danger {
            t.danger_fg1
        } else {
            t.neutral_fg1
        };
        match self.kind {
            ButtonKind::Primary => Paint {
                bg: match (self.danger, down) {
                    (true, true) => t.danger_fg1,
                    (true, false) => lerp(t.danger, t.danger_fg1, h),
                    (false, true) => t.brand_bg_pressed,
                    (false, false) => lerp(t.brand_bg, t.brand_bg_hover, h),
                },
                fg: t.neutral_fg_on_brand,
                border: TRANSPARENT,
            },
            ButtonKind::Secondary => Paint {
                bg: if down {
                    t.neutral_bg1_pressed
                } else {
                    lerp(t.neutral_bg1, t.neutral_bg1_hover, h)
                },
                fg: fg_plain,
                border: lerp(t.stroke1, t.stroke1_hover, h),
            },
            ButtonKind::Subtle => Paint {
                bg: if down {
                    t.subtle_pressed
                } else {
                    lerp(TRANSPARENT, t.subtle_hover, h)
                },
                fg: fg_plain,
                border: TRANSPARENT,
            },
            ButtonKind::Transparent => Paint {
                bg: TRANSPARENT,
                fg: if self.danger {
                    t.danger_fg1
                } else {
                    lerp(t.brand_fg1, t.brand_fg2, h)
                },
                border: TRANSPARENT,
            },
        }
    }
}

/// Knoepfe in einer Reihe, rechtsbuendig (Fusszeile eines Dialogs) oder
/// linksbuendig, senkrecht mittig in `r`. Liefert den gedrueckten Index.
pub fn button_row(
    ui: &mut Ui,
    r: Rect,
    align_right: bool,
    buttons: &[Button<'_>],
) -> Option<usize> {
    let sizes: Vec<Size> = buttons.iter().map(|b| b.measure(ui)).collect();
    let gaps = tok::S * crate::units::f64_of(buttons.len().saturating_sub(1));
    let total: f64 = sizes.iter().map(|s| s.width).sum::<f64>() + gaps;
    let mut x = if align_right { r.x1 - total } else { r.x0 };
    let cy = r.center().y;
    let mut hit = None;
    for (i, (b, s)) in buttons.iter().zip(&sizes).enumerate() {
        let br = Rect::new(x, cy - s.height / 2.0, x + s.width, cy + s.height / 2.0);
        if b.show(ui, br) {
            hit = Some(i);
        }
        x += s.width + tok::S;
    }
    hit
}

/// Wie ein Symbolknopf steht (`Chrome.Tone`): normal, rot fuer "stumm",
/// blau fuer "an", weiss auf dunklem Grund (Leiste ueber einem Bild).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tone {
    #[default]
    Normal,
    Danger,
    Brand,
    OnDark,
}

/// Deckkraft von Weiss fuer Hover und Druck auf dunklem Grund.
const ON_DARK_HOVER: u8 = 0x26;
const ON_DARK_PRESSED: u8 = 0x40;
/// Symbolgroesse im Symbolknopf, wie im C#-Client.
pub const ICON_BUTTON_GLYPH: f64 = 18.0;

/// Ein Knopf nur mit Symbol (Board "Zustaende"): durchsichtig in Ruhe,
/// grau beim Zeigen und Druecken, Fokusring nur nach der Tastatur.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IconButton<'a> {
    pub icon: Icon,
    pub key: &'a str,
    pub tone: Tone,
    pub disabled: bool,
    pub icon_size: f64,
}

impl<'a> IconButton<'a> {
    #[must_use]
    pub fn new(icon: Icon, key: &'a str) -> Self {
        Self {
            icon,
            key,
            tone: Tone::Normal,
            disabled: false,
            icon_size: ICON_BUTTON_GLYPH,
        }
    }

    #[must_use]
    pub fn tone(self, tone: Tone) -> Self {
        Self { tone, ..self }
    }

    pub fn show(&self, ui: &mut Ui, r: Rect) -> bool {
        let id = ui.id(self.key);
        let over = !self.disabled && ui.hit(r);
        let down = over && ui.input.left_down;
        let focused = ui.focusable(id, r, self.disabled);
        let h = ui.hover(id, over);
        let t = ui.theme;
        let white = Color::WHITE;
        let (rest, hover, fg) = match self.tone {
            Tone::Danger => (t.danger_bg1, t.danger_bg1, t.danger_fg1),
            Tone::Brand => (t.brand_bg2, t.brand_bg2_hover, t.brand_fg2),
            Tone::OnDark => (TRANSPARENT, with_alpha(white, ON_DARK_HOVER), white),
            Tone::Normal => (TRANSPARENT, t.neutral_bg6, t.neutral_fg1),
        };
        let pressed = if self.tone == Tone::OnDark {
            with_alpha(white, ON_DARK_PRESSED)
        } else {
            t.stroke1
        };
        let bg = if down { pressed } else { lerp(rest, hover, h) };
        ui.fill(r, bg, tok::R_MEDIUM);
        let fg = if self.disabled {
            t.neutral_fg_disabled
        } else {
            fg
        };
        ui.icon_in(self.icon, r, self.icon_size, fg);
        if focused && ui.focus_visible() {
            ui.focus_ring(r, tok::R_MEDIUM);
        }
        if over {
            ui.set_cursor(Cursor::Hand);
        }
        !self.disabled && ((over && ui.input.clicked) || ui.activated(id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{Key, Mods};
    use crate::ui::tests::frame;

    #[test]
    fn measures_with_icon_and_minimum_width() {
        let mut ui = Ui::new();
        let plain = Button::new("Trennen").measure(&mut ui);
        let with_icon = Button::new("Trennen")
            .with_icon(Icon::SignOut)
            .measure(&mut ui);
        assert!((plain.height - tok::CONTROL_MEDIUM).abs() < f64::EPSILON);
        assert!(with_icon.width > plain.width + tok::ICON_MEDIUM);
        let icon_only = Button {
            icon: Some(Icon::Plus),
            ..Button::default()
        }
        .measure(&mut ui);
        assert!((icon_only.width - tok::CONTROL_MEDIUM).abs() < f64::EPSILON);
        for size in [ButtonSize::Small, ButtonSize::Large] {
            let s = Button {
                size,
                ..Button::new("x")
            }
            .measure(&mut ui);
            assert!(s.height > 0.0);
        }
    }

    #[test]
    fn click_needs_press_and_release_over_the_button() {
        let mut ui = Ui::new();
        let r = Rect::new(10.0, 10.0, 110.0, 42.0);
        ui.input.move_mouse(Point::new(50.0, 20.0));
        ui.input.press_left();
        frame(&mut ui, 0);
        assert!(!Button::primary("Speichern").show(&mut ui, r));
        let out = ui.end_frame();
        assert_eq!(out.cursor, Cursor::Hand);
        ui.input.release_left();
        frame(&mut ui, 16);
        assert!(Button::primary("Speichern").show(&mut ui, r));
        let _ = ui.end_frame();
        // Gesperrt: kein Klick.
        ui.input.press_left();
        ui.input.release_left();
        frame(&mut ui, 32);
        let off = Button {
            disabled: true,
            ..Button::new("Speichern")
        };
        assert!(!off.show(&mut ui, r));
        let _ = ui.end_frame();
    }

    #[test]
    fn keyboard_activates_the_focused_button() {
        let mut ui = Ui::new();
        let r = Rect::new(0.0, 0.0, 80.0, 32.0);
        frame(&mut ui, 0);
        Button::new("A").show(&mut ui, r);
        let _ = ui.end_frame();
        ui.input.push_key(Key::Tab, Mods::NONE);
        frame(&mut ui, 16);
        Button::new("A").show(&mut ui, r);
        let _ = ui.end_frame();
        ui.input.push_key(Key::Space, Mods::NONE);
        frame(&mut ui, 32);
        assert!(Button::new("A").show(&mut ui, r));
        let _ = ui.end_frame();
    }

    #[test]
    fn every_kind_and_tone_draws() {
        let mut ui = Ui::new();
        ui.input.move_mouse(Point::new(5.0, 5.0));
        ui.input.left_down = true;
        frame(&mut ui, 0);
        let r = Rect::new(0.0, 0.0, 80.0, 32.0);
        for kind in [
            ButtonKind::Primary,
            ButtonKind::Secondary,
            ButtonKind::Subtle,
            ButtonKind::Transparent,
        ] {
            for danger in [false, true] {
                for disabled in [false, true] {
                    let b = Button {
                        kind,
                        danger,
                        disabled,
                        key: Some("k"),
                        ..Button::new("Löschen")
                    };
                    b.show(&mut ui, r);
                }
            }
        }
        for tone in [Tone::Normal, Tone::Danger, Tone::Brand, Tone::OnDark] {
            IconButton::new(Icon::Mic, "mic")
                .tone(tone)
                .show(&mut ui, r);
        }
        let hit = button_row(
            &mut ui,
            Rect::new(0.0, 100.0, 400.0, 140.0),
            true,
            &[Button::new("Abbrechen"), Button::primary("OK")],
        );
        assert_eq!(hit, None);
        assert!(!ui.draw.is_empty());
        let _ = ui.end_frame();
    }

    #[test]
    fn icon_button_clicks() {
        let mut ui = Ui::new();
        let r = Rect::new(0.0, 0.0, 32.0, 32.0);
        ui.input.move_mouse(Point::new(10.0, 10.0));
        ui.input.press_left();
        ui.input.release_left();
        frame(&mut ui, 0);
        assert!(IconButton::new(Icon::Mic, "mic").show(&mut ui, r));
        let off = IconButton {
            disabled: true,
            ..IconButton::new(Icon::Mic, "mic2")
        };
        assert!(!off.show(&mut ui, r));
        let _ = ui.end_frame();
    }
}
