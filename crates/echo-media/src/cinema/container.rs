//! Container-Demuxer fuer MKV/WebM (`matroska-demuxer`) und MP4/M4V/MOV (`mp4`
//! plus eigener `stsd`-Scanner fuer `hvc1`/`hev1`/`hvcC`, `ac-3`, `ec-3`,
//! `Opus`, `fLaC` und `dtsc`).

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::time::Duration;

use matroska_demuxer::{
    MatroskaFile, TrackEntry, TrackType as MkvTrackType, TransferCharacteristics,
};
use mp4::{Mp4Reader, TrackType as Mp4TrackType};

use super::block_reader::{BlockReader, MediaSource};
use super::mkv::MkvStream;
use super::{
    AudioCodec, AudioTrackInfo, CinemaError, ColorTransfer, MediaInfo, MediaPacket, Rotation,
    VideoCodec, VideoTrackInfo,
};

/// EBML-Kopfkennung von Matroska/WebM.
const EBML_MAGIC: [u8; 4] = [0x1a, 0x45, 0xdf, 0xa3];
/// Standard-Bildrate, wenn ein Container keine Dauer je Frame angibt.
const FALLBACK_FPS: u32 = 24;

/// Geoeffnete Filmdatei (MKV oder MP4) mit einheitlicher Paket- und Seek-API.
pub struct MediaFile {
    info: MediaInfo,
    active_audio: Option<u32>,
    backend: Backend,
}

enum Backend {
    Mkv {
        stream: MkvStream<BlockReader>,
        scale_ns: u64,
        video_track: u64,
        audio_tracks: HashMap<u64, u32>,
    },
    Mp4 {
        reader: Box<Mp4Reader<BlockReader>>,
        video_track: u32,
        video_sample: u32,
        video_count: u32,
        video_scale: u32,
        audio_sample: HashMap<u32, (u32, u32, u32)>, // track_id -> (next_sample, count, scale)
    },
}

impl std::fmt::Debug for MediaFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MediaFile")
            .field("info", &self.info)
            .field("active_audio", &self.active_audio)
            .finish_non_exhaustive()
    }
}

impl MediaFile {
    /// Oeffnet eine lokale MKV- oder MP4-Datei und liest Spuren & Metadaten.
    pub fn open(path: &Path) -> Result<Self, CinemaError> {
        let file = File::open(path).map_err(|e| CinemaError::Io(e.to_string()))?;
        Self::read(Box::new(file))
    }

    /// Wie [`Self::open`], aus einer beliebigen Quelle, etwa einer Datei auf
    /// dem Server (echo-386).
    pub fn read(source: Box<dyn MediaSource>) -> Result<Self, CinemaError> {
        let mut raw = BlockReader::new(source).map_err(|e| CinemaError::Io(e.to_string()))?;
        let mut head = [0u8; 12];
        let n = raw
            .read(&mut head)
            .map_err(|e| CinemaError::Io(e.to_string()))?;
        raw.seek(SeekFrom::Start(0))
            .map_err(|e| CinemaError::Io(e.to_string()))?;

        if n >= 4 && head[..4] == EBML_MAGIC {
            open_mkv(raw)
        } else if n >= 8 && &head[4..8] == b"ftyp" {
            open_mp4(raw)
        } else {
            Err(CinemaError::Unsupported(
                "Nur MKV- und MP4-Dateien werden unterstuetzt.".into(),
            ))
        }
    }

    #[must_use]
    pub fn info(&self) -> &MediaInfo {
        &self.info
    }

    #[must_use]
    pub fn active_audio(&self) -> Option<u32> {
        self.active_audio
    }

    /// Waehlt eine andere Tonspur fuer die weitere Wiedergabe.
    pub fn select_audio(&mut self, track_id: u32) -> Option<&AudioTrackInfo> {
        if self
            .info
            .audio_tracks
            .iter()
            .any(|t| t.track_id == track_id)
        {
            self.active_audio = Some(track_id);
            self.info
                .audio_tracks
                .iter()
                .find(|t| t.track_id == track_id)
        } else {
            None
        }
    }

    /// Springt an die Schluesselstelle vor oder bei `target` und liefert die
    /// ungefaehre Zielzeit zurueck.
    pub fn seek(&mut self, target: Duration) -> Result<(), CinemaError> {
        match &mut self.backend {
            Backend::Mkv {
                stream, scale_ns, ..
            } => {
                let ns = u64::try_from(target.as_nanos()).unwrap_or(u64::MAX);
                let ts = ns / (*scale_ns).max(1);
                stream.seek(ts)
            }
            Backend::Mp4 {
                reader,
                video_track,
                video_sample,
                video_count,
                video_scale,
                audio_sample,
            } => {
                let target_ms = u64::try_from(target.as_millis()).unwrap_or(u64::MAX);
                *video_sample =
                    find_mp4_keyframe(reader, *video_track, *video_count, *video_scale, target_ms);
                for (&tid, (sample, count, scale)) in audio_sample.iter_mut() {
                    *sample = find_mp4_sample_at(reader, tid, *count, *scale, target_ms);
                }
                Ok(())
            }
        }
    }

    /// Liefert das naechste Video- oder aktive Audio-Paket; `Ok(None)` am Ende.
    pub fn next_packet(&mut self) -> Result<Option<MediaPacket>, CinemaError> {
        match &mut self.backend {
            Backend::Mkv {
                stream,
                scale_ns,
                video_track,
                audio_tracks,
            } => {
                let v_track = *video_track;
                let active = self.active_audio;
                let frame = stream.next_frame(|track| {
                    track == v_track
                        || audio_tracks
                            .get(&track)
                            .is_some_and(|&tid| active == Some(tid))
                })?;
                let Some(frame) = frame else {
                    return Ok(None);
                };
                let pts_ms = mkv_timestamp_ms(frame.timestamp_ticks, *scale_ns);
                if frame.track == v_track {
                    return Ok(Some(MediaPacket::Video {
                        pts_ms,
                        keyframe: frame.keyframe,
                        data: frame.data,
                    }));
                }
                if let Some(&tid) = audio_tracks.get(&frame.track) {
                    return Ok(Some(MediaPacket::Audio {
                        track_id: tid,
                        pts_ms,
                        data: frame.data,
                    }));
                }
                Ok(None)
            }
            Backend::Mp4 {
                reader,
                video_track,
                video_sample,
                video_count,
                video_scale,
                audio_sample,
            } => {
                let video_pts = next_mp4_pts(
                    reader,
                    *video_track,
                    *video_sample,
                    *video_count,
                    *video_scale,
                );
                let audio_pts = self.active_audio.and_then(|tid| {
                    let &(sample, count, scale) = audio_sample.get(&tid)?;
                    next_mp4_pts(reader, tid, sample, count, scale).map(|pts| (tid, pts))
                });
                let take_video = match (video_pts, audio_pts) {
                    (None, None) => return Ok(None),
                    (Some(_), None) => true,
                    (None, Some(_)) => false,
                    (Some(v), Some((_, a))) => v <= a,
                };
                if take_video {
                    let sample_id = *video_sample;
                    *video_sample += 1;
                    let sample = reader
                        .read_sample(*video_track, sample_id)
                        .map_err(|e| CinemaError::Container(format!("MP4 video: {e}")))?;
                    let Some(sample) = sample else {
                        return Ok(None);
                    };
                    let pts =
                        mp4_sample_pts_ms(sample.start_time, sample.rendering_offset, *video_scale);
                    Ok(Some(MediaPacket::Video {
                        pts_ms: pts,
                        keyframe: sample.is_sync,
                        data: sample.bytes.to_vec(),
                    }))
                } else if let Some((tid, _)) = audio_pts
                    && let Some((sample_id, _, scale)) = audio_sample.get_mut(&tid)
                {
                    let current = *sample_id;
                    *sample_id += 1;
                    let scale = *scale;
                    let sample = reader
                        .read_sample(tid, current)
                        .map_err(|e| CinemaError::Container(format!("MP4 audio: {e}")))?;
                    let Some(sample) = sample else {
                        return Ok(None);
                    };
                    let pts = mp4_sample_pts_ms(sample.start_time, sample.rendering_offset, scale);
                    Ok(Some(MediaPacket::Audio {
                        track_id: tid,
                        pts_ms: pts,
                        data: sample.bytes.to_vec(),
                    }))
                } else {
                    Ok(None)
                }
            }
        }
    }
}

// --- Matroska / WebM --------------------------------------------------------

fn open_mkv(mut reader: BlockReader) -> Result<MediaFile, CinemaError> {
    let (info, scale_ns, video_track_num, audio_map) = {
        let file = MatroskaFile::open(&mut reader)
            .map_err(|e| CinemaError::Container(format!("MKV: {e}")))?;
        let scale_ns = file.info().timestamp_scale().get();
        let duration_ms = file.info().duration().map_or(0, |d| {
            #[allow(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                clippy::cast_precision_loss
            )]
            {
                ((d * scale_ns as f64) / 1_000_000.0).max(0.0) as u64
            }
        });

        let mut video: Option<VideoTrackInfo> = None;
        let mut video_track_num = 0u64;
        let mut audio_tracks = Vec::new();
        let mut audio_map = HashMap::new();

        for track in file.tracks() {
            let num = track.track_number().get();
            let tid = u32::try_from(num).unwrap_or(u32::MAX);
            match track.track_type() {
                MkvTrackType::Video if video.is_none() => {
                    if let Some(info) = parse_mkv_video(track, tid) {
                        video_track_num = num;
                        video = Some(info);
                    }
                }
                MkvTrackType::Audio => {
                    if let Some(info) = parse_mkv_audio(track, tid) {
                        audio_map.insert(num, tid);
                        audio_tracks.push(info);
                    }
                }
                _ => {}
            }
        }

        let video = video.ok_or_else(|| {
            CinemaError::Unsupported(
                "Keine unterstuetzte H.264- oder H.265-Videospur gefunden.".into(),
            )
        })?;
        let info = MediaInfo {
            duration_ms,
            video,
            audio_tracks,
        };
        (info, scale_ns, video_track_num, audio_map)
    };

    let stream = MkvStream::new(reader, video_track_num)?;
    let active_audio = info.audio_tracks.first().map(|t| t.track_id);
    Ok(MediaFile {
        info,
        active_audio,
        backend: Backend::Mkv {
            stream,
            scale_ns,
            video_track: video_track_num,
            audio_tracks: audio_map,
        },
    })
}

fn parse_mkv_video(track: &TrackEntry, track_id: u32) -> Option<VideoTrackInfo> {
    let codec = match track.codec_id() {
        "V_MPEG4/ISO/AVC" => VideoCodec::H264,
        "V_MPEGH/ISO/HEVC" => VideoCodec::H265,
        _ => return None,
    };
    let v = track.video()?;
    let width = u32::try_from(v.pixel_width().get()).unwrap_or(1280);
    let height = u32::try_from(v.pixel_height().get()).unwrap_or(720);
    let fps = track
        .default_duration()
        .and_then(|ns| {
            #[allow(
                clippy::cast_precision_loss,
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss
            )]
            let r = (1_000_000_000.0 / ns.get() as f64).round() as u32;
            (r > 0).then_some(r.clamp(1, 60))
        })
        .unwrap_or(FALLBACK_FPS);
    let color = match v
        .colour()
        .and_then(matroska_demuxer::Colour::transfer_characteristics)
    {
        Some(TransferCharacteristics::Bt2100) => ColorTransfer::Hdr10Pq,
        _ => ColorTransfer::Sdr,
    };
    Some(VideoTrackInfo {
        track_id,
        codec,
        width,
        height,
        rotation: Rotation::None,
        fps,
        color,
        extradata: track.codec_private().unwrap_or(&[]).to_vec(),
    })
}

fn parse_mkv_audio(track: &TrackEntry, track_id: u32) -> Option<AudioTrackInfo> {
    let codec = match track.codec_id() {
        "A_AC3" => AudioCodec::Ac3,
        "A_EAC3" => AudioCodec::Eac3,
        "A_DTS" | "A_DTS/EXPRESS" | "A_DTS/LOSSLESS" => AudioCodec::Dts,
        "A_OPUS" => AudioCodec::Opus,
        id if id.starts_with("A_AAC") => AudioCodec::Aac,
        "A_MPEG/L3" => AudioCodec::Mp3,
        "A_FLAC" => AudioCodec::Flac,
        "A_VORBIS" => AudioCodec::Vorbis,
        "A_ALAC" => AudioCodec::Alac,
        "A_PCM/INT/LIT" => {
            let bits = track
                .audio()
                .and_then(matroska_demuxer::Audio::bit_depth)
                .map_or(16, std::num::NonZero::get);
            if bits == 24 {
                AudioCodec::PcmS24Le
            } else {
                AudioCodec::PcmS16Le
            }
        }
        "A_PCM/FLOAT/IEEE" => AudioCodec::PcmF32Le,
        _ => return None,
    };
    let a = track.audio();
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let sample_rate = a.map_or(48_000, |x| x.sampling_frequency().round() as u32);
    let channels = a.map_or(2, |x| u16::try_from(x.channels().get()).unwrap_or(2));
    let language = track
        .language_bcp47()
        .or_else(|| track.language())
        .map(str::to_owned);
    let title = track.name().map(str::to_owned);
    Some(AudioTrackInfo {
        track_id,
        codec,
        language,
        title,
        channels,
        sample_rate,
        extradata: track.codec_private().unwrap_or(&[]).to_vec(),
    })
}

fn mkv_timestamp_ms(timestamp: u64, scale_ns: u64) -> u64 {
    let ns = u128::from(timestamp) * u128::from(scale_ns);
    u64::try_from(ns / 1_000_000).unwrap_or(u64::MAX)
}

// --- MP4 / ISOBMFF ----------------------------------------------------------

/// Zusaetzliche Codec-Infos aus rohen `stsd`-Boxen, die `mp4 0.14` nicht
/// vollstaendig einliest (`hvc1`/`hvcC`, `ac-3`, `ec-3`, `Opus`, `fLaC`, `dtsc`, `colr`).
#[derive(Debug, Default)]
struct RawMp4TrackMeta {
    fourcc: [u8; 4],
    extradata: Vec<u8>,
    width: u32,
    height: u32,
    sample_rate: u32,
    channels: u16,
    color: ColorTransfer,
    rotation: Rotation,
}

fn open_mp4(mut raw: BlockReader) -> Result<MediaFile, CinemaError> {
    let size = raw.len();
    let extra = scan_mp4_stsd(&mut raw, size);
    raw.seek(SeekFrom::Start(0))
        .map_err(|e| CinemaError::Io(e.to_string()))?;

    let reader = Mp4Reader::read_header(raw, size)
        .map_err(|e| CinemaError::Container(format!("MP4: {e}")))?;
    let duration_ms = u64::try_from(reader.duration().as_millis()).unwrap_or(u64::MAX);

    let mut ids: Vec<u32> = reader.tracks().keys().copied().collect();
    ids.sort_unstable();

    let mut video: Option<(VideoTrackInfo, u32, u32)> = None;
    let mut audio_tracks = Vec::new();
    let mut audio_sample = HashMap::new();

    for tid in ids {
        let Some(track) = reader.tracks().get(&tid) else {
            continue;
        };
        let meta = extra.get(&tid);
        match track.track_type() {
            Ok(Mp4TrackType::Video) if video.is_none() => {
                if let Some(info) = parse_mp4_video(track, meta) {
                    video = Some((info, track.sample_count(), track.timescale()));
                }
            }
            Ok(Mp4TrackType::Audio) => {
                if let Some(info) = parse_mp4_audio(track, meta) {
                    audio_sample.insert(tid, (1, track.sample_count(), track.timescale()));
                    audio_tracks.push(info);
                }
            }
            _ => {}
        }
    }

    let (video, video_count, video_scale) = video.ok_or_else(|| {
        CinemaError::Unsupported("Keine unterstuetzte H.264- oder H.265-Videospur gefunden.".into())
    })?;
    let video_track = video.track_id;
    let active_audio = audio_tracks.first().map(|t| t.track_id);
    let info = MediaInfo {
        duration_ms,
        video,
        audio_tracks,
    };
    Ok(MediaFile {
        info,
        active_audio,
        backend: Backend::Mp4 {
            reader: Box::new(reader),
            video_track,
            video_sample: 1,
            video_count,
            video_scale,
            audio_sample,
        },
    })
}

fn parse_mp4_video(track: &mp4::Mp4Track, raw: Option<&RawMp4TrackMeta>) -> Option<VideoTrackInfo> {
    let codec = match raw.map(|r| &r.fourcc) {
        Some(b"avc1" | b"avc3") => VideoCodec::H264,
        Some(b"hvc1" | b"hev1") => VideoCodec::H265,
        _ => match track.media_type().ok()? {
            mp4::MediaType::H264 => VideoCodec::H264,
            mp4::MediaType::H265 => VideoCodec::H265,
            _ => return None,
        },
    };
    let width = raw
        .map(|r| r.width)
        .filter(|&w| w > 0)
        .unwrap_or_else(|| u32::from(track.width()));
    let height = raw
        .map(|r| r.height)
        .filter(|&h| h > 0)
        .unwrap_or_else(|| u32::from(track.height()));
    let fps = mp4_fps(track);
    let extradata = raw
        .map(|r| r.extradata.clone())
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| build_avcc_from_mp4_track(track));
    let color = raw.map_or(ColorTransfer::Sdr, |r| r.color);
    let rotation = raw.map_or(Rotation::None, |r| r.rotation);
    let (width, height) = rotation.turned((width, height));
    Some(VideoTrackInfo {
        track_id: track.track_id(),
        codec,
        width,
        height,
        rotation,
        fps,
        color,
        extradata,
    })
}

/// Berechnet die Bildrate aus Timescale und erstem `stts`-Eintrag, da
/// `Mp4Track::frame_rate()` grob auf ganze Zahlen abrundet (docs/techstack.md).
fn mp4_fps(track: &mp4::Mp4Track) -> u32 {
    let scale = f64::from(track.timescale());
    if let Some(first) = track.trak.mdia.minf.stbl.stts.entries.first()
        && first.sample_delta > 0
    {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let fps = (scale / f64::from(first.sample_delta)).round() as u32;
        if fps > 0 {
            return fps.clamp(1, 60);
        }
    }
    FALLBACK_FPS
}

fn build_avcc_from_mp4_track(track: &mp4::Mp4Track) -> Vec<u8> {
    let Some(entry) = &track.trak.mdia.minf.stbl.stsd.avc1 else {
        return Vec::new();
    };
    let cfg = &entry.avcc;
    let mut out = vec![
        1,
        cfg.avc_profile_indication,
        cfg.profile_compatibility,
        cfg.avc_level_indication,
        0xfc | (cfg.length_size_minus_one & 0x03),
        0xe0 | (u8::try_from(cfg.sequence_parameter_sets.len()).unwrap_or(0) & 0x1f),
    ];
    for sps in &cfg.sequence_parameter_sets {
        let len = u16::try_from(sps.bytes.len()).unwrap_or(u16::MAX);
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(&sps.bytes);
    }
    out.push(u8::try_from(cfg.picture_parameter_sets.len()).unwrap_or(0));
    for pps in &cfg.picture_parameter_sets {
        let len = u16::try_from(pps.bytes.len()).unwrap_or(u16::MAX);
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(&pps.bytes);
    }
    out
}

fn parse_mp4_audio(track: &mp4::Mp4Track, raw: Option<&RawMp4TrackMeta>) -> Option<AudioTrackInfo> {
    let codec = match raw.map(|r| &r.fourcc) {
        Some(b"mp4a") => AudioCodec::Aac,
        Some(b"ac-3") => AudioCodec::Ac3,
        Some(b"ec-3") => AudioCodec::Eac3,
        Some(b"Opus") => AudioCodec::Opus,
        Some(b"fLaC") => AudioCodec::Flac,
        Some(b"alac") => AudioCodec::Alac,
        Some(b"dtsc" | b"dtsh" | b"dtsl" | b"dtse") => AudioCodec::Dts,
        _ => match track.media_type().ok()? {
            mp4::MediaType::AAC => AudioCodec::Aac,
            _ => return None,
        },
    };
    let sample_rate = raw
        .map(|r| r.sample_rate)
        .filter(|&r| r > 0)
        .or_else(|| track.sample_freq_index().ok().map(|f| f.freq()))
        .unwrap_or(track.timescale().max(8_000));
    let channels = raw
        .map(|r| r.channels)
        .filter(|&c| c > 0)
        .or_else(|| {
            track.channel_config().ok().map(|c| match c {
                mp4::ChannelConfig::Mono => 1,
                mp4::ChannelConfig::Stereo => 2,
                mp4::ChannelConfig::Three => 3,
                mp4::ChannelConfig::Four => 4,
                mp4::ChannelConfig::Five => 5,
                mp4::ChannelConfig::FiveOne => 6,
                mp4::ChannelConfig::SevenOne => 8,
            })
        })
        .unwrap_or(2);
    let extradata = raw
        .map(|r| r.extradata.clone())
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| build_aac_asc_from_mp4_track(track));
    let lang = track.language();
    let language = (!lang.is_empty() && lang != "und").then(|| lang.to_owned());
    Some(AudioTrackInfo {
        track_id: track.track_id(),
        codec,
        language,
        title: None,
        channels,
        sample_rate,
        extradata,
    })
}

fn build_aac_asc_from_mp4_track(track: &mp4::Mp4Track) -> Vec<u8> {
    let Some(esds) = track
        .trak
        .mdia
        .minf
        .stbl
        .stsd
        .mp4a
        .as_ref()
        .and_then(|m| m.esds.as_ref())
    else {
        return Vec::new();
    };
    let d = &esds.es_desc.dec_config.dec_specific;
    // ISO/IEC 14496-3 AudioSpecificConfig (2 Byte fuer Standard-Profile).
    let b0 = (d.profile << 3) | ((d.freq_index >> 1) & 0x07);
    let b1 = ((d.freq_index & 0x01) << 7) | ((d.chan_conf & 0x0f) << 3);
    vec![b0, b1]
}

fn mp4_sample_pts_ms(start_time: u64, rendering_offset: i32, timescale: u32) -> u64 {
    let scale = u128::from(timescale.max(1));
    let pts = start_time.saturating_add_signed(i64::from(rendering_offset));
    u64::try_from(u128::from(pts) * 1_000 / scale).unwrap_or(u64::MAX)
}

fn next_mp4_pts(
    reader: &Mp4Reader<BlockReader>,
    track_id: u32,
    sample_id: u32,
    count: u32,
    scale: u32,
) -> Option<u64> {
    if sample_id == 0 || sample_id > count {
        return None;
    }
    let track = reader.tracks().get(&track_id)?;
    let start = sample_start_time(track, sample_id);
    Some(mp4_sample_pts_ms(start, 0, scale))
}

fn sample_start_time(track: &mp4::Mp4Track, sample_id: u32) -> u64 {
    let mut rem = sample_id.saturating_sub(1);
    let mut time = 0u64;
    for entry in &track.trak.mdia.minf.stbl.stts.entries {
        if rem < entry.sample_count {
            time += u64::from(rem) * u64::from(entry.sample_delta);
            return time;
        }
        time += u64::from(entry.sample_count) * u64::from(entry.sample_delta);
        rem -= entry.sample_count;
    }
    time
}

fn find_mp4_sample_at(
    reader: &Mp4Reader<BlockReader>,
    track_id: u32,
    count: u32,
    scale: u32,
    target_ms: u64,
) -> u32 {
    let Some(track) = reader.tracks().get(&track_id) else {
        return 1;
    };
    let target_ticks = u128::from(target_ms) * u128::from(scale.max(1)) / 1_000;
    let mut sample = 1u32;
    let mut ticks = 0u128;
    for entry in &track.trak.mdia.minf.stbl.stts.entries {
        let delta = u128::from(entry.sample_delta);
        let span = u128::from(entry.sample_count) * delta;
        if ticks + span >= target_ticks && delta > 0 {
            let offset = u32::try_from((target_ticks - ticks) / delta).unwrap_or(0);
            return (sample + offset).clamp(1, count.max(1));
        }
        ticks += span;
        sample = sample.saturating_add(entry.sample_count);
    }
    count.max(1)
}

fn find_mp4_keyframe(
    reader: &Mp4Reader<BlockReader>,
    track_id: u32,
    count: u32,
    scale: u32,
    target_ms: u64,
) -> u32 {
    let target = find_mp4_sample_at(reader, track_id, count, scale, target_ms);
    let Some(stss) = reader
        .tracks()
        .get(&track_id)
        .and_then(|t| t.trak.mdia.minf.stbl.stss.as_ref())
    else {
        return target;
    };
    stss.entries
        .iter()
        .copied()
        .take_while(|&s| s <= target)
        .last()
        .unwrap_or(1)
}

// --- Roher MP4-stsd-Scanner (fuer hvc1/hvcC, colr, ac-3, ec-3, Opus, fLaC) --

fn scan_mp4_stsd<R: Read + Seek>(file: &mut R, file_size: u64) -> HashMap<u32, RawMp4TrackMeta> {
    let mut out = HashMap::new();
    let mut pos = 0u64;
    while pos + 8 <= file_size {
        let Ok((box_type, box_end, hdr)) = read_box_header(file, pos, file_size) else {
            break;
        };
        if &box_type == b"moov" {
            scan_moov(file, pos + hdr, box_end, &mut out);
            break;
        }
        if box_end <= pos {
            break;
        }
        pos = box_end;
    }
    out
}

fn scan_moov<R: Read + Seek>(
    file: &mut R,
    mut pos: u64,
    end: u64,
    out: &mut HashMap<u32, RawMp4TrackMeta>,
) {
    while pos + 8 <= end {
        let Ok((box_type, box_end, hdr)) = read_box_header(file, pos, end) else {
            break;
        };
        if &box_type == b"trak" {
            scan_trak(file, pos + hdr, box_end, out);
        }
        if box_end <= pos {
            break;
        }
        pos = box_end;
    }
}

fn scan_trak<R: Read + Seek>(
    file: &mut R,
    mut pos: u64,
    end: u64,
    out: &mut HashMap<u32, RawMp4TrackMeta>,
) {
    let mut header: Option<(u32, Rotation)> = None;
    let mut meta: Option<RawMp4TrackMeta> = None;
    while pos + 8 <= end {
        let Ok((box_type, box_end, hdr)) = read_box_header(file, pos, end) else {
            break;
        };
        match &box_type {
            b"tkhd" => header = read_track_header(file, pos + hdr, box_end),
            b"mdia" => meta = find_stsd_in_container(file, pos + hdr, box_end),
            _ => {}
        }
        if box_end <= pos {
            break;
        }
        pos = box_end;
    }
    if let (Some((id, rotation)), Some(mut m)) = (header, meta) {
        m.rotation = rotation;
        out.insert(id, m);
    }
}

fn find_stsd_in_container<R: Read + Seek>(
    file: &mut R,
    mut pos: u64,
    end: u64,
) -> Option<RawMp4TrackMeta> {
    while pos + 8 <= end {
        let (box_type, box_end, hdr) = read_box_header(file, pos, end).ok()?;
        match &box_type {
            b"minf" | b"stbl" => {
                if let Some(m) = find_stsd_in_container(file, pos + hdr, box_end) {
                    return Some(m);
                }
            }
            b"stsd" => return parse_raw_stsd(file, pos + hdr, box_end),
            _ => {}
        }
        if box_end <= pos {
            break;
        }
        pos = box_end;
    }
    None
}

fn parse_raw_stsd<R: Read + Seek>(file: &mut R, start: u64, end: u64) -> Option<RawMp4TrackMeta> {
    // FullBox: 4 Byte version/flags + 4 Byte entry_count.
    let entry_pos = start + 8;
    if entry_pos + 8 > end {
        return None;
    }
    let (fourcc, entry_end, hdr) = read_box_header(file, entry_pos, end).ok()?;
    let body = read_range(file, entry_pos + hdr, entry_end)?;
    let mut meta = RawMp4TrackMeta {
        fourcc,
        ..RawMp4TrackMeta::default()
    };
    match &fourcc {
        b"avc1" | b"avc3" | b"hvc1" | b"hev1" if body.len() >= 78 => {
            meta.width = u32::from(u16::from_be_bytes([body[24], body[25]]));
            meta.height = u32::from(u16::from_be_bytes([body[26], body[27]]));
            scan_visual_children(&body[78..], &mut meta);
        }
        b"mp4a" | b"ac-3" | b"ec-3" | b"Opus" | b"fLaC" | b"alac" | b"dtsc" | b"dtsh" | b"dtsl"
        | b"dtse"
            if body.len() >= 28 =>
        {
            meta.channels = u16::from_be_bytes([body[16], body[17]]);
            meta.sample_rate = u32::from(u16::from_be_bytes([body[24], body[25]]));
            scan_audio_children(&body[28..], &mut meta);
        }
        _ => {}
    }
    Some(meta)
}

fn scan_visual_children(mut slice: &[u8], meta: &mut RawMp4TrackMeta) {
    while slice.len() >= 8 {
        let size = u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]) as usize;
        if size < 8 || size > slice.len() {
            break;
        }
        let kind = &slice[4..8];
        let payload = &slice[8..size];
        if kind == b"avcC" || kind == b"hvcC" {
            meta.extradata = payload.to_vec();
        } else if kind == b"colr" && payload.len() >= 10 && &payload[..4] == b"nclx" {
            // ISO/IEC 23091-2: transfer_characteristics = 16 entspricht PQ (HDR10).
            let transfer = u16::from_be_bytes([payload[6], payload[7]]);
            if transfer == 16 {
                meta.color = ColorTransfer::Hdr10Pq;
            }
        }
        slice = &slice[size..];
    }
}

fn scan_audio_children(mut slice: &[u8], meta: &mut RawMp4TrackMeta) {
    while slice.len() >= 8 {
        let size = u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]) as usize;
        if size < 8 || size > slice.len() {
            break;
        }
        let kind = &slice[4..8];
        let payload = &slice[8..size];
        if kind == b"dfLa" && payload.len() > 4 {
            // FLAC-StreamInfo-Block hinter dem FullBox-Kopf.
            meta.extradata = payload[4..].to_vec();
        } else if kind == b"alac" && payload.len() > 4 {
            meta.extradata = payload[4..].to_vec();
        }
        slice = &slice[size..];
    }
}

/// Laenge eines `tkhd` der Version 1 bis zum Ende der Matrix.
const TRACK_HEADER_BYTES: u64 = 88;

/// Kennung der Spur und wie sie gedreht gezeigt wird.
fn read_track_header<R: Read + Seek>(
    file: &mut R,
    start: u64,
    end: u64,
) -> Option<(u32, Rotation)> {
    let body = read_range(file, start, end.min(start + TRACK_HEADER_BYTES))?;
    parse_track_header(&body)
}

fn parse_track_header(body: &[u8]) -> Option<(u32, Rotation)> {
    let (id_at, matrix_at) = if *body.first()? == 1 {
        (20, 52)
    } else {
        (12, 40)
    };
    let word = |at: usize| {
        body.get(at..at + 4)
            .and_then(|b| b.try_into().ok())
            .map(u32::from_be_bytes)
    };
    // Die Matrix beginnt mit a, b, u, c; Handys drehen damit Hochformat.
    let sign = |at: usize| word(at).map_or(0, |w| w.cast_signed().signum());
    let rotation = match (sign(matrix_at), sign(matrix_at + 4)) {
        (0, 1) => Rotation::Quarter,
        (-1, 0) => Rotation::Half,
        (0, -1) => Rotation::ThreeQuarter,
        _ => Rotation::None,
    };
    Some((word(id_at)?, rotation))
}

fn read_box_header<R: Read + Seek>(
    file: &mut R,
    pos: u64,
    limit: u64,
) -> Result<([u8; 4], u64, u64), ()> {
    file.seek(SeekFrom::Start(pos)).map_err(|_| ())?;
    let mut hdr = [0u8; 8];
    file.read_exact(&mut hdr).map_err(|_| ())?;
    let size32 = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]);
    let box_type = [hdr[4], hdr[5], hdr[6], hdr[7]];
    let (size, hdr_len) = match size32 {
        0 => (limit.saturating_sub(pos), 8u64),
        1 => {
            let mut ext = [0u8; 8];
            file.read_exact(&mut ext).map_err(|_| ())?;
            (u64::from_be_bytes(ext), 16u64)
        }
        n => (u64::from(n), 8u64),
    };
    let end = pos.saturating_add(size).min(limit);
    Ok((box_type, end, hdr_len))
}

fn read_range<R: Read + Seek>(file: &mut R, start: u64, end: u64) -> Option<Vec<u8>> {
    let len = usize::try_from(end.checked_sub(start)?).ok()?;
    if len > 1_048_576 {
        return None;
    }
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = vec![0u8; len];
    file.read_exact(&mut buf).ok()?;
    Some(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_media_files() {
        let path = std::env::temp_dir().join("echo-cinema-not-media.bin");
        std::fs::write(&path, b"kein video").unwrap();
        let err = MediaFile::open(&path).unwrap_err();
        assert!(matches!(err, CinemaError::Unsupported(_)));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn track_headers_tell_how_phones_were_held() {
        let header = |a: i32, b: i32, c: i32, d: i32| {
            let mut body = vec![0u8; 76];
            body[15] = 7;
            for (at, value) in [(40, a), (44, b), (52, c), (56, d)] {
                body[at..at + 4].copy_from_slice(&(value << 16).to_be_bytes());
            }
            parse_track_header(&body)
        };
        assert_eq!(header(1, 0, 0, 1), Some((7, Rotation::None)));
        assert_eq!(header(0, 1, -1, 0), Some((7, Rotation::Quarter)));
        assert_eq!(header(-1, 0, 0, -1), Some((7, Rotation::Half)));
        assert_eq!(header(0, -1, 1, 0), Some((7, Rotation::ThreeQuarter)));
        assert_eq!(parse_track_header(&[]), None);
        assert_eq!(parse_track_header(&[0; 8]), None);
    }

    #[test]
    fn mkv_timestamp_scales_cleanly() {
        assert_eq!(mkv_timestamp_ms(1_500, 1_000_000), 1_500);
        assert_eq!(mkv_timestamp_ms(3_000, 500_000), 1_500);
    }
}
