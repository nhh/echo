//! Empfangene Musik je Sender ordnen, dekodieren und beim Abspielen
//! dazumischen (echo-16). Getrennt vom Sprach-Mixer, weil Musik Stereo ist,
//! einen groesseren Puffer vertraegt und eine eigene Lautstaerke hat.
//!
//! Geordnet wird nach Sequenz im `JitterBuffer` mit festem Vorlauf
//! (echo-146): als Datagramm kommen Pakete auch vertauscht an, und der
//! Dekodierer vertraegt keine vertauschten Pakete. Fehlt ein Paket, kommt
//! Stille statt einer Schaetzung: bei Musik faellt ein erfundenes Stueck
//! mehr auf als eine kurze Luecke.
//!
//! Filmton zu einem Bild, das hier zu sehen ist, spielt nicht nach dem
//! eigenen Vorlauf, sondern nach dem Bild (echo-163): jeder Rahmen dann,
//! wenn seine Sendezeit dran ist. Vorher liefen Bild und Ton je nach der
//! eigenen Ankunft an, und was dabei auseinanderlief, blieb als Versatz.

use std::sync::Arc;
use std::time::Duration;

use super::codec::{
    CodecError, FRAME_MS, FrameDecoder, MUSIC_CHANNELS, MUSIC_FRAME_VALUES, StreamKind, VoiceCodec,
};
use super::inbox::Packet;
use super::jitter::{JitterBuffer, Step};
use super::sources::{Feeds, Live, Lives, sources};
use crate::dsp::SAMPLE_RATE;

/// Was jetzt gemischt wird, hoert man erst nach der Wiedergabelatenz (60 ms,
/// dazu ein Geraetetakt); das Bild, das jetzt dran ist, sieht man erst nach
/// dem naechsten Bildschirmtakt und dem Zusammensetzen durch Windows, zwei
/// Takte bei 60 Hz. Um den Unterschied laeuft der Ton dem Bild voraus.
const OUTPUT_LATENCY_MS: i32 = 70;
const PICTURE_LATENCY_MS: i32 = 30;
pub const AHEAD_OF_PICTURE_MS: i32 = OUTPUT_LATENCY_MS - PICTURE_LATENCY_MS;

/// Liegt der naechste Rahmen um mehr als das vor seiner Zeit, kommt erst
/// Stille; liegt er um mehr als einen Rahmen und das dahinter, faellt er
/// weg. Dazwischen spielt der Ton einfach weiter, so wird nur selten
/// nachgestellt. Der Ton liegt so hoechstens 10 ms vor und 30 ms hinter dem
/// Bild, weit unter dem, was auffaellt (ITU-R BT.1359: 45 ms vor, 125 ms
/// hinter).
const SYNC_TOLERANCE_MS: i32 = 10;

/// Ein Rahmen in Millisekunden, als Abstand.
#[allow(clippy::cast_possible_wrap)] // 20 passt in i32.
const FRAME_DISTANCE_MS: i32 = FRAME_MS as i32;

/// So viel Ton zum Bild wird hoechstens vorgehalten (6,4 s); steht das Bild
/// laenger, faellt das Aelteste heraus. Ein Bildschirm darf bis 5 s hinter
/// der Leitung laufen (echo-360), sein Ton muss so lange warten koennen.
const MAX_TIMED_FRAMES: usize = 320;

/// So lange ohne Filmton, dann ist die Quelle weg (1 s).
const IDLE_FRAMES_TO_FINISH: u32 = 50;

/// So viele Rahmen zu 20 ms werden gesammelt, bevor es losgeht: 300 ms.
/// Musik und Filmton teilen sich die Leitung mit dem Bild, und hinter jedem
/// Keyframe verspaeten sich die Tonpakete um bis zu einige hundert
/// Millisekunden. Mit 100 ms setzte der Ton alle paar Sekunden aus, mit
/// 300 ms nicht mehr (echo-81).
const PREBUFFER_FRAMES: usize = 15;

/// Um so viel spielt der Ton spaeter, als er ankommt (echo-81).
#[allow(clippy::cast_possible_truncation)] // 15 * 20 ms
pub const PREBUFFER: Duration = Duration::from_millis(PREBUFFER_FRAMES as u64 * FRAME_MS as u64);

/// Mehr Pakete bleiben nicht zwischen Netz und Render-Thread liegen.
const INBOX_CAPACITY: usize = 80;

/// So viele Musikquellen werden hoechstens gleichzeitig gemischt.
pub const MAX_MUSIC_SOURCES: usize = 16;

/// Wo das Bild zu einem Ton gerade steht (echo-163). Wird vom Render-Thread
/// gefragt: die Antwort darf weder warten noch allokieren (etwa aus
/// Atomics, die die Bildanzeige schreibt).
pub trait PictureClock: Send + Sync {
    /// Zeigt dieser Sender hier ein Bild? Dann spielt sein Ton nach dem
    /// Bild, sonst nach seinem eigenen Vorlauf (etwa, wer nur zuhoert).
    fn shows(&self, sender: u16) -> bool;

    /// Die Sendezeit des Bildes, das gerade zu sehen ist. `None`, solange das
    /// Bild vorlaeuft oder nach einer Luecke nachsammelt: dann wartet der
    /// Ton.
    fn now(&self, sender: u16) -> Option<u32>;
}

#[derive(Debug, Clone)]
struct Timed {
    stamp: u32,
    packet: Packet,
}

/// Der Zustand einer Musikquelle auf dem Render-Thread.
struct Music {
    decoder: Box<dyn FrameDecoder>,
    jitter: JitterBuffer,
    pcm: [f32; MUSIC_FRAME_VALUES],
    offset: usize,
    /// Der laufende Rahmen ist Stille (warten, Luecke).
    silent: bool,
    /// Spielt die Quelle zum Bild? Dann liegen ihre Pakete nach Sendezeit
    /// geordnet in `timed` statt im Jitter-Puffer.
    synced: bool,
    /// Vorab mit `MAX_TIMED_FRAMES` Platz angelegt; waechst nie.
    timed: Vec<Timed>,
    idle: u32,
}

impl std::fmt::Debug for Music {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Music")
            .field("synced", &self.synced)
            .field("timed", &self.timed.len())
            .finish_non_exhaustive()
    }
}

impl Music {
    fn new(decoder: Box<dyn FrameDecoder>) -> Self {
        Self {
            decoder,
            jitter: JitterBuffer::new(PREBUFFER_FRAMES, PREBUFFER_FRAMES),
            pcm: [0.0; MUSIC_FRAME_VALUES],
            offset: MUSIC_FRAME_VALUES,
            silent: true,
            synced: false,
            timed: Vec::with_capacity(MAX_TIMED_FRAMES),
            idle: 0,
        }
    }
}

/// Legt Netz-Seite und Render-Seite eines Musik-Mixers an. `pictures` sagt,
/// wo das Bild zu einem Ton steht; ohne spielt jeder Ton nach seinem
/// eigenen Vorlauf.
#[must_use]
pub fn music_mixer(
    codec: Arc<dyn VoiceCodec>,
    pictures: Option<Arc<dyn PictureClock>>,
) -> (MusicInput, MusicMixer) {
    let (feeds, lives) = sources(MAX_MUSIC_SOURCES, INBOX_CAPACITY);
    (MusicInput { codec, feeds }, MusicMixer { lives, pictures })
}

/// Die Netz-Seite: nimmt Pakete an, vergisst Sender und stellt
/// Lautstaerken ein. Darf allokieren.
#[derive(Debug)]
pub struct MusicInput {
    codec: Arc<dyn VoiceCodec>,
    feeds: Feeds<Music>,
}

impl MusicInput {
    /// Legt das Paket ab. `stamp` ist die Sendezeit, beim Filmton die des
    /// Bildes.
    pub fn push(
        &mut self,
        sender: u16,
        sequence: u16,
        opus: &[u8],
        stamp: u32,
    ) -> Result<(), CodecError> {
        let codec = &self.codec;
        let feed = self.feeds.live_or_new(sender, || {
            Ok::<_, CodecError>(Music::new(codec.decoder(StreamKind::Music)?))
        })?;
        if let Some(feed) = feed {
            feed.inbox.post(opus, sequence, stamp);
        }
        Ok(())
    }

    /// Ein Sender hat aufgehoert. Freigegeben wird nach dem naechsten
    /// Mischen.
    pub fn forget(&mut self, sender: u16) {
        self.feeds.retire(sender);
    }

    pub fn clear(&mut self) {
        self.feeds.retire_all();
    }

    /// Lautstaerke je Quelle, 0..1 (echo-16). Jeder Zuhoerer stellt sich
    /// einzelne Musik leiser, ohne alle anderen mitzudrehen.
    pub fn set_volume(&mut self, sender: u16, volume: f32) {
        self.feeds.set_volume(sender, volume);
    }

    #[must_use]
    pub fn volume_of(&self, sender: u16) -> f32 {
        self.feeds.volume_of(sender)
    }

    /// Wer gerade spielt; fuer die Oberflaeche.
    #[must_use]
    pub fn senders(&self) -> Vec<u16> {
        self.feeds.senders()
    }

    /// Spielt gerade jemand Musik in den Kanal?
    #[must_use]
    pub fn active(&self) -> bool {
        !self.feeds.senders().is_empty()
    }
}

/// Die Render-Seite: mischt die Musik dazu. Allokiert nicht und nimmt
/// keinen Lock.
pub struct MusicMixer {
    lives: Lives<Music>,
    pictures: Option<Arc<dyn PictureClock>>,
}

impl std::fmt::Debug for MusicMixer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MusicMixer")
            .field("lives", &self.lives)
            .field("pictures", &self.pictures.is_some())
            .finish()
    }
}

impl MusicMixer {
    /// Mischt die Musik additiv nach `stereo` (interleaved, 48 kHz, -1..1).
    /// Der Puffer wird nicht geleert; Sprache liegt schon darin.
    pub fn add(&mut self, stereo: &mut [f32]) {
        let pictures = self.pictures.as_deref();
        self.lives.mix_each(|source| {
            let clock = pictures.filter(|clock| clock.shows(source.sender));
            follow(&mut source.state, clock.is_some());
            receive(source);
            match clock {
                Some(clock) => mix_synced(source, stereo, clock),
                None => mix(source, stereo),
            }
        });
    }
}

/// Wechselt zwischen eigenem Vorlauf und dem Bild, etwa wenn der Zuschauer
/// das Bild einschaltet. Was im anderen Puffer lag, faellt weg.
fn follow(music: &mut Music, synced: bool) {
    if music.synced == synced {
        return;
    }
    music.synced = synced;
    music.offset = MUSIC_FRAME_VALUES;
    music.idle = 0;
    if synced {
        music.jitter.clear();
    } else {
        music.timed.clear();
    }
}

/// Ordnet, was das Netz abgelegt hat: in den Jitter-Puffer, oder beim Ton
/// zum Bild nach Sendezeit. Datagramme kommen auch vertauscht an.
fn receive(source: &mut Live<Music>) {
    let music = &mut source.state;
    while let Some(posted) = source.inbox.take() {
        if music.synced {
            insert_timed(&mut music.timed, posted.stamp, posted.packet);
        } else {
            music
                .jitter
                .insert(posted.sequence, posted.packet.as_slice());
        }
    }
}

/// Sortiert nach Sendezeit ein. Ist kein Platz mehr, faellt das Aelteste
/// heraus, auch wenn das das neue ist; so waechst der Vec nie.
fn insert_timed(timed: &mut Vec<Timed>, stamp: u32, packet: Packet) {
    let mut at = timed.len();
    while at > 0 && lag(timed[at - 1].stamp, stamp) < 0 {
        at -= 1;
    }
    if timed.len() >= MAX_TIMED_FRAMES {
        if at == 0 {
            return;
        }
        timed.remove(0);
        at -= 1;
    }
    timed.insert(at, Timed { stamp, packet });
}

/// Traegt die Quelle in den Mix ein. False, wenn sie fertig ist.
fn mix(source: &mut Live<Music>, stereo: &mut [f32]) -> bool {
    let volume = source.volume();
    let music = &mut source.state;
    for pair in stereo.as_chunks_mut::<MUSIC_CHANNELS>().0 {
        if music.offset >= MUSIC_FRAME_VALUES {
            let step = music.jitter.tick();
            if step == Step::Finished {
                return false;
            }
            next_frame(&mut *music.decoder, step, &mut music.pcm, &mut music.silent);
            music.offset = 0;
        }
        add_frame_pair(music, pair, volume);
    }
    true
}

/// Der naechste Rahmen: das Paket dekodiert, sonst 20 ms Stille. Auch
/// Warten dauert einen Rahmen, damit der Puffer in 20-ms-Schritten zaehlt,
/// egal wie gross der Wiedergabepuffer ist. Eine Luecke (`Recover`) behaelt
/// ihr Paket im Puffer; es kommt im naechsten Rahmen dran.
fn next_frame(
    decoder: &mut dyn FrameDecoder,
    step: Step<'_>,
    pcm: &mut [f32; MUSIC_FRAME_VALUES],
    silent: &mut bool,
) {
    *silent = match step {
        Step::Play(packet) => !decode_into(decoder, packet, pcm),
        _ => true,
    };
}

/// Ein kaputtes Paket ist Stille.
fn decode_into(
    decoder: &mut dyn FrameDecoder,
    packet: &[u8],
    pcm: &mut [f32; MUSIC_FRAME_VALUES],
) -> bool {
    decoder.decode(packet, pcm).is_ok_and(|samples| samples > 0)
}

fn add_frame_pair(music: &mut Music, pair: &mut [f32], volume: f32) {
    if !music.silent {
        pair[0] += music.pcm[music.offset] * volume;
        pair[1] += music.pcm[music.offset + 1] * volume;
    }
    music.offset += MUSIC_CHANNELS;
}

/// Wie `mix`, aber im Takt des Bildes. Ein Aufruf kann mehrere Rahmen
/// fuellen, beim Start etwa den ganzen Wiedergabepuffer; jeder spaetere ist
/// entsprechend spaeter zu hoeren und bekommt eine spaetere Zielzeit.
fn mix_synced(source: &mut Live<Music>, stereo: &mut [f32], clock: &dyn PictureClock) -> bool {
    let volume = source.volume();
    let sender = source.sender;
    let music = &mut source.state;
    for (index, pair) in stereo
        .as_chunks_mut::<MUSIC_CHANNELS>()
        .0
        .iter_mut()
        .enumerate()
    {
        if music.offset >= MUSIC_FRAME_VALUES && !next_synced(music, clock, sender, later_ms(index))
        {
            return false;
        }
        add_frame_pair(music, pair, volume);
    }
    true
}

/// So viel spaeter als der Anfang des Aufrufs ist der Abtastzeitpunkt
/// `index` zu hoeren.
fn later_ms(index: usize) -> i32 {
    let ms = index as u64 * 1000 / u64::from(SAMPLE_RATE);
    i32::try_from(ms).unwrap_or(i32::MAX)
}

/// Der naechste Rahmen zum Bild: der, dessen Sendezeit jetzt dran ist.
/// Aeltere fallen weg, ein zu frueher wartet mit Stille. Solange das Bild
/// vorlaeuft oder nach einer Luecke nachsammelt, wartet der Ton mit. False,
/// wenn lange nichts mehr kam.
#[allow(clippy::cast_sign_loss)] // die Summe ist ein Zeitstempel mit Ueberlauf
fn next_synced(music: &mut Music, clock: &dyn PictureClock, sender: u16, later_ms: i32) -> bool {
    music.offset = 0;
    music.silent = true;
    if music.timed.is_empty() {
        music.idle += 1;
        return music.idle < IDLE_FRAMES_TO_FINISH;
    }

    music.idle = 0;
    let Some(picture) = clock.now(sender) else {
        return true;
    };

    let target = picture.wrapping_add((AHEAD_OF_PICTURE_MS + later_ms) as u32);
    let stale = music
        .timed
        .iter()
        .take_while(|frame| lag(frame.stamp, target) > FRAME_DISTANCE_MS + SYNC_TOLERANCE_MS)
        .count();
    music.timed.drain(..stale);

    let Some(frame) = music.timed.first() else {
        return true;
    };
    if lag(frame.stamp, target) < -SYNC_TOLERANCE_MS {
        return true;
    }

    let frame = music.timed.remove(0);
    music.silent = !decode_into(&mut *music.decoder, frame.packet.as_slice(), &mut music.pcm);
    true
}

/// Wie weit ein Rahmen hinter der Zielzeit liegt, in Millisekunden; negativ
/// ist er zu frueh. Ueberlaufsicher.
#[allow(clippy::cast_possible_wrap)] // genau das ist gewollt
fn lag(stamp: u32, target: u32) -> i32 {
    target.wrapping_sub(stamp) as i32
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

    use super::*;
    use crate::voice::codec::{MAX_PACKET_BYTES, MUSIC_BITRATE, Opus, tests::tone};

    const SENDER: u16 = 7;

    struct Encoder(Box<dyn super::super::codec::FrameEncoder>, usize);

    impl Encoder {
        fn new() -> Self {
            Self(Opus.encoder(StreamKind::Music, MUSIC_BITRATE).unwrap(), 0)
        }

        fn frame(&mut self, loud: bool) -> Vec<u8> {
            let pcm = if loud {
                tone(StreamKind::Music, 0.4, self.1)
            } else {
                vec![0.0; MUSIC_FRAME_VALUES]
            };
            self.1 += 1;
            let mut packet = [0u8; MAX_PACKET_BYTES];
            let len = self.0.encode(&pcm, &mut packet).unwrap();
            packet[..len].to_vec()
        }
    }

    fn prebuffer_frames() -> usize {
        usize::try_from(PREBUFFER.as_millis() / u128::from(FRAME_MS)).unwrap()
    }

    fn audible(mixer: &mut MusicMixer) -> bool {
        let mut stereo = vec![0f32; MUSIC_FRAME_VALUES];
        mixer.add(&mut stereo);
        stereo.iter().fold(0f32, |p, s| p.max(s.abs())) > 0.05
    }

    fn plain() -> (MusicInput, MusicMixer) {
        music_mixer(Arc::new(Opus), None)
    }

    #[test]
    fn nothing_plays_until_the_prebuffer_is_full() {
        let mut encoder = Encoder::new();
        let (mut input, mut mixer) = plain();
        let frames = prebuffer_frames();
        for sequence in 0..frames - 1 {
            input
                .push(
                    SENDER,
                    u16::try_from(sequence).unwrap(),
                    &encoder.frame(true),
                    0,
                )
                .unwrap();
        }
        assert!(!audible(&mut mixer));

        input
            .push(
                SENDER,
                u16::try_from(frames - 1).unwrap(),
                &encoder.frame(true),
                0,
            )
            .unwrap();
        assert!(audible(&mut mixer));
        assert!(input.active());
        assert_eq!(input.senders(), [SENDER]);
    }

    /// Eine Luecke von 200 ms, wie hinter einem Keyframe gemessen: mit dem
    /// Vorlauf klingt jeder Rahmen weiter.
    #[test]
    fn a_gap_shorter_than_the_prebuffer_is_not_heard() {
        let mut encoder = Encoder::new();
        let (mut input, mut mixer) = plain();
        let frames = prebuffer_frames();
        let mut sequence = 0u16;
        for _ in 0..frames {
            input
                .push(SENDER, sequence, &encoder.frame(true), 0)
                .unwrap();
            sequence += 1;
        }

        for i in 0..10 {
            assert!(audible(&mut mixer), "Rahmen {i}");
        }
        for _ in 0..10 {
            input
                .push(SENDER, sequence, &encoder.frame(true), 0)
                .unwrap();
            sequence += 1;
        }
        for i in 0..frames {
            assert!(audible(&mut mixer), "nach der Luecke, Rahmen {i}");
        }
    }

    /// Als Datagramm kommen Pakete vertauscht an (echo-146); gespielt wird
    /// trotzdem in der Reihenfolge des Senders.
    #[test]
    fn packets_play_in_sequence_order_whatever_the_arrival() {
        const TONE_FRAMES: usize = 5;
        let mut encoder = Encoder::new();
        let (mut input, mut mixer) = plain();
        let frames = prebuffer_frames();
        let packets: Vec<Vec<u8>> = (0..frames)
            .map(|i| encoder.frame(i < TONE_FRAMES))
            .collect();
        for i in (0..frames).rev() {
            input
                .push(SENDER, u16::try_from(i).unwrap(), &packets[i], 0)
                .unwrap();
        }

        // Erst Ton, dann Stille; Opus klingt kurz nach, deshalb bleiben zwei
        // Rahmen dazwischen offen.
        let heard: Vec<bool> = (0..frames).map(|_| audible(&mut mixer)).collect();
        assert!(heard[..TONE_FRAMES].iter().all(|&h| h), "{heard:?}");
        assert!(heard[TONE_FRAMES + 2..].iter().all(|&h| !h), "{heard:?}");
    }

    #[test]
    fn a_forgotten_sender_stops_at_once() {
        let mut encoder = Encoder::new();
        let (mut input, mut mixer) = plain();
        for sequence in 0..u16::try_from(prebuffer_frames()).unwrap() {
            input
                .push(SENDER, sequence, &encoder.frame(true), 0)
                .unwrap();
        }
        input.set_volume(SENDER, 0.5);
        assert!((input.volume_of(SENDER) - 0.5).abs() < f32::EPSILON);
        assert!(audible(&mut mixer));

        input.forget(SENDER);
        assert!(!input.active());
        assert!(!audible(&mut mixer));

        input.push(SENDER, 100, &encoder.frame(true), 0).unwrap();
        input.clear();
        assert!(!audible(&mut mixer));
        assert!(format!("{mixer:?}").contains("MusicMixer"));
    }

    #[test]
    fn a_source_without_packets_finishes() {
        let mut encoder = Encoder::new();
        let (mut input, mut mixer) = plain();
        input.push(SENDER, 0, &encoder.frame(true), 0).unwrap();
        for _ in 0..80 {
            audible(&mut mixer);
        }
        assert!(!input.active());
    }

    /// Eine Bilduhr zum Stellen; `u64::MAX` heisst: das Bild laeuft vor.
    struct Picture {
        shows: AtomicBool,
        now: AtomicU64,
    }

    impl Picture {
        fn new(shows: bool) -> Arc<Self> {
            Arc::new(Self {
                shows: AtomicBool::new(shows),
                now: AtomicU64::new(u64::MAX),
            })
        }

        fn set(&self, stamp: u32) {
            self.now.store(u64::from(stamp), Ordering::Relaxed);
        }
    }

    impl PictureClock for Picture {
        fn shows(&self, sender: u16) -> bool {
            self.shows.load(Ordering::Relaxed) && sender == SENDER
        }

        fn now(&self, sender: u16) -> Option<u32> {
            let now = u32::try_from(self.now.load(Ordering::Relaxed)).ok()?;
            self.shows(sender).then_some(now)
        }
    }

    /// Filmton zu einem Bild, das hier zu sehen ist (echo-163): er wartet,
    /// solange das Bild vorlaeuft, laesst weg, was schon vorbei ist, und
    /// spielt dann den Rahmen, der zum Bild gehoert. Die ersten zehn Rahmen
    /// sind still, die naechsten laut; steht das Bild am Ende des ersten
    /// lauten, ist alles davor vorbei, und es muss sofort Ton kommen.
    #[test]
    fn film_sound_plays_the_frame_that_belongs_to_the_picture() {
        const QUIET: u32 = 10;
        const START: u32 = 5_000;
        let mut encoder = Encoder::new();
        let picture = Picture::new(true);
        let (mut input, mut mixer) = music_mixer(Arc::new(Opus), Some(picture.clone()));
        for i in 0..2 * QUIET {
            let packet = encoder.frame(i >= QUIET);
            input
                .push(
                    SENDER,
                    u16::try_from(i).unwrap(),
                    &packet,
                    START + i * FRAME_MS,
                )
                .unwrap();
        }

        assert!(!audible(&mut mixer), "das Bild laeuft noch vor");

        let now = START + (QUIET + 1) * FRAME_MS;
        picture.set(now - u32::try_from(AHEAD_OF_PICTURE_MS).unwrap());
        assert!(audible(&mut mixer), "der Rahmen zum Bild ist laut");
    }

    #[test]
    fn film_sound_waits_for_a_frame_that_is_too_early() {
        let mut encoder = Encoder::new();
        let picture = Picture::new(true);
        let (mut input, mut mixer) = music_mixer(Arc::new(Opus), Some(picture.clone()));
        input.push(SENDER, 0, &encoder.frame(true), 10_000).unwrap();
        picture.set(1_000);
        assert!(!audible(&mut mixer));
        picture.set(10_000 - u32::try_from(AHEAD_OF_PICTURE_MS).unwrap());
        assert!(audible(&mut mixer));
    }

    /// Ohne Bild beim Zuhoerer bleibt es beim eigenen Vorlauf; schaltet er
    /// das Bild ein, folgt der Ton dem Bild.
    #[test]
    fn film_sound_without_a_picture_keeps_its_own_prebuffer() {
        let mut encoder = Encoder::new();
        let picture = Picture::new(false);
        let (mut input, mut mixer) = music_mixer(Arc::new(Opus), Some(picture.clone()));
        let frames = u32::try_from(prebuffer_frames()).unwrap();
        for i in 0..frames {
            input
                .push(
                    SENDER,
                    u16::try_from(i).unwrap(),
                    &encoder.frame(true),
                    i * FRAME_MS,
                )
                .unwrap();
        }
        assert!(audible(&mut mixer));

        picture.shows.store(true, Ordering::Relaxed);
        assert!(!audible(&mut mixer), "der Jitter-Puffer ist verworfen");
        picture.shows.store(false, Ordering::Relaxed);
        assert!(!audible(&mut mixer));
    }

    #[test]
    fn timed_frames_stay_sorted_and_bounded() {
        let mut timed = Vec::with_capacity(MAX_TIMED_FRAMES);
        let capacity = timed.capacity();
        for stamp in [40, 0, 20, 60] {
            insert_timed(&mut timed, stamp, Packet::EMPTY);
        }
        let stamps: Vec<u32> = timed.iter().map(|t| t.stamp).collect();
        assert_eq!(stamps, [0, 20, 40, 60]);

        for i in 0..u32::try_from(MAX_TIMED_FRAMES).unwrap() {
            insert_timed(&mut timed, 1_000 + i, Packet::EMPTY);
        }
        assert_eq!(timed.len(), MAX_TIMED_FRAMES);
        assert_eq!(timed[0].stamp, 1_000, "die aeltesten fielen heraus");
        insert_timed(&mut timed, 0, Packet::EMPTY);
        assert_ne!(timed[0].stamp, 0, "zu alt fuer einen vollen Puffer");
        assert_eq!(timed.capacity(), capacity, "der Vec waechst nie");
    }

    #[test]
    fn lag_crosses_the_wrap() {
        assert_eq!(lag(u32::MAX, 9), 10);
        assert_eq!(lag(9, u32::MAX), -10);
        assert_eq!(later_ms(48_000), 1000);
    }
}
