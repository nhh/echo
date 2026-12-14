//! Sprache vom Aufnahme-Thread ins Netz (echo-257). Der Aufnahme-Thread
//! ist Echtzeit: er kopiert die Opus-Bytes in einen Platz fester Groesse
//! eines lockfreien Ringpuffers und weckt den Sendetask ueber einen
//! `AtomicWaker` — kein Lock, keine Allokation, kein Syscall ins Netz. Den
//! Rahmen baut und schickt der Task der Verbindung.

use std::future::poll_fn;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::Poll;
use std::time::Instant;

use atomic_waker::AtomicWaker;
use echo_protocol::{FrameKind, VoiceFrame, Wire};
use parking_lot::Mutex;

/// Groesser kann die Nutzlast eines Sprachrahmens nicht sein.
const MAX_OPUS: usize = Wire::MAX_VOICE_FRAME_BYTES - VoiceFrame::HEADER_SIZE;
/// 16 Rahmen sind 320 ms; haengt das Netz laenger, faellt Neues weg, statt
/// spaeter alt anzukommen.
const SLOTS: usize = 16;

/// Ein Rahmen im Ring, ohne Heap.
struct Packet {
    at: Instant,
    len: usize,
    opus: [u8; MAX_OPUS],
}

/// Was Sender und Sendetask teilen: der Ring zum Abholen und der Wecker.
#[derive(Default)]
pub(super) struct VoiceOutbox {
    /// Der Ring des juengsten [`VoiceSender`]; der Task holt ihn sich.
    fresh: Mutex<Option<rtrb::Consumer<Packet>>>,
    has_fresh: AtomicBool,
    waker: AtomicWaker,
}

/// Die Aufnahme-Seite: gehoert dem Aufnahme-Thread, `send` blockiert nie.
pub struct VoiceSender {
    ring: rtrb::Producer<Packet>,
    outbox: Arc<VoiceOutbox>,
}

impl std::fmt::Debug for VoiceSender {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VoiceSender").finish_non_exhaustive()
    }
}

impl VoiceSender {
    /// Ein kodierter Opus-Frame (20 ms); leer = Ende des Sprechens. Ist der
    /// Ring voll oder der Frame zu gross, faellt er weg.
    pub fn send(&mut self, opus: &[u8]) {
        if opus.len() > MAX_OPUS {
            return;
        }
        let mut packet = Packet {
            at: Instant::now(),
            len: opus.len(),
            opus: [0; MAX_OPUS],
        };
        packet.opus[..opus.len()].copy_from_slice(opus);
        // Voll: der Rahmen faellt weg, das Netz hinkt ohnehin hinterher.
        let _ = self.ring.push(packet);
        self.outbox.waker.wake();
    }
}

impl VoiceOutbox {
    /// Ein neuer Ring fuer eine neue Aufnahme; ein alter verfaellt.
    pub(super) fn sender(self: &Arc<Self>) -> VoiceSender {
        let (ring, consumer) = rtrb::RingBuffer::new(SLOTS);
        *self.fresh.lock() = Some(consumer);
        self.has_fresh.store(true, Ordering::Release);
        self.waker.wake();
        VoiceSender {
            ring,
            outbox: Arc::clone(self),
        }
    }

    /// Der Sendetask einer Verbindung: holt Rahmen ab und gibt sie an
    /// `send` (Kopf mit Nummer und Zeit seit `started`). Endet nie; die
    /// Verbindung bricht ihn ab. Der Ring ueberlebt das fuer die naechste.
    pub(super) async fn run(
        &self,
        started: Instant,
        mut sequence: impl FnMut() -> u16,
        mut send: impl FnMut(Vec<u8>),
    ) -> crate::DisconnectReason {
        let mut ring = Held {
            outbox: self,
            ring: None,
        };
        loop {
            // Nur `&mut` ueber das Await: der Ring ist `Send`, nicht `Sync`.
            let current = &mut ring.ring;
            poll_fn(move |cx| {
                self.waker.register(cx.waker());
                let ready = self.has_fresh.load(Ordering::Acquire)
                    || current.as_ref().is_some_and(|r| !r.is_empty());
                if ready {
                    Poll::Ready(())
                } else {
                    Poll::Pending
                }
            })
            .await;
            if self.has_fresh.swap(false, Ordering::AcqRel)
                && let Some(fresh) = self.fresh.lock().take()
            {
                ring.ring = Some(fresh);
            }
            let Some(consumer) = ring.ring.as_mut() else {
                continue;
            };
            while let Ok(packet) = consumer.pop() {
                let elapsed = packet.at.saturating_duration_since(started).as_millis();
                let frame = VoiceFrame {
                    kind: FrameKind::Voice,
                    sender: 0,
                    sequence: sequence(),
                    timestamp_ms: u32::try_from(elapsed).unwrap_or(u32::MAX),
                    opus: &packet.opus[..packet.len],
                };
                send(frame.to_bytes());
            }
        }
    }
}

/// Gibt den Ring zurueck, wenn der Task endet, damit die naechste
/// Verbindung ihn weiter liest; ein inzwischen neuerer gewinnt.
struct Held<'a> {
    outbox: &'a VoiceOutbox,
    ring: Option<rtrb::Consumer<Packet>>,
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        let mut fresh = self.outbox.fresh.lock();
        if fresh.is_none()
            && let Some(ring) = self.ring.take()
        {
            *fresh = Some(ring);
            self.outbox.has_fresh.store(true, Ordering::Release);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn frames_leave_in_order_and_the_ring_survives_the_task() {
        let outbox = Arc::new(VoiceOutbox::default());
        let mut sender = outbox.sender();
        sender.send(&[1, 2, 3]);
        sender.send(&[]);
        sender.send(&[0; MAX_OPUS + 1]);
        let (sent, mut got) = tokio::sync::mpsc::unbounded_channel();
        let mut next = 0u16;
        let task = {
            let outbox = Arc::clone(&outbox);
            tokio::spawn(async move {
                outbox
                    .run(
                        Instant::now(),
                        move || {
                            next += 1;
                            next
                        },
                        move |bytes| {
                            let _ = sent.send(bytes);
                        },
                    )
                    .await
            })
        };
        let first = got.recv().await.unwrap();
        let frame = VoiceFrame::parse(&first).unwrap();
        assert_eq!((frame.sequence, frame.opus), (1, &[1u8, 2, 3][..]));
        let end = got.recv().await.unwrap();
        assert!(VoiceFrame::parse(&end).unwrap().is_end());
        task.abort();
        let _ = task.await;
        // Ohne Task fuellt sich der Ring und laeuft ueber, ohne zu blockieren.
        for _ in 0..SLOTS + 4 {
            sender.send(&[9]);
        }
        assert!(
            outbox.has_fresh.load(Ordering::Acquire),
            "Ring zurueckgegeben"
        );
    }
}
