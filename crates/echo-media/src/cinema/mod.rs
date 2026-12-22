//! Gemeinsames Kino in reinem Rust: Demuxen von MKV/MP4, Video-Dekodierung
//! (H.264 und H.265 inkl. 10-Bit/HDR10), Audio-Dekodierung (AC-3, E-AC-3,
//! DTS Core, AAC, MP3, FLAC, Vorbis, ALAC, Opus, PCM), 5.1->Stereo-Downmix,
//! 48-kHz-Resampling, einheitliches H.264/Opus-Ausgabeformat und `FilmClock`.

mod audio;
mod block_reader;
mod clock;
mod container;
mod mkv;
mod nal;
mod rotation;
mod still;
mod video;

pub use audio::{CinemaAudioPipeline, EncodedAudioFrame, downmix_by_count, downmix_to_stereo};
pub use block_reader::MediaSource;
pub use clock::{FilmClock, stamp};
pub use container::MediaFile;
pub use nal::{NalConfig, parse_avcc, parse_hvcc, split_annex_b, split_nals, write_annex_b};
pub use rotation::Rotation;
pub use still::still;
pub use video::{
    CinemaVideoDecoder, CinemaVideoTranscoder, DecodedVideoFrame, TranscodedVideoFrame,
    build_pq_sdr_lut, is_closed_idr_packet, nal_length_size, scale_i420_u8,
};

/// Fehler beim Oeffnen, Demuxen oder Transkodieren einer Filmdatei.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CinemaError {
    #[error("file error: {0}")]
    Io(String),
    #[error("container error: {0}")]
    Container(String),
    #[error("codec error: {0}")]
    Codec(String),
    #[error("unsupported media: {0}")]
    Unsupported(String),
}

/// Unterstuetzte Quell-Videocodecs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoCodec {
    H264,
    H265,
}

/// Farbraum-Uebertragungskurve der Videospur (fuer HDR10 -> SDR).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColorTransfer {
    #[default]
    Sdr,
    Hdr10Pq,
}

/// Unterstuetzte Quell-Audiocodecs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioCodec {
    Ac3,
    Eac3,
    Dts,
    Opus,
    Aac,
    Mp3,
    Flac,
    Vorbis,
    Alac,
    PcmS16Le,
    PcmS24Le,
    PcmF32Le,
}

impl AudioCodec {
    /// Kurzer Name fuer die Tonspur-Auswahl in der Oberflaeche.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Ac3 => "AC-3",
            Self::Eac3 => "E-AC-3",
            Self::Dts => "DTS",
            Self::Opus => "Opus",
            Self::Aac => "AAC",
            Self::Mp3 => "MP3",
            Self::Flac => "FLAC",
            Self::Vorbis => "Vorbis",
            Self::Alac => "ALAC",
            Self::PcmS16Le | Self::PcmS24Le | Self::PcmF32Le => "PCM",
        }
    }
}

/// Metadaten der Videospur einer Filmdatei.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoTrackInfo {
    pub track_id: u32,
    pub codec: VideoCodec,
    /// So wie gezeigt, also nach der Drehung.
    pub width: u32,
    pub height: u32,
    pub rotation: Rotation,
    pub fps: u32,
    pub color: ColorTransfer,
    pub extradata: Vec<u8>,
}

/// Metadaten einer Tonspur einer Filmdatei.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioTrackInfo {
    pub track_id: u32,
    pub codec: AudioCodec,
    pub language: Option<String>,
    pub title: Option<String>,
    pub channels: u16,
    pub sample_rate: u32,
    pub extradata: Vec<u8>,
}

impl AudioTrackInfo {
    /// Lesbare Bezeichnung fuer das Spurmenue, etwa `"Deutsch · DTS 5.1"`.
    #[must_use]
    pub fn display_label(&self) -> String {
        let mut parts = Vec::new();
        if let Some(title) = self.title.as_deref().filter(|s| !s.trim().is_empty()) {
            parts.push(title.trim().to_owned());
        } else if let Some(lang) = self.language.as_deref().filter(|s| !s.trim().is_empty()) {
            parts.push(lang.trim().to_uppercase());
        }
        let layout = match self.channels {
            1 => "Mono",
            2 => "Stereo",
            6 => "5.1",
            8 => "7.1",
            n => return format!("{} · {n}ch", self.codec.label()),
        };
        parts.push(format!("{} {layout}", self.codec.label()));
        parts.join(" · ")
    }
}

/// Zusammenfassung aller Spuren einer geoeffneten Filmdatei.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaInfo {
    pub duration_ms: u64,
    pub video: VideoTrackInfo,
    pub audio_tracks: Vec<AudioTrackInfo>,
}

/// Ein gelesenes Paket aus dem Container.
#[derive(Debug, Clone)]
pub enum MediaPacket {
    Video {
        pts_ms: u64,
        keyframe: bool,
        data: Vec<u8>,
    },
    Audio {
        track_id: u32,
        pts_ms: u64,
        data: Vec<u8>,
    },
}
