//! Eine Tafel, wie dieser Client sie sieht (echo-183). Gehoert dem
//! UI-Thread.
//!
//! Eigene Aenderungen gelten sofort und gehen zugleich an den Server; der
//! schickt sie allen zurueck, in seiner Reihenfolge — wer zuletzt kommt,
//! gewinnt. Kommt das Echo einer eigenen Aenderung, waehrend schon neuere
//! unterwegs sind (Ziehen), bleibt die neuere stehen, sonst spraenge die
//! Form zurueck. Fremde Aenderungen gelten immer.
//!
//! Rueckgaengig und Wiederholen betreffen nur die eigenen Schritte; ein
//! Schritt ist eine ganze Geste (ein Strich, ein Verschieben), nicht jede
//! Mausbewegung darin.

use std::collections::{BTreeMap, HashMap};

use echo_protocol::ShapeDto;

use super::shape::BoardShape;

/// Eine Aenderung an einer Form, so wie sie ueber das Netz geht: die Form
/// als JSON, oder `None` fuer "geloescht".
pub type BoardChange = ShapeDto;

/// So viele Schritte lassen sich zuruecknehmen.
const MAX_UNDO: usize = 200;

/// Je Form der Stand vor oder nach einem Schritt; `None` heisst "gab es
/// nicht".
type States = BTreeMap<String, Option<BoardShape>>;

#[derive(Debug, Clone)]
struct Step {
    before: States,
    after: States,
}

#[derive(Debug, Clone, Default)]
pub struct BoardDocument {
    shapes: HashMap<String, BoardShape>,
    /// Eigene Aenderungen je Form, deren Echo noch aussteht.
    pending: HashMap<String, u32>,
    undo: Vec<Step>,
    redo: Vec<Step>,
    gesture: Option<States>,
}

impl BoardDocument {
    /// Unten zuerst.
    #[must_use]
    pub fn shapes(&self) -> Vec<&BoardShape> {
        let mut shapes: Vec<_> = self.shapes.values().collect();
        shapes.sort_by(|a, b| a.index.total_cmp(&b.index).then_with(|| a.id.cmp(&b.id)));
        shapes
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.shapes.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.shapes.is_empty()
    }

    #[must_use]
    pub fn find(&self, id: &str) -> Option<&BoardShape> {
        self.shapes.get(id)
    }

    /// Der Platz ueber allem, was schon liegt.
    #[must_use]
    pub fn next_index(&self) -> f64 {
        self.shapes
            .values()
            .map(|s| s.index)
            .max_by(f64::total_cmp)
            .map_or(1.0, |top| top + 1.0)
    }

    #[must_use]
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    #[must_use]
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Der Stand vom Server beim Oeffnen; vergisst alles Eigene.
    pub fn load(&mut self, shapes: impl IntoIterator<Item = BoardShape>) {
        *self = Self {
            shapes: shapes.into_iter().map(|s| (s.id.clone(), s)).collect(),
            ..Self::default()
        };
    }

    // --- Vom Server -------------------------------------------------------------

    /// Eine Aenderung in der Reihenfolge des Servers. `own` heisst: das Echo
    /// einer eigenen.
    pub fn apply_remote(&mut self, change: &BoardChange, own: bool) {
        if own && let Some(waiting) = self.pending.get_mut(&change.id) {
            if *waiting > 1 {
                *waiting -= 1;
                return;
            }
            self.pending.remove(&change.id);
        }
        match &change.json {
            None => {
                self.shapes.remove(&change.id);
            }
            Some(json) => {
                // Was nicht stimmt, bleibt weg; die Tafel laeuft weiter.
                if let Some(shape) = BoardShape::from_json(json, &change.id) {
                    self.shapes.insert(change.id.clone(), shape);
                }
            }
        }
    }

    // --- Eigene Aenderungen -----------------------------------------------------

    /// Beginnt eine Geste; alles bis [`Self::end_gesture`] wird ein Schritt.
    pub fn begin_gesture(&mut self) {
        self.gesture.get_or_insert_with(States::new);
    }

    /// Legt Formen ab oder ersetzt sie und loescht andere. Liefert, was an
    /// den Server gehen soll; was davon wirklich rausgeht, meldet
    /// [`Self::sent`]. Ausserhalb einer Geste ist das gleich ein ganzer
    /// Schritt.
    pub fn change(&mut self, put: Vec<BoardShape>, remove: &[String]) -> Vec<BoardChange> {
        let single = self.gesture.is_none();
        self.begin_gesture();
        let mut changes = Vec::with_capacity(put.len() + remove.len());
        for shape in put {
            self.remember(&shape.id);
            changes.push(BoardChange {
                id: shape.id.clone(),
                json: Some(shape.to_json()),
            });
            self.shapes.insert(shape.id.clone(), shape);
        }
        for id in remove {
            if !self.shapes.contains_key(id) {
                continue;
            }
            self.remember(id);
            self.shapes.remove(id);
            changes.push(BoardChange {
                id: id.clone(),
                json: None,
            });
        }
        if single {
            self.end_gesture();
        }
        changes
    }

    /// Schliesst die Geste als einen Schritt ab; eine Geste, die nichts
    /// geaendert hat, ist keiner.
    pub fn end_gesture(&mut self) {
        let Some(before) = self.gesture.take() else {
            return;
        };
        let after: States = before
            .keys()
            .map(|id| (id.clone(), self.find(id).cloned()))
            .collect();
        if before == after {
            return;
        }
        self.undo.push(Step { before, after });
        self.redo.clear();
        if self.undo.len() > MAX_UNDO {
            self.undo.remove(0);
        }
    }

    /// Nimmt den letzten eigenen Schritt zurueck; liefert, was an den Server
    /// geht.
    pub fn undo(&mut self) -> Vec<BoardChange> {
        self.end_gesture();
        let Some(step) = self.undo.pop() else {
            return Vec::new();
        };
        let changes = self.restore(&step.before);
        self.redo.push(step);
        changes
    }

    pub fn redo(&mut self) -> Vec<BoardChange> {
        self.end_gesture();
        let Some(step) = self.redo.pop() else {
            return Vec::new();
        };
        let changes = self.restore(&step.after);
        self.undo.push(step);
        changes
    }

    /// Diese Aenderungen sind jetzt unterwegs; ihre Echos kommen noch. Beim
    /// Ziehen geht nicht jede Zwischenstellung raus, nur was gesendet wurde,
    /// zaehlt.
    pub fn sent(&mut self, changes: &[BoardChange]) {
        for change in changes {
            *self.pending.entry(change.id.clone()).or_default() += 1;
        }
    }

    fn restore(&mut self, states: &States) -> Vec<BoardChange> {
        let mut changes = Vec::with_capacity(states.len());
        for (id, shape) in states {
            match shape {
                None => {
                    if self.shapes.remove(id).is_some() {
                        changes.push(BoardChange {
                            id: id.clone(),
                            json: None,
                        });
                    }
                }
                Some(shape) => {
                    changes.push(BoardChange {
                        id: id.clone(),
                        json: Some(shape.to_json()),
                    });
                    self.shapes.insert(id.clone(), shape.clone());
                }
            }
        }
        changes
    }

    /// Merkt sich den Stand einer Form vor ihrer ersten Aenderung in der Geste.
    fn remember(&mut self, id: &str) {
        let before = self.find(id).cloned();
        if let Some(gesture) = &mut self.gesture {
            gesture.entry(id.to_owned()).or_insert(before);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::ShapeKind;

    fn rect(id: &str, x: f32) -> BoardShape {
        BoardShape {
            x,
            w: 10.0,
            h: 10.0,
            ..BoardShape::new(id, ShapeKind::Rectangle)
        }
    }

    #[test]
    fn a_gesture_is_one_undo_step() {
        let mut doc = BoardDocument::default();
        doc.begin_gesture();
        for x in 0..10u8 {
            let _ = doc.change(vec![rect("r", f32::from(x))], &[]);
        }
        doc.end_gesture();

        let undo = doc.undo();
        assert_eq!(
            undo,
            [BoardChange {
                id: "r".into(),
                json: None
            }]
        );
        assert!(doc.find("r").is_none());
        assert!(!doc.can_undo());
        assert!(doc.can_redo());

        let redo = doc.redo();
        assert!((doc.find("r").unwrap().x - 9.0).abs() < f32::EPSILON);
        assert_eq!(redo.len(), 1);
        assert!(doc.undo().len() == 1 && doc.undo().is_empty());
        assert_eq!(doc.redo().len(), 1);
        assert!(doc.redo().is_empty());
    }

    #[test]
    fn an_old_echo_of_mine_does_not_pull_the_shape_back_but_others_win() {
        let mut doc = BoardDocument::default();
        let first = doc.change(vec![rect("r", 0.0)], &[]);
        doc.sent(&first);
        let second = doc.change(vec![rect("r", 50.0)], &[]);
        doc.sent(&second);

        doc.apply_remote(&first[0], true);
        assert!((doc.find("r").unwrap().x - 50.0).abs() < f32::EPSILON);

        let foreign = BoardChange {
            id: "r".into(),
            json: Some(rect("r", 99.0).to_json()),
        };
        doc.apply_remote(&foreign, false);
        assert!((doc.find("r").unwrap().x - 99.0).abs() < f32::EPSILON);

        // Das Echo der neueren eigenen Aenderung kam beim Server nach der
        // fremden: sie gilt.
        doc.apply_remote(&second[0], true);
        assert!((doc.find("r").unwrap().x - 50.0).abs() < f32::EPSILON);
    }

    #[test]
    fn removing_stacking_and_loading() {
        let mut doc = BoardDocument::default();
        assert!(doc.is_empty());
        assert!((doc.next_index() - 1.0).abs() < f64::EPSILON);
        let top = BoardShape {
            index: 5.0,
            ..rect("b", 0.0)
        };
        let _ = doc.change(vec![top, rect("a", 0.0), rect("c", 0.0)], &[]);
        let order: Vec<_> = doc.shapes().iter().map(|s| s.id.as_str()).collect();
        assert_eq!(order, ["a", "c", "b"]);
        assert!((doc.next_index() - 6.0).abs() < f64::EPSILON);

        // Was es nicht gibt, wird nicht geloescht und ist kein Schritt.
        let undo_before = doc.can_undo();
        assert!(doc.change(vec![], &["fehlt".to_owned()]).is_empty());
        assert_eq!(doc.can_undo(), undo_before);
        let removed = doc.change(vec![], &["a".to_owned()]);
        assert_eq!(removed[0].json, None);
        assert_eq!(doc.len(), 2);
        assert_eq!(doc.undo()[0].id, "a");
        assert_eq!(doc.len(), 3);

        // Kaputtes vom Server bleibt weg; Loeschen vom Server gilt.
        doc.apply_remote(
            &BoardChange {
                id: "x".into(),
                json: Some("{kaputt".into()),
            },
            false,
        );
        assert!(doc.find("x").is_none());
        doc.apply_remote(
            &BoardChange {
                id: "c".into(),
                json: None,
            },
            false,
        );
        assert!(doc.find("c").is_none());

        doc.load([rect("z", 1.0)]);
        assert_eq!(doc.len(), 1);
        assert!(!doc.can_undo());
    }

    #[test]
    fn the_undo_history_has_a_limit() {
        let mut doc = BoardDocument::default();
        for x in 0..=u16::try_from(MAX_UNDO).unwrap() {
            let _ = doc.change(vec![rect("r", f32::from(x))], &[]);
        }
        let mut steps = 0;
        while !doc.undo().is_empty() {
            steps += 1;
        }
        assert_eq!(steps, MAX_UNDO);
        // Der erste Schritt (das Anlegen) ist vergessen: die Form bleibt.
        assert!((doc.find("r").unwrap().x).abs() < f32::EPSILON);
    }

    #[test]
    fn a_gesture_that_ends_where_it_began_is_no_step() {
        let mut doc = BoardDocument::default();
        let _ = doc.change(vec![rect("r", 0.0)], &[]);
        let _ = doc.undo();
        assert!(doc.can_redo());
        doc.begin_gesture();
        let _ = doc.change(vec![rect("q", 1.0)], &[]);
        let _ = doc.change(vec![], &["q".to_owned()]);
        doc.end_gesture();
        assert!(!doc.can_undo());
        // Kein neuer Schritt, also bleibt auch das Wiederholen.
        assert!(doc.can_redo());
    }
}
