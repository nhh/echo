//! Kaputte Rahmen bringen keinen Decoder zum Absturz (echo-240).
//!
//! Der Client bekommt den Ton aus fremden Dateien und vom Netz; ein Rahmen
//! darf nur ein `Err` liefern, nie den Frame-Loop beenden. Getestet ueber
//! `FrameDecoder`, wie der Client die Decoder benutzt.

// Fehlende Fixtures sind ein kaputter Checkout: Abbruch ist die Antwort.
#![allow(clippy::panic)]

use echo_media::codec::{DolbyFrames, DtsFrames, FrameDecoder};
use proptest::prelude::*;
use std::path::PathBuf;

/// Mehr Lautsprecher kennt `SpeakerLayout` nicht.
const MAX_SPEAKERS: usize = 6;

fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/csharp/codec")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Liest einen Strom Rahmen fuer Rahmen wie der Client: Kopf lesen, Rahmen
/// abschneiden, dekodieren. Prueft nebenbei, dass ein gelesener Kopf in den
/// Puffer passt, den `max_samples` verspricht.
fn decode_stream(decoder: &mut dyn FrameDecoder, stream: &[u8]) -> usize {
    let mut output = vec![0.0f32; decoder.max_samples() * MAX_SPEAKERS];
    let mut offset = 0;
    let mut frames = 0;
    while offset + decoder.header_bytes() <= stream.len() {
        let Some(info) = decoder.read_frame(&stream[offset..]) else {
            offset += 1;
            continue;
        };
        assert!(info.samples <= decoder.max_samples());
        assert!(info.speakers.len() <= MAX_SPEAKERS);
        let end = (offset + info.frame_bytes).min(stream.len());
        if decoder.decode(&stream[offset..end], &mut output).is_ok() {
            frames += 1;
        }
        offset += info.frame_bytes.max(1);
    }

    frames
}

#[test]
fn clean_streams_decode_through_the_trait() {
    for (name, mut decoder) in [
        (
            "surround-51.eac3",
            Box::new(DolbyFrames::default()) as Box<dyn FrameDecoder>,
        ),
        ("stereo-44k.dts", Box::new(DtsFrames::default())),
    ] {
        let stream = fixture(name);
        assert!(decode_stream(decoder.as_mut(), &stream) > 10, "{name}");
        decoder.reset();
        assert!(decode_stream(decoder.as_mut(), &stream) > 10, "{name}");
    }
}

/// Sync-Wort, dann Zufall: so kommt Muell durch die Kopfpruefung bis in den
/// Decoder.
fn with_sync(sync: &'static [u8]) -> impl Strategy<Value = Vec<u8>> {
    proptest::collection::vec(any::<u8>(), 0..4096).prop_map(move |tail| {
        let mut frame = sync.to_vec();
        frame.extend(tail);
        frame
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn random_dolby_frames_never_panic(frame in with_sync(&[0x0b, 0x77])) {
        let mut decoder = DolbyFrames::default();
        let mut output = vec![0.0f32; decoder.max_samples() * MAX_SPEAKERS];
        let _ = decoder.read_frame(&frame);
        let _ = decoder.decode(&frame, &mut output);
    }

    #[test]
    fn random_dts_frames_never_panic(frame in with_sync(&[0x7f, 0xfe, 0x80, 0x01])) {
        let mut decoder = DtsFrames::default();
        let mut output = vec![0.0f32; decoder.max_samples() * MAX_SPEAKERS];
        let _ = decoder.read_frame(&frame);
        let _ = decoder.decode(&frame, &mut output);
    }

    /// Bitfehler irgendwo in einem echten Strom, ohne die Pruefsumme zu
    /// reparieren, dazu ein abgeschnittenes Ende.
    #[test]
    fn flipped_bits_in_real_streams_never_panic(
        dts in any::<bool>(),
        flips in proptest::collection::vec(any::<prop::sample::Index>(), 1..16),
        cut in any::<prop::sample::Index>(),
    ) {
        let (name, mut decoder): (_, Box<dyn FrameDecoder>) = if dts {
            ("surround-51.dts", Box::new(DtsFrames::default()))
        } else {
            ("surround-51.eac3", Box::new(DolbyFrames::default()))
        };
        let mut stream = fixture(name);
        stream.truncate(stream.len().min(64 * 1024));
        for flip in &flips {
            let bit = flip.index(stream.len() * 8);
            stream[bit / 8] ^= 0x80 >> (bit % 8);
        }
        let end = cut.index(stream.len()) + 1;
        decode_stream(decoder.as_mut(), &stream[..end]);
    }
}
