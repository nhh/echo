//! Kurze Toene zu typischen Aktionen (echo-65): zwei weiche Glockentoene,
//! aufwaerts fuers Kommen, abwaerts fuers Gehen, und ein einzelnes helles
//! "Pling" fuer eine Chatnachricht (echo-171). Sie werden hier erzeugt,
//! damit keine Klangdateien mitmuessen.
//!
//! Erzeugt werden sie einmal beim Anlegen, ausserhalb des Audio-Threads.
//! Ausgeloest wird ueber einen lockfreien Ringpuffer (`CueTrigger`),
//! gemischt allein auf dem Render-Thread (`CuePlayer`).

use std::f64::consts::PI;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rtrb::{Consumer, Producer, RingBuffer};

use super::codec::MUSIC_CHANNELS;
use crate::dsp::SAMPLE_RATE;

/// Ein kurzer Ton zu einer typischen Aktion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cue {
    /// Jemand kommt in den eigenen Kanal, oder man betritt selbst einen.
    Join,
    /// Jemand verlaesst den eigenen Kanal, oder man selbst.
    Leave,
    /// Eine Chatnachricht von jemand anderem (echo-171).
    Message,
}

/// Zwei Toene eine Quarte auseinander (E5, A5), der zweite setzt ein,
/// waehrend der erste ausklingt.
const LOW_HZ: f64 = 659.25;
const HIGH_HZ: f64 = 880.0;
const NOTE_SECONDS: f64 = 0.18;
const SECOND_NOTE_AT: f64 = 0.09;
const ATTACK_SECONDS: f64 = 0.005;
const DECAY_SECONDS: f64 = 0.06;

/// Am Ende jedes Tons wird ausgeblendet; hart abgeschnitten knackte es.
const RELEASE_SECONDS: f64 = 0.01;

/// Leise genug, dass es neben Sprache nicht stoert.
const LEVEL: f64 = 0.2;

/// Etwas Oberton klingt nach Glocke statt nach Pieps.
const OVERTONE: f64 = 0.25;

/// Kommen mehrere Toene auf einmal, etwa beim Verbinden, reicht einer.
const MAX_PENDING: usize = 2;

/// Das Pling: E6, eine Oktave ueber dem Gong, kurz und leiser als er. Es
/// soll auffallen, ohne neben Sprache zu stoeren.
const PLING_HZ: f64 = 1318.5;
const PLING_SECONDS: f64 = 0.3;
const PLING_DECAY_SECONDS: f64 = 0.07;
const PLING_LEVEL: f64 = 0.12;

/// Schreibt jemand mehrere Nachrichten kurz hintereinander, klingt es
/// hoechstens einmal je Sekunde.
const MESSAGE_GAP: Duration = Duration::from_secs(1);

/// Die fertig gerechneten Toene, 48 kHz stereo interleaved.
#[derive(Debug)]
struct CueSounds {
    join: Box<[f32]>,
    leave: Box<[f32]>,
    message: Box<[f32]>,
}

impl CueSounds {
    fn render() -> Self {
        Self {
            join: render_gong(LOW_HZ, HIGH_HZ),
            leave: render_gong(HIGH_HZ, LOW_HZ),
            message: render_pling(),
        }
    }

    fn of(&self, cue: Cue) -> &[f32] {
        match cue {
            Cue::Join => &self.join,
            Cue::Leave => &self.leave,
            Cue::Message => &self.message,
        }
    }
}

/// Rechnet die Toene und legt Ausloeser und Spieler an. Allokiert; nicht
/// auf dem Audio-Thread rufen.
#[must_use]
pub fn cue_player() -> (CueTrigger, CuePlayer) {
    let (producer, consumer) = RingBuffer::new(MAX_PENDING);
    let sounds = Arc::new(CueSounds::render());
    (
        CueTrigger {
            pending: producer,
            last_message: None,
        },
        CuePlayer {
            pending: consumer,
            sounds,
            playing: None,
            offset: 0,
        },
    )
}

/// Loest Toene aus. Ein Schreiber; wer von mehreren Threads ausloest, legt
/// ihn hinter einen Mutex. Ob ein Ton gewollt ist (Einstellungen,
/// stummer Lautsprecher), entscheidet der Aufrufer.
#[derive(Debug)]
pub struct CueTrigger {
    pending: Producer<Cue>,
    last_message: Option<Instant>,
}

impl CueTrigger {
    /// Spielt `cue`, sobald der laufende Ton fertig ist. Ein Pling kommt
    /// hoechstens einmal je `MESSAGE_GAP`; mehr als `MAX_PENDING` wartende
    /// Toene fallen weg. True, wenn der Ton angenommen wurde.
    pub fn play(&mut self, cue: Cue, now: Instant) -> bool {
        if cue == Cue::Message && !self.message_due(now) {
            return false;
        }
        self.pending.push(cue).is_ok()
    }

    /// Ist seit dem letzten Pling genug Zeit vergangen? Merkt sich dann
    /// dieses.
    fn message_due(&mut self, now: Instant) -> bool {
        if self
            .last_message
            .is_some_and(|last| now.saturating_duration_since(last) < MESSAGE_GAP)
        {
            return false;
        }
        self.last_message = Some(now);
        true
    }
}

/// Mischt die Toene; gehoert dem Render-Thread, allokiert nicht.
#[derive(Debug)]
pub struct CuePlayer {
    pending: Consumer<Cue>,
    sounds: Arc<CueSounds>,
    playing: Option<Cue>,
    offset: usize,
}

impl CuePlayer {
    /// Mischt den laufenden Ton additiv nach `stereo` (interleaved, 48 kHz).
    pub fn add(&mut self, stereo: &mut [f32]) {
        let mut rest = stereo;
        while !rest.is_empty() {
            let Some(cue) = self.current() else {
                return;
            };
            let sound = &self.sounds.of(cue)[self.offset..];
            let n = sound.len().min(rest.len());
            for (out, &sample) in rest[..n].iter_mut().zip(sound) {
                *out += sample;
            }
            self.offset += n;
            rest = &mut rest[n..];
        }
    }

    /// Der Ton, der gerade laeuft, oder der naechste wartende.
    fn current(&mut self) -> Option<Cue> {
        if let Some(cue) = self.playing
            && self.offset < self.sounds.of(cue).len()
        {
            return Some(cue);
        }
        self.playing = self.pending.pop().ok();
        self.offset = 0;
        self.playing
    }
}

/// Zwei Glockentoene nacheinander, stereo interleaved.
fn render_gong(first_hz: f64, second_hz: f64) -> Box<[f32]> {
    render(SECOND_NOTE_AT + NOTE_SECONDS, |t| {
        (bell(first_hz, t, NOTE_SECONDS, DECAY_SECONDS)
            + bell(second_hz, t - SECOND_NOTE_AT, NOTE_SECONDS, DECAY_SECONDS))
            * LEVEL
    })
}

/// Ein einzelner heller Glockenton, stereo interleaved.
fn render_pling() -> Box<[f32]> {
    render(PLING_SECONDS, |t| {
        bell(PLING_HZ, t, PLING_SECONDS, PLING_DECAY_SECONDS) * PLING_LEVEL
    })
}

/// `seconds` lang `sample(t)` auf beiden Kanaelen.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
fn render(seconds: f64, sample: impl Fn(f64) -> f64) -> Box<[f32]> {
    let rate = f64::from(SAMPLE_RATE);
    let frames = (seconds * rate) as usize;
    (0..frames)
        .flat_map(|n| {
            let value = sample(n as f64 / rate) as f32;
            [value; MUSIC_CHANNELS]
        })
        .collect()
}

fn bell(hz: f64, t: f64, length: f64, decay: f64) -> f64 {
    if !(0.0..=length).contains(&t) {
        return 0.0;
    }
    let envelope = (t / ATTACK_SECONDS).min(1.0)
        * ((length - t) / RELEASE_SECONDS).min(1.0)
        * (-t / decay).exp();
    let phase = 2.0 * PI * hz * t;
    envelope * (phase.sin() + OVERTONE * (2.0 * phase).sin()) / (1.0 + OVERTONE)
}

#[cfg(test)]
// Gemischt auf Stille sind die Toene bitgleich mit den gerechneten.
#[allow(clippy::float_cmp)]
mod tests {
    use super::*;

    fn peak(samples: &[f32]) -> f32 {
        samples.iter().fold(0f32, |p, s| p.max(s.abs()))
    }

    #[test]
    fn coming_and_going_sound_different_and_stay_quiet() {
        let join = render_gong(LOW_HZ, HIGH_HZ);
        let leave = render_gong(HIGH_HZ, LOW_HZ);

        assert_ne!(join, leave);
        assert!((0.05..=0.3).contains(&peak(&join)));
        assert!(join[join.len() - 2].abs() < 0.001, "kein Knacken am Ende");
    }

    /// Das Pling fuer Chatnachrichten (echo-171): ein Ton, heller und
    /// leiser als der Gong, ohne Knacken am Ende.
    #[test]
    fn the_message_pling_is_bright_short_and_quieter_than_the_gong() {
        let pling = render_pling();
        let gong = render_gong(LOW_HZ, HIGH_HZ);

        assert!((0.03..=peak(&gong)).contains(&peak(&pling)));
        #[allow(clippy::cast_precision_loss)]
        let seconds = pling.len() as f64 / 2.0 / 48_000.0;
        assert!((0.1..=0.5).contains(&seconds));
        assert!(pling[pling.len() - 2].abs() < 0.001);
    }

    /// Viele Nachrichten hintereinander: ein Pling je Sekunde, nicht eins
    /// je Nachricht.
    #[test]
    fn a_burst_of_messages_plings_once_per_second() {
        let (mut trigger, mut player) = cue_player();
        let start = Instant::now();
        let mut buffer = vec![0f32; 2 * 48_000];

        assert!(trigger.play(Cue::Message, start));
        assert!(!trigger.play(Cue::Message, start));
        assert!(!trigger.play(Cue::Message, start + Duration::from_millis(500)));
        player.add(&mut buffer);
        assert!(buffer.iter().any(|&v| v != 0.0));

        buffer.fill(0.0);
        player.add(&mut buffer);
        assert!(peak(&buffer) < f32::EPSILON);

        assert!(trigger.play(Cue::Message, start + Duration::from_millis(1100)));
        player.add(&mut buffer);
        assert!(peak(&buffer) > 0.03);
    }

    #[test]
    fn a_cue_is_mixed_once_and_then_is_quiet() {
        let (mut trigger, mut player) = cue_player();
        trigger.play(Cue::Join, Instant::now());
        let mut buffer = vec![0f32; 2 * 48_000];
        player.add(&mut buffer);
        assert!(peak(&buffer) > 0.05);

        buffer.fill(0.0);
        player.add(&mut buffer);
        assert!(peak(&buffer) < f32::EPSILON);
    }

    /// Kleine Wiedergabepuffer: ein Ton laeuft ueber viele Aufrufe weiter,
    /// der naechste schliesst ohne Luecke an, mehr als zwei wartende fallen
    /// weg.
    #[test]
    fn cues_continue_across_small_buffers_and_queue_up_to_two() {
        let (mut trigger, mut player) = cue_player();
        let now = Instant::now();
        assert!(trigger.play(Cue::Join, now));
        assert!(trigger.play(Cue::Leave, now));
        assert!(!trigger.play(Cue::Join, now), "mehr als zwei warten nicht");

        let sounds = CueSounds::render();
        let expected: Vec<f32> = sounds
            .join
            .iter()
            .chain(sounds.leave.iter())
            .copied()
            .collect();
        let mut mixed = Vec::new();
        let mut block = [0f32; 480];
        while mixed.len() < expected.len() + block.len() {
            block.fill(0.0);
            player.add(&mut block);
            mixed.extend_from_slice(&block);
        }
        assert_eq!(&mixed[..expected.len()], &expected[..]);
        assert!(peak(&mixed[expected.len()..]) < f32::EPSILON);
    }
}
