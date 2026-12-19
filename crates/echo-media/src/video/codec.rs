//! H.264 mit rusty_h264: Constrained Baseline, ohne Lookahead, ein Bild
//! hinein, ein Paket heraus, ohne Verzoegerung (echo-234).

use rusty_h264::{Decoder, Encoder, EncoderConfig, YuvPlanes, set_turbo};

use super::convert::{I420, i420_to_bgra};
use super::quality::{KEYFRAME_INTERVAL, VideoSize, bitrate};

/// Was beim Kodieren oder Dekodieren schiefgeht.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum VideoError {
    #[error("video encode: {0}")]
    Encode(String),
    #[error("video decode: {0}")]
    Decode(String),
}

/// Ein kodiertes Bild: eine Access Unit in Annex B.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodedPicture {
    pub data: Vec<u8>,
    /// Ein IDR mit SPS und PPS; damit kann ein Zuschauer anfangen.
    pub keyframe: bool,
}

/// Der Encoder fuer eine feste Groesse und Rate. Eine neue Groesse braucht
/// einen neuen Encoder.
pub struct VideoEncoder {
    encoder: Encoder,
    size: VideoSize,
    fps: u32,
}

impl std::fmt::Debug for VideoEncoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VideoEncoder")
            .field("size", &self.size)
            .field("fps", &self.fps)
            .finish_non_exhaustive()
    }
}

impl VideoEncoder {
    pub fn new(size: VideoSize, fps: u32) -> Result<Self, VideoError> {
        let fps = fps.max(1);
        // P16x16-Fast-Partition (~1,8x schnellerer Echtzeit-Encode fuer 60-fps-Spiele).
        set_turbo(true);
        let (width, height) = (size.width as usize, size.height as usize);
        let mut config = EncoderConfig::baseline(width, height);
        let keyint = u32::try_from(KEYFRAME_INTERVAL.as_secs()).unwrap_or(u32::MAX) * fps;
        config.gop_size = keyint;
        config.min_keyint = keyint;
        #[allow(clippy::cast_precision_loss)]
        {
            config.framerate = fps as f32;
        }
        config.bitrate = bitrate(size, fps);
        let encoder = Encoder::new(config).map_err(|e| VideoError::Encode(e.to_string()))?;
        Ok(Self { encoder, size, fps })
    }

    #[must_use]
    pub fn size(&self) -> VideoSize {
        self.size
    }

    #[must_use]
    pub fn fps(&self) -> u32 {
        self.fps
    }

    /// Das naechste Bild wird ein Keyframe; ein Zuschauer kam dazu oder hat
    /// Bilder verloren.
    pub fn request_keyframe(&mut self) {
        self.encoder.request_keyframe();
    }

    pub fn encode(&mut self, picture: &I420) -> Result<EncodedPicture, VideoError> {
        let half = picture.width / 2;
        let planes = YuvPlanes {
            width: picture.width,
            height: picture.height,
            y: &picture.y,
            u: &picture.u,
            v: &picture.v,
            stride_y: picture.width,
            stride_c: half,
        };
        let data = self
            .encoder
            .encode_planes(&planes)
            .map_err(|e| VideoError::Encode(e.to_string()))?;
        let keyframe = is_keyframe(&data);
        Ok(EncodedPicture { data, keyframe })
    }
}

/// NAL-Typ 5 ist ein IDR-Slice.
const NAL_IDR: u8 = 5;
const NAL_TYPE_MASK: u8 = 0x1f;

/// Ob die Access Unit ein IDR enthaelt. Sucht die Startcodes 00 00 01.
#[must_use]
pub fn is_keyframe(annex_b: &[u8]) -> bool {
    annex_b
        .windows(4)
        .any(|w| w[..3] == [0, 0, 1] && w[3] & NAL_TYPE_MASK == NAL_IDR)
}

/// Ein dekodiertes Bild in BGRA, fertig fuer die Oberflaeche.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedPicture {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

/// Der Decoder eines Stroms.
pub struct VideoDecoder {
    decoder: Decoder,
}

impl std::fmt::Debug for VideoDecoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VideoDecoder").finish_non_exhaustive()
    }
}

impl Default for VideoDecoder {
    fn default() -> Self {
        Self {
            decoder: Decoder::new(),
        }
    }
}

impl VideoDecoder {
    /// Eine Access Unit; ein Bild, wenn eins fertig ist.
    pub fn decode(&mut self, annex_b: &[u8]) -> Result<Option<DecodedPicture>, VideoError> {
        let Some(frame) = self
            .decoder
            .decode(annex_b)
            .map_err(|e| VideoError::Decode(e.to_string()))?
        else {
            return Ok(None);
        };
        let picture = I420 {
            width: frame.width,
            height: frame.height,
            y: frame.y,
            u: frame.u,
            v: frame.v,
        };
        Ok(Some(DecodedPicture {
            width: u32::try_from(picture.width).unwrap_or(u32::MAX),
            height: u32::try_from(picture.height).unwrap_or(u32::MAX),
            bgra: i420_to_bgra(&picture),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::video::{Bgra, bgra_to_i420};

    const SIZE: VideoSize = VideoSize {
        width: 64,
        height: 48,
    };

    /// Ein Verlauf, der sich je Bild verschiebt.
    fn picture(shift: u32) -> I420 {
        let mut data = Vec::new();
        for y in 0..SIZE.height {
            for x in 0..SIZE.width {
                #[allow(clippy::cast_possible_truncation)]
                data.extend([((x + shift) * 4) as u8, (y * 5) as u8, 128, 255]);
            }
        }
        let mut out = I420::black(SIZE.width as usize, SIZE.height as usize);
        bgra_to_i420(
            &Bgra {
                width: SIZE.width,
                height: SIZE.height,
                data: &data,
            },
            &mut out,
        );
        out
    }

    #[test]
    fn pictures_go_through_encoder_and_decoder() {
        let mut sender = VideoEncoder::new(SIZE, 30).unwrap();
        let mut viewer = VideoDecoder::default();
        let mut shown = 0;
        for i in 0..5 {
            let encoded = sender.encode(&picture(i)).unwrap();
            assert_eq!(encoded.keyframe, i == 0, "nur das erste ist IDR");
            if let Some(decoded) = viewer.decode(&encoded.data).unwrap() {
                assert_eq!((decoded.width, decoded.height), (SIZE.width, SIZE.height));
                assert_eq!(decoded.bgra.len(), (SIZE.width * SIZE.height * 4) as usize);
                shown += 1;
            }
        }
        assert_eq!(shown, 5);
        assert_eq!(sender.size(), SIZE);
        assert!(format!("{sender:?}{viewer:?}").contains("VideoEncoder"));
    }

    #[test]
    fn a_requested_keyframe_comes_with_the_next_picture() {
        let mut sender = VideoEncoder::new(SIZE, 30).unwrap();
        sender.encode(&picture(0)).unwrap();
        assert!(!sender.encode(&picture(1)).unwrap().keyframe);
        sender.request_keyframe();
        assert!(sender.encode(&picture(2)).unwrap().keyframe);
    }

    #[test]
    fn garbage_is_not_a_picture() {
        let mut viewer = VideoDecoder::default();
        assert!(!matches!(
            viewer.decode(&[0, 0, 1, 0x65, 1, 2, 3]),
            Ok(Some(_))
        ));
        assert!(!is_keyframe(&[0, 0, 1, 0x41]));
        assert!(is_keyframe(&[0, 0, 0, 1, 0x65]));
    }
}
