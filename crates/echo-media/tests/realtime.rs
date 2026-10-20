//! Die Audio-Threads allokieren nicht und geben nichts frei (CLAUDE.md 4,
//! echo-248). `assert_no_alloc` zaehlt jeden Aufruf des Allocators im
//! geprueften Abschnitt; der Allocator gilt nur fuer dieses Testprogramm.

use std::f32::consts::PI;
use std::sync::Arc;
use std::time::Instant;

use assert_no_alloc::{AllocDisabler, assert_no_alloc, reset_violation_count, violation_count};
use echo_media::dsp::{DeviceFormat, SampleFormat};
use echo_media::voice::{
    CaptureHost, CapturePipeline, CaptureSettings, CodecError, Cue, FRAME_SAMPLES,
    MAX_PACKET_BYTES, MUSIC_BITRATE, Opus, PlaybackPipeline, StreamKind, VOICE_BITRATE, VoiceCodec,
    cue_player, music_mixer, voice_mixer,
};

#[global_allocator]
static ALLOCATOR: AllocDisabler = AllocDisabler;

/// Wie oft `section` den Allocator gerufen hat. Der Zaehler ist je Thread.
fn allocations(section: impl FnOnce()) -> u32 {
    reset_violation_count();
    assert_no_alloc(section);
    violation_count()
}

#[allow(clippy::cast_precision_loss)]
fn packets(kind: StreamKind, bitrate: u32, frames: usize) -> Result<Vec<Vec<u8>>, CodecError> {
    let mut encoder = Opus.encoder(kind, bitrate)?;
    let channels = kind.channels();
    let mut packet = [0u8; MAX_PACKET_BYTES];
    (0..frames)
        .map(|f| {
            let pcm: Vec<f32> = (0..kind.frame_values())
                .map(|i| {
                    let t = (f * FRAME_SAMPLES + i / channels) as f32 / 48_000.0;
                    0.3 * (2.0 * PI * 440.0 * t).sin()
                })
                .collect();
            let len = encoder.encode(&pcm, &mut packet)?;
            Ok(packet[..len].to_vec())
        })
        .collect()
}

fn stereo_48k() -> DeviceFormat {
    DeviceFormat {
        sample_rate: 48_000,
        channels: 2,
        sample: SampleFormat::F32,
    }
}

#[test]
fn playing_voice_music_and_cues_does_not_allocate() {
    let voice_packets = packets(StreamKind::Voice, VOICE_BITRATE, 300).unwrap();
    let music_packets = packets(StreamKind::Music, MUSIC_BITRATE, 300).unwrap();
    let (mut voice_input, voice) = voice_mixer(Arc::new(Opus));
    let (mut music_input, music) = music_mixer(Arc::new(Opus), None);
    let (mut cues, cue_mixer) = cue_player();
    // 44,1 kHz, damit auch der Resampler mitlaeuft.
    let format = DeviceFormat {
        sample_rate: 44_100,
        ..stereo_48k()
    };
    let mut playback = PlaybackPipeline::new(voice, music, cue_mixer, format);
    let mut device = vec![0u8; 441 * format.block_align()];

    let mut total = 0;
    for (sequence, (voice, music)) in (0u16..).zip(voice_packets.iter().zip(&music_packets)) {
        voice_input.push(1, sequence, voice).unwrap();
        voice_input.push(2, sequence, voice).unwrap();
        music_input.push(3, sequence, music, 0).unwrap();
        if sequence % 50 == 0 {
            cues.play(Cue::Join, Instant::now());
        }
        total += allocations(|| {
            playback.render(&mut device);
        });
    }
    voice_input.end(1, 300);
    total += allocations(|| {
        for _ in 0..10 {
            playback.render(&mut device);
        }
    });

    assert_eq!(total, 0, "Render-Pfad hat {total}-mal allokiert");
}

/// Ein Host, der nur zaehlt; Senden darf auf dem Aufnahme-Thread nichts
/// anlegen.
struct Counter {
    start: Instant,
    sent: usize,
}

impl CaptureHost for Counter {
    fn is_connected(&self) -> bool {
        true
    }

    fn push_to_talk(&self) -> bool {
        false
    }

    fn now(&self) -> Instant {
        self.start
    }

    fn send_voice(&mut self, _opus: &[u8]) {
        self.sent += 1;
    }
}

#[test]
fn capturing_does_not_allocate() {
    for noise_suppression in [false, true] {
        let format = DeviceFormat {
            sample_rate: 44_100,
            channels: 2,
            sample: SampleFormat::I16,
        };
        let settings = CaptureSettings {
            noise_suppression,
            ..CaptureSettings::default()
        };
        let mut capture = CapturePipeline::new(&Opus, format, settings).unwrap();
        let mut host = Counter {
            start: Instant::now(),
            sent: 0,
        };
        #[allow(clippy::cast_possible_truncation)]
        let block: Vec<u8> = (0..441u16)
            .flat_map(|i| {
                let v = ((f32::from(i) * 0.0627).sin() * 9000.0) as i16;
                [v.to_le_bytes(), v.to_le_bytes()].concat()
            })
            .collect();

        // Der Encoder legt beim ersten Wechsel zwischen SILK und CELT Puffer an.
        for _ in 0..20 {
            capture.push_device(&block, &mut host).unwrap();
        }
        let total = allocations(|| {
            for _ in 0..200 {
                capture.push_device(&block, &mut host).unwrap();
            }
        });

        assert!(host.sent > 0);
        assert_eq!(total, 0, "Aufnahme (RNNoise {noise_suppression}) allokiert");
    }
}

/// Die bekannte Grenze von rusty-opus 1.0.2 (echo-248): FEC und Schaetzung
/// im Hybrid-Modus allokieren im Crate. Faellt dieser Test, hat das Crate
/// es behoben, und der Hinweis in `voice/codec.rs` kann weg.
#[test]
fn gaps_still_allocate_inside_rusty_opus() {
    let voice_packets = packets(StreamKind::Voice, VOICE_BITRATE, 100).unwrap();
    let (mut input, mut mixer) = voice_mixer(Arc::new(Opus));
    let mut stereo = vec![0f32; FRAME_SAMPLES * 2];
    for (sequence, packet) in (0u16..).zip(&voice_packets).take(40) {
        input.push(1, sequence, packet).unwrap();
        mixer.read(&mut stereo);
    }

    // 40 fehlt, 41 ist da: aus dessen FEC wiederherstellen.
    input.push(1, 41, &voice_packets[41]).unwrap();
    let recover = allocations(|| {
        for _ in 0..3 {
            mixer.read(&mut stereo);
        }
    });
    // Danach kommt nichts mehr: schaetzen.
    let conceal = allocations(|| {
        for _ in 0..3 {
            mixer.read(&mut stereo);
        }
    });

    assert!(recover > 0 && conceal > 0, "FEC {recover}, PLC {conceal}");
}
