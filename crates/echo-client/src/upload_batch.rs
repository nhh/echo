//! Die Bilder einer Chatnachricht oder eines Posts als eine Sendung
//! (echo-346). Die Liste der Uebertragungen raeumt fertige sofort weg; die
//! Sendung haelt ihre Uploads, damit die Ansicht "12 von 40" zeigen kann,
//! bis alle durch sind. Kein Zeichnen, keine IO.

use crate::files::{Transfer, TransferState};

/// Wohin die Bilder einer Sendung gehen; danach sucht sich jede Eingabe
/// ihre Anzeige aus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UploadTarget {
    /// Das offene Gespraech im Chat.
    Chat,
    /// Ein neuer Post der Timeline.
    Post,
    /// Ein Kommentar unter diesem Post.
    Comment(i64),
}

/// Die Uploads einer Sendung.
#[derive(Debug, Clone)]
pub struct UploadBatch {
    target: UploadTarget,
    transfers: Vec<Transfer>,
}

/// Wie weit eine Sendung ist, fuer die Anzeige.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BatchProgress {
    /// Angekommen.
    pub sent: usize,
    pub failed: usize,
    pub total: usize,
    /// 0 bis 1 ueber alle Bilder; das laufende zaehlt anteilig.
    pub fraction: f32,
}

impl BatchProgress {
    /// Die Nummer des Bildes, das gerade hochgeht, ab 1.
    #[must_use]
    pub fn current(&self) -> usize {
        (self.sent + self.failed + 1).min(self.total)
    }
}

impl UploadBatch {
    #[must_use]
    pub fn new(target: UploadTarget, transfers: Vec<Transfer>) -> Self {
        Self { target, transfers }
    }

    #[must_use]
    pub fn target(&self) -> UploadTarget {
        self.target
    }

    pub fn cancel(&self) {
        for transfer in &self.transfers {
            transfer.progress.cancel();
        }
    }

    /// Alle angekommen oder gescheitert.
    #[must_use]
    pub fn is_finished(&self) -> bool {
        self.transfers
            .iter()
            .all(|t| matches!(t.state(), TransferState::Done | TransferState::Failed(_)))
    }

    #[must_use]
    pub fn progress(&self) -> BatchProgress {
        let mut sent = 0;
        let mut failed = 0;
        let mut finished_share = 0.0_f32;
        for t in &self.transfers {
            match t.state() {
                TransferState::Done => {
                    sent += 1;
                    finished_share += 1.0;
                }
                TransferState::Failed(_) => {
                    failed += 1;
                    finished_share += 1.0;
                }
                #[allow(clippy::cast_precision_loss)] // Prozent sind klein.
                _ => finished_share += t.percent() as f32 / 100.0,
            }
        }
        let total = self.transfers.len();
        #[allow(clippy::cast_precision_loss)] // Hoechstens ein paar Dutzend Bilder.
        let fraction = if total == 0 {
            1.0
        } else {
            (finished_share / total as f32).clamp(0.0, 1.0)
        };
        BatchProgress {
            sent,
            failed,
            total,
            fraction,
        }
    }
}

/// Fasst die offenen Sendungen eines Ziels zusammen; `None`, wenn dort
/// nichts hochgeht.
#[must_use]
pub fn combined(batches: &[UploadBatch], target: UploadTarget) -> Option<BatchProgress> {
    sum(batches.iter().filter(|b| b.target == target))
}

/// Alle offenen Sendungen zusammen, fuer das Datei-Symbol (echo-348).
#[must_use]
pub fn combined_all(batches: &[UploadBatch]) -> Option<BatchProgress> {
    sum(batches.iter())
}

fn sum<'a>(batches: impl Iterator<Item = &'a UploadBatch>) -> Option<BatchProgress> {
    let mine: Vec<BatchProgress> = batches.map(UploadBatch::progress).collect();
    if mine.is_empty() {
        return None;
    }
    let total: usize = mine.iter().map(|p| p.total).sum();
    #[allow(clippy::cast_precision_loss)] // Hoechstens ein paar Dutzend Bilder.
    let fraction = if total == 0 {
        1.0
    } else {
        mine.iter()
            .map(|p| p.fraction * p.total as f32)
            .sum::<f32>()
            / total as f32
    };
    Some(BatchProgress {
        sent: mine.iter().map(|p| p.sent).sum(),
        failed: mine.iter().map(|p| p.failed).sum(),
        total,
        fraction,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::{Direction, Transfers};

    fn batch(target: UploadTarget, n: usize) -> (UploadBatch, Vec<Transfer>) {
        let mut list = Transfers::default();
        let transfers: Vec<Transfer> = (0..n)
            .map(|i| list.add(Direction::Up, &format!("{i}")))
            .collect();
        (UploadBatch::new(target, transfers.clone()), transfers)
    }

    #[test]
    fn progress_counts_finished_images_and_the_running_share() {
        let (sending, t) = batch(UploadTarget::Chat, 4);
        let start = sending.progress();
        assert_eq!(
            (start.sent, start.failed, start.total, start.current()),
            (0, 0, 4, 1)
        );
        assert!(start.fraction.abs() < f32::EPSILON);
        assert!(!sending.is_finished());

        t[0].set_state(TransferState::Done);
        t[1].set_state(TransferState::Failed("kaputt".into()));
        // Ein laufendes Bild ohne bekannte Groesse zaehlt noch nichts.
        t[2].set_state(TransferState::Running);
        let half = sending.progress();
        assert_eq!((half.sent, half.failed, half.current()), (1, 1, 3));
        assert!((half.fraction - 0.5).abs() < 1e-6, "{half:?}");

        t[2].set_state(TransferState::Done);
        t[3].set_state(TransferState::Done);
        assert!(sending.is_finished());
        assert_eq!(
            sending.progress().current(),
            4,
            "nie ueber die Zahl der Bilder"
        );
        assert!((sending.progress().fraction - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn combined_only_looks_at_its_target() {
        let (chat_a, a) = batch(UploadTarget::Chat, 2);
        let (chat_b, _) = batch(UploadTarget::Chat, 2);
        let (post, _) = batch(UploadTarget::Post, 3);
        a[0].set_state(TransferState::Done);
        let all = [chat_a, chat_b, post];

        let chat = combined(&all, UploadTarget::Chat).unwrap();
        assert_eq!((chat.sent, chat.total), (1, 4));
        assert!((chat.fraction - 0.25).abs() < 1e-6);
        assert_eq!(combined(&all, UploadTarget::Post).unwrap().total, 3);
        assert_eq!(combined(&all, UploadTarget::Comment(7)), None);
        assert_eq!(combined_all(&all).unwrap().total, 7);
        assert_eq!(combined_all(&[]), None);
        assert_eq!(all[2].target(), UploadTarget::Post);
    }
}
