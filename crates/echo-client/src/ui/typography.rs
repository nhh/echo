//! Die Schriftrollen der Oberflaeche (echo-323). Jede sichtbare Rolle hat
//! genau eine Setzung, damit die Rangfolge ueberall gleich liest:
//! Ueberschrift > Abschnitt > Inhalt > Notiz > Meta. Inhalt ist die
//! Grundschrift von gpui-kit und braucht keine Rolle.
//!
//! Gedaempfte Farbe heisst "nebensaechlich"; fett heisst "wichtig". Beides
//! zusammen gibt es nur fuer Abschnittskoepfe, die bewusst leise ordnen.

use gpui_kit::component::{ActiveTheme as _, StyledExt as _};
use gpui_kit::{App, Styled};

/// Die Rollen als Erweiterung jedes stylbaren Elements.
pub(super) trait Typography: Styled + Sized {
    /// Groesste Stufe, einmal je Ansicht (Begruessung).
    fn headline(self) -> Self {
        self.text_2xl().font_semibold()
    }

    /// Ordnet Gruppen innerhalb einer Ansicht oder eines Dialogs
    /// (Favoriten, Ton/Allgemein, Spaltenkoepfe, Kommentarzahl).
    fn section(self, cx: &App) -> Self {
        self.text_xs()
            .font_semibold()
            .text_color(cx.theme().muted_foreground)
    }

    /// Wer etwas geschrieben hat oder was ein Eintrag ist.
    fn strong(self) -> Self {
        self.font_semibold()
    }

    /// Ganze Saetze neben dem Inhalt: Leerzustaende, Laden, Hinweise.
    fn note(self, cx: &App) -> Self {
        self.text_sm().text_color(cx.theme().muted_foreground)
    }

    /// Kleinste Stufe: Zeiten, Zaehler, Groessen, Systemzeilen.
    fn meta(self, cx: &App) -> Self {
        self.text_xs().text_color(cx.theme().muted_foreground)
    }
}

impl<T: Styled> Typography for T {}
