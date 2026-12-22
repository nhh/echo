//! Ein Standbild aus einem Video, fuer die Vorschau vor dem Abspielen
//! (echo-386).

use std::path::Path;
use std::time::Duration;

use super::{CinemaError, CinemaVideoDecoder, MediaFile, MediaInfo, MediaPacket};
use crate::video::{I420, VideoQuality, VideoSize};

/// Von hier kommt das Bild; ganz am Anfang ist oft alles schwarz.
const STILL_AT: Duration = Duration::from_secs(1);
/// Spaetestens nach so vielen Bildpaketen gilt, was bis dahin da ist: ein
/// Standbild ist keine lange Suche wert.
const MAX_PACKETS: usize = 240;

/// Spuren und Standbild einer Datei, hoechstens so gross wie `quality`.
/// Scheitert, wenn der Player das Video nicht abspielen koennte.
pub fn still(path: &Path, quality: VideoQuality) -> Result<(MediaInfo, I420), CinemaError> {
    let mut media = MediaFile::open(path)?;
    let info = media.info().clone();
    let target = quality.fit(VideoSize {
        width: info.video.width.max(2),
        height: info.video.height.max(2),
    });
    let mut decoder = CinemaVideoDecoder::new(&info.video, target)?;
    let wanted = STILL_AT.min(Duration::from_millis(info.duration_ms / 2));
    let wanted_ms = u64::try_from(wanted.as_millis()).unwrap_or(0);
    let mut last = None;
    let mut packets = 0;
    while packets < MAX_PACKETS {
        match media.next_packet()? {
            Some(MediaPacket::Video {
                pts_ms,
                keyframe,
                data,
            }) => {
                packets += 1;
                decoder.push(&data, pts_ms, keyframe)?;
            }
            Some(MediaPacket::Audio { .. }) => continue,
            None => break,
        }
        while let Some(frame) = decoder.next_frame() {
            if frame.pts_ms >= wanted_ms {
                return Ok((info, frame.picture));
            }
            last = Some(frame.picture);
        }
    }
    decoder.flush();
    while let Some(frame) = decoder.next_frame() {
        last = Some(frame.picture);
    }
    last.map(|picture| (info, picture))
        .ok_or_else(|| CinemaError::Codec("no picture".into()))
}
