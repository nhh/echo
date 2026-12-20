//! Ein kodiertes Videobild auf der Leitung (echo-49). Bilder gehen nicht
//! einzeln, sondern in einem einzigen geordneten unidirektionalen Stream:
//! QUIC sichert die Reihenfolge nur innerhalb eines Streams zu, und ein Bild,
//! das zu frueh oder gar nicht ankommt, zerlegt alles bis zum naechsten
//! Keyframe. Der Stream beginnt mit [`VideoFrame::STREAM_START`], danach
//! folgen Bilder mit je vier Byte Laenge davor. Gleiches Byte-Layout wie beim
//! C#-Vorgaenger:
//!
//! ```text
//! Byte 0       Art (3 = Video)
//! Byte 1..2    Absender-ID (vom Server gesetzt; der Client schickt 0)
//! Byte 3..6    laufende Nummer
//! Byte 7..10   Zeitstempel in ms
//! Byte 11      Merkmale, Bit 0 = Keyframe
//! Byte 12..13  Breite
//! Byte 14..15  Hoehe
//! Byte 16..    kodiertes Bild
//! ```
//!
//! Alle Zahlen little endian, die Laenge davor als i32 wie beim Vorgaenger.

use crate::{ProtocolError, Wire};

const HEADER_SIZE: usize = 16;
const LENGTH_PREFIX: usize = 4;
const KIND_VIDEO: u8 = 3;
const KEYFRAME_BIT: u8 = 1;
const CODEC_H265_BIT: u8 = 2;

/// Video-Codec einer kodierten Access Unit (in Byte 11 Bit 1 von [`VideoFrame`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum VideoCodec {
    #[default]
    H264,
    H265,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoFrame<'a> {
    pub sender: u16,
    pub sequence: u32,
    pub timestamp_ms: u32,
    pub keyframe: bool,
    pub codec: VideoCodec,
    pub width: u16,
    pub height: u16,
    pub payload: &'a [u8],
}

impl<'a> VideoFrame<'a> {
    pub const HEADER_SIZE: usize = HEADER_SIZE;

    /// Das erste Byte eines Videostreams; Ton beginnt mit seiner Art (1, 2),
    /// daran trennt der Empfaenger beides.
    pub const STREAM_START: u8 = 4;

    /// Vier Byte Laenge vor jedem Bild im Stream.
    pub const LENGTH_PREFIX: usize = LENGTH_PREFIX;

    #[must_use]
    pub fn size(&self) -> usize {
        Self::HEADER_SIZE + self.payload.len()
    }

    /// Kopf und Nutzlast in einen neuen Puffer.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(self.size());
        self.write_into(&mut bytes);
        bytes
    }

    /// Ein Bild fuer den Stream: Laenge, Kopf, Nutzlast in einem Puffer und
    /// damit in einem Schreibvorgang (echo-74).
    #[must_use]
    pub fn pack_for_stream(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(Self::LENGTH_PREFIX + self.size());
        // Ein Bild ist hoechstens `Wire::MAX_VIDEO_FRAME_BYTES` gross; mehr
        // nimmt kein Empfaenger an, die Saettigung ist also nie zu sehen.
        let length = i32::try_from(self.size()).unwrap_or(i32::MAX);
        bytes.extend_from_slice(&length.to_le_bytes());
        self.write_into(&mut bytes);
        bytes
    }

    fn write_into(&self, bytes: &mut Vec<u8>) {
        bytes.push(KIND_VIDEO);
        bytes.extend_from_slice(&self.sender.to_le_bytes());
        bytes.extend_from_slice(&self.sequence.to_le_bytes());
        bytes.extend_from_slice(&self.timestamp_ms.to_le_bytes());
        let mut flags = 0u8;
        if self.keyframe {
            flags |= KEYFRAME_BIT;
        }
        if self.codec == VideoCodec::H265 {
            flags |= CODEC_H265_BIT;
        }
        bytes.push(flags);
        bytes.extend_from_slice(&self.width.to_le_bytes());
        bytes.extend_from_slice(&self.height.to_le_bytes());
        bytes.extend_from_slice(self.payload);
    }

    /// Liest ein Bild ohne Laenge davor, ohne die Nutzlast zu kopieren. Ein
    /// Bild ohne Nutzlast ist keines.
    pub fn parse(bytes: &'a [u8]) -> Result<Self, ProtocolError> {
        if bytes.len() > Wire::MAX_VIDEO_FRAME_BYTES {
            return Err(ProtocolError::TooLarge(bytes.len()));
        }
        let (header, payload) = bytes
            .split_first_chunk::<HEADER_SIZE>()
            .filter(|(_, payload)| !payload.is_empty())
            .ok_or(ProtocolError::ShortVideoFrame(bytes.len()))?;
        if header[0] != KIND_VIDEO {
            return Err(ProtocolError::UnknownFrameKind(header[0]));
        }
        Ok(Self {
            sender: u16::from_le_bytes([header[1], header[2]]),
            sequence: u32::from_le_bytes([header[3], header[4], header[5], header[6]]),
            timestamp_ms: u32::from_le_bytes([header[7], header[8], header[9], header[10]]),
            keyframe: header[11] & KEYFRAME_BIT != 0,
            codec: if header[11] & CODEC_H265_BIT != 0 {
                VideoCodec::H265
            } else {
                VideoCodec::H264
            },
            width: u16::from_le_bytes([header[12], header[13]]),
            height: u16::from_le_bytes([header[14], header[15]]),
            payload,
        })
    }

    /// Die Laenge aus den vier Byte vor einem Bild; `None`, wenn sie kein
    /// Bild sein kann. Dann ist der Stream nicht mehr zu lesen.
    #[must_use]
    pub fn body_length(prefix: [u8; LENGTH_PREFIX]) -> Option<usize> {
        usize::try_from(i32::from_le_bytes(prefix))
            .ok()
            .filter(|&length| length > 0 && length <= Wire::MAX_VIDEO_FRAME_BYTES + HEADER_SIZE)
    }

    /// Der Server setzt den Absender ein (die Kennung des Streams), bevor er
    /// das Bild weiterreicht.
    pub fn stamp_sender(bytes: &mut [u8], sender: u16) -> Result<(), ProtocolError> {
        let len = bytes.len();
        let id = bytes
            .get_mut(1..3)
            .ok_or(ProtocolError::ShortVideoFrame(len))?;
        id.copy_from_slice(&sender.to_le_bytes());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn frame(payload: &[u8]) -> VideoFrame<'_> {
        VideoFrame {
            sender: 0x0102,
            sequence: 0x0304_0506,
            timestamp_ms: 0x0708_090a,
            keyframe: true,
            codec: VideoCodec::H264,
            width: 1280,
            height: 720,
            payload,
        }
    }

    #[test]
    fn layout_matches_the_csharp_version() {
        assert_eq!(
            frame(&[0xaa]).to_bytes(),
            [
                3, 0x02, 0x01, 0x06, 0x05, 0x04, 0x03, 0x0a, 0x09, 0x08, 0x07, 1, 0x00, 0x05, 0xd0,
                0x02, 0xaa
            ]
        );
    }

    #[test]
    fn stream_packing_puts_the_length_first() {
        let packed = frame(b"h264").pack_for_stream();
        let prefix = [packed[0], packed[1], packed[2], packed[3]];
        assert_eq!(VideoFrame::body_length(prefix), Some(20));
        assert_eq!(&packed[4..], frame(b"h264").to_bytes());
    }

    #[test]
    fn rejects_short_foreign_and_oversized_frames() {
        assert!(matches!(
            VideoFrame::parse(&[3; 16]),
            Err(ProtocolError::ShortVideoFrame(16))
        ));
        assert!(matches!(
            VideoFrame::parse(&[2; 17]),
            Err(ProtocolError::UnknownFrameKind(2))
        ));
        let huge = vec![3; Wire::MAX_VIDEO_FRAME_BYTES + 1];
        assert!(matches!(
            VideoFrame::parse(&huge),
            Err(ProtocolError::TooLarge(_))
        ));
        let mut plain = [3; 17];
        plain[11] = 0;
        assert!(!VideoFrame::parse(&plain).unwrap().keyframe);
    }

    #[test]
    fn rejects_impossible_lengths() {
        assert_eq!(VideoFrame::body_length(0i32.to_le_bytes()), None);
        assert_eq!(VideoFrame::body_length((-5i32).to_le_bytes()), None);
        let too_long = i32::try_from(Wire::MAX_VIDEO_FRAME_BYTES + HEADER_SIZE + 1).unwrap();
        assert_eq!(VideoFrame::body_length(too_long.to_le_bytes()), None);
    }

    #[test]
    fn server_stamps_the_sender() {
        let mut bytes = frame(b"x").to_bytes();
        VideoFrame::stamp_sender(&mut bytes, 42).unwrap();
        assert_eq!(VideoFrame::parse(&bytes).unwrap().sender, 42);
        assert!(VideoFrame::stamp_sender(&mut [3], 42).is_err());
    }

    proptest! {
        #[test]
        fn frames_round_trip(
            sender: u16,
            sequence: u32,
            timestamp_ms: u32,
            keyframe: bool,
            h265: bool,
            width: u16,
            height: u16,
            payload in proptest::collection::vec(any::<u8>(), 1..400),
        ) {
            let codec = if h265 { VideoCodec::H265 } else { VideoCodec::H264 };
            let frame = VideoFrame { sender, sequence, timestamp_ms, keyframe, codec, width, height, payload: &payload };
            let bytes = frame.to_bytes();
            prop_assert_eq!(VideoFrame::parse(&bytes).unwrap(), frame);
        }

        #[test]
        fn parsing_never_panics(bytes in proptest::collection::vec(any::<u8>(), 0..64)) {
            let _ = VideoFrame::parse(&bytes);
        }
    }
}
