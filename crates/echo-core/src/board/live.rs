//! Die offene Tafel zwischen Session und Oberflaeche (echo-183): nimmt die
//! Ereignisse der Session in das Dokument, sammelt eigene Aenderungen und
//! gibt sie in Portionen heraus, die in eine Nachricht passen, und merkt
//! sich die Zeiger der anderen samt Laserspur.
//!
//! Kennt keine Session: die Oberflaeche reicht Ereignisse herein und
//! schickt, was [`LiveBoard::flush`] liefert, mit `Session::edit_board`.
//! Zeit kommt als Argument, damit sich alles ohne Uhr pruefen laesst.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use super::document::{BoardChange, BoardDocument};
use super::geometry::Vec2;
use crate::events::EventKind;

/// So oft gehen gesammelte Aenderungen hoechstens an den Server.
pub const FLUSH_INTERVAL: Duration = Duration::from_millis(50);

/// So oft geht der eigene Zeiger hoechstens an die anderen.
pub const POINTER_INTERVAL: Duration = Duration::from_millis(50);

/// So lange bleibt ein Zeiger ohne Bewegung sichtbar.
pub const POINTER_TIMEOUT: Duration = Duration::from_secs(10);

/// So lange leuchtet ein Punkt der Laserspur nach.
pub const LASER_LIFE: Duration = Duration::from_secs(1);

/// Eine Nachricht an den Server bleibt weit unter `Wire::MAX_MESSAGE_BYTES`.
const BATCH_BYTES: usize = 256 * 1024;
const BATCH_CHANGES: usize = 400;

/// Der Zeiger eines anderen auf der Tafel.
#[derive(Debug, Clone, PartialEq)]
pub struct Pointer {
    pub at: Vec2,
    pub seen: Instant,
    /// Die Punkte der Laserspur mit ihrer Zeit, aelteste zuerst.
    pub trail: Vec<(Vec2, Instant)>,
}

#[derive(Debug, Clone)]
pub struct LiveBoard {
    board_id: String,
    name: String,
    loaded: bool,
    document: BoardDocument,
    participants: Vec<u16>,
    pointers: HashMap<u16, Pointer>,
    outbox: Vec<BoardChange>,
    flushed_at: Option<Instant>,
}

impl LiveBoard {
    /// Eine Tafel, die gerade geoeffnet wird; der Stand kommt mit den
    /// Ereignissen.
    #[must_use]
    pub fn new(board_id: &str) -> Self {
        Self {
            board_id: board_id.to_owned(),
            name: String::new(),
            loaded: false,
            document: BoardDocument::default(),
            participants: Vec::new(),
            pointers: HashMap::new(),
            outbox: Vec::new(),
            flushed_at: None,
        }
    }

    #[must_use]
    pub fn board_id(&self) -> &str {
        &self.board_id
    }

    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Ob `BoardOpened` schon da war.
    #[must_use]
    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    #[must_use]
    pub fn document(&self) -> &BoardDocument {
        &self.document
    }

    #[must_use]
    pub fn participants(&self) -> &[u16] {
        &self.participants
    }

    /// Erst wer mitmacht, darf zeichnen.
    #[must_use]
    pub fn is_participant(&self, client: u16) -> bool {
        self.participants.contains(&client)
    }

    /// Nimmt ein Ereignis der Session; `true`, wenn es diese Tafel betraf.
    pub fn apply(&mut self, event: &EventKind, now: Instant) -> bool {
        match event {
            EventKind::BoardOpened {
                board_id,
                name,
                participants,
            } if *board_id == self.board_id => {
                self.document.load([]);
                self.name.clone_from(name);
                self.participants.clone_from(participants);
                self.loaded = true;
            }
            EventKind::BoardEdited {
                board_id,
                own,
                changes,
                ..
            } if *board_id == self.board_id => {
                for change in changes {
                    self.document.apply_remote(change, *own);
                }
            }
            EventKind::BoardPresence {
                board_id,
                participants,
            } if *board_id == self.board_id => {
                self.participants.clone_from(participants);
            }
            EventKind::BoardPointer {
                board_id,
                by,
                x,
                y,
                laser,
            } if *board_id == self.board_id => self.moved(*by, Vec2::new(*x, *y), *laser, now),
            _ => return false,
        }
        true
    }

    /// Eigene Aenderungen am Dokument; sie warten auf [`Self::flush`].
    pub fn edit(&mut self, edit: impl FnOnce(&mut BoardDocument) -> Vec<BoardChange>) {
        let changes = edit(&mut self.document);
        self.queue(changes);
    }

    /// Was an den Server geht, in Portionen, die je in eine Nachricht passen;
    /// leer, solange seit dem letzten Mal weniger als [`FLUSH_INTERVAL`]
    /// vergangen ist, ausser mit `force`. Je Form geht nur ihr letzter Stand.
    pub fn flush(&mut self, now: Instant, force: bool) -> Vec<Vec<BoardChange>> {
        let due = force
            || self
                .flushed_at
                .is_none_or(|at| now.saturating_duration_since(at) >= FLUSH_INTERVAL);
        if self.outbox.is_empty() || !due {
            return Vec::new();
        }
        self.flushed_at = Some(now);
        let batches = batches(std::mem::take(&mut self.outbox));
        for batch in &batches {
            self.document.sent(batch);
        }
        batches
    }

    /// Die Zeiger der anderen, die noch zu sehen sind; vergessene und zu
    /// alte Laserpunkte fallen dabei weg.
    pub fn pointers(&mut self, own_id: u16, now: Instant) -> Vec<(u16, &Pointer)> {
        for pointer in self.pointers.values_mut() {
            pointer
                .trail
                .retain(|(_, at)| now.saturating_duration_since(*at) <= LASER_LIFE);
        }
        self.pointers
            .retain(|_, p| now.saturating_duration_since(p.seen) <= POINTER_TIMEOUT);
        let mut visible: Vec<_> = self
            .pointers
            .iter()
            .filter(|(id, _)| **id != own_id)
            .map(|(id, p)| (*id, p))
            .collect();
        visible.sort_by_key(|(id, _)| *id);
        visible
    }

    fn queue(&mut self, changes: Vec<BoardChange>) {
        for change in changes {
            match self.outbox.iter_mut().find(|c| c.id == change.id) {
                Some(queued) => *queued = change,
                None => self.outbox.push(change),
            }
        }
    }

    fn moved(&mut self, by: u16, at: Vec2, laser: bool, now: Instant) {
        let pointer = self.pointers.entry(by).or_insert_with(|| Pointer {
            at,
            seen: now,
            trail: Vec::new(),
        });
        pointer.at = at;
        pointer.seen = now;
        if laser {
            pointer.trail.push((at, now));
        }
    }
}

/// Teilt in Portionen von hoechstens [`BATCH_BYTES`] und [`BATCH_CHANGES`];
/// eine einzelne grosse Form geht allein.
fn batches(changes: Vec<BoardChange>) -> Vec<Vec<BoardChange>> {
    let mut batches = Vec::new();
    let mut batch: Vec<BoardChange> = Vec::new();
    let mut bytes = 0;
    for change in changes {
        let size = change.id.len() + change.json.as_ref().map_or(0, String::len);
        if !batch.is_empty() && (bytes + size > BATCH_BYTES || batch.len() >= BATCH_CHANGES) {
            batches.push(std::mem::take(&mut batch));
            bytes = 0;
        }
        batch.push(change);
        bytes += size;
    }
    if !batch.is_empty() {
        batches.push(batch);
    }
    batches
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::{BoardShape, ShapeKind};

    fn rect(id: &str, x: f32) -> BoardShape {
        BoardShape {
            x,
            ..BoardShape::new(id, ShapeKind::Rectangle)
        }
    }

    fn opened(board: &str) -> EventKind {
        EventKind::BoardOpened {
            board_id: board.into(),
            name: "Plan".into(),
            participants: vec![1],
        }
    }

    #[test]
    fn events_of_the_open_board_land_in_the_document() {
        let now = Instant::now();
        let mut board = LiveBoard::new("b");
        assert!(!board.is_loaded());
        assert!(!board.apply(&opened("andere"), now));
        assert!(board.apply(&opened("b"), now));
        assert!(board.is_loaded());
        assert_eq!(board.name(), "Plan");
        assert!(board.is_participant(1));

        let edited = EventKind::BoardEdited {
            board_id: "b".into(),
            by: 2,
            own: false,
            changes: vec![BoardChange {
                id: "r".into(),
                json: Some(rect("r", 5.0).to_json()),
            }],
        };
        assert!(board.apply(&edited, now));
        assert_eq!(board.document().len(), 1);

        let presence = EventKind::BoardPresence {
            board_id: "b".into(),
            participants: vec![1, 2],
        };
        assert!(board.apply(&presence, now));
        assert_eq!(board.participants(), [1, 2]);
        assert!(!board.apply(
            &EventKind::Info(crate::Notice::HostKeyRemembered {
                fingerprint: "x".into()
            }),
            now
        ));
        assert_eq!(board.board_id(), "b");
    }

    #[test]
    fn own_changes_wait_and_go_out_once_per_shape() {
        let start = Instant::now();
        let mut board = LiveBoard::new("b");
        board.edit(|doc| doc.change(vec![rect("r", 1.0)], &[]));
        board.edit(|doc| doc.change(vec![rect("r", 2.0), rect("q", 0.0)], &[]));
        let sent = board.flush(start, false);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].len(), 2);
        assert!(sent[0][0].json.as_ref().unwrap().contains("\"x\":2"));

        board.edit(|doc| doc.change(vec![rect("r", 3.0)], &[]));
        assert!(
            board
                .flush(start + Duration::from_millis(10), false)
                .is_empty()
        );
        assert_eq!(board.flush(start + FLUSH_INTERVAL, false).len(), 1);
        assert!(board.flush(start + FLUSH_INTERVAL * 3, true).is_empty());

        // Das alte Echo zieht die Form nicht zurueck.
        let echo = EventKind::BoardEdited {
            board_id: "b".into(),
            by: 1,
            own: true,
            changes: sent[0].clone(),
        };
        board.apply(&echo, start);
        assert!((board.document().find("r").unwrap().x - 3.0).abs() < f32::EPSILON);
    }

    #[test]
    fn big_changes_are_split_into_messages() {
        let many: Vec<_> = (0..=BATCH_CHANGES)
            .map(|i| BoardChange {
                id: format!("s{i}"),
                json: None,
            })
            .collect();
        assert_eq!(
            batches(many).iter().map(Vec::len).collect::<Vec<_>>(),
            [400, 1]
        );
        let big = |id: &str| BoardChange {
            id: id.into(),
            json: Some("x".repeat(BATCH_BYTES)),
        };
        assert_eq!(batches(vec![big("a"), big("b")]).len(), 2);
    }

    #[test]
    fn pointers_fade_and_lasers_leave_a_short_trail() {
        let start = Instant::now();
        let mut board = LiveBoard::new("b");
        let pointer = |by, laser| EventKind::BoardPointer {
            board_id: "b".into(),
            by,
            x: 1.0,
            y: 2.0,
            laser,
        };
        board.apply(&pointer(2, true), start);
        board.apply(&pointer(2, true), start + Duration::from_millis(500));
        board.apply(&pointer(1, false), start);

        let seen = board.pointers(1, start + Duration::from_millis(1200));
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].0, 2);
        assert_eq!(seen[0].1.trail.len(), 1);
        assert_eq!(seen[0].1.at, Vec2::new(1.0, 2.0));

        assert!(board.pointers(1, start + POINTER_TIMEOUT * 2).is_empty());
    }
}
