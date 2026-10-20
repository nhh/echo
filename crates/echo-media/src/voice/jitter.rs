//! Ordnet die Sprachpakete eines Sprechers nach Sequenznummer und gibt sie
//! im 20-ms-Takt der Wiedergabe heraus (echo-141).

use super::codec::MAX_PACKET_BYTES;
use super::inbox::Packet;

/// So viele Frames fasst der Puffer (1,28 s), genug fuer den Vorlauf der
/// Musik und einen Schub dahinter; was weiter vorn liegt, ist ein neuer
/// Anfang.
const CAPACITY: usize = 64;

/// `CAPACITY` als Abstand zweier Sequenznummern.
#[allow(clippy::cast_possible_wrap, clippy::cast_possible_truncation)]
const CAPACITY_DISTANCE: i32 = CAPACITY as i32;

/// So lange wird leer gelaufen geschaetzt (100 ms), dann ist Stille, und der
/// naechste Einsatz puffert neu vor.
const MAX_WAIT: u32 = 5;

/// Nach der Endmarke wird nur kurz auf Nachzuegler gewartet (40 ms).
const END_WAIT: u32 = 2;

/// So lange ohne Leerlauf, dann schrumpft das Ziel um einen Frame (10 s).
const CALM_FRAMES_TO_SHRINK: u32 = 500;

/// So lange mehr Vorlauf als noetig, dann wird ein Frame ausgelassen (1 s).
const EXCESS_FRAMES_TO_DROP: u32 = 50;

/// Ohne jedes Paket so lange, dann ist die Quelle weg (1 s), etwa wenn die
/// Endmarke verloren ging.
const IDLE_TICKS_TO_FINISH: u32 = 50;

/// Was ein Sprecher als naechstes abspielt (siehe `JitterBuffer::tick`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step<'a> {
    /// Noch nichts abzuspielen (Vorpuffer fuellt sich): Stille.
    Wait,
    /// Das Paket abspielen.
    Play(&'a [u8]),
    /// Der Frame fehlt, das naechste Paket ist da: den fehlenden aus dessen
    /// FEC-Anteil wiederherstellen. Das Paket bleibt im Puffer.
    Recover(&'a [u8]),
    /// Der Frame fehlt: der Codec schaetzt ihn (PLC).
    Conceal,
    /// Der Sprecher ist fertig; die Quelle kann weg.
    Finished,
}

#[derive(Debug, Clone)]
struct Slot {
    used: bool,
    sequence: u16,
    packet: Packet,
}

/// Ordnet nach Sequenznummer und entscheidet je 20-ms-Takt, was gespielt
/// wird. Vorher spielte der Mixer in Ankunftsreihenfolge mit festen 40 ms
/// Vorlauf; ueberholte Frames klangen nach Zirpen, verspaetete wurden
/// geschaetzt und danach trotzdem gespielt.
///
/// - Reihenfolge: nach Sequenz; Doppelte und zu Spaete fallen weg.
/// - Luecke: ist das Paket danach da, wird aus dessen FEC wiederhergestellt,
///   sonst geschaetzt.
/// - Leer gelaufen: warten statt weiterzaehlen (geschaetzt, bis das Paket
///   kommt). Das verlaengert den Vorlauf um genau die Verspaetung, und das
///   Ziel waechst mit.
/// - Ruhige Leitung: das Ziel schrumpft langsam; zu viel Vorlauf wird mit
///   einem ausgelassenen Frame abgebaut.
/// - Ende: erst nach dem letzten Frame vor der Endmarke, auch wenn die Marke
///   sie ueberholt hat.
///
/// Musik nutzt denselben Puffer mit festem, tiefem Vorlauf (echo-146):
/// `min_target` = `max_target`.
///
/// Gehoert allein dem Render-Thread. Die Pakete liegen in festen Plaetzen,
/// die beim Anlegen allokiert werden; `insert` und `tick` allokieren nicht.
#[derive(Debug)]
pub struct JitterBuffer {
    slots: Box<[Slot]>,
    min_target: usize,
    max_target: usize,
    target: usize,
    count: usize,
    highest: u16,
    next: u16,
    started: bool,
    ended: bool,
    end_sequence: u16,
    waited: u32,
    prebuffer_ticks: usize,
    idle_ticks: u32,
    calm: u32,
    excess: u32,
    discarded: u64,
}

impl Default for JitterBuffer {
    fn default() -> Self {
        Self::new(Self::MIN_TARGET, Self::MAX_TARGET)
    }
}

impl JitterBuffer {
    /// Start und Untergrenze des Vorlaufs: 40 ms.
    pub const MIN_TARGET: usize = 2;

    /// Obergrenze des Vorlaufs: 120 ms. Die gemessenen Ausreisser (echo-82)
    /// lagen darueber; die warten wir nicht ab, die schaetzt Opus.
    pub const MAX_TARGET: usize = 6;

    /// Der Vorlauf bewegt sich zwischen `min_target` und `max_target`
    /// Frames.
    #[must_use]
    pub fn new(min_target: usize, max_target: usize) -> Self {
        let empty = Slot {
            used: false,
            sequence: 0,
            packet: Packet::EMPTY,
        };
        Self {
            slots: vec![empty; CAPACITY].into_boxed_slice(),
            min_target,
            max_target: max_target.max(min_target),
            target: min_target,
            count: 0,
            highest: 0,
            next: 0,
            started: false,
            ended: false,
            end_sequence: 0,
            waited: 0,
            prebuffer_ticks: 0,
            idle_ticks: 0,
            calm: 0,
            excess: 0,
            discarded: 0,
        }
    }

    /// Angestrebter Vorlauf in Frames.
    #[must_use]
    pub fn target(&self) -> usize {
        self.target
    }

    /// Wie viele Frames gerade vorliegen oder erwartet werden.
    #[must_use]
    pub fn depth(&self) -> usize {
        if !self.started {
            self.count
        } else if self.count == 0 {
            0
        } else {
            usize::try_from(diff(self.highest, self.next) + 1).unwrap_or(0)
        }
    }

    /// Wie viele Pakete der Puffer bisher verworfen hat: doppelt, zu spaet,
    /// ueberschrieben, ausgelassen, zu gross oder beim Leeren.
    #[must_use]
    pub fn discarded(&self) -> u64 {
        self.discarded
    }

    /// Nimmt ein Paket; der Puffer kopiert es in einen festen Platz.
    /// Laenger als jedes Opus-Paket faellt es weg.
    pub fn insert(&mut self, sequence: u16, packet: &[u8]) {
        if packet.len() > MAX_PACKET_BYTES {
            self.discarded += 1;
            return;
        }

        self.idle_ticks = 0;
        if self.ended && diff(sequence, self.end_sequence) >= 0 {
            // Nach der Endmarke: der naechste Einsatz, bevor diese Quelle
            // fertig war. Weiter wie bisher, die Marke selbst ist eine Luecke.
            self.ended = false;
        }

        if self.started && diff(sequence, self.next) < 0 {
            // Zu spaet: sein Platz wurde schon geschaetzt.
            self.discarded += 1;
            self.grow();
            return;
        }

        if self.count > 0 || self.started {
            let reference = if self.started {
                self.next
            } else {
                self.highest
            };
            let ahead = diff(sequence, reference);
            if ahead >= CAPACITY_DISTANCE || (!self.started && ahead <= -CAPACITY_DISTANCE) {
                // Weit weg von allem, was da ist: ein neuer Anfang (etwa nach
                // einer langen Unterbrechung).
                self.clear();
                self.started = false;
            }
        }

        let slot = &mut self.slots[slot_of(sequence)];
        if slot.used {
            self.discarded += 1;
            if slot.sequence == sequence {
                return;
            }
            self.count -= 1;
        }

        // Passt immer: die Laenge ist oben geprueft.
        slot.packet.set(packet);
        slot.used = true;
        slot.sequence = sequence;
        if self.count == 0 || diff(sequence, self.highest) > 0 {
            self.highest = sequence;
        }
        self.count += 1;
    }

    /// Die Endmarke: `sequence` ist ihre eigene Nummer, alles davor gehoert
    /// noch zum Einsatz.
    pub fn end(&mut self, sequence: u16) {
        self.ended = true;
        self.end_sequence = sequence;
    }

    /// Was im naechsten 20-ms-Takt gespielt wird.
    pub fn tick(&mut self) -> Step<'_> {
        if !self.started && !self.try_start() {
            let idle = self.idle_ticks;
            self.idle_ticks += 1;
            return if idle >= IDLE_TICKS_TO_FINISH || (self.ended && self.count == 0) {
                self.finish()
            } else {
                Step::Wait
            };
        }

        if self.ended && diff(self.next, self.end_sequence) >= 0 {
            return self.finish();
        }

        if let Some(index) = self.take(self.next) {
            self.next = self.next.wrapping_add(1);
            self.waited = 0;
            self.settle();
            // `take` gibt den Platz nur frei; die Bytes bleiben bis zum
            // naechsten `insert` liegen, und den verhindert die Leihe.
            return Step::Play(self.slots[index].packet.as_slice());
        }

        if self.count > 0 {
            // Eine Luecke, dahinter geht es weiter: verloren oder ueberholt.
            self.next = self.next.wrapping_add(1);
            self.waited = 0;
            return match self.peek(self.next) {
                Some(index) => Step::Recover(self.slots[index].packet.as_slice()),
                None => Step::Conceal,
            };
        }

        self.ran_dry()
    }

    /// Wirft alle Pakete weg.
    pub fn clear(&mut self) {
        for slot in &mut self.slots {
            if slot.used {
                slot.used = false;
                self.discarded += 1;
            }
        }
        self.count = 0;
    }

    fn try_start(&mut self) -> bool {
        if self.count == 0 {
            return false;
        }

        self.prebuffer_ticks += 1;
        // Kommt der Vorpuffer nicht voll (ein einzelnes Wort, verlorene
        // Endmarke), beginnt das Abspielen nach hoechstem Vorlauf trotzdem.
        if self.count < self.target && !self.ended && self.prebuffer_ticks <= self.max_target {
            return false;
        }

        self.next = self.lowest();
        self.started = true;
        self.waited = 0;
        self.prebuffer_ticks = 0;
        self.idle_ticks = 0;
        true
    }

    /// Nichts mehr da: der naechste Frame ist unterwegs oder verloren.
    /// Warten und schaetzen, ohne weiterzuzaehlen; kommt er, wird er
    /// gespielt.
    fn ran_dry(&mut self) -> Step<'static> {
        self.waited += 1;
        if self.ended {
            return if self.waited > END_WAIT {
                self.finish()
            } else {
                Step::Conceal
            };
        }

        if self.waited == 1 {
            self.grow();
        }

        if self.waited > MAX_WAIT {
            self.started = false;
            self.waited = 0;
            return Step::Wait;
        }

        Step::Conceal
    }

    /// Nach jedem gespielten Frame: bei ruhiger Leitung Vorlauf abbauen.
    fn settle(&mut self) {
        self.calm += 1;
        if self.calm >= CALM_FRAMES_TO_SHRINK && self.target > self.min_target {
            self.target -= 1;
            self.calm = 0;
        }

        self.excess = if self.depth() > self.target + 1 {
            self.excess + 1
        } else {
            0
        };
        if self.excess >= EXCESS_FRAMES_TO_DROP {
            self.excess = 0;
            if self.take(self.next).is_some() {
                self.discarded += 1;
                self.next = self.next.wrapping_add(1);
            }
        }
    }

    fn grow(&mut self) {
        self.target = (self.target + 1).min(self.max_target);
        self.calm = 0;
    }

    fn finish(&mut self) -> Step<'static> {
        self.clear();
        self.started = false;
        self.ended = false;
        Step::Finished
    }

    /// Gibt den Platz von `sequence` frei und liefert seinen Index.
    fn take(&mut self, sequence: u16) -> Option<usize> {
        let index = self.peek(sequence)?;
        self.slots[index].used = false;
        self.count -= 1;
        Some(index)
    }

    fn peek(&self, sequence: u16) -> Option<usize> {
        let index = slot_of(sequence);
        let slot = &self.slots[index];
        (slot.used && slot.sequence == sequence).then_some(index)
    }

    fn lowest(&self) -> u16 {
        self.slots
            .iter()
            .filter(|slot| slot.used)
            .map(|slot| slot.sequence)
            .fold(self.highest, |lowest, sequence| {
                if diff(sequence, lowest) < 0 {
                    sequence
                } else {
                    lowest
                }
            })
    }
}

fn slot_of(sequence: u16) -> usize {
    usize::from(sequence) % CAPACITY
}

/// Abstand zweier Sequenznummern ueber den Ueberlauf hinweg.
#[allow(clippy::cast_possible_wrap)] // genau das ist gewollt
pub(crate) fn diff(a: u16, b: u16) -> i32 {
    i32::from(a.wrapping_sub(b) as i16)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    /// Jedes Paket traegt seine Sequenz als Inhalt, damit sichtbar ist, was
    /// gespielt wird.
    fn insert(buffer: &mut JitterBuffer, sequences: &[u16]) {
        for &sequence in sequences {
            buffer.insert(sequence, &sequence.to_le_bytes());
        }
    }

    fn sequence_of(packet: &[u8]) -> u16 {
        u16::from_le_bytes([packet[0], packet[1]])
    }

    fn tick(buffer: &mut JitterBuffer) -> String {
        match buffer.tick() {
            Step::Play(p) => format!("P{}", sequence_of(p)),
            Step::Recover(p) => format!("R{}", sequence_of(p)),
            Step::Conceal => "C".into(),
            Step::Wait => "W".into(),
            Step::Finished => "F".into(),
        }
    }

    fn ticks(buffer: &mut JitterBuffer, count: usize) -> Vec<String> {
        (0..count).map(|_| tick(buffer)).collect()
    }

    #[test]
    fn waits_for_the_prebuffer_before_playing() {
        let mut b = JitterBuffer::default();
        insert(&mut b, &[0]);
        assert_eq!(tick(&mut b), "W");

        insert(&mut b, &[1]);
        assert_eq!(ticks(&mut b, 2), ["P0", "P1"]);
    }

    #[test]
    fn plays_in_sequence_order_whatever_the_arrival() {
        let mut b = JitterBuffer::default();
        insert(&mut b, &[2, 0, 3, 1]);
        assert_eq!(ticks(&mut b, 4), ["P0", "P1", "P2", "P3"]);
    }

    #[test]
    fn drops_duplicates() {
        let mut b = JitterBuffer::default();
        insert(&mut b, &[0, 0, 1]);
        assert_eq!(b.discarded(), 1);
        assert_eq!(ticks(&mut b, 2), ["P0", "P1"]);
    }

    #[test]
    fn recovers_a_gap_from_the_following_packet() {
        let mut b = JitterBuffer::default();
        insert(&mut b, &[0, 1, 3, 4]);
        assert_eq!(ticks(&mut b, 5), ["P0", "P1", "R3", "P3", "P4"]);
    }

    #[test]
    fn conceals_a_gap_without_the_following_packet() {
        let mut b = JitterBuffer::default();
        insert(&mut b, &[0, 1, 4]);
        assert_eq!(ticks(&mut b, 5), ["P0", "P1", "C", "R4", "P4"]);
    }

    #[test]
    fn waits_for_a_delayed_packet_instead_of_skipping_it() {
        let mut b = JitterBuffer::default();
        insert(&mut b, &[0, 1]);
        assert_eq!(ticks(&mut b, 3), ["P0", "P1", "C"]);
        assert_eq!(b.target(), JitterBuffer::MIN_TARGET + 1);

        insert(&mut b, &[2]);
        assert_eq!(tick(&mut b), "P2");
    }

    #[test]
    fn drops_a_packet_that_comes_after_its_gap_was_filled() {
        let mut b = JitterBuffer::default();
        insert(&mut b, &[0, 1, 3]);
        assert_eq!(ticks(&mut b, 3), ["P0", "P1", "R3"]);

        insert(&mut b, &[2]);

        assert_eq!(b.discarded(), 1);
        assert_eq!(b.target(), JitterBuffer::MIN_TARGET + 1);
        assert_eq!(tick(&mut b), "P3");
    }

    #[test]
    fn target_grows_no_further_than_the_maximum() {
        let mut b = JitterBuffer::default();
        insert(&mut b, &[0, 1, 3]);
        ticks(&mut b, 3);
        for _ in 0..10 {
            insert(&mut b, &[2]);
        }
        assert_eq!(b.target(), JitterBuffer::MAX_TARGET);
    }

    #[test]
    fn target_shrinks_on_a_calm_line() {
        let mut b = JitterBuffer::default();
        insert(&mut b, &[0, 1]);
        ticks(&mut b, 3);
        assert_eq!(b.target(), JitterBuffer::MIN_TARGET + 1);

        for sequence in 2..502 {
            insert(&mut b, &[sequence]);
            assert_eq!(tick(&mut b), format!("P{sequence}"));
        }
        assert_eq!(b.target(), JitterBuffer::MIN_TARGET);
    }

    #[test]
    fn drops_a_frame_when_too_far_ahead() {
        let mut b = JitterBuffer::default();
        let mut next = 0u16;
        while next < 10 {
            insert(&mut b, &[next]);
            next += 1;
        }

        let mut played = Vec::new();
        for _ in 0..60 {
            insert(&mut b, &[next]);
            next += 1;
            match b.tick() {
                Step::Play(p) => played.push(sequence_of(p)),
                other => panic!("{other:?}"),
            }
        }

        assert_eq!(b.discarded(), 1);
        let span = usize::from(played[played.len() - 1] - played[0]) + 1;
        assert_eq!(span, played.len() + 1, "genau ein Frame ausgelassen");
    }

    #[test]
    fn ran_dry_conceals_briefly_then_falls_silent() {
        let mut b = JitterBuffer::default();
        insert(&mut b, &[0, 1]);
        assert_eq!(
            ticks(&mut b, 9),
            ["P0", "P1", "C", "C", "C", "C", "C", "W", "W"]
        );
    }

    #[test]
    fn finishes_after_the_last_frame_before_the_end_marker() {
        let mut b = JitterBuffer::default();
        insert(&mut b, &[0, 1]);
        b.end(2);
        assert_eq!(ticks(&mut b, 3), ["P0", "P1", "F"]);
    }

    #[test]
    fn plays_frames_that_the_end_marker_overtook() {
        let mut b = JitterBuffer::default();
        insert(&mut b, &[0, 1]);
        b.end(4);
        assert_eq!(ticks(&mut b, 3), ["P0", "P1", "C"]);

        insert(&mut b, &[2]);
        assert_eq!(tick(&mut b), "P2");
        insert(&mut b, &[3]);
        assert_eq!(ticks(&mut b, 2), ["P3", "F"]);
    }

    #[test]
    fn the_end_marker_waits_only_briefly_for_stragglers() {
        let mut b = JitterBuffer::default();
        insert(&mut b, &[0, 1]);
        b.end(9);
        assert_eq!(ticks(&mut b, 5), ["P0", "P1", "C", "C", "F"]);
    }

    #[test]
    fn an_end_marker_alone_finishes() {
        let mut b = JitterBuffer::default();
        b.end(0);
        assert_eq!(tick(&mut b), "F");
    }

    #[test]
    fn a_new_talk_spurt_after_the_end_marker_keeps_playing() {
        let mut b = JitterBuffer::default();
        insert(&mut b, &[0, 1]);
        b.end(2);
        insert(&mut b, &[3, 4]);
        assert_eq!(ticks(&mut b, 5), ["P0", "P1", "R3", "P3", "P4"]);
    }

    #[test]
    fn a_lost_end_marker_finishes_after_a_second_of_silence() {
        let mut b = JitterBuffer::default();
        insert(&mut b, &[0, 1]);
        let steps = ticks(&mut b, 70);
        assert!(!steps[..52].contains(&"F".to_string()));
        assert!(steps.contains(&"F".to_string()));
    }

    #[test]
    fn a_single_word_starts_after_the_longest_prebuffer() {
        let mut b = JitterBuffer::default();
        insert(&mut b, &[0]);
        assert_eq!(ticks(&mut b, 7), ["W", "W", "W", "W", "W", "W", "P0"]);
    }

    #[test]
    fn follows_the_sequence_across_the_wrap() {
        let mut b = JitterBuffer::default();
        insert(&mut b, &[65534, 0, 65535, 1]);
        assert_eq!(ticks(&mut b, 4), ["P65534", "P65535", "P0", "P1"]);
    }

    #[test]
    fn a_far_jump_starts_over() {
        let mut b = JitterBuffer::default();
        insert(&mut b, &[0, 1]);
        ticks(&mut b, 2);
        insert(&mut b, &[1000, 1001]);
        assert_eq!(ticks(&mut b, 2), ["P1000", "P1001"]);
    }

    #[test]
    fn a_far_jump_backwards_before_the_start_starts_over() {
        let mut b = JitterBuffer::default();
        insert(&mut b, &[1000, 1001, 100]);
        assert_eq!(b.depth(), 1);
        insert(&mut b, &[101]);
        assert_eq!(ticks(&mut b, 2), ["P100", "P101"]);
    }

    #[test]
    fn a_colliding_slot_replaces_the_older_packet() {
        let mut b = JitterBuffer::default();
        insert(&mut b, &[0, 1, 64]);
        assert_eq!(b.depth(), 2);
        assert_eq!(b.discarded(), 1);
    }

    #[test]
    fn an_oversized_packet_is_discarded() {
        let mut b = JitterBuffer::default();
        b.insert(0, &[0; MAX_PACKET_BYTES + 1]);
        assert_eq!((b.depth(), b.discarded()), (0, 1));
    }

    #[test]
    fn clear_discards_every_packet() {
        let mut b = JitterBuffer::default();
        insert(&mut b, &[0, 1, 2]);
        b.clear();
        assert_eq!(b.discarded(), 3);
        assert_eq!(b.depth(), 0);
    }

    #[test]
    fn depth_counts_what_is_expected_once_playing() {
        let mut b = JitterBuffer::default();
        insert(&mut b, &[0, 1, 5]);
        assert_eq!(b.depth(), 3);
        tick(&mut b);
        assert_eq!(b.depth(), 5, "1 bis 5 liegen vor oder werden erwartet");
    }

    #[test]
    fn music_keeps_a_fixed_prebuffer() {
        let mut b = JitterBuffer::new(15, 15);
        let sequences: Vec<u16> = (0..14).collect();
        insert(&mut b, &sequences);
        assert_eq!(tick(&mut b), "W");
        insert(&mut b, &[14]);
        assert_eq!(tick(&mut b), "P0");
    }

    #[derive(Debug, Clone)]
    enum Event {
        Insert(u16),
        End(u16),
        Tick,
    }

    fn event() -> impl Strategy<Value = Event> {
        prop_oneof![
            4 => (0u16..200).prop_map(Event::Insert),
            1 => (0u16..200).prop_map(Event::End),
            4 => Just(Event::Tick),
        ]
    }

    proptest! {
        /// Was auch ankommt: nichts geraet ausser Tritt, der Vorlauf bleibt
        /// in seinen Grenzen, jedes gespielte Paket ist eines, das ankam, und
        /// ohne neues Paket dazwischen spielt keines zweimal.
        #[test]
        fn invariants_hold_for_any_arrival(events in proptest::collection::vec(event(), 0..400)) {
            let mut b = JitterBuffer::default();
            let mut inserted = std::collections::HashSet::new();
            let mut last_played: Option<u16> = None;
            for event in events {
                match event {
                    Event::Insert(s) => {
                        inserted.insert(s);
                        last_played = None;
                        b.insert(s, &s.to_le_bytes());
                    }
                    Event::End(s) => b.end(s),
                    Event::Tick => match b.tick() {
                        Step::Play(p) => {
                            let s = sequence_of(p);
                            prop_assert!(inserted.contains(&s));
                            prop_assert_ne!(Some(s), last_played, "kein Paket zweimal");
                            last_played = Some(s);
                        }
                        Step::Recover(p) => prop_assert!(inserted.contains(&sequence_of(p))),
                        Step::Wait | Step::Conceal | Step::Finished => {}
                    },
                }
                prop_assert!((JitterBuffer::MIN_TARGET..=JitterBuffer::MAX_TARGET).contains(&b.target()));
            }
        }

        /// In beliebiger Reihenfolge angekommen, kommt eine lueckenlose Folge
        /// genau einmal und geordnet heraus.
        #[test]
        fn a_shuffled_run_plays_in_order(start: u16, len in 2usize..40, seed: u64) {
            let mut sequences: Vec<u16> = (0..len).map(|i| start.wrapping_add(u16::try_from(i).unwrap())).collect();
            let mut order = seed;
            for i in (1..sequences.len()).rev() {
                order = order.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                let j = usize::try_from(order >> 33).unwrap() % (i + 1);
                sequences.swap(i, j);
            }
            let mut b = JitterBuffer::new(len, len);
            insert(&mut b, &sequences);
            for i in 0..len {
                let expected = start.wrapping_add(u16::try_from(i).unwrap());
                prop_assert_eq!(tick(&mut b), format!("P{expected}"));
            }
        }
    }
}
