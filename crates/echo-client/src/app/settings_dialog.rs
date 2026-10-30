//! Die Einstellungen (wie `SettingsDialog.cs`): links Ton (Geraete,
//! Sendemodus mit Schwelle und Live-Pegel oder Taste, Verstaerkung,
//! Lautstaerke), rechts Allgemeines (Name, Darstellung, Toene).
//! Aenderungen wirken sofort, weil die App den Entwurf je Frame an Ton und
//! Aussehen gibt; "Übernehmen" speichert, "Abbrechen" stellt den alten
//! Stand wieder her.

use echo_devices::hotkey::{CHOICES, name_of};
use echo_ui::layout::Column;
use echo_ui::tokens as tok;
use echo_ui::widgets::button::button_row;
use echo_ui::widgets::progress::meter;
use echo_ui::widgets::{
    Button, Checkbox, Dialog, Dropdown, MenuState, Radio, Segmented, Slider, TextField, TextState,
};
use echo_ui::{Align, Ui};
use kurbo::Rect;

use super::chat_view::wrap;
use crate::settings::{Appearance, Settings, Transmit};
use crate::voice::AudioDevice;

const DIALOG_W: f64 = 680.0;
const DIALOG_BODY_H: f64 = 520.0;
const COLUMN_GAP: f64 = tok::XXL;
const HEADING_H: f64 = 28.0;
const LABEL_H: f64 = 20.0;
const CONTROL_H: f64 = 32.0;
const ROW_GAP: f64 = tok::XS;
/// Abstand zwischen Gruppen.
const GROUP_GAP: f64 = tok::M;
const METER_H: f64 = 6.0;
/// Die Schwelle in dB, wie der Pegel (-60 bis 0).
const ACTIVATION_MIN_DB: f64 = -60.0;
const ACTIVATION_MAX_DB: f64 = 0.0;
/// Verstaerkung bis 200 %.
const MAX_GAIN: f64 = 2.0;
const PERCENT: f64 = 100.0;
const NOTE_H: f64 = 48.0;

const DEFAULT_DEVICE: &str = "Standard (Windows)";
const TRANSMIT_MODES: [Transmit; 3] = [
    Transmit::VoiceActivation,
    Transmit::PushToTalk,
    Transmit::Continuous,
];
const APPEARANCES: [Appearance; 3] = [Appearance::System, Appearance::Light, Appearance::Dark];
const APPEARANCE_LABELS: [&str; 3] = ["Wie Windows", "Hell", "Dunkel"];

/// Welches Auswahlfeld sein Menue offen hat; immer hoechstens eins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Picker {
    Input,
    Output,
    Key,
}

/// Was der Pegel gerade zeigt.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Meter {
    pub(crate) level: f32,
    pub(crate) transmitting: bool,
}

/// Was der Nutzer will.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SettingsAnswer {
    Open,
    Apply(Box<Settings>),
    /// Der Stand von vor dem Oeffnen.
    Cancel(Box<Settings>),
}

#[derive(Debug)]
pub(crate) struct SettingsDialog {
    original: Settings,
    pub(crate) draft: Settings,
    nickname: TextState,
    inputs: Vec<AudioDevice>,
    outputs: Vec<AudioDevice>,
    menu: Option<(Picker, Rect, MenuState)>,
}

/// Die Namen fuer ein Auswahlfeld: zuerst das Standardgeraet, das von
/// Windows mit Stern.
fn device_names(devices: &[AudioDevice]) -> Vec<String> {
    std::iter::once(DEFAULT_DEVICE.to_owned())
        .chain(devices.iter().map(|d| {
            if d.is_default {
                format!("{} ★", d.name)
            } else {
                d.name.clone()
            }
        }))
        .collect()
}

/// Index im Auswahlfeld; ein unbekanntes Geraet steht als "Standard" da.
fn device_index(devices: &[AudioDevice], id: Option<&str>) -> usize {
    id.and_then(|id| devices.iter().position(|d| d.id == id))
        .map_or(0, |i| i + 1)
}

/// Die Wahl aus dem Auswahlfeld zurueck in eine Geraete-ID.
fn device_at(devices: &[AudioDevice], index: usize) -> Option<String> {
    index
        .checked_sub(1)
        .and_then(|i| devices.get(i))
        .map(|d| d.id.clone())
}

impl SettingsDialog {
    pub(crate) fn new(
        settings: &Settings,
        inputs: Vec<AudioDevice>,
        outputs: Vec<AudioDevice>,
    ) -> Self {
        Self {
            original: settings.clone(),
            draft: settings.clone(),
            nickname: TextState::new(&settings.nickname),
            inputs,
            outputs,
            menu: None,
        }
    }

    pub(crate) fn show(&mut self, ui: &mut Ui, level: Meter) -> SettingsAnswer {
        let f = Dialog {
            key: Some("settings"),
            ..Dialog::new("Einstellungen", DIALOG_W, DIALOG_BODY_H)
        }
        .open(ui);
        let half = (f.body.width() - COLUMN_GAP) / 2.0;
        let left = Rect::new(f.body.x0, f.body.y0, f.body.x0 + half, f.body.y1);
        let right = Rect::new(left.x1 + COLUMN_GAP, f.body.y0, f.body.x1, f.body.y1);
        let mut pickers = Vec::new();
        self.audio_column(ui, left, level, &mut pickers);
        self.general_column(ui, right);
        // Die Menues zuletzt, damit sie ueber dem Rest des Dialogs liegen.
        self.open_menu(ui, &pickers);
        let pressed = button_row(
            ui,
            f.footer,
            true,
            &[Button::new("Abbrechen"), Button::primary("Übernehmen")],
        );
        let (closed, confirmed) = (f.closed, f.confirmed);
        f.close(ui);
        if pressed == Some(1) || (confirmed && self.menu.is_none()) {
            let mut applied = self.draft.clone();
            let name = self.nickname.text().trim();
            if !name.is_empty() {
                name.clone_into(&mut applied.nickname);
            }
            SettingsAnswer::Apply(Box::new(applied))
        } else if pressed == Some(0) || (closed && self.menu.is_none()) {
            SettingsAnswer::Cancel(Box::new(self.original.clone()))
        } else {
            SettingsAnswer::Open
        }
    }

    fn audio_column(
        &mut self,
        ui: &mut Ui,
        r: Rect,
        level: Meter,
        pickers: &mut Vec<(Picker, Rect)>,
    ) {
        let mut col = Column::new(r, ROW_GAP);
        heading(ui, &mut col, "Ton");
        pickers.push((Picker::Input, labelled(ui, &mut col, "Aufnahmegerät")));
        pickers.push((Picker::Output, labelled(ui, &mut col, "Wiedergabegerät")));
        col.next(GROUP_GAP);
        label(ui, &mut col, "Senden");
        for mode in TRANSMIT_MODES {
            let at = col.next(CONTROL_H).origin();
            if Radio::new(mode.label()).show(ui, at, self.draft.transmit_mode == mode) {
                self.draft.transmit_mode = mode;
            }
        }
        // RNNoise (echo-124): entrauscht und oeffnet nach Sprache statt nur nach Pegel.
        Checkbox::new("Rauschunterdrückung").show(
            ui,
            col.next(CONTROL_H).origin(),
            &mut self.draft.noise_suppression,
        );
        col.next(GROUP_GAP);
        match self.draft.transmit_mode {
            Transmit::VoiceActivation => self.activation(ui, &mut col, level),
            Transmit::PushToTalk => pickers.push((Picker::Key, labelled(ui, &mut col, "Taste"))),
            Transmit::Continuous => {}
        }
        let gain = percent_slider(
            ui,
            &mut col,
            "Mikrofonverstärkung",
            "gain",
            f64::from(self.draft.input_gain),
            MAX_GAIN,
        );
        self.draft.input_gain = to_f32(gain);
        let volume = percent_slider(
            ui,
            &mut col,
            "Lautstärke",
            "volume",
            f64::from(self.draft.output_volume),
            1.0,
        );
        self.draft.output_volume = to_f32(volume);
    }

    /// Schwelle der Sprachaktivierung mit dem Pegel darueber auf derselben
    /// Skala, damit man sieht, wann die eigene Stimme durchkommt.
    fn activation(&mut self, ui: &mut Ui, col: &mut Column, level: Meter) {
        label(ui, col, "Schwelle der Sprachaktivierung");
        let mut db = f64::from(self.draft.voice_activation_db);
        let text = format!("{db:.0} dB");
        let slider = Slider {
            value_text: Some(&text),
            ..Slider::new("activation", ACTIVATION_MIN_DB, ACTIVATION_MAX_DB)
        };
        let meter_row = col.next(METER_H);
        let row = col.next(CONTROL_H);
        let track = slider.track(row);
        let t = ui.theme;
        let color = if level.transmitting {
            t.success
        } else {
            t.neutral_fg3
        };
        meter(
            ui,
            Rect::new(track.x0, meter_row.y0, track.x1, meter_row.y1),
            f64::from(level.level),
            color,
        );
        if slider.show(ui, row, &mut db) {
            self.draft.voice_activation_db = to_f32(db);
        }
        col.next(GROUP_GAP);
    }

    fn general_column(&mut self, ui: &mut Ui, r: Rect) {
        let mut col = Column::new(r, ROW_GAP);
        heading(ui, &mut col, "Allgemein");
        let row = labelled(ui, &mut col, "Name");
        TextField {
            key: Some("nickname"),
            ..TextField::new("Dein Name")
        }
        .show(ui, row, &mut self.nickname);
        col.next(GROUP_GAP);
        label(ui, &mut col, "Darstellung");
        let mut look = APPEARANCES
            .iter()
            .position(|a| *a == self.draft.appearance)
            .unwrap_or(0);
        let at = col.next(CONTROL_H).origin();
        if Segmented::new("appearance", &APPEARANCE_LABELS).show(ui, at, &mut look) {
            self.draft.appearance = APPEARANCES[look];
        }
        col.next(GROUP_GAP);
        Checkbox::new("Ton beim Betreten und Verlassen").show(
            ui,
            col.next(CONTROL_H).origin(),
            &mut self.draft.sounds.join_leave,
        );
        Checkbox::new("Ton bei neuen Chatnachrichten").show(
            ui,
            col.next(CONTROL_H).origin(),
            &mut self.draft.sounds.chat,
        );
        col.next(GROUP_GAP);
        let note = col.next(NOTE_H);
        let fg = ui.theme.neutral_fg3;
        let text =
            "Einstellungen, Favoriten und bekannte Server liegen in client.sqlite im Profil.";
        for (i, line) in wrap(ui, tok::CAPTION1, text, note.width())
            .iter()
            .enumerate()
        {
            let y = note.y0 + crate::units::f64_of(i) * tok::CAPTION1.line_height;
            let row = Rect::new(note.x0, y, note.x1, y + tok::CAPTION1.line_height);
            ui.text_in(row, row.x0, line, tok::CAPTION1, fg, Align::Left);
        }
    }

    /// Zeichnet die Knoepfe der Auswahlfelder und das offene Menue.
    fn open_menu(&mut self, ui: &mut Ui, pickers: &[(Picker, Rect)]) {
        let input_names = device_names(&self.inputs);
        let output_names = device_names(&self.outputs);
        let key_names: Vec<String> = CHOICES.iter().map(|k| k.name.to_owned()).collect();
        let input_sel = device_index(&self.inputs, self.draft.input_device_id.as_deref());
        let output_sel = device_index(&self.outputs, self.draft.output_device_id.as_deref());
        let key_sel = CHOICES
            .iter()
            .position(|k| k.virtual_key == self.draft.push_to_talk_key);
        // Eine Taste, die die Liste nicht kennt, steht als eigener Eintrag da.
        let mut key_names = key_names;
        let key_sel = key_sel.unwrap_or_else(|| {
            key_names.push(name_of(self.draft.push_to_talk_key));
            key_names.len() - 1
        });
        let names = |p: Picker| match p {
            Picker::Input => (&input_names, input_sel, "indev"),
            Picker::Output => (&output_names, output_sel, "outdev"),
            Picker::Key => (&key_names, key_sel, "pttkey"),
        };
        for (picker, r) in pickers {
            let (list, selected, key) = names(*picker);
            let options: Vec<&str> = list.iter().map(String::as_str).collect();
            let dd = Dropdown::new(key, &options, selected);
            let open = self.menu.as_ref().is_some_and(|(p, _, _)| p == picker);
            if dd.button(ui, *r, open) {
                self.menu = Some((*picker, *r, dd.menu_state(*r)));
            }
        }
        let Some((picker, r, mut st)) = self.menu.take() else {
            return;
        };
        let (list, selected, key) = names(picker);
        let options: Vec<&str> = list.iter().map(String::as_str).collect();
        let res = Dropdown::new(key, &options, selected).menu(ui, &mut st);
        if let Some(i) = res.chosen {
            self.pick(picker, i);
        }
        if !res.closed {
            self.menu = Some((picker, r, st));
        }
    }

    fn pick(&mut self, picker: Picker, index: usize) {
        match picker {
            Picker::Input => self.draft.input_device_id = device_at(&self.inputs, index),
            Picker::Output => self.draft.output_device_id = device_at(&self.outputs, index),
            Picker::Key => {
                if let Some(k) = CHOICES.get(index) {
                    self.draft.push_to_talk_key = k.virtual_key;
                }
            }
        }
    }
}

fn heading(ui: &mut Ui, col: &mut Column, text: &str) {
    let fg = ui.theme.neutral_fg1;
    let row = col.next(HEADING_H);
    ui.text_in(row, row.x0, text, tok::SUBTITLE2, fg, Align::Left);
}

fn label(ui: &mut Ui, col: &mut Column, text: &str) {
    let fg = ui.theme.neutral_fg2;
    let row = col.next(LABEL_H);
    ui.text_in(row, row.x0, text, tok::CAPTION1, fg, Align::Left);
}

/// Beschriftung und darunter die Zeile fuer das Bedienelement.
fn labelled(ui: &mut Ui, col: &mut Column, text: &str) -> Rect {
    label(ui, col, text);
    let row = col.next(CONTROL_H);
    col.next(ROW_GAP);
    row
}

/// Ein Regler von 0 bis `max` mit Prozentanzeige.
fn percent_slider(
    ui: &mut Ui,
    col: &mut Column,
    text: &str,
    key: &str,
    value: f64,
    max: f64,
) -> f64 {
    label(ui, col, text);
    let mut v = value;
    let shown = format!("{:.0} %", v * PERCENT);
    let slider = Slider {
        value_text: Some(&shown),
        ..Slider::new(key, 0.0, max)
    };
    slider.show(ui, col.next(CONTROL_H), &mut v);
    v
}

/// Reglerwerte liegen in kleinen Bereichen; f32 reicht fuer die Datei.
#[allow(clippy::cast_possible_truncation)]
fn to_f32(v: f64) -> f32 {
    v as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(id: &str, is_default: bool) -> AudioDevice {
        AudioDevice {
            id: id.into(),
            name: format!("Gerät {id}"),
            is_default,
        }
    }

    #[test]
    fn devices_map_to_choices_and_back() {
        let list = [device("a", false), device("b", true)];
        assert_eq!(
            device_names(&list),
            [DEFAULT_DEVICE, "Gerät a", "Gerät b ★"]
        );
        assert_eq!(device_index(&list, None), 0);
        assert_eq!(device_index(&list, Some("b")), 2);
        assert_eq!(device_index(&list, Some("weg")), 0, "abgesteckt");
        assert_eq!(device_at(&list, 0), None);
        assert_eq!(device_at(&list, 1).as_deref(), Some("a"));
        assert_eq!(device_at(&list, 9), None);
    }

    #[test]
    fn picks_change_the_draft() {
        let mut d = SettingsDialog::new(
            &Settings::default(),
            vec![device("mic", true)],
            vec![device("spk", true)],
        );
        d.pick(Picker::Input, 1);
        d.pick(Picker::Output, 1);
        d.pick(Picker::Key, 1);
        assert_eq!(d.draft.input_device_id.as_deref(), Some("mic"));
        assert_eq!(d.draft.output_device_id.as_deref(), Some("spk"));
        assert_eq!(d.draft.push_to_talk_key, CHOICES[1].virtual_key);
        d.pick(Picker::Key, 99);
        assert_eq!(d.draft.push_to_talk_key, CHOICES[1].virtual_key);
        d.pick(Picker::Input, 0);
        assert_eq!(d.draft.input_device_id, None);
    }
}
