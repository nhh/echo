//! Die Bearbeitung eines einzeiligen Textes ohne Zeichnen: Caret, Auswahl,
//! Wortspruenge, Loeschen, Einfuegen, Undo/Redo. Caret und Anker sind
//! Byte-Indizes, immer auf Zeichengrenzen. Das Feld ([`super::text_field`])
//! uebersetzt Maus und Tasten hierher; Tests kommen ohne Fenster aus.

use crate::input::{Key, KeyEvent};

/// So viele Undo-Schritte bleiben, bevor die aeltere Haelfte verfaellt.
const UNDO_LIMIT: usize = 200;

/// Wie das Feld Eingaben behandelt.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EditRules {
    pub read_only: bool,
    /// Passwort: Kopieren, Ausschneiden und Undo sind gesperrt, weil sie
    /// den Klartext preisgaeben oder Punkte statt Zeichen liefern.
    pub password: bool,
    /// Hoechstzahl der Zeichen; 0 = unbegrenzt.
    pub max_chars: usize,
}

/// Was eine Taste bewirkt hat.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EditEffect {
    pub changed: bool,
    /// Enter: Absenden (Chat, Verbinden).
    pub submitted: bool,
    /// Text fuer die Zwischenablage (Strg+C, Strg+X).
    pub copied: Option<String>,
    /// Caret oder Auswahl hat sich bewegt (Blinken neu starten).
    pub moved: bool,
}

/// Art der letzten Bearbeitung: Tippen oder Loeschen in Folge ist ein
/// Undo-Schritt, nicht einer je Zeichen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum EditKind {
    #[default]
    None,
    Typing,
    Deleting,
}

type Snapshot = (String, usize, usize);

/// Zustand eines Eingabefelds; liegt beim Aufrufer, nicht im Widget.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextState {
    text: String,
    caret: usize,
    anchor: usize,
    /// Waagrechter Versatz des Inhalts (Pixel), damit der Caret sichtbar bleibt.
    pub scroll_x: f64,
    /// Zeitpunkt, ab dem der Caret blinkt (Skala von `Ui::now`).
    pub(crate) blink_start: f64,
    pub(crate) dragging: bool,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    last_edit: EditKind,
}

impl TextState {
    /// Mit Text, Caret am Ende.
    #[must_use]
    pub fn new(text: &str) -> Self {
        Self {
            text: text.to_owned(),
            caret: text.len(),
            anchor: text.len(),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Ersetzt den Text von aussen (Favorit uebernommen); Caret ans Ende,
    /// der Verlauf beginnt neu.
    pub fn set_text(&mut self, text: &str) {
        *self = Self {
            scroll_x: 0.0,
            ..Self::new(text)
        };
    }

    #[must_use]
    pub fn caret(&self) -> usize {
        self.caret
    }

    #[must_use]
    pub fn anchor(&self) -> usize {
        self.anchor
    }

    #[must_use]
    pub fn has_selection(&self) -> bool {
        self.caret != self.anchor
    }

    #[must_use]
    pub fn selection(&self) -> std::ops::Range<usize> {
        self.caret.min(self.anchor)..self.caret.max(self.anchor)
    }

    #[must_use]
    pub fn selected(&self) -> &str {
        &self.text[self.selection()]
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.text.len();
    }

    /// Setzt den Caret (Klick); mit `extend` bleibt der Anker (Umschalt).
    pub fn set_caret(&mut self, index: usize, extend: bool) {
        self.caret = floor_boundary(&self.text, index);
        if !extend {
            self.anchor = self.caret;
        }
    }

    /// Waehlt das Wort um `index` (Doppelklick).
    pub fn select_word(&mut self, index: usize) {
        let i = floor_boundary(&self.text, index);
        self.anchor = word_start(&self.text, i);
        self.caret = word_end(&self.text, i);
    }

    /// Fuegt getippten Text ein; Steuerzeichen fallen weg.
    pub fn insert(&mut self, typed: &str, rules: EditRules) -> bool {
        if rules.read_only {
            return false;
        }
        let clean: String = typed.chars().filter(|c| !c.is_control()).collect();
        self.replace_selection(&clean, EditKind::Typing, rules)
    }

    /// Fuegt aus der Zwischenablage ein: Zeilenumbrueche werden Leerzeichen.
    pub fn paste(&mut self, clip: &str, rules: EditRules) -> bool {
        if rules.read_only {
            return false;
        }
        let one_line: String = clip
            .replace("\r\n", " ")
            .chars()
            .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
            .filter(|c| !c.is_control())
            .collect();
        self.replace_selection(&one_line, EditKind::None, rules)
    }

    fn replace_selection(&mut self, with: &str, kind: EditKind, rules: EditRules) -> bool {
        let with = self.limit(with, rules.max_chars);
        if with.is_empty() && !self.has_selection() {
            return false;
        }
        self.snapshot(kind);
        let range = self.selection();
        self.text.replace_range(range.clone(), &with);
        self.caret = range.start + with.len();
        self.anchor = self.caret;
        true
    }

    /// Kuerzt Eingefuegtes so, dass `max_chars` nicht ueberschritten wird.
    fn limit(&self, with: &str, max_chars: usize) -> String {
        if max_chars == 0 {
            return with.to_owned();
        }
        let kept = self.text.chars().count() - self.selected().chars().count();
        with.chars().take(max_chars.saturating_sub(kept)).collect()
    }

    fn delete(&mut self, range: std::ops::Range<usize>) -> bool {
        if range.is_empty() {
            return false;
        }
        self.snapshot(if self.has_selection() {
            EditKind::None
        } else {
            EditKind::Deleting
        });
        self.text.replace_range(range.clone(), "");
        self.caret = range.start;
        self.anchor = self.caret;
        true
    }

    fn snapshot(&mut self, kind: EditKind) {
        if kind != EditKind::None && kind == self.last_edit {
            return;
        }
        self.undo.push((self.text.clone(), self.caret, self.anchor));
        if self.undo.len() > UNDO_LIMIT {
            self.undo.drain(..UNDO_LIMIT / 2);
        }
        self.redo.clear();
        self.last_edit = kind;
    }

    fn undo_redo(&mut self, undo: bool) -> bool {
        let (from, to) = if undo {
            (&mut self.undo, &mut self.redo)
        } else {
            (&mut self.redo, &mut self.undo)
        };
        let Some((text, caret, anchor)) = from.pop() else {
            return false;
        };
        to.push((std::mem::take(&mut self.text), self.caret, self.anchor));
        self.text = text;
        self.caret = floor_boundary(&self.text, caret);
        self.anchor = floor_boundary(&self.text, anchor);
        self.last_edit = EditKind::None;
        true
    }

    /// Bewegt den Caret; ohne `extend` faellt eine Auswahl zusammen.
    fn move_to(&mut self, to: usize, extend: bool) {
        self.caret = floor_boundary(&self.text, to);
        if !extend {
            self.anchor = self.caret;
        }
        self.last_edit = EditKind::None;
    }

    /// Wendet eine Taste an.
    pub fn apply_key(&mut self, k: KeyEvent, rules: EditRules) -> EditEffect {
        let mut fx = EditEffect::default();
        let ctrl = k.mods.ctrl();
        let shift = k.mods.shift();
        let editable = !rules.read_only;
        match k.key {
            Key::Left => {
                let to = if self.has_selection() && !shift {
                    self.selection().start
                } else if ctrl {
                    word_start(&self.text, prev_boundary(&self.text, self.caret))
                } else {
                    prev_boundary(&self.text, self.caret)
                };
                self.move_to(to, shift);
                fx.moved = true;
            }
            Key::Right => {
                let to = if self.has_selection() && !shift {
                    self.selection().end
                } else if ctrl {
                    word_end(&self.text, self.caret)
                } else {
                    next_boundary(&self.text, self.caret)
                };
                self.move_to(to, shift);
                fx.moved = true;
            }
            Key::Home | Key::Up | Key::PageUp => {
                self.move_to(0, shift);
                fx.moved = true;
            }
            Key::End | Key::Down | Key::PageDown => {
                self.move_to(self.text.len(), shift);
                fx.moved = true;
            }
            Key::Backspace if editable => {
                let range = if self.has_selection() {
                    self.selection()
                } else {
                    let prev = prev_boundary(&self.text, self.caret);
                    let from = if ctrl {
                        word_start(&self.text, prev)
                    } else {
                        prev
                    };
                    from..self.caret
                };
                fx.changed = self.delete(range);
            }
            Key::Delete if editable => {
                let range = if self.has_selection() {
                    self.selection()
                } else {
                    let to = if ctrl {
                        word_end(&self.text, self.caret)
                    } else {
                        next_boundary(&self.text, self.caret)
                    };
                    self.caret..to
                };
                fx.changed = self.delete(range);
            }
            Key::Enter => fx.submitted = true,
            Key::A if ctrl => {
                self.select_all();
                fx.moved = true;
            }
            Key::C if ctrl && !rules.password && self.has_selection() => {
                fx.copied = Some(self.selected().to_owned());
            }
            Key::X if ctrl && !rules.password && editable && self.has_selection() => {
                fx.copied = Some(self.selected().to_owned());
                fx.changed = self.delete(self.selection());
            }
            Key::Z if ctrl && editable && !rules.password => fx.changed = self.undo_redo(!shift),
            Key::Y if ctrl && editable && !rules.password => fx.changed = self.undo_redo(false),
            _ => {}
        }
        fx.moved |= fx.changed;
        fx
    }
}

fn floor_boundary(t: &str, i: usize) -> usize {
    let mut i = i.min(t.len());
    while !t.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn prev_boundary(t: &str, i: usize) -> usize {
    t[..i].char_indices().next_back().map_or(0, |(p, _)| p)
}

fn next_boundary(t: &str, i: usize) -> usize {
    t[i..].chars().next().map_or(t.len(), |c| i + c.len_utf8())
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Anfang des Wortes vor `i`: erst Trenner, dann das Wort ueberspringen.
#[must_use]
pub fn word_start(t: &str, i: usize) -> usize {
    let head = &t[..floor_boundary(t, i)];
    let trimmed = head.trim_end_matches(|c| !is_word(c));
    trimmed.trim_end_matches(is_word).len()
}

/// Ende des Wortes ab `i` plus folgende Trenner.
#[must_use]
pub fn word_end(t: &str, i: usize) -> usize {
    let start = floor_boundary(t, i);
    let tail = &t[start..];
    let after_word = tail.trim_start_matches(is_word);
    let after_gap = after_word.trim_start_matches(|c| !is_word(c));
    t.len() - after_gap.len()
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::input::Mods;

    const FREE: EditRules = EditRules {
        read_only: false,
        password: false,
        max_chars: 0,
    };

    fn key(st: &mut TextState, key: Key, mods: Mods) -> EditEffect {
        st.apply_key(KeyEvent::new(key, mods), FREE)
    }

    #[test]
    fn typing_moves_the_caret_over_umlauts() {
        let mut st = TextState::default();
        assert!(st.insert("Grü", FREE));
        assert!(st.insert("ße\u{7}", FREE));
        assert_eq!(st.text(), "Grüße");
        assert_eq!(st.caret(), "Grüße".len());
        key(&mut st, Key::Left, Mods::NONE);
        key(&mut st, Key::Left, Mods::NONE);
        assert_eq!(st.caret(), "Grü".len());
        key(&mut st, Key::Backspace, Mods::NONE);
        assert_eq!(st.text(), "Grße");
        key(&mut st, Key::Delete, Mods::NONE);
        assert_eq!(st.text(), "Gre");
        assert!(!st.insert("", FREE));
    }

    #[test]
    fn selection_with_shift_and_ctrl_words() {
        let mut st = TextState::new("Hallo schöne Welt");
        key(&mut st, Key::Left, Mods::CTRL);
        assert_eq!(st.caret(), "Hallo schöne ".len());
        key(&mut st, Key::Left, Mods::CTRL | Mods::SHIFT);
        assert_eq!(st.selected(), "schöne ");
        // Pfeil ohne Umschalt faellt an den Anfang der Auswahl.
        key(&mut st, Key::Left, Mods::NONE);
        assert_eq!(st.caret(), "Hallo ".len());
        assert!(!st.has_selection());
        key(&mut st, Key::Right, Mods::CTRL);
        assert_eq!(st.caret(), "Hallo schöne ".len());
        key(&mut st, Key::End, Mods::SHIFT);
        assert_eq!(st.selected(), "Welt");
        key(&mut st, Key::Right, Mods::NONE);
        assert_eq!(st.caret(), st.text().len());
        key(&mut st, Key::Home, Mods::NONE);
        assert_eq!(st.caret(), 0);
        key(&mut st, Key::Right, Mods::SHIFT);
        assert_eq!(st.selected(), "H");
        key(&mut st, Key::Right, Mods::NONE);
        assert_eq!(st.caret(), 1);
        key(&mut st, Key::A, Mods::CTRL);
        assert_eq!(st.selected(), "Hallo schöne Welt");
        st.select_word(8);
        assert_eq!(st.selected(), "schöne ");
        st.set_caret(2, false);
        st.set_caret(4, true);
        assert_eq!(st.selection(), 2..4);
        assert_eq!(st.anchor(), 2);
        st.set_caret(999, false);
        assert_eq!(st.caret(), st.text().len());
    }

    #[test]
    fn ctrl_backspace_and_delete_remove_words() {
        let mut st = TextState::new("eins zwei drei");
        key(&mut st, Key::Backspace, Mods::CTRL);
        assert_eq!(st.text(), "eins zwei ");
        key(&mut st, Key::Home, Mods::NONE);
        key(&mut st, Key::Delete, Mods::CTRL);
        assert_eq!(st.text(), "zwei ");
        key(&mut st, Key::End, Mods::SHIFT);
        key(&mut st, Key::Backspace, Mods::NONE);
        assert_eq!(st.text(), "");
        assert!(!key(&mut st, Key::Backspace, Mods::NONE).changed);
    }

    #[test]
    fn clipboard_and_undo() {
        let mut st = TextState::new("abc");
        key(&mut st, Key::A, Mods::CTRL);
        assert_eq!(
            key(&mut st, Key::C, Mods::CTRL).copied.as_deref(),
            Some("abc")
        );
        let fx = key(&mut st, Key::X, Mods::CTRL);
        assert_eq!(fx.copied.as_deref(), Some("abc"));
        assert_eq!(st.text(), "");
        assert!(st.paste("x\r\ny\nz", FREE));
        assert_eq!(st.text(), "x y z");
        assert!(key(&mut st, Key::Z, Mods::CTRL).changed);
        assert_eq!(st.text(), "");
        assert!(key(&mut st, Key::Z, Mods::CTRL).changed);
        assert_eq!(st.text(), "abc");
        assert!(key(&mut st, Key::Y, Mods::CTRL).changed);
        assert_eq!(st.text(), "");
        assert!(key(&mut st, Key::Z, Mods::CTRL | Mods::SHIFT).changed);
        assert_eq!(st.text(), "x y z");
        assert!(!key(&mut st, Key::Y, Mods::CTRL).changed);
        assert!(key(&mut st, Key::Enter, Mods::NONE).submitted);
    }

    #[test]
    fn typing_in_a_row_is_one_undo_step() {
        let mut st = TextState::default();
        for c in ["H", "a", "l", "l", "o"] {
            st.insert(c, FREE);
        }
        key(&mut st, Key::Z, Mods::CTRL);
        assert_eq!(st.text(), "");
        for i in 0..(UNDO_LIMIT + 10) {
            st.paste(&i.to_string(), FREE);
        }
        assert!(st.undo.len() <= UNDO_LIMIT);
    }

    #[test]
    fn password_blocks_copy_and_undo_read_only_blocks_edits() {
        let secret = EditRules {
            password: true,
            ..FREE
        };
        let mut st = TextState::new("geheim");
        st.select_all();
        assert_eq!(
            st.apply_key(KeyEvent::new(Key::C, Mods::CTRL), secret)
                .copied,
            None
        );
        assert_eq!(
            st.apply_key(KeyEvent::new(Key::X, Mods::CTRL), secret)
                .copied,
            None
        );
        assert!(
            !st.apply_key(KeyEvent::new(Key::Z, Mods::CTRL), secret)
                .changed
        );
        let ro = EditRules {
            read_only: true,
            ..FREE
        };
        assert!(!st.insert("x", ro));
        assert!(!st.paste("x", ro));
        assert!(
            !st.apply_key(KeyEvent::new(Key::Backspace, Mods::NONE), ro)
                .changed
        );
        assert_eq!(st.text(), "geheim");
        st.set_text("neu");
        assert_eq!((st.text(), st.caret()), ("neu", 3));
    }

    #[test]
    fn max_chars_cuts_input() {
        let rules = EditRules {
            max_chars: 4,
            ..FREE
        };
        let mut st = TextState::new("ab");
        assert!(st.insert("cdef", rules));
        assert_eq!(st.text(), "abcd");
        assert!(!st.insert("x", rules));
        st.select_all();
        assert!(st.paste("ÄÖÜßx", rules));
        assert_eq!(st.text(), "ÄÖÜß");
    }

    proptest! {
        #[test]
        fn caret_stays_on_char_boundaries(
            text in "[a-zäöü ]{0,20}",
            keys in proptest::collection::vec(0usize..8, 0..40),
        ) {
            let mut st = TextState::new(&text);
            let all = [Key::Left, Key::Right, Key::Home, Key::End, Key::Backspace, Key::Delete, Key::Z, Key::A];
            for k in keys {
                let mods = if k % 3 == 0 { Mods::CTRL } else if k % 3 == 1 { Mods::SHIFT } else { Mods::NONE };
                st.apply_key(KeyEvent::new(all[k], mods), FREE);
                prop_assert!(st.text().is_char_boundary(st.caret()));
                prop_assert!(st.text().is_char_boundary(st.anchor()));
                prop_assert!(st.caret() <= st.text().len());
            }
        }

        #[test]
        fn word_jumps_are_monotonic(text in "[a-zä ,.]{0,30}", i in 0usize..40) {
            let ws = word_start(&text, i);
            let we = word_end(&text, i);
            prop_assert!(ws <= i.min(text.len()));
            prop_assert!(we >= floor_boundary(&text, i));
            prop_assert!(text.is_char_boundary(ws) && text.is_char_boundary(we));
        }
    }
}
