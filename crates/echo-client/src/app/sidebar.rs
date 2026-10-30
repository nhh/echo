//! Kopf und Fuss der Seitenleiste: oben der Server (wie `ServerHeader.cs`)
//! mit Zustand, Belegung, Antwortzeit und dem Menue "…", unten man selbst
//! (wie `SelfBar.cs`) mit Pegel und den Knoepfen fuer Mikrofon, Ton und
//! Abwesend.

use std::time::Duration;

use echo_core::ConnectionState;
use echo_ui::icons::Icon;
use echo_ui::tokens as tok;
use echo_ui::widgets::badge::{LIVE_DOT, tile};
use echo_ui::widgets::progress::{meter, spinner};
use echo_ui::widgets::{IconButton, Tone};
use echo_ui::{Align, Ui};
use kurbo::{Point, Rect};

use super::chrome;

pub(crate) const HEADER_H: f64 = 64.0;
const TILE: f64 = 36.0;
const MENU_BUTTON: f64 = 32.0;
const SPINNER: f64 = 12.0;
const SERVER_GLYPH: f64 = 18.0;

pub(crate) const SELF_BAR_H: f64 = 72.0;
const SELF_AVATAR: f64 = 18.0;
const SELF_BUTTON: f64 = 32.0;
const SELF_BUTTON_GAP: f64 = 2.0;
const SELF_BUTTONS: usize = 4;
const METER_W: f64 = 88.0;
const METER_H: f64 = 4.0;
/// Darunter passen Name und Pegel nicht neben die Knoepfe; dann bleiben
/// Kreis und Knoepfe (Board "Schmal").
const MIN_WIDTH_FOR_TEXT: f64 = 260.0;

/// Was der Kopf zeigt.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ServerInfo {
    pub(crate) state: ConnectionState,
    pub(crate) name: String,
    pub(crate) online: usize,
    pub(crate) round_trip: Option<Duration>,
}

/// Zeichnet den Kopf; liefert, wo das Menue aufgehen soll, wenn "…"
/// gedrueckt wurde.
pub(crate) fn server_header(ui: &mut Ui, r: Rect, info: &ServerInfo) -> Option<Point> {
    let t = ui.theme;
    ui.push_id("serverheader");
    ui.fill(Rect::new(r.x0, r.y1 - 1.0, r.x1, r.y1), t.stroke2, 0.0);
    let cy = r.center().y;
    let tile_r = Rect::new(
        r.x0 + tok::L,
        cy - TILE / 2.0,
        r.x0 + tok::L + TILE,
        cy + TILE / 2.0,
    );
    let named = info.state != ConnectionState::Disconnected && !info.name.is_empty();
    if named {
        tile(ui, tile_r, &chrome::initials(&info.name), t.brand_bg);
    } else {
        ui.fill(tile_r, t.stroke2, tok::R_LARGE);
        ui.icon_in(Icon::Server, tile_r, SERVER_GLYPH, t.neutral_fg3);
    }
    let menu = Rect::new(
        r.x1 - tok::M - MENU_BUTTON,
        cy - MENU_BUTTON / 2.0,
        r.x1 - tok::M,
        cy + MENU_BUTTON / 2.0,
    );
    let text = Rect::new(tile_r.x1 + tok::M, r.y0, menu.x0 - tok::S, r.y1);
    let title = if named {
        info.name.as_str()
    } else {
        "Kein Server"
    };
    let (title_st, line_st) = (tok::SUBTITLE2, tok::CAPTION1);
    let top = cy - f64::midpoint(title_st.line_height, line_st.line_height);
    let title_row = Rect::new(text.x0, top, text.x1, top + title_st.line_height);
    let shown = ui.ellipsize(title, title_st, text.width()).into_owned();
    ui.text_in(
        title_row,
        text.x0,
        &shown,
        title_st,
        t.neutral_fg1,
        Align::Left,
    );
    let line = Rect::new(
        text.x0,
        title_row.y1,
        text.x1,
        title_row.y1 + line_st.line_height,
    );
    let mut x = line.x0;
    if info.state == ConnectionState::Connecting {
        spinner(ui, Point::new(x + SPINNER / 2.0, line.center().y), SPINNER);
    } else {
        let col = if info.state == ConnectionState::Connected {
            t.success
        } else {
            t.neutral_fg_disabled
        };
        ui.circle(
            Point::new(x + LIVE_DOT / 2.0, line.center().y),
            LIVE_DOT / 2.0,
            col,
        );
    }
    x += SPINNER + tok::S_NUDGE;
    let status = status(info);
    let shown = ui.ellipsize(&status, line_st, line.x1 - x).into_owned();
    ui.text_in(line, x, &shown, line_st, t.neutral_fg3, Align::Left);
    let open = IconButton::new(Icon::More, "menu")
        .show(ui, menu)
        .then(|| Point::new(menu.x0, menu.y1 + tok::XS));
    ui.pop_id();
    open
}

/// Die Zeile unter dem Namen des Servers.
pub(crate) fn status(info: &ServerInfo) -> String {
    match info.state {
        ConnectionState::Connecting => "Verbinde …".to_owned(),
        ConnectionState::Connected => match info.round_trip {
            Some(rtt) => {
                let ms = rtt.as_millis().max(1);
                format!("Verbunden · {} online · {ms} ms", info.online)
            }
            None => format!("Verbunden · {} online", info.online),
        },
        ConnectionState::Disconnected => "Nicht verbunden".to_owned(),
    }
}

/// Wer man selbst ist und wie man klingt.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Me {
    pub(crate) key: String,
    pub(crate) name: String,
    pub(crate) mode: &'static str,
    /// Pegel des Mikrofons 0 bis 1.
    pub(crate) level: f64,
    pub(crate) transmitting: bool,
    pub(crate) mic_muted: bool,
    pub(crate) speaker_muted: bool,
    pub(crate) presence: Presence,
}

/// Ob man da ist; "abwesend" geht nur verbunden.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Presence {
    Offline,
    Online,
    Away,
}

/// Welcher Knopf der Eigenleiste gedrueckt wurde; je Frame hoechstens einer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SelfAction {
    ToggleMic,
    ToggleSpeaker,
    ToggleAway,
    OpenSettings,
}

pub(crate) fn self_bar(ui: &mut Ui, r: Rect, me: &Me) -> Option<SelfAction> {
    let t = ui.theme;
    ui.push_id("selfbar");
    ui.fill(r, t.neutral_bg5, 0.0);
    ui.fill(Rect::new(r.x0, r.y0, r.x1, r.y0 + 1.0), t.stroke2, 0.0);
    let cy = r.center().y;
    let cx = r.x0 + tok::M + SELF_AVATAR;
    let buttons = crate::units::f64_of(SELF_BUTTONS) * SELF_BUTTON
        + crate::units::f64_of(SELF_BUTTONS - 1) * SELF_BUTTON_GAP;
    let mut x = r.x1 - tok::M - buttons;
    // Die Knoepfe gehen vor: reicht der Platz nicht, entfaellt der Kreis.
    if x >= cx + SELF_AVATAR + tok::S {
        let id = ui.id("talk");
        let talking = ui.transition(id, me.transmitting, tok::DURATION_FAST);
        chrome::avatar(
            ui,
            Point::new(cx, cy),
            SELF_AVATAR,
            &me.key,
            &me.name,
            talking,
            1.0,
        );
    }
    let text_left = cx + SELF_AVATAR + tok::M_NUDGE;
    if r.width() >= MIN_WIDTH_FOR_TEXT {
        identity(ui, Rect::new(text_left, r.y0, x - tok::S, r.y1), me);
    }
    let mut next = || {
        let b = Rect::new(
            x,
            cy - SELF_BUTTON / 2.0,
            x + SELF_BUTTON,
            cy + SELF_BUTTON / 2.0,
        );
        x += SELF_BUTTON + SELF_BUTTON_GAP;
        b
    };
    let (mic, mic_tone) = if me.mic_muted {
        (Icon::MicOff, Tone::Danger)
    } else {
        (Icon::Mic, Tone::Normal)
    };
    let (spk, spk_tone) = if me.speaker_muted {
        (Icon::HeadphonesOff, Tone::Danger)
    } else {
        (Icon::Headphones, Tone::Normal)
    };
    let away_tone = if me.presence == Presence::Away {
        Tone::Brand
    } else {
        Tone::Normal
    };
    let away = IconButton {
        disabled: me.presence == Presence::Offline,
        ..IconButton::new(Icon::Moon, "away").tone(away_tone)
    };
    let buttons = [
        (
            IconButton::new(mic, "mic").tone(mic_tone),
            SelfAction::ToggleMic,
        ),
        (
            IconButton::new(spk, "spk").tone(spk_tone),
            SelfAction::ToggleSpeaker,
        ),
        (away, SelfAction::ToggleAway),
        (
            IconButton::new(Icon::Sliders, "settings"),
            SelfAction::OpenSettings,
        ),
    ];
    let mut pressed = None;
    for (button, action) in buttons {
        if button.show(ui, next()) {
            pressed = Some(action);
        }
    }
    ui.pop_id();
    pressed
}

/// Name, Sendemodus und Pegel neben dem Kreis.
fn identity(ui: &mut Ui, r: Rect, me: &Me) {
    let t = ui.theme;
    let (name_st, mode_st) = (tok::BODY1_STRONG, tok::CAPTION1);
    let block = name_st.line_height + mode_st.line_height + tok::XS + METER_H;
    let mut y = r.center().y - block / 2.0;
    let name = ui.ellipsize(&me.name, name_st, r.width()).into_owned();
    let row = Rect::new(r.x0, y, r.x1, y + name_st.line_height);
    ui.text_in(row, r.x0, &name, name_st, t.neutral_fg1, Align::Left);
    y += name_st.line_height;
    let mode = ui.ellipsize(me.mode, mode_st, r.width()).into_owned();
    let row = Rect::new(r.x0, y, r.x1, y + mode_st.line_height);
    ui.text_in(row, r.x0, &mode, mode_st, t.neutral_fg3, Align::Left);
    y += mode_st.line_height + tok::XS;
    let col = if me.transmitting {
        t.success
    } else {
        t.neutral_fg3
    };
    let bar = Rect::new(r.x0, y, r.x0 + METER_W.min(r.width()), y + METER_H);
    meter(ui, bar, me.level, col);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_status_line_names_state_people_and_delay() {
        let mut info = ServerInfo {
            state: ConnectionState::Connected,
            name: "Azeroth Voice".into(),
            online: 9,
            round_trip: Some(Duration::from_micros(300)),
        };
        assert_eq!(status(&info), "Verbunden · 9 online · 1 ms");
        info.round_trip = None;
        assert_eq!(status(&info), "Verbunden · 9 online");
        info.state = ConnectionState::Connecting;
        assert_eq!(status(&info), "Verbinde …");
        info.state = ConnectionState::Disconnected;
        assert_eq!(status(&info), "Nicht verbunden");
    }
}
