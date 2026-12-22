//! Ganze Videodateien durch Demuxer und Decoder. Die Dateien sind klein und
//! mit ffmpeg aus Testbildern gemacht (`fixtures/video`).

#![allow(clippy::unwrap_used, clippy::panic)]

use std::fs::File;
use std::path::PathBuf;
use std::time::Duration;

use echo_media::cinema::{
    CinemaAudioPipeline, CinemaVideoDecoder, MediaFile, MediaPacket, VideoCodec, still,
};
use echo_media::video::{VideoQuality, VideoSize};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/video")
        .join(name)
}

/// Dekodiert alles und liefert (Bilder, Tonrahmen, Bildgroesse).
fn decode_all(media: &mut MediaFile) -> (usize, usize, (usize, usize)) {
    let info = media.info().clone();
    let size = VideoSize {
        width: info.video.width,
        height: info.video.height,
    };
    let mut video = CinemaVideoDecoder::new(&info.video, size).unwrap();
    let mut audio = CinemaAudioPipeline::new(&info.audio_tracks[0]).unwrap();
    let (mut pictures, mut sounds, mut shown) = (0, 0, (0, 0));
    let mut previous = None;
    loop {
        let packet = media.next_packet().unwrap();
        match &packet {
            Some(MediaPacket::Video {
                pts_ms,
                keyframe,
                data,
            }) => video.push(data, *pts_ms, *keyframe).unwrap(),
            Some(MediaPacket::Audio { pts_ms, data, .. }) => audio.push(data, *pts_ms).unwrap(),
            None => video.flush(),
        }
        while let Some(frame) = video.next_frame() {
            assert!(previous.is_none_or(|p| p < frame.pts_ms), "Reihenfolge");
            previous = Some(frame.pts_ms);
            shown = (frame.picture.width, frame.picture.height);
            pictures += 1;
        }
        while audio.next_frame().is_some() {
            sounds += 1;
        }
        if packet.is_none() {
            return (pictures, sounds, shown);
        }
    }
}

#[test]
fn an_mp4_plays_from_any_source_and_seeks() {
    let file = File::open(fixture("quer.mp4")).unwrap();
    let mut media = MediaFile::read(Box::new(file)).unwrap();
    assert_eq!(media.info().video.codec, VideoCodec::H264);
    assert_eq!(media.info().duration_ms / 100, 20);
    let (pictures, sounds, size) = decode_all(&mut media);
    assert_eq!((pictures, size), (30, (160, 90)));
    assert!((95..=102).contains(&sounds), "{sounds} Rahmen zu 20 ms");

    media.seek(Duration::from_millis(1500)).unwrap();
    let Some(MediaPacket::Video {
        pts_ms, keyframe, ..
    }) = media.next_packet().unwrap()
    else {
        panic!("Bild erwartet");
    };
    assert!(keyframe);
    assert!((900..=1500).contains(&pts_ms), "{pts_ms}");
}

#[test]
fn an_mkv_with_h265_plays() {
    let mut media = MediaFile::open(&fixture("quer.mkv")).unwrap();
    assert_eq!(media.info().video.codec, VideoCodec::H265);
    let (pictures, sounds, size) = decode_all(&mut media);
    assert_eq!((pictures, size), (30, (160, 90)));
    assert!(sounds > 90);
}

#[test]
fn a_portrait_phone_video_stands_upright() {
    let mut media = MediaFile::open(&fixture("hochkant.mp4")).unwrap();
    assert_eq!(
        (media.info().video.width, media.info().video.height),
        (90, 160)
    );
    let (pictures, _, size) = decode_all(&mut media);
    assert_eq!((pictures, size), (30, (90, 160)));
}

#[test]
fn a_still_shows_the_video_and_refuses_what_cannot_play() {
    let (info, picture) = still(&fixture("quer.mp4"), VideoQuality::P480).unwrap();
    assert_eq!(info.audio_tracks.len(), 1);
    assert_eq!((picture.width, picture.height), (160, 90));
    let brightest = picture.y.iter().max().unwrap();
    assert!(*brightest > 100, "nicht schwarz");
    assert!(still(&fixture("README.md"), VideoQuality::P480).is_err());
}
