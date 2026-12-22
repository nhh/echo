//! Gemeinsame Masse, Abstaende und Rahmen der Oberflaeche: Kopf- und
//! Fussleisten teilen dieselbe Hoehe, damit Trennlinien quer ueber
//! Seitenleiste und Inhalt in einer Flucht liegen; Karten, Blasen und
//! Dialog-Fusszeilen folgen demselben Raster.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::base::{ResizeHandleRenderer, ResizeHandleState};
use gpui_kit::component::resizable::resize_handle_appearance;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Div, ElementId, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, SharedString, Stateful, StatefulInteractiveElement as _,
    Styled as _, Window, div, prelude::FluentBuilder as _, px,
};

use super::palette;
use super::typography::Typography as _;

/// Hoehe der oberen Leisten (Serverkopf und Kanalkopf), damit ihre
/// Trennlinien buendig durchlaufen.
pub(super) const BAR_HEADER_H: f32 = 64.0;
/// Kompaktere Kopfleiste im schmalen Fenster, mit genug Luft ueber und unter
/// dem Server-Avatar.
pub(super) const BAR_HEADER_NARROW_H: f32 = 56.0;
/// Hoehe der unteren Leisten (Eigenleiste, Chat-Eingabe, Dateifuss),
/// damit auch unten eine durchgehende Linie entsteht.
pub(super) const BAR_FOOTER_H: f32 = 64.0;

/// Hoehe der Command-Bar unten in der Seitenleiste (echo-348).
pub(super) const COMMAND_BAR_H: f32 = 52.0;
/// Abstand der Command-Bar zum Rand der Seitenleiste.
pub(super) const COMMAND_BAR_INSET: f32 = 8.0;

/// Breite der senkrechten App-Leiste.
pub(super) const APP_BAR_W: f32 = 52.0;
/// Hoehe der waagerechten App-Leiste im schmalen Fenster.
pub(super) const APP_BAR_NARROW_H: f32 = 44.0;
/// Kantenlaenge der App-Knoepfe und ihrer Symbole, breit und schmal.
pub(super) const APP_BUTTON: f32 = 36.0;
pub(super) const APP_BUTTON_NARROW: f32 = 32.0;
pub(super) const APP_ICON: f32 = 20.0;
pub(super) const APP_ICON_NARROW: f32 = 18.0;
/// Fortschrittsring in der Ecke eines App-Knopfs.
pub(super) const NAV_RING: f32 = 14.0;
/// Oberer Einzug der senkrechten App-Leiste: setzt den ersten Knopf mittig
/// auf die Hoehe von Server- und Kanalkopf.
pub(super) const APP_BAR_TOP_PAD: f32 = (BAR_HEADER_H - APP_BUTTON) / 2.0;

/// Unterer Einzug: setzt den Ping-Punkt auf die Hoehe der Command-Bar.
pub(super) const APP_BAR_BOTTOM_PAD: f32 = COMMAND_BAR_INSET + (COMMAND_BAR_H - APP_BUTTON) / 2.0;

/// Seitlicher Rand des Inhalts aller Apps (Timeline, Chat, Dateien), damit
/// nichts am Fensterrand klebt (echo-300).
pub(super) const APP_INSET: f32 = 24.0;
/// Schmaler Rand bei schmalen Fenstern, wo jeder Pixel Breite zaehlt.
pub(super) const APP_INSET_NARROW: f32 = 12.0;

/// Vertikaler Innenabstand oben und unten in Listen-Containern, damit das
/// erste und letzte Element nie am Rand oder an einer Trennlinie klebt.
pub(super) const LIST_PAD_Y: f32 = 8.0;
/// Vertikaler Innenabstand einzelner Listenzeilen (Dateien, Favoriten, Emojis).
pub(super) const LIST_ROW_PAD_Y: f32 = 6.0;

/// Innenabstand von Karten (Timeline-Composer und Post-Karten), damit
/// Eingabe und Beitraege auf derselben Kante sitzen.
pub(super) const CARD_PAD_X: f32 = 16.0;
pub(super) const CARD_PAD_Y: f32 = 14.0;

/// Innenabstand einer Sprechblase und Abstand zur vorigen Zeile.
pub(super) const BUBBLE_PAD_X: f32 = 12.0;
pub(super) const BUBBLE_PAD_Y: f32 = 8.0;
pub(super) const BUBBLE_GAP: f32 = 4.0;
/// Hoechstbreite einer Textblase im Chat fuer angenehme Zeilenlaenge auf
/// breiten Bildschirmen.
pub(super) const BUBBLE_MAX_W: f32 = 760.0;
/// Toenung und Rand eigener Nachrichten und Reaktionen.
pub(super) const OWN_TINT: f32 = 0.12;
pub(super) const OWN_BORDER_TINT: f32 = 0.28;
/// Leichte Flaechentoenung beim Ziehen von Dateien ueber grosse Bereiche
/// (Chat, Dateibereich) und gezielte Ablageziele (Ordner, Pfadstufen).
pub(super) const DROP_AREA_TINT: f32 = 0.08;
pub(super) const DROP_TARGET_TINT: f32 = 0.15;

/// Reaktions-Pille und eigenes Emoji darin (Chat, Posts, Kommentare).
pub(super) const REACTION_H: f32 = 26.0;
pub(super) const REACTION_IMAGE: f32 = 18.0;

/// Kantenlaenge der Plakette in leeren Ansichten (Dateien, Bildschirm).
pub(super) const EMPTY_BADGE: f32 = 48.0;
/// Hoechstbreite des Hinweistexts in Leerzustaenden und Statuskarten.
pub(super) const EMPTY_TEXT_W: f32 = 400.0;
/// Fester Platz fuer Titelzeile, Fusszeile und Aussenrand eines Dialogs;
/// alles darueber darf in `dialog_scroll` scrollen.
pub(super) const DIALOG_CHROME_H: f32 = 200.0;
/// Gruener Punkt fuer aktive Bildschirm-Streams in der App-Leiste.
pub(super) const LIVE_DOT: f32 = 8.0;
/// Hoehe eines senkrechten Trennstrichs in Kopfleisten.
pub(super) const HEADER_DIVIDER_H: f32 = 20.0;

/// Hoehe der Kopfleiste passend zur Fensterbreite.
pub(super) fn bar_header_h(narrow: bool) -> Pixels {
    px(if narrow {
        BAR_HEADER_NARROW_H
    } else {
        BAR_HEADER_H
    })
}

/// Der seitliche Rand fuer den Inhalt einer App.
pub(super) fn app_inset(narrow: bool) -> Pixels {
    px(if narrow { APP_INSET_NARROW } else { APP_INSET })
}

/// Zentrierte Symbol-Plakette ueber Leerzustaenden (Dateien, Bildschirm).
pub(super) fn empty_badge(icon: IconName, cx: &App) -> Div {
    div()
        .size(px(EMPTY_BADGE))
        .mb_2()
        .flex()
        .items_center()
        .justify_center()
        .rounded_xl()
        .bg(cx.theme().muted)
        .text_color(cx.theme().muted_foreground)
        .child(Icon::new(icon).size(px(APP_ICON)))
}

/// Senkrechter Trennstrich zwischen Gruppen in einer Kopfleiste.
pub(super) fn header_divider(cx: &App) -> Div {
    div()
        .w(px(1.))
        .h(px(HEADER_DIVIDER_H))
        .flex_none()
        .bg(cx.theme().border)
}

/// Einheitliche Kopfleiste: gleiche Hoehe und vertikaler Innenabstand. Die
/// untere Linie zieht, wer die Leiste traegt: breit die Top-Navigation,
/// schmal der Inhalt.
pub(super) fn header_bar(narrow: bool) -> Div {
    h_flex()
        .h(bar_header_h(narrow))
        .flex_none()
        .py_1p5()
        .gap_3()
        .items_center()
}

/// Einheitliche Fussleiste (Eigenleiste und Dateifuss): feste Hoehe,
/// mittige Ausrichtung und obere Trennlinie.
pub(super) fn footer_bar(border: Hsla) -> Div {
    h_flex()
        .h(px(BAR_FOOTER_H))
        .flex_none()
        .items_center()
        .border_t_1()
        .border_color(border)
}

/// Schwebende Leiste unten (echo-348): Command-Bar unter dem Baum und
/// Chat-Eingabe teilen Hoehe, Rand, Rundung und Schatten, damit sie auf
/// einer Linie liegen. `slot` ist der Abstand zum Rand drumherum.
pub(super) fn floating_bar_slot() -> Div {
    div().flex_none().p(px(COMMAND_BAR_INSET))
}

/// Die Karte selbst, siehe [`floating_bar_slot`].
pub(super) fn floating_bar(fill: Hsla, cx: &App) -> Div {
    h_flex()
        .min_h(px(COMMAND_BAR_H))
        .px_2()
        .gap_2()
        .rounded_lg()
        .border_1()
        .border_color(cx.theme().sidebar_border)
        .bg(fill)
        // Unter einer durchscheinenden Flaeche saehe man den Schatten.
        .when(!cx.theme().is_dark(), gpui_kit::Styled::shadow_md)
}

/// Der Ziehgriff zwischen Baum und Inhalt. Im Dunkeln trennen dort nur die
/// Flaechen (echo-365): in Ruhe hat er die Farbe der Seitenleiste, unter dem
/// Zeiger zeichnet ihn gpui-kit wie ueberall.
pub(super) fn split_handle() -> ResizeHandleRenderer {
    let kit = resize_handle_appearance();
    Rc::new(move |handle, window, cx| {
        if cx.theme().is_dark() && handle.state() == ResizeHandleState::Idle {
            let line = div().w(px(1.)).h_full().bg(cx.theme().sidebar);
            return Some(line.into_any_element());
        }
        kit(handle, window, cx)
    })
}

/// Einheitliche Karte mit Rahmen, Rundung, Hintergrund und Innenabstand
/// (Timeline-Composer, Post-Karten).
pub(super) fn card(cx: &App) -> Div {
    let (border, fill) = palette::card(cx);
    v_flex()
        .px(px(CARD_PAD_X))
        .py(px(CARD_PAD_Y))
        .rounded_lg()
        .border_1()
        .border_color(border)
        .bg(fill)
}

/// Leise Abschnitts-Ueberschrift mit feiner unterer Trennlinie
/// (Favoriten-Liste, Einstellungs-Abschnitte).
pub(super) fn section_header(label: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .flex_none()
        .pb_2()
        .border_b_1()
        .border_color(cx.theme().border)
        .section(cx)
        .child(label.into())
}

/// Zentrierter Leerzustand mit Symbol-Plakette, Titel und erklaerendem
/// Inhalt (Dateibereich, Stream-Galerie, Pop-out-Platzhalter, Timeline).
pub(super) fn empty_state(
    icon: IconName,
    title: impl Into<SharedString>,
    body: impl IntoElement,
    cx: &App,
) -> Div {
    v_flex()
        .size_full()
        .p_6()
        .gap_2p5()
        .items_center()
        .justify_center()
        .child(empty_badge(icon, cx))
        .child(div().strong().text_center().child(title.into()))
        .child(
            div()
                .max_w(px(EMPTY_TEXT_W))
                .text_center()
                .note(cx)
                .child(body),
        )
}

/// Zentrierter Ladezustand mit Spinner.
pub(super) fn loading_state() -> AnyElement {
    v_flex()
        .size_full()
        .p_6()
        .items_center()
        .justify_center()
        .child(Spinner::new())
        .into_any_element()
}

/// Hoechsthoehe fuer scrollbare Dialog-Inhalte im aktuellen Fenster.
pub(super) fn dialog_max_h(window: &Window) -> Pixels {
    (window.viewport_size().height - px(DIALOG_CHROME_H)).max(px(120.0))
}

/// Scrollbarer Dialog-Inhalt, damit lange Formulare auf schmalen oder
/// niedrigen Fenstern nicht abgeschnitten werden.
pub(super) fn dialog_scroll(id: impl Into<ElementId>, window: &Window) -> Stateful<Div> {
    v_flex()
        .id(id)
        .max_h(dialog_max_h(window))
        .pb_2()
        .overflow_y_scroll()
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

/// Scrollbarer Listen-Container mit garantiertem Abstand oben und unten,
/// damit das erste und letzte Element nie an Kanten oder Trennlinien klebt.
pub(super) fn list_view(id: impl Into<ElementId>) -> Stateful<Div> {
    v_flex()
        .id(id)
        .size_full()
        .overflow_y_scroll()
        .py(px(LIST_PAD_Y))
        .gap_1()
}

/// Einheitliche Listenzeile mit abgerundeter Auswahlflaeche und sicherem
/// Innenabstand nach oben und unten.
pub(super) fn list_row(id: impl Into<ElementId>) -> Stateful<Div> {
    h_flex()
        .id(id)
        .items_center()
        .py(px(LIST_ROW_PAD_Y))
        .rounded_md()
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
    fn app_inset_and_header_shrink_for_narrow_windows() {
        assert_eq!(app_inset(false), px(APP_INSET));
        assert_eq!(app_inset(true), px(APP_INSET_NARROW));
        assert!(app_inset(true) < app_inset(false));
        assert_eq!(bar_header_h(false), px(BAR_HEADER_H));
        assert_eq!(bar_header_h(true), px(BAR_HEADER_NARROW_H));
        assert!(bar_header_h(true) < bar_header_h(false));
    }

    #[test]
    fn list_layout_padding_is_positive() {
        const {
            assert!(LIST_PAD_Y >= 8.0);
            assert!(LIST_ROW_PAD_Y >= 6.0);
            assert!(DROP_AREA_TINT > 0.0 && DROP_AREA_TINT < DROP_TARGET_TINT);
            assert!(EMPTY_TEXT_W > 0.0 && DIALOG_CHROME_H > 0.0);
        }
    }
}
