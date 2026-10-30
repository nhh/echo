//! Die Dialoge des ersten Schritts: Verbinden mit den Favoriten (wie
//! `ConnectDialog.cs`), der geaenderte Schluessel eines Servers (wie
//! `HostKeyDialog.cs`, echo-2) und das Passwort eines Kanals. Jeder ist ein
//! Zustand beim Aufrufer und liefert je Frame, was der Nutzer will.

use echo_core::ConnectOptions;
use echo_storage::Favorite;
use echo_ui::layout::Column;
use echo_ui::tokens as tok;
use echo_ui::widgets::button::button_row;
use echo_ui::widgets::{Button, Dialog, ListItem, ListState, ListView, TextField, TextState};
use echo_ui::{Align, Ui};
use kurbo::Rect;

const CONNECT_W: f64 = 720.0;
const CONNECT_BODY_H: f64 = 300.0;
const LIST_W: f64 = 240.0;
const LABEL_H: f64 = 18.0;
const FIELD_H: f64 = 32.0;
const FIELD_GAP: f64 = tok::S;

const HOST_KEY_W: f64 = 520.0;
const HOST_KEY_BODY_H: f64 = 236.0;
const EXPLANATION_H: f64 = 80.0;
const FINGERPRINT_H: f64 = 22.0;
const WARNING_H: f64 = 40.0;

const PROMPT_W: f64 = 420.0;
const PROMPT_BODY_H: f64 = 72.0;

/// Der Dialog "Mit Server verbinden".
#[derive(Debug, Default)]
pub(crate) struct ConnectForm {
    pub(crate) address: TextState,
    pub(crate) nickname: TextState,
    pub(crate) password: TextState,
    pub(crate) name: TextState,
    pub(crate) list: ListState,
}

/// Was im Verbinden-Dialog gewollt ist.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct ConnectResult {
    pub(crate) connect: Option<Favorite>,
    pub(crate) save: Option<Favorite>,
    /// Die Adresse des Favoriten, der weg soll.
    pub(crate) remove: Option<String>,
    pub(crate) close: bool,
}

impl ConnectForm {
    pub(crate) fn new(address: &str, nickname: &str) -> Self {
        Self {
            address: TextState::new(address),
            nickname: TextState::new(nickname),
            ..Self::default()
        }
    }

    /// Fuellt die Felder mit einem Favoriten, wie ein Klick in die Liste.
    pub(crate) fn fill(&mut self, f: &Favorite) {
        self.address.set_text(&f.address);
        self.nickname.set_text(&f.nickname);
        self.password
            .set_text(f.server_password.as_deref().unwrap_or_default());
        self.name.set_text(&f.name);
    }

    /// Der Stand der Felder als Favorit; ohne Namen heisst er wie die Adresse.
    pub(crate) fn current(&self) -> Option<Favorite> {
        let address = self.address.text().trim();
        if address.is_empty() {
            return None;
        }
        let name = match self.name.text().trim() {
            "" => address,
            n => n,
        };
        let password = self.password.text();
        Some(Favorite {
            name: name.to_owned(),
            address: address.to_owned(),
            nickname: self.nickname.text().trim().to_owned(),
            server_password: (!password.is_empty()).then(|| password.to_owned()),
            default_channel: None,
            default_channel_password: None,
        })
    }

    pub(crate) fn show(&mut self, ui: &mut Ui, favorites: &[Favorite]) -> ConnectResult {
        let mut res = ConnectResult::default();
        let f = Dialog {
            key: Some("connect"),
            ..Dialog::new("Mit Server verbinden", CONNECT_W, CONNECT_BODY_H)
        }
        .open(ui);
        let list = Rect::new(
            f.body.x0,
            f.body.y0 + tok::S,
            f.body.x0 + LIST_W,
            f.body.y1 - tok::S,
        );
        self.favorite_list(ui, list, favorites, &mut res);
        let form = Rect::new(list.x1 + tok::XL, f.body.y0 + tok::S, f.body.x1, f.body.y1);
        let mut col = Column::new(form, FIELD_GAP);
        let mut submitted = false;
        for (label, placeholder, key, password, which) in [
            ("Serveradresse", "echo.example.org", "address", false, 0),
            ("Name", "", "nick", false, 1),
            ("Serverpasswort (optional)", "", "pass", true, 2),
        ] {
            let state = match which {
                0 => &mut self.address,
                1 => &mut self.nickname,
                _ => &mut self.password,
            };
            let field = TextField {
                key: Some(key),
                password,
                ..TextField::new(placeholder)
            };
            submitted |= labelled(ui, &mut col, label, &field, state);
        }
        let row = labelled_row(ui, &mut col, "Als Favorit speichern");
        let save = Button::new("Speichern");
        let w = save.measure(ui).width;
        let name_field = Rect::new(row.x0, row.y0, row.x1 - w - tok::S, row.y1);
        let _ = TextField {
            key: Some("favname"),
            ..TextField::new("Name des Favoriten")
        }
        .show(ui, name_field, &mut self.name);
        if save.show(ui, Rect::new(row.x1 - w, row.y0, row.x1, row.y1)) {
            res.save = self.current();
        }
        let pressed = button_row(
            ui,
            f.footer,
            true,
            &[Button::new("Abbrechen"), Button::primary("Verbinden")],
        );
        let closed = f.closed;
        let confirmed = f.confirmed;
        f.close(ui);
        if (pressed == Some(1) || confirmed || submitted)
            && let Some(target) = self.current().filter(|c| !c.nickname.is_empty())
        {
            res.connect = Some(target);
        }
        res.close |= pressed == Some(0) || closed;
        res
    }

    fn favorite_list(
        &mut self,
        ui: &mut Ui,
        r: Rect,
        favorites: &[Favorite],
        res: &mut ConnectResult,
    ) {
        let t = ui.theme;
        let head = Rect::new(r.x0, r.y0, r.x1, r.y0 + LABEL_H);
        ui.text_in(
            head,
            r.x0,
            "Favoriten",
            tok::CAPTION1,
            t.neutral_fg2,
            Align::Left,
        );
        let remove = Button {
            disabled: self.list.selected.is_none(),
            ..Button::new("Entfernen")
        };
        let remove_h = remove.measure(ui).height;
        let box_r = Rect::new(r.x0, head.y1, r.x1, r.y1 - remove_h - tok::S);
        ui.fill(box_r, t.neutral_bg1, tok::R_MEDIUM);
        ui.stroke(box_r, t.stroke2, tok::R_MEDIUM, tok::STROKE_THIN);
        if favorites.is_empty() {
            let row = Rect::new(box_r.x0, box_r.y0, box_r.x1, box_r.y0 + FIELD_H);
            ui.text_in(
                row,
                row.x0 + tok::S,
                "Noch keine Favoriten.",
                tok::CAPTION1,
                t.neutral_fg3,
                Align::Left,
            );
        }
        let items: Vec<ListItem> = favorites.iter().map(|f| ListItem::new(&f.name)).collect();
        let before = self.list.selected;
        let lr = ListView::new("favorites").show(ui, box_r, &mut self.list, &items);
        if self.list.selected != before
            && let Some(f) = self.list.selected.and_then(|i| favorites.get(i))
        {
            self.fill(f);
        }
        if let Some(f) = lr.activated.and_then(|i| favorites.get(i)) {
            res.connect = Some(f.clone());
        }
        let button = Rect::new(r.x0, r.y1 - remove_h, r.x0 + remove.measure(ui).width, r.y1);
        if remove.show(ui, button)
            && let Some(f) = self.list.selected.and_then(|i| favorites.get(i))
        {
            res.remove = Some(f.address.clone());
            self.list.selected = None;
        }
    }
}

/// Beschriftung und Feld untereinander; true bei Enter im Feld.
fn labelled(
    ui: &mut Ui,
    col: &mut Column,
    label: &str,
    field: &TextField<'_>,
    state: &mut TextState,
) -> bool {
    let r = labelled_row(ui, col, label);
    field.show(ui, r, state).submitted
}

/// Schreibt die Beschriftung und liefert die Zeile fuer das Feld darunter.
fn labelled_row(ui: &mut Ui, col: &mut Column, label: &str) -> Rect {
    let fg = ui.theme.neutral_fg2;
    let head = col.next(LABEL_H);
    ui.text_in(head, head.x0, label, tok::CAPTION1, fg, Align::Left);
    col.next(FIELD_H)
}

/// Der Server zeigt einen anderen Schluessel als beim letzten Mal. Wie bei
/// SSH stehen beide da, der Nutzer entscheidet; Enter nimmt bewusst nicht an.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HostKeyPrompt {
    pub(crate) host: String,
    pub(crate) known: String,
    pub(crate) offered: String,
    pub(crate) options: ConnectOptions,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Decision {
    Open,
    Accept,
    Cancel,
}

impl HostKeyPrompt {
    pub(crate) fn show(&self, ui: &mut Ui) -> Decision {
        let t = ui.theme;
        let f = Dialog {
            key: Some("hostkey"),
            ..Dialog::new("Serverschlüssel geändert", HOST_KEY_W, HOST_KEY_BODY_H)
        }
        .open(ui);
        let mut col = Column::new(f.body, tok::S);
        let warning = col.next(WARNING_H);
        ui.fill(warning, t.warning_bg1, tok::R_MEDIUM);
        ui.stroke(warning, t.warning_stroke1, tok::R_MEDIUM, tok::STROKE_THIN);
        let text = format!("{} zeigt einen anderen Schlüssel.", self.host);
        let shown = ui
            .ellipsize(&text, tok::BODY1_STRONG, warning.width() - 2.0 * tok::M)
            .into_owned();
        ui.text_in(
            warning,
            warning.x0 + tok::M,
            &shown,
            tok::BODY1_STRONG,
            t.warning_fg1,
            Align::Left,
        );
        let explanation = col.next(EXPLANATION_H);
        paragraph(
            ui,
            explanation,
            "Das passiert, wenn der Server neu aufgesetzt wurde, oder wenn sich jemand \
             dazwischenschaltet. Nimm den neuen Schlüssel nur an, wenn du weißt, warum er \
             sich geändert hat.",
        );
        for (label, value) in [("Bisher", &self.known), ("Jetzt", &self.offered)] {
            let head = col.next(LABEL_H);
            ui.text_in(
                head,
                head.x0,
                label,
                tok::CAPTION1,
                t.neutral_fg3,
                Align::Left,
            );
            let row = col.next(FINGERPRINT_H);
            let shown = ui.ellipsize(value, tok::BODY1, row.width()).into_owned();
            ui.text_in(row, row.x0, &shown, tok::BODY1, t.neutral_fg1, Align::Left);
        }
        let pressed = button_row(
            ui,
            f.footer,
            true,
            &[
                Button::new("Abbrechen"),
                Button {
                    danger: true,
                    ..Button::primary("Neuen Schlüssel annehmen")
                },
            ],
        );
        let closed = f.closed;
        f.close(ui);
        match pressed {
            Some(1) => Decision::Accept,
            Some(_) => Decision::Cancel,
            None if closed => Decision::Cancel,
            None => Decision::Open,
        }
    }
}

/// Umbrochener Text in `r`, so viele Zeilen wie hineinpassen.
fn paragraph(ui: &mut Ui, r: Rect, text: &str) {
    let fg = ui.theme.neutral_fg2;
    let lines: Vec<String> = ui
        .wrap(text, tok::BODY1, r.width())
        .into_iter()
        .map(str::to_owned)
        .collect();
    let mut y = r.y0;
    for line in lines {
        if y + tok::BODY1.line_height > r.y1 {
            break;
        }
        let row = Rect::new(r.x0, y, r.x1, y + tok::BODY1.line_height);
        ui.text_in(row, r.x0, &line, tok::BODY1, fg, Align::Left);
        y += tok::BODY1.line_height;
    }
}

/// Das Passwort eines Kanals vor dem Betreten.
#[derive(Debug, Default)]
pub(crate) struct ChannelPassword {
    pub(crate) channel: u64,
    pub(crate) title: String,
    pub(crate) password: TextState,
}

/// Was der Passwort-Dialog will.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PasswordAnswer {
    Open,
    Join(String),
    Cancel,
}

impl ChannelPassword {
    pub(crate) fn new(channel: u64, name: &str) -> Self {
        Self {
            channel,
            title: format!("Kanal „{name}“"),
            password: TextState::default(),
        }
    }

    pub(crate) fn show(&mut self, ui: &mut Ui) -> PasswordAnswer {
        let f = Dialog {
            key: Some("channelpassword"),
            ..Dialog::new(&self.title, PROMPT_W, PROMPT_BODY_H)
        }
        .open(ui);
        let mut col = Column::new(f.body, FIELD_GAP);
        let field = TextField {
            key: Some("channelpass"),
            ..TextField::password("Kanalpasswort")
        };
        let id = field.id(ui);
        if !ui.seen(id, "shown") {
            ui.set_focus(id, false);
            ui.settle(id, "shown", true);
        }
        let submitted = labelled(ui, &mut col, "Kanalpasswort", &field, &mut self.password);
        let pressed = button_row(
            ui,
            f.footer,
            true,
            &[Button::new("Abbrechen"), Button::primary("Beitreten")],
        );
        let (closed, confirmed) = (f.closed, f.confirmed);
        f.close(ui);
        if pressed == Some(1) || confirmed || submitted {
            PasswordAnswer::Join(self.password.text().to_owned())
        } else if pressed == Some(0) || closed {
            PasswordAnswer::Cancel
        } else {
            PasswordAnswer::Open
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_form_becomes_a_favorite() {
        let mut form = ConnectForm::new("  ", "Thrall");
        assert_eq!(form.current(), None, "ohne Adresse kein Favorit");
        form.address.set_text("voice.example:9988 ");
        let f = form.current().unwrap();
        assert_eq!(f.name, "voice.example:9988");
        assert_eq!(f.server_password, None);
        let other = Favorite {
            name: "Gilde".into(),
            address: "gilde.example".into(),
            nickname: "Jaina".into(),
            server_password: Some("geheim".into()),
            default_channel: None,
            default_channel_password: None,
        };
        form.fill(&other);
        assert_eq!(form.current().unwrap(), other);
    }
}
