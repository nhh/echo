//! H.264 mit rusty_h264: Constrained Baseline, ohne Lookahead, ein Bild
//! hinein, ein Paket heraus, ohne Verzoegerung (echo-234).

use rusty_h264::{Decoder, EncodeError, Encoder, EncoderConfig, YuvPlanes, set_turbo};

use super::convert::{I420, i420_planes_to_bgra_into};
use super::quality::{KEYFRAME_INTERVAL, VideoSize, bitrate};

/// Reserve ueber dem Worst-Case-Rohbild (`w * h * 3 / 2`) fuer SPS/PPS/Slice-Kopf.
const ENCODE_SCRATCH_MARGIN: usize = 4096;
const MIN_ENCODE_SCRATCH: usize = 64 * 1024;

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
/// einen neuen Encoder. Haelt einen einmalig allokierten Ausgabepuffer, damit
/// `encode_borrowed` je Bild keine Heap-Allokation ausloest.
pub struct VideoEncoder {
    encoder: Encoder,
    size: VideoSize,
    fps: u32,
    scratch: Vec<u8>,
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
        let scratch_len = (width * height * 3 / 2).max(MIN_ENCODE_SCRATCH) + ENCODE_SCRATCH_MARGIN;
        Ok(Self {
            encoder,
            size,
            fps,
            scratch: vec![0u8; scratch_len],
        })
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

    /// Kodiert `picture` ohne neue Heap-Allokation in den internen Puffer und
    /// liefert die Annex-B-Bytes samt Keyframe-Flag.
    pub fn encode_borrowed(&mut self, picture: &I420) -> Result<(&[u8], bool), VideoError> {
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
        let len = match self.encoder.encode_into(&planes, &mut self.scratch) {
            Ok(len) => len,
            Err(EncodeError::BufferTooSmall { needed }) => {
                self.scratch.resize(needed + ENCODE_SCRATCH_MARGIN, 0);
                return Err(VideoError::Encode(format!(
                    "encode scratch grown to {needed} bytes"
                )));
            }
            Err(err) => return Err(VideoError::Encode(err.to_string())),
        };
        let data = &self.scratch[..len];
        let keyframe = is_keyframe(data);
        Ok((data, keyframe))
    }

    pub fn encode(&mut self, picture: &I420) -> Result<EncodedPicture, VideoError> {
        let (data, keyframe) = self.encode_borrowed(picture)?;
        Ok(EncodedPicture {
            data: data.to_vec(),
            keyframe,
        })
    }
}

/// NAL-Typen 1..=5 sind VCL-Slices; 5 ist IDR.
const NAL_VCL_MIN: u8 = 1;
const NAL_IDR: u8 = 5;
const NAL_TYPE_MASK: u8 = 0x1f;

/// Ob die Access Unit ein IDR enthaelt. Stoppt am ersten VCL-Slice-NAL, statt
/// bei P-Frames die gesamte Nutzlast linear zu scannen.
#[must_use]
pub fn is_keyframe(annex_b: &[u8]) -> bool {
    let mut i = 0;
    while i + 3 < annex_b.len() {
        if annex_b[i] == 0 && annex_b[i + 1] == 0 && annex_b[i + 2] == 1 {
            let nal_type = annex_b[i + 3] & NAL_TYPE_MASK;
            if nal_type == NAL_IDR {
                return true;
            }
            if (NAL_VCL_MIN..NAL_IDR).contains(&nal_type) {
                return false;
            }
            i += 4;
            continue;
        }
        i += 1;
    }
    false
}

/// Ob die H.265-Access-Unit ein IRAP-Bild (BLA/IDR/CRA, NAL-Typen 16..=21)
/// enthaelt. Stoppt am ersten VCL-Slice-NAL, genau wie [`is_keyframe`].
#[must_use]
pub fn is_keyframe_h265(annex_b: &[u8]) -> bool {
    const H265_IRAP_MIN: u8 = 16;
    const H265_IRAP_MAX: u8 = 21;
    const H265_VCL_MAX: u8 = 31;

    let mut i = 0;
    while i + 3 < annex_b.len() {
        if annex_b[i] == 0 && annex_b[i + 1] == 0 && annex_b[i + 2] == 1 {
            let nal_type = (annex_b[i + 3] >> 1) & 0x3f;
            if (H265_IRAP_MIN..=H265_IRAP_MAX).contains(&nal_type) {
                return true;
            }
            if nal_type <= H265_VCL_MAX {
                return false;
            }
            i += 4;
            continue;
        }
        i += 1;
    }
    false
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
    /// Eine Access Unit; ein Bild, wenn eins fertig ist. Gibt die YUV-Ebenen
    /// direkt an den Decoder zurueck (`recycle_frame`), damit dieser je Bild
    /// nicht neu allokiert.
    pub fn decode(&mut self, annex_b: &[u8]) -> Result<Option<DecodedPicture>, VideoError> {
        let mut bgra = Vec::new();
        let Some((width, height)) = self.decode_into(annex_b, &mut bgra)? else {
            return Ok(None);
        };
        Ok(Some(DecodedPicture {
            width,
            height,
            bgra,
        }))
    }

    /// Dekodiert direkt in einen vorhandenen BGRA-Puffer und recycelt das
    /// YUV-Bild im Decoder.
    pub fn decode_into(
        &mut self,
        annex_b: &[u8],
        bgra: &mut Vec<u8>,
    ) -> Result<Option<(u32, u32)>, VideoError> {
        let Some(frame) = self
            .decoder
            .decode(annex_b)
            .map_err(|e| VideoError::Decode(e.to_string()))?
        else {
            return Ok(None);
        };
        let width = u32::try_from(frame.width).unwrap_or(u32::MAX);
        let height = u32::try_from(frame.height).unwrap_or(u32::MAX);
        i420_planes_to_bgra_into(
            frame.width,
            frame.height,
            &frame.y,
            &frame.u,
            &frame.v,
            bgra,
        );
        self.decoder.recycle_frame(frame);
        Ok(Some((width, height)))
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
        // SPS + PPS + IDR wird erkannt, P-Slice stoppt sofort vor der Nutzlast.
        assert!(is_keyframe(&[
            0, 0, 0, 1, 0x67, 1, 2, 0, 0, 0, 1, 0x68, 3, 0, 0, 1, 0x65, 9
        ]));
        assert!(!is_keyframe(&[0, 0, 1, 0x41, 0, 0, 1, 0x65]));
        assert!(!is_keyframe(&[]));
    }

    #[test]
    fn h265_keyframe_detection_matches_irap_nal_types() {
        // TRAIL_R (type 1 => byte0 = 0x02)
        assert!(!is_keyframe_h265(&[0, 0, 1, 0x02, 0x01]));
        // IDR_W_RADL (type 19 => byte0 = 0x26)
        assert!(is_keyframe_h265(&[0, 0, 0, 1, 0x26, 0x01]));
        // VPS (32=0x40), SPS (33=0x42), PPS (34=0x44), CRA (21=0x2a)
        assert!(is_keyframe_h265(&[
            0, 0, 0, 1, 0x40, 0x01, 0, 0, 0, 1, 0x42, 0x01, 0, 0, 0, 1, 0x44, 0x01, 0, 0, 0, 1,
            0x2a, 0x01,
        ]));
        // Non-IRAP VCL vor IDR => stoppt am ersten VCL
        assert!(!is_keyframe_h265(&[
            0, 0, 1, 0x02, 0x01, 0, 0, 1, 0x26, 0x01
        ]));
        assert!(!is_keyframe_h265(&[]));
    }

    #[test]
    fn encode_borrowed_and_decode_into_reuse_buffers() {
        let mut sender = VideoEncoder::new(SIZE, 30).unwrap();
        let mut viewer = VideoDecoder::default();
        let mut bgra = Vec::new();
        let mut first_ptr = None;
        for i in 0..4 {
            let (au, kf) = sender.encode_borrowed(&picture(i)).unwrap();
            assert_eq!(kf, i == 0);
            let dims = viewer.decode_into(au, &mut bgra).unwrap().unwrap();
            assert_eq!(dims, (SIZE.width, SIZE.height));
            assert_eq!(bgra.len(), (SIZE.width * SIZE.height * 4) as usize);
            match first_ptr {
                None => first_ptr = Some(bgra.as_ptr()),
                Some(ptr) => assert_eq!(bgra.as_ptr(), ptr),
            }
        }
    }
}
