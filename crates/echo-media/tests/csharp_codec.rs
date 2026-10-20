//! Die Decoder fuer AC-3, E-AC-3 und DTS gegen den C#-Vorgaenger (echo-240).
//!
//! `tests/fixtures/csharp/codec` haelt die Teststroeme des C#-Decoders und
//! was dieser daraus macht, erzeugt mit `tools/gen-codec-fixtures.cs`. Beide
//! rechnen in derselben Reihenfolge mit `f32`, ohne FMA; die Ausgabe muss
//! darum bitgleich sein, nicht nur nahe dran. Der C#-Decoder selbst ist dort
//! gegen liba52 (AC-3, bis auf die Rundung auf 16 Bit) und ffmpeg geprueft.

// Fehlende Fixtures sind ein kaputter Checkout: Abbruch ist die Antwort.
// Gleichheit von f32 ist hier gewollt, die Ausgabe muss bitgleich sein.
#![allow(clippy::unwrap_used, clippy::panic, clippy::float_cmp)]

use echo_media::codec::ac3::{Ac3Decoder, Ac3Header};
use echo_media::codec::dts::{DtsDecoder, DtsHeader};
use echo_media::codec::{DecodeError, Speaker};
use std::path::PathBuf;

/// Groesster Ausgabepuffer: DTS mit 4096 Samples und sechs Kanaelen.
const MAX_OUTPUT: usize = 4096 * 6;

/// Damit der Vergleich der verfaelschten Rahmen auch zaehlt, ob ein
/// abgelehnter Rahmen Stille schreibt oder nichts.
const FILL: f32 = 0.25;

const DOLBY_STREAMS: [&str; 6] = [
    "mono-32k.ac3",
    "stereo-48k.ac3",
    "stereo-coupling-44k.ac3",
    "surround-51.ac3",
    "stereo-48k.eac3",
    "surround-51.eac3",
];
const DTS_STREAMS: [&str; 2] = ["stereo-44k.dts", "surround-51.dts"];

fn is_dts(name: &str) -> bool {
    std::path::Path::new(name)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("dts"))
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/csharp/codec")
        .join(name)
}

fn read(name: &str) -> Vec<u8> {
    std::fs::read(fixture(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn text(name: &str) -> String {
    String::from_utf8(read(name)).unwrap()
}

/// Einer der beiden Decoder hinter derselben Schnittstelle.
enum Decoder {
    Dolby(Box<Ac3Decoder>),
    Dts(Box<DtsDecoder>),
}

impl Decoder {
    fn for_stream(name: &str, dither: bool) -> Self {
        if is_dts(name) {
            Self::Dts(Box::new(DtsDecoder::new()))
        } else if dither {
            Self::Dolby(Box::new(Ac3Decoder::new()))
        } else {
            Self::Dolby(Box::new(Ac3Decoder::without_dither()))
        }
    }

    fn decode(&mut self, frame: &[u8], output: &mut [f32]) -> Result<(), DecodeError> {
        match self {
            Self::Dolby(d) => d.decode(frame, output),
            Self::Dts(d) => d.decode(frame, output),
        }
    }

    fn shape(&self) -> (u32, usize, usize) {
        match self {
            Self::Dolby(d) => (d.sample_rate(), d.channels(), d.samples()),
            Self::Dts(d) => (d.sample_rate(), d.channels(), d.samples()),
        }
    }
}

/// Ein roher Strom ist Rahmen an Rahmen; der Kopf sagt die Laenge.
fn frames(name: &str) -> Vec<Vec<u8>> {
    let stream = read(name);
    let mut frames = Vec::new();
    let mut offset = 0;
    loop {
        let rest = &stream[offset..];
        let length = if is_dts(name) {
            DtsHeader::read(rest).map(|h| h.frame_bytes)
        } else {
            Ac3Header::read(rest).map(|h| h.frame_bytes)
        };
        match length {
            Some(length) if length <= rest.len() => {
                frames.push(rest[..length].to_vec());
                offset += length;
            }
            _ => return frames,
        }
    }
}

fn bytes(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn fnv(bytes: &[u8], mut hash: u64) -> u64 {
    for &b in bytes {
        hash = (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

const FNV_START: u64 = 0xcbf2_9ce4_8422_2325;

/// Jeder Rahmen jedes Stroms kommt bitgleich mit dem C#-Decoder heraus.
fn decodes_like_csharp(name: &str, reference: &str, dither: bool) {
    let mut decoder = Decoder::for_stream(name, dither);
    let mut pcm = vec![0.0f32; MAX_OUTPUT];
    let lines: Vec<String> = text(reference).lines().map(str::to_owned).collect();
    let frames = frames(name);
    assert_eq!(frames.len(), lines.len(), "{name}: Zahl der Rahmen");
    for (index, (frame, line)) in frames.iter().zip(&lines).enumerate() {
        decoder
            .decode(frame, &mut pcm)
            .unwrap_or_else(|e| panic!("{name}, Rahmen {index}: {e}"));
        let (rate, channels, samples) = decoder.shape();
        let hash = fnv(&bytes(&pcm[..channels * samples]), FNV_START);
        assert_eq!(
            format!("{rate} {channels} {samples} {hash:016x}"),
            *line,
            "{name}, Rahmen {index}"
        );
    }
}

#[test]
fn every_stream_decodes_bit_exactly_like_csharp() {
    for name in DOLBY_STREAMS.iter().chain(&DTS_STREAMS) {
        decodes_like_csharp(name, &format!("{name}.frames"), false);
    }
}

/// Mit Rauschen fuer Mantissen ohne Bits: derselbe Xorshift, dieselben Werte.
#[test]
fn dither_is_the_same_noise_as_in_csharp() {
    for name in ["stereo-48k.ac3", "surround-51.eac3"] {
        decodes_like_csharp(name, &format!("{name}.dither.frames"), true);
    }
}

/// Was der Hash nicht sagt: wie weit ein Rahmen vom C#-Decoder weg ist. Hier
/// am zweiten Rahmen (mit Ueberlappung des ersten), mit Schranke 0.
#[test]
fn the_second_frame_matches_sample_for_sample() {
    for name in DOLBY_STREAMS.iter().chain(&DTS_STREAMS) {
        let reference: Vec<f32> = read(&format!("{name}.frame1.f32"))
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&c| f32::from_le_bytes(c))
            .collect();
        let frames = frames(name);
        let mut decoder = Decoder::for_stream(name, false);
        let mut pcm = vec![0.0f32; MAX_OUTPUT];
        decoder.decode(&frames[0], &mut pcm).unwrap();
        decoder.decode(&frames[1], &mut pcm).unwrap();
        let worst = reference
            .iter()
            .zip(&pcm)
            .map(|(r, d)| (r - d).abs())
            .fold(0.0f32, f32::max);
        assert!(worst == 0.0, "{name}: größte Abweichung {worst:e}");
    }
}

/// Ein SplitMix64 wie im Generator.
struct SplitMix64(u64);

impl SplitMix64 {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, bound: usize) -> usize {
        usize::try_from(self.next() % u64::try_from(bound).unwrap()).unwrap()
    }
}

fn crc16(data: &[u8]) -> u16 {
    let mut crc: u16 = 0;
    for &b in data {
        crc ^= u16::from(b) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x8005
            } else {
                crc << 1
            };
        }
    }
    crc
}

/// Wie `Mutate` im Generator: ein Bit nahe am Kopf oder bis zu drei irgendwo,
/// bei Dolby danach die Pruefsumme passend gemacht.
fn mutate(frames: &[Vec<u8>], random: &mut SplitMix64, dts: bool) -> (usize, Vec<u8>) {
    let index = 1 + random.below(frames.len() - 2);
    let mut bytes = frames[index].clone();
    let length = bytes.len();
    let near_header = random.next().is_multiple_of(2);
    let low = match (near_header, dts) {
        (true, true) => 4,
        (true, false) => 5,
        (false, true) => 16,
        (false, false) => 8,
    };
    let high = if near_header {
        (length - 2).min(40)
    } else {
        length - 2
    };
    let flips = if near_header { 1 } else { 1 + random.below(3) };
    for _ in 0..flips {
        let bit = low * 8 + random.below((high - low) * 8);
        bytes[bit >> 3] ^= 0x80 >> (bit & 7);
    }

    if !dts {
        let crc = crc16(&bytes[2..length - 2]).to_be_bytes();
        bytes[length - 2..].copy_from_slice(&crc);
    }
    (index, bytes)
}

fn outcome(result: &Result<(), DecodeError>) -> char {
    if result.is_ok() { 'o' } else { 'e' }
}

/// Verfaelschte Rahmen gehen durch Wege, die die sauberen Stroeme nicht
/// nehmen (AHT, Spectral Extension, kurze Bloecke, Delta-Zuteilung). Beide
/// Decoder muessen dasselbe daraus machen: dasselbe Urteil, dieselben
/// Abtastwerte, auch fuer den sauberen Rahmen danach.
#[test]
fn corrupted_frames_end_like_in_csharp() {
    for name in DOLBY_STREAMS.iter().chain(&DTS_STREAMS) {
        let dts = is_dts(name);
        let frames = frames(name);
        let seed = 0xEC40_0240u64 + u64::try_from(name.len()).unwrap();
        let mut random = SplitMix64(seed);
        for (case, line) in text(&format!("{name}.mutations")).lines().enumerate() {
            let (index, mutated) = mutate(&frames, &mut random, dts);
            let mut decoder = Decoder::for_stream(name, false);
            let mut pcm = vec![0.0f32; MAX_OUTPUT];
            decoder.decode(&frames[index - 1], &mut pcm).unwrap();
            pcm.fill(FILL);
            let first = decoder.decode(&mutated, &mut pcm);
            if line == "x" {
                // In C# eine Ausnahme: hier reicht, dass nichts abstuerzt.
                continue;
            }

            let hash = fnv(&bytes(&pcm), FNV_START);
            pcm.fill(FILL);
            let second = decoder.decode(&frames[index + 1], &mut pcm);
            let hash = fnv(&bytes(&pcm), hash);
            assert_eq!(
                format!("{}{} {hash:016x}", outcome(&first), outcome(&second)),
                line,
                "{name}, Fall {case} (Rahmen {index}): {first:?}"
            );
        }
    }
}

#[test]
fn an_enhanced_header_says_what_it_is() {
    let stream = read("stereo-48k.eac3");
    let header = Ac3Header::read(&stream).unwrap();
    assert!(header.enhanced);
    assert!(header.primary);
    assert_eq!(header.sample_rate, 48000);
    assert_eq!(header.blocks, 6);
    assert_eq!(header.frame_bytes, 512);
    assert_eq!(header.channels(), 2);
}

/// Ein abhaengiger Teilstrom (strmtyp 1, etwa die hinteren Kanaele von
/// 7.1) gehoert nicht zum Hauptprogramm und wird nicht dekodiert.
#[test]
fn a_dependent_substream_is_not_played() {
    let mut frame = frames("stereo-48k.eac3").remove(0);
    frame[2] = (frame[2] & 0x3f) | 0x40;
    let mut output = vec![0.5f32; Ac3Decoder::SAMPLES_PER_FRAME * 2];

    assert!(!Ac3Header::read(&frame).unwrap().primary);
    assert_eq!(
        Ac3Decoder::new().decode(&frame, &mut output),
        Err(DecodeError::NotPrimary)
    );
    assert!(output.iter().all(|&v| v == 0.5));
}

#[test]
fn an_ac3_frame_with_a_damaged_byte_is_silent_and_the_next_one_decodes() {
    let frames = frames("stereo-48k.ac3");
    let mut decoder = Ac3Decoder::new();
    let mut pcm = vec![0.5f32; Ac3Decoder::SAMPLES_PER_FRAME * 2];
    let mut broken = frames[3].clone();
    broken[100] ^= 0x55;

    decoder.decode(&frames[2], &mut pcm).unwrap();
    assert_eq!(
        decoder.decode(&broken, &mut pcm),
        Err(DecodeError::Checksum)
    );
    assert!(pcm.iter().all(|&v| v == 0.0));
    decoder.decode(&frames[4], &mut pcm).unwrap();
}

#[test]
fn a_short_frame_or_buffer_leaves_the_output_alone() {
    let frames = frames("stereo-48k.ac3");
    let mut decoder = Ac3Decoder::new();
    let mut pcm = vec![0.5f32; Ac3Decoder::SAMPLES_PER_FRAME * 2];
    let half = &frames[0][..frames[0].len() / 2];
    assert!(matches!(
        decoder.decode(half, &mut pcm),
        Err(DecodeError::Truncated { .. })
    ));
    let mut small = vec![0.5f32; 100];
    assert!(matches!(
        decoder.decode(&frames[0], &mut small),
        Err(DecodeError::OutputTooSmall { needed: 3072, .. })
    ));
    assert!(pcm.iter().chain(&small).all(|&v| v == 0.5));

    let dts = &self::frames("stereo-44k.dts")[0];
    let mut decoder = DtsDecoder::new();
    assert!(matches!(
        decoder.decode(&dts[..100], &mut pcm),
        Err(DecodeError::Truncated { .. })
    ));
    assert!(matches!(
        decoder.decode(dts, &mut small),
        Err(DecodeError::OutputTooSmall { .. })
    ));
}

#[test]
fn the_dts_header_says_what_it_is() {
    let header = DtsHeader::read(&read("surround-51.dts")).unwrap();
    assert_eq!(header.sample_rate, 48000);
    assert_eq!(header.samples, 512);
    assert_eq!(header.frame_bytes, 1024);
    assert_eq!(header.channels(), 6);
    assert_eq!(
        &*header.speakers(),
        &[
            Speaker::Left,
            Speaker::Right,
            Speaker::Centre,
            Speaker::LowFrequency,
            Speaker::SurroundLeft,
            Speaker::SurroundRight
        ]
    );
}

/// Ab AMODE 10 stecken Kanaele in Erweiterungen, die echo nicht spielt.
#[test]
fn a_dts_mode_beyond_the_core_is_rejected() {
    let mut frame = read("surround-51.dts")[..DtsHeader::BYTES].to_vec();
    // AMODE steht in den Bits 60 bis 65: vier im Byte 7, zwei im Byte 8.
    let mode = 10u8;
    frame[7] = (frame[7] & 0xF0) | (mode >> 2);
    frame[8] = (frame[8] & 0x3F) | ((mode & 3) << 6);
    assert!(DtsHeader::read(&frame).is_none());
}

/// Der Kern hat keine Pruefsumme ueber die Samples; auffallen kann nur ein
/// Fehler, der den Bitstrom verschiebt, etwa in der Seiteninformation
/// (hier Byte 40). Dann steht DSYNC am Ende des Subframes nicht mehr dort.
#[test]
fn a_dts_frame_with_damaged_side_information_is_silent_and_the_next_one_decodes() {
    let frames = frames("stereo-44k.dts");
    let mut decoder = DtsDecoder::new();
    let mut pcm = vec![0.5f32; DtsDecoder::SAMPLES_PER_FRAME * 2];
    let mut broken = frames[3].clone();
    broken[40] ^= 0x55;

    decoder.decode(&frames[2], &mut pcm).unwrap();
    assert!(matches!(
        decoder.decode(&broken, &mut pcm),
        Err(DecodeError::Corrupt(_))
    ));
    let written = decoder.samples() * decoder.channels();
    assert!(pcm[..written].iter().all(|&v| v == 0.0));
    decoder.decode(&frames[4], &mut pcm).unwrap();
}
