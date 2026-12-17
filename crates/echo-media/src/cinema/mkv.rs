//! Robuster Matroska/WebM-Cluster- und Cues-Leser (echo-cinema).
//!
//! `matroska-demuxer` 0.8 hat einen Bug bei `CueRelativePosition`: beim Seek
//! liest es immer Cluster #0 statt des Ziel-Clusters und landet mitten in
//! Bilddaten (`invalid ebml data size. integers can be at most 8 bytes`).
//! Metadaten (`Info`, `Tracks`) kommen weiter aus `matroska-demuxer`, aber das
//! Lesen von Clustern/Bloecken und das Springen ueber `Cues` laufen direkt
//! ueber den gepufferten `BufReader<File>` — ohne unnoetige Kopien fuer
//! inaktive Spuren (z. B. PGS-Untertitel oder zweite Tonspuren).

use std::collections::{HashSet, VecDeque};
use std::io::{BufRead, Read, Seek, SeekFrom};

use super::CinemaError;

// EBML-Elementkennungen (Matroska-Spezifikation RFC 9559).
const ID_EBML: u32 = 0x1A45_DFA3;
const ID_SEGMENT: u32 = 0x1853_8067;
const ID_SEEK_HEAD: u32 = 0x114D_9B74;
const ID_SEEK: u32 = 0x4DBB;
const ID_SEEK_ID: u32 = 0x53AB;
const ID_SEEK_POSITION: u32 = 0x53AC;
const ID_CUES: u32 = 0x1C53_BB6B;
const ID_CUE_POINT: u32 = 0xBB;
const ID_CUE_TIME: u32 = 0xB3;
const ID_CUE_TRACK_POSITIONS: u32 = 0xB7;
const ID_CUE_TRACK: u32 = 0xF7;
const ID_CUE_CLUSTER_POSITION: u32 = 0xF1;
const ID_CLUSTER: u32 = 0x1F43_B675;
const ID_TIMESTAMP: u32 = 0xE7;
const ID_SIMPLE_BLOCK: u32 = 0xA3;
const ID_BLOCK_GROUP: u32 = 0xA0;
const ID_BLOCK: u32 = 0xA1;
const ID_REFERENCE_BLOCK: u32 = 0xFB;

/// Groesste noch plausible Block-Nutzlast (32 MiB) als Schutz vor kaputten Dateien.
const MAX_BLOCK_BYTES: usize = 32 * 1024 * 1024;
/// Hoechstens so viele verkettete SeekHeads verfolgen.
const MAX_SEEK_HEADS: usize = 4;

/// Ein Eintrag aus der Matroska-`Cues`-Tabelle: Zeitstempel in Ticks und
/// absolute Dateiposition des zugehoerigen `Cluster`-Elements.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct CueEntry {
    pub(super) time_ticks: u64,
    pub(super) cluster_offset: u64,
}

/// Ein einzelnes gelesenes Paket aus einem `SimpleBlock` oder `BlockGroup`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct MkvBlockFrame {
    pub(super) track: u64,
    pub(super) timestamp_ticks: u64,
    pub(super) keyframe: bool,
    pub(super) data: Vec<u8>,
}

/// Gepufferter MKV-Paketstrom mit eigenem Cues- und Cluster-Seek.
pub(super) struct MkvStream<R> {
    reader: R,
    video_track: u64,
    first_cluster_offset: u64,
    cues: Vec<CueEntry>,
    cluster_timestamp: u64,
    queued: VecDeque<MkvBlockFrame>,
    /// Nach einem Seek erst ab dem ersten Video-Keyframe ausgeben, damit
    /// der Decoder sauber aufsetzt.
    awaiting_video_keyframe: bool,
}

impl<R: BufRead + Seek> MkvStream<R> {
    /// Liest Segment-Struktur, `SeekHead` und `Cues` und positioniert den
    /// Leser auf dem ersten `Cluster`.
    pub(super) fn new(mut reader: R, video_track: u64) -> Result<Self, CinemaError> {
        let layout = scan_segment_layout(&mut reader, video_track)?;
        reader
            .seek(SeekFrom::Start(layout.first_cluster_offset))
            .map_err(|e| CinemaError::Io(e.to_string()))?;
        Ok(Self {
            reader,
            video_track,
            first_cluster_offset: layout.first_cluster_offset,
            cues: layout.cues,
            cluster_timestamp: 0,
            queued: VecDeque::new(),
            awaiting_video_keyframe: false,
        })
    }

    /// Springt zum letzten Cluster mit Zeitstempel `<= target_ticks`.
    /// Nutzt `Cues` (immer Cluster-Start, nie fehleranfaellige `CueRelativePosition`)
    /// und faellt ohne `Cues` auf schnelles Cluster-Ueberspringen zurueck.
    pub(super) fn seek(&mut self, target_ticks: u64) -> Result<(), CinemaError> {
        self.queued.clear();
        self.cluster_timestamp = 0;

        let target_offset = if target_ticks == 0 {
            self.first_cluster_offset
        } else if let Some(offset) = lookup_cue_cluster(&self.cues, target_ticks) {
            offset
        } else {
            scan_cluster_for_timestamp(&mut self.reader, self.first_cluster_offset, target_ticks)?
        };

        self.reader
            .seek(SeekFrom::Start(target_offset))
            .map_err(|e| CinemaError::Io(e.to_string()))?;
        self.awaiting_video_keyframe = target_ticks > 0;
        Ok(())
    }

    /// Liefert das naechste Paket fuer eine der relevanten Spuren (`wanted`).
    /// Pakete anderer Spuren (z. B. Untertitel, inaktive Tonspuren) werden
    /// ohne Allokation uebersprungen.
    pub(super) fn next_frame<F>(
        &mut self,
        mut wanted: F,
    ) -> Result<Option<MkvBlockFrame>, CinemaError>
    where
        F: FnMut(u64) -> bool,
    {
        loop {
            if let Some(frame) = self.queued.pop_front() {
                if !wanted(frame.track) {
                    continue;
                }
                if self.awaiting_video_keyframe {
                    if frame.track == self.video_track && frame.keyframe {
                        self.awaiting_video_keyframe = false;
                        return Ok(Some(frame));
                    }
                    continue;
                }
                return Ok(Some(frame));
            }

            let Some(header) = read_element_header(&mut self.reader)? else {
                return Ok(None);
            };
            match header.id {
                ID_CLUSTER => {
                    // Cluster ist ein Master-Element: direkt hineinlesen.
                }
                ID_TIMESTAMP => {
                    let size = header.size.unwrap_or(0);
                    if size <= 8 {
                        self.cluster_timestamp = read_uint(&mut self.reader, size)?;
                    } else {
                        skip_bytes(&mut self.reader, size)?;
                    }
                }
                ID_SIMPLE_BLOCK => {
                    let Some(size) = header.size else {
                        return Ok(None);
                    };
                    self.read_simple_block(size, &mut wanted)?;
                }
                ID_BLOCK_GROUP => {
                    let Some(size) = header.size else {
                        return Ok(None);
                    };
                    self.read_block_group(size, &mut wanted)?;
                }
                ID_CUES => {
                    // Cues stehen oft am Dateiende hinter dem letzten Cluster.
                    if let Some(size) = header.size {
                        skip_bytes(&mut self.reader, size)?;
                    } else {
                        return Ok(None);
                    }
                }
                _ => {
                    if let Some(size) = header.size {
                        skip_bytes(&mut self.reader, size)?;
                    } else {
                        return Ok(None);
                    }
                }
            }
        }
    }

    fn read_simple_block<F>(&mut self, block_size: u64, wanted: &mut F) -> Result<(), CinemaError>
    where
        F: FnMut(u64) -> bool,
    {
        parse_block(
            &mut self.reader,
            block_size,
            self.cluster_timestamp,
            None,
            wanted,
            &mut self.queued,
        )
    }

    fn read_block_group<F>(&mut self, group_size: u64, wanted: &mut F) -> Result<(), CinemaError>
    where
        F: FnMut(u64) -> bool,
    {
        let start = self
            .reader
            .stream_position()
            .map_err(|e| CinemaError::Io(e.to_string()))?;
        let end = start.saturating_add(group_size);
        let mut has_reference = false;
        let mut block_start = self.queued.len();

        while self
            .reader
            .stream_position()
            .map_err(|e| CinemaError::Io(e.to_string()))?
            < end
        {
            let Some(child) = read_element_header(&mut self.reader)? else {
                break;
            };
            match child.id {
                ID_BLOCK => {
                    let Some(size) = child.size else {
                        break;
                    };
                    block_start = self.queued.len();
                    parse_block(
                        &mut self.reader,
                        size,
                        self.cluster_timestamp,
                        Some(true),
                        wanted,
                        &mut self.queued,
                    )?;
                }
                ID_REFERENCE_BLOCK => {
                    has_reference = true;
                    if let Some(size) = child.size {
                        skip_bytes(&mut self.reader, size)?;
                    }
                }
                _ => {
                    if let Some(size) = child.size {
                        skip_bytes(&mut self.reader, size)?;
                    } else {
                        break;
                    }
                }
            }
        }

        if has_reference {
            for frame in self.queued.iter_mut().skip(block_start) {
                frame.keyframe = false;
            }
        }
        // Auf genau das Ende der BlockGroup setzen, falls Kinder uebersprungen wurden.
        let pos = self
            .reader
            .stream_position()
            .map_err(|e| CinemaError::Io(e.to_string()))?;
        if pos < end {
            skip_bytes(&mut self.reader, end - pos)?;
        }
        Ok(())
    }
}

// --- Segment-Layout & Cues --------------------------------------------------

struct SegmentLayout {
    first_cluster_offset: u64,
    cues: Vec<CueEntry>,
}

fn scan_segment_layout<R: BufRead + Seek>(
    reader: &mut R,
    video_track: u64,
) -> Result<SegmentLayout, CinemaError> {
    reader
        .seek(SeekFrom::Start(0))
        .map_err(|e| CinemaError::Io(e.to_string()))?;

    // EBML-Kopf ueberspringen und Segment oeffnen.
    let mut segment_data_offset = None;
    while let Some(hdr) = read_element_header(reader)? {
        if hdr.id == ID_SEGMENT {
            segment_data_offset = Some(
                reader
                    .stream_position()
                    .map_err(|e| CinemaError::Io(e.to_string()))?,
            );
            break;
        }
        if hdr.id == ID_EBML || hdr.size.is_some() {
            if let Some(size) = hdr.size {
                skip_bytes(reader, size)?;
            } else {
                break;
            }
        }
    }

    let segment_data_offset = segment_data_offset
        .ok_or_else(|| CinemaError::Container("MKV: Segment nicht gefunden".into()))?;

    let mut first_cluster: Option<u64> = None;
    let mut cues_offset: Option<u64> = None;
    let mut seek_heads = Vec::new();

    // Top-Level-Elemente im Segment bis zum ersten Cluster scannen.
    loop {
        let elem_pos = reader
            .stream_position()
            .map_err(|e| CinemaError::Io(e.to_string()))?;
        let Some(hdr) = read_element_header(reader)? else {
            break;
        };
        match hdr.id {
            ID_SEEK_HEAD => {
                if let Some(size) = hdr.size {
                    seek_heads.push((elem_pos, size));
                    skip_bytes(reader, size)?;
                }
            }
            ID_CUES => {
                cues_offset = Some(elem_pos);
                if let Some(size) = hdr.size {
                    skip_bytes(reader, size)?;
                } else {
                    break;
                }
            }
            ID_CLUSTER => {
                first_cluster = Some(elem_pos);
                break;
            }
            _ => {
                if let Some(size) = hdr.size {
                    skip_bytes(reader, size)?;
                } else {
                    break;
                }
            }
        }
    }

    // SeekHeads auswerten (inkl. verketteter zweiter SeekHead am Dateiende).
    let mut visited = HashSet::new();
    let mut pending_heads: VecDeque<u64> = seek_heads.into_iter().map(|(pos, _)| pos).collect();
    while let Some(head_pos) = pending_heads.pop_front() {
        if visited.len() >= MAX_SEEK_HEADS || !visited.insert(head_pos) {
            continue;
        }
        if let Ok(entries) = parse_seek_head(reader, head_pos) {
            for (target_id, rel_pos) in entries {
                let abs_pos = segment_data_offset.saturating_add(rel_pos);
                match target_id {
                    ID_CUES if cues_offset.is_none() => cues_offset = Some(abs_pos),
                    ID_CLUSTER if first_cluster.is_none() => first_cluster = Some(abs_pos),
                    ID_SEEK_HEAD if !visited.contains(&abs_pos) => pending_heads.push_back(abs_pos),
                    _ => {}
                }
            }
        }
    }

    let first_cluster_offset =
        first_cluster.ok_or_else(|| CinemaError::Container("MKV: Kein Cluster gefunden".into()))?;

    let mut cues = match cues_offset {
        Some(pos) => parse_cues(reader, pos, segment_data_offset, video_track).unwrap_or_default(),
        None => Vec::new(),
    };
    cues.sort_by_key(|c| c.time_ticks);
    cues.dedup_by_key(|c| c.time_ticks);

    Ok(SegmentLayout {
        first_cluster_offset,
        cues,
    })
}

fn parse_seek_head<R: BufRead + Seek>(
    reader: &mut R,
    head_pos: u64,
) -> Result<Vec<(u32, u64)>, CinemaError> {
    reader
        .seek(SeekFrom::Start(head_pos))
        .map_err(|e| CinemaError::Io(e.to_string()))?;
    let Some(hdr) = read_element_header(reader)? else {
        return Ok(Vec::new());
    };
    if hdr.id != ID_SEEK_HEAD {
        return Ok(Vec::new());
    }
    let Some(size) = hdr.size else {
        return Ok(Vec::new());
    };
    let end = reader
        .stream_position()
        .map_err(|e| CinemaError::Io(e.to_string()))?
        .saturating_add(size);

    let mut out = Vec::new();
    while reader
        .stream_position()
        .map_err(|e| CinemaError::Io(e.to_string()))?
        < end
    {
        let Some(child) = read_element_header(reader)? else {
            break;
        };
        let Some(child_size) = child.size else {
            break;
        };
        if child.id == ID_SEEK {
            if let Some(entry) = parse_seek_entry(reader, child_size)? {
                out.push(entry);
            }
        } else {
            skip_bytes(reader, child_size)?;
        }
    }
    Ok(out)
}

fn parse_seek_entry<R: BufRead + Seek>(
    reader: &mut R,
    entry_size: u64,
) -> Result<Option<(u32, u64)>, CinemaError> {
    let end = reader
        .stream_position()
        .map_err(|e| CinemaError::Io(e.to_string()))?
        .saturating_add(entry_size);
    let mut seek_id: Option<u32> = None;
    let mut seek_pos: Option<u64> = None;

    while reader
        .stream_position()
        .map_err(|e| CinemaError::Io(e.to_string()))?
        < end
    {
        let Some(child) = read_element_header(reader)? else {
            break;
        };
        let Some(size) = child.size else {
            break;
        };
        match child.id {
            ID_SEEK_ID if (1..=4).contains(&size) => {
                #[allow(clippy::cast_possible_truncation)]
                {
                    seek_id = Some(read_uint(reader, size)? as u32);
                }
            }
            ID_SEEK_POSITION if size <= 8 => {
                seek_pos = Some(read_uint(reader, size)?);
            }
            _ => skip_bytes(reader, size)?,
        }
    }
    Ok(seek_id.zip(seek_pos))
}

fn parse_cues<R: BufRead + Seek>(
    reader: &mut R,
    cues_pos: u64,
    segment_data_offset: u64,
    video_track: u64,
) -> Result<Vec<CueEntry>, CinemaError> {
    reader
        .seek(SeekFrom::Start(cues_pos))
        .map_err(|e| CinemaError::Io(e.to_string()))?;
    let Some(hdr) = read_element_header(reader)? else {
        return Ok(Vec::new());
    };
    if hdr.id != ID_CUES {
        return Ok(Vec::new());
    }
    let Some(size) = hdr.size else {
        return Ok(Vec::new());
    };
    let end = reader
        .stream_position()
        .map_err(|e| CinemaError::Io(e.to_string()))?
        .saturating_add(size);

    let mut cues = Vec::new();
    while reader
        .stream_position()
        .map_err(|e| CinemaError::Io(e.to_string()))?
        < end
    {
        let Some(child) = read_element_header(reader)? else {
            break;
        };
        let Some(child_size) = child.size else {
            break;
        };
        if child.id == ID_CUE_POINT {
            if let Some(cue) =
                parse_cue_point(reader, child_size, segment_data_offset, video_track)?
            {
                cues.push(cue);
            }
        } else {
            skip_bytes(reader, child_size)?;
        }
    }
    Ok(cues)
}

fn parse_cue_point<R: BufRead + Seek>(
    reader: &mut R,
    point_size: u64,
    segment_data_offset: u64,
    video_track: u64,
) -> Result<Option<CueEntry>, CinemaError> {
    let end = reader
        .stream_position()
        .map_err(|e| CinemaError::Io(e.to_string()))?
        .saturating_add(point_size);
    let mut cue_time: Option<u64> = None;
    let mut video_pos: Option<u64> = None;
    let mut fallback_pos: Option<u64> = None;

    while reader
        .stream_position()
        .map_err(|e| CinemaError::Io(e.to_string()))?
        < end
    {
        let Some(child) = read_element_header(reader)? else {
            break;
        };
        let Some(size) = child.size else {
            break;
        };
        match child.id {
            ID_CUE_TIME if size <= 8 => {
                cue_time = Some(read_uint(reader, size)?);
            }
            ID_CUE_TRACK_POSITIONS => {
                if let Some((track, cluster_rel)) = parse_cue_track_pos(reader, size)? {
                    if track == video_track {
                        video_pos = Some(cluster_rel);
                    } else if fallback_pos.is_none() {
                        fallback_pos = Some(cluster_rel);
                    }
                }
            }
            _ => skip_bytes(reader, size)?,
        }
    }

    let Some(time_ticks) = cue_time else {
        return Ok(None);
    };
    let Some(cluster_rel) = video_pos.or(fallback_pos) else {
        return Ok(None);
    };
    Ok(Some(CueEntry {
        time_ticks,
        cluster_offset: segment_data_offset.saturating_add(cluster_rel),
    }))
}

fn parse_cue_track_pos<R: BufRead + Seek>(
    reader: &mut R,
    size: u64,
) -> Result<Option<(u64, u64)>, CinemaError> {
    let end = reader
        .stream_position()
        .map_err(|e| CinemaError::Io(e.to_string()))?
        .saturating_add(size);
    let mut track: Option<u64> = None;
    let mut cluster_pos: Option<u64> = None;

    while reader
        .stream_position()
        .map_err(|e| CinemaError::Io(e.to_string()))?
        < end
    {
        let Some(child) = read_element_header(reader)? else {
            break;
        };
        let Some(child_size) = child.size else {
            break;
        };
        match child.id {
            ID_CUE_TRACK if child_size <= 8 => track = Some(read_uint(reader, child_size)?),
            ID_CUE_CLUSTER_POSITION if child_size <= 8 => {
                cluster_pos = Some(read_uint(reader, child_size)?);
            }
            _ => skip_bytes(reader, child_size)?,
        }
    }
    Ok(track.zip(cluster_pos))
}

fn lookup_cue_cluster(cues: &[CueEntry], target_ticks: u64) -> Option<u64> {
    if cues.is_empty() {
        return None;
    }
    let idx = cues.partition_point(|c| c.time_ticks <= target_ticks);
    let best = idx.saturating_sub(1);
    Some(cues[best].cluster_offset)
}

/// Fallback-Seek ohne `Cues`: springt von Cluster zu Cluster anhand ihrer
/// EBML-Groesse, ohne Blockdaten einzulesen.
fn scan_cluster_for_timestamp<R: BufRead + Seek>(
    reader: &mut R,
    first_cluster_offset: u64,
    target_ticks: u64,
) -> Result<u64, CinemaError> {
    reader
        .seek(SeekFrom::Start(first_cluster_offset))
        .map_err(|e| CinemaError::Io(e.to_string()))?;

    let mut best_cluster = first_cluster_offset;
    loop {
        let elem_pos = reader
            .stream_position()
            .map_err(|e| CinemaError::Io(e.to_string()))?;
        let Some(hdr) = read_element_header(reader)? else {
            return Ok(best_cluster);
        };
        if hdr.id != ID_CLUSTER {
            if let Some(size) = hdr.size {
                skip_bytes(reader, size)?;
                continue;
            }
            return Ok(best_cluster);
        }
        let cluster_data_start = reader
            .stream_position()
            .map_err(|e| CinemaError::Io(e.to_string()))?;
        let Some(cluster_size) = hdr.size else {
            return Ok(best_cluster);
        };
        let next_cluster = cluster_data_start.saturating_add(cluster_size);

        // Nur das erste Timestamp-Element im Cluster lesen.
        let mut ts = None;
        while reader
            .stream_position()
            .map_err(|e| CinemaError::Io(e.to_string()))?
            < next_cluster
        {
            let Some(child) = read_element_header(reader)? else {
                break;
            };
            if child.id == ID_TIMESTAMP && child.size.is_some_and(|s| s <= 8) {
                ts = Some(read_uint(reader, child.size.unwrap_or(0))?);
                break;
            }
            if let Some(s) = child.size {
                skip_bytes(reader, s)?;
            } else {
                break;
            }
        }

        if let Some(cluster_ts) = ts {
            if cluster_ts > target_ticks {
                return Ok(best_cluster);
            }
            best_cluster = elem_pos;
            if cluster_ts == target_ticks {
                return Ok(best_cluster);
            }
        }
        reader
            .seek(SeekFrom::Start(next_cluster))
            .map_err(|e| CinemaError::Io(e.to_string()))?;
    }
}

// --- Block- und Lacing-Parser -----------------------------------------------

fn parse_block<R: BufRead + Seek, F: FnMut(u64) -> bool>(
    reader: &mut R,
    block_size: u64,
    cluster_timestamp: u64,
    forced_keyframe: Option<bool>,
    wanted: &mut F,
    out: &mut VecDeque<MkvBlockFrame>,
) -> Result<(), CinemaError> {
    let start = reader
        .stream_position()
        .map_err(|e| CinemaError::Io(e.to_string()))?;
    let end = start.saturating_add(block_size);

    if block_size < 4 {
        skip_bytes(reader, block_size)?;
        return Ok(());
    }

    let Some(track) = read_vint_value(reader)? else {
        reader
            .seek(SeekFrom::Start(end))
            .map_err(|e| CinemaError::Io(e.to_string()))?;
        return Ok(());
    };

    let mut hdr = [0u8; 3];
    reader
        .read_exact(&mut hdr)
        .map_err(|e| CinemaError::Io(e.to_string()))?;
    let rel_ts = i16::from_be_bytes([hdr[0], hdr[1]]);
    let flags = hdr[2];
    let keyframe = forced_keyframe.unwrap_or((flags & 0x80) != 0);
    let lacing = (flags >> 1) & 0x03;

    let payload_pos = reader
        .stream_position()
        .map_err(|e| CinemaError::Io(e.to_string()))?;
    let remaining = end.saturating_sub(payload_pos);

    if !wanted(track) {
        skip_bytes(reader, remaining)?;
        return Ok(());
    }

    let timestamp_ticks = cluster_timestamp.saturating_add_signed(i64::from(rel_ts));

    let sizes = match lacing {
        0 => vec![remaining],
        1 => read_xiph_lace_sizes(reader, end)?,
        2 => read_fixed_lace_sizes(reader, end)?,
        3 => read_ebml_lace_sizes(reader, end)?,
        _ => unreachable!(),
    };

    for size in sizes {
        let len = usize::try_from(size)
            .map_err(|_| CinemaError::Container("MKV: Block zu gross".into()))?;
        if len > MAX_BLOCK_BYTES {
            return Err(CinemaError::Container(
                "MKV: Block ueberschreitet Limit".into(),
            ));
        }
        let mut data = vec![0u8; len];
        reader
            .read_exact(&mut data)
            .map_err(|e| CinemaError::Io(e.to_string()))?;
        out.push_back(MkvBlockFrame {
            track,
            timestamp_ticks,
            keyframe,
            data,
        });
    }

    let pos = reader
        .stream_position()
        .map_err(|e| CinemaError::Io(e.to_string()))?;
    if pos < end {
        skip_bytes(reader, end - pos)?;
    }
    Ok(())
}

fn read_xiph_lace_sizes<R: BufRead + Seek>(
    reader: &mut R,
    end: u64,
) -> Result<Vec<u64>, CinemaError> {
    let count = usize::from(read_u8(reader)?) + 1;
    let mut sizes = Vec::with_capacity(count);
    let mut sum = 0u64;
    for _ in 0..count - 1 {
        let mut frame_size = 0u64;
        loop {
            let b = read_u8(reader)?;
            frame_size = frame_size.saturating_add(u64::from(b));
            if b != 0xFF {
                break;
            }
        }
        sum = sum.saturating_add(frame_size);
        sizes.push(frame_size);
    }
    let pos = reader
        .stream_position()
        .map_err(|e| CinemaError::Io(e.to_string()))?;
    let total_payload = end.saturating_sub(pos);
    sizes.push(total_payload.saturating_sub(sum));
    Ok(sizes)
}

fn read_fixed_lace_sizes<R: BufRead + Seek>(
    reader: &mut R,
    end: u64,
) -> Result<Vec<u64>, CinemaError> {
    let count = u64::from(read_u8(reader)?) + 1;
    let pos = reader
        .stream_position()
        .map_err(|e| CinemaError::Io(e.to_string()))?;
    let total = end.saturating_sub(pos);
    let each = total / count;
    let count_usize = usize::try_from(count).unwrap_or(1);
    Ok(vec![each; count_usize])
}

fn read_ebml_lace_sizes<R: BufRead + Seek>(
    reader: &mut R,
    end: u64,
) -> Result<Vec<u64>, CinemaError> {
    let count = usize::from(read_u8(reader)?) + 1;
    let mut sizes = Vec::with_capacity(count);
    let first = read_vint_value(reader)?
        .ok_or_else(|| CinemaError::Container("MKV: Ungueltige EBML-Lacing-Groesse".into()))?;
    sizes.push(first);
    let mut prev = first;
    let mut sum = first;
    for _ in 1..count - 1 {
        let delta = read_signed_vint(reader)?;
        prev = prev.saturating_add_signed(delta);
        sum = sum.saturating_add(prev);
        sizes.push(prev);
    }
    let pos = reader
        .stream_position()
        .map_err(|e| CinemaError::Io(e.to_string()))?;
    let total_payload = end.saturating_sub(pos);
    sizes.push(total_payload.saturating_sub(sum));
    Ok(sizes)
}

// --- EBML-Grundbausteine ----------------------------------------------------

#[derive(Debug, Clone, Copy)]
struct ElementHeader {
    id: u32,
    size: Option<u64>,
}

fn read_element_header<R: BufRead>(reader: &mut R) -> Result<Option<ElementHeader>, CinemaError> {
    let Some(id) = read_element_id(reader)? else {
        return Ok(None);
    };
    let size = read_vint_size(reader)?;
    Ok(Some(ElementHeader { id, size }))
}

fn read_element_id<R: BufRead>(reader: &mut R) -> Result<Option<u32>, CinemaError> {
    let mut first = [0u8; 1];
    match reader.read(&mut first) {
        Ok(0) => return Ok(None),
        Ok(_) => {}
        Err(e) => return Err(CinemaError::Io(e.to_string())),
    }
    let b0 = first[0];
    if b0 == 0 {
        return Err(CinemaError::Container(
            "MKV: Ungueltige Element-ID (0)".into(),
        ));
    }
    let extra = b0.leading_zeros() as usize;
    if extra > 3 {
        return Err(CinemaError::Container(format!(
            "MKV: Element-ID zu lang ({} Bytes)",
            extra + 1
        )));
    }
    let mut val = u32::from(b0);
    if extra > 0 {
        let mut rest = [0u8; 3];
        reader
            .read_exact(&mut rest[..extra])
            .map_err(|e| CinemaError::Io(e.to_string()))?;
        for &b in &rest[..extra] {
            val = (val << 8) | u32::from(b);
        }
    }
    Ok(Some(val))
}

/// Liest eine EBML-Groesse als VINT; `None` bedeutet "unbekannte Groesse" (alle Datenbits 1).
fn read_vint_size<R: BufRead>(reader: &mut R) -> Result<Option<u64>, CinemaError> {
    let (raw, width) = read_vint_raw(reader)?;
    let unknown_mask = (1u64 << (7 * width)) - 1;
    Ok((raw != unknown_mask).then_some(raw))
}

fn read_vint_value<R: BufRead>(reader: &mut R) -> Result<Option<u64>, CinemaError> {
    let (raw, _width) = read_vint_raw(reader)?;
    Ok(Some(raw))
}

fn read_signed_vint<R: BufRead>(reader: &mut R) -> Result<i64, CinemaError> {
    let (raw, width) = read_vint_raw(reader)?;
    let bias = (1i64 << (7 * width - 1)) - 1;
    #[allow(clippy::cast_possible_wrap)]
    Ok(raw as i64 - bias)
}

fn read_vint_raw<R: BufRead>(reader: &mut R) -> Result<(u64, u32), CinemaError> {
    let b0 = read_u8(reader)?;
    if b0 == 0 {
        return Err(CinemaError::Container("MKV: Ungueltige VINT-Laenge".into()));
    }
    let extra = b0.leading_zeros();
    let width = extra + 1;
    if width > 8 {
        return Err(CinemaError::Container("MKV: VINT ueber 8 Bytes".into()));
    }
    let mask = if width == 8 {
        0
    } else {
        (1u8 << (7 - extra)) - 1
    };
    let mut val = u64::from(b0 & mask);
    if extra > 0 {
        let mut rest = [0u8; 7];
        reader
            .read_exact(&mut rest[..extra as usize])
            .map_err(|e| CinemaError::Io(e.to_string()))?;
        for &b in &rest[..extra as usize] {
            val = (val << 8) | u64::from(b);
        }
    }
    Ok((val, width))
}

fn read_uint<R: Read>(reader: &mut R, size: u64) -> Result<u64, CinemaError> {
    let len = usize::try_from(size)
        .map_err(|_| CinemaError::Container("MKV: Integer-Groesse zu gross".into()))?;
    if len > 8 {
        return Err(CinemaError::Container(format!(
            "MKV: Integer mit {len} Bytes"
        )));
    }
    let mut buf = [0u8; 8];
    reader
        .read_exact(&mut buf[8 - len..])
        .map_err(|e| CinemaError::Io(e.to_string()))?;
    Ok(u64::from_be_bytes(buf))
}

fn read_u8<R: Read>(reader: &mut R) -> Result<u8, CinemaError> {
    let mut b = [0u8; 1];
    reader
        .read_exact(&mut b)
        .map_err(|e| CinemaError::Io(e.to_string()))?;
    Ok(b[0])
}

fn skip_bytes<R: BufRead + Seek>(reader: &mut R, n: u64) -> Result<(), CinemaError> {
    let Ok(delta) = i64::try_from(n) else {
        return Err(CinemaError::Container("MKV: Sprungweite zu gross".into()));
    };
    reader
        .seek_relative(delta)
        .map_err(|e| CinemaError::Io(e.to_string()))
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    fn ebml_vint_size(len: usize) -> Vec<u8> {
        if let Ok(b) = u8::try_from(len)
            && b < 0x7F
        {
            vec![0x80 | b]
        } else {
            let v = 0x4000u16 | u16::try_from(len).unwrap();
            v.to_be_bytes().to_vec()
        }
    }

    fn elem(id: &[u8], body: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(id);
        out.extend_from_slice(&ebml_vint_size(body.len()));
        out.extend_from_slice(body);
        out
    }

    fn simple_block(track: u8, rel_ts: i16, keyframe: bool, payload: &[u8]) -> Vec<u8> {
        let mut b = Vec::new();
        b.push(0x80 | track);
        b.extend_from_slice(&rel_ts.to_be_bytes());
        b.push(if keyframe { 0x80 } else { 0x00 });
        b.extend_from_slice(payload);
        elem(&[0xA3], &b)
    }

    fn fixed_laced_block(track: u8, rel_ts: i16, frames: &[&[u8]]) -> Vec<u8> {
        let mut b = Vec::new();
        b.push(0x80 | track);
        b.extend_from_slice(&rel_ts.to_be_bytes());
        b.push(0x04); // fixed-size lacing (0b10 << 1)
        b.push(u8::try_from(frames.len() - 1).unwrap());
        for f in frames {
            b.extend_from_slice(f);
        }
        elem(&[0xA3], &b)
    }

    /// Baut ein minimales Matroska mit 2 Clustern und `Cues` inklusive
    /// `CueRelativePosition` (genau das Muster, bei dem `matroska-demuxer` abstuerzt).
    fn sample_mkv_with_relative_cues() -> Vec<u8> {
        let ebml = elem(&[0x1A, 0x45, 0xDF, 0xA3], &[0x42, 0x86, 0x81, 0x01]);

        let mut c0_body = Vec::new();
        c0_body.extend_from_slice(&elem(&[0xE7], &[0x00])); // Timestamp 0
        c0_body.extend_from_slice(&simple_block(1, 0, true, b"v0-kf"));
        c0_body.extend_from_slice(&fixed_laced_block(2, 0, &[b"a00", b"a01"]));
        c0_body.extend_from_slice(&simple_block(9, 10, false, b"ignored-subtitle"));
        let cluster0 = elem(&[0x1F, 0x43, 0xB6, 0x75], &c0_body);

        let mut c1_body = Vec::new();
        c1_body.extend_from_slice(&elem(&[0xE7], &1000u16.to_be_bytes())); // Timestamp 1000
        c1_body.extend_from_slice(&simple_block(1, 0, false, b"v1-nonkf"));
        c1_body.extend_from_slice(&simple_block(1, 40, true, b"v1-kf"));
        c1_body.extend_from_slice(&simple_block(2, 40, true, b"a1"));
        let cluster1 = elem(&[0x1F, 0x43, 0xB6, 0x75], &c1_body);

        // SeekHead zeigt auf Cues am Ende.
        let make_seek_head = |cues_rel: u16| {
            let mut seek = Vec::new();
            seek.extend_from_slice(&elem(&[0x53, 0xAB], &[0x1C, 0x53, 0xBB, 0x6B]));
            seek.extend_from_slice(&elem(&[0x53, 0xAC], &cues_rel.to_be_bytes()));
            elem(&[0x11, 0x4D, 0x9B, 0x74], &elem(&[0x4D, 0xBB], &seek))
        };
        let sh_len = make_seek_head(0).len();
        let sh = make_seek_head(u16::try_from(sh_len + cluster0.len() + cluster1.len()).unwrap());
        assert_eq!(sh.len(), sh_len);

        // Cluster-Offsets in Cues inkl. SeekHead und CueRelativePosition=96.
        let c0_pos = u16::try_from(sh.len()).unwrap();
        let c1_pos = u16::try_from(sh.len() + cluster0.len()).unwrap();

        let mut track_pos_first = Vec::new();
        track_pos_first.extend_from_slice(&elem(&[0xF7], &[1]));
        track_pos_first.extend_from_slice(&elem(&[0xF1], &c0_pos.to_be_bytes()));
        let mut cue_first = Vec::new();
        cue_first.extend_from_slice(&elem(&[0xB3], &[0]));
        cue_first.extend_from_slice(&elem(&[0xB7], &track_pos_first));

        let mut track_pos_second = Vec::new();
        track_pos_second.extend_from_slice(&elem(&[0xF7], &[1]));
        track_pos_second.extend_from_slice(&elem(&[0xF1], &c1_pos.to_be_bytes()));
        track_pos_second.extend_from_slice(&elem(&[0xF0], &[96]));
        let mut cue_second = Vec::new();
        cue_second.extend_from_slice(&elem(&[0xB3], &1040u16.to_be_bytes()));
        cue_second.extend_from_slice(&elem(&[0xB7], &track_pos_second));

        let mut cues_body = Vec::new();
        cues_body.extend_from_slice(&elem(&[0xBB], &cue_first));
        cues_body.extend_from_slice(&elem(&[0xBB], &cue_second));
        let cues = elem(&[0x1C, 0x53, 0xBB, 0x6B], &cues_body);

        let mut seg_body = Vec::new();
        seg_body.extend_from_slice(&sh);
        seg_body.extend_from_slice(&cluster0);
        seg_body.extend_from_slice(&cluster1);
        seg_body.extend_from_slice(&cues);

        let mut file = ebml;
        file.extend_from_slice(&elem(&[0x18, 0x53, 0x80, 0x67], &seg_body));
        file
    }

    #[test]
    fn reads_laced_frames_skips_unwanted_tracks_and_seeks_with_relative_cues() {
        let bytes = sample_mkv_with_relative_cues();
        let mut stream = MkvStream::new(Cursor::new(bytes), 1).unwrap();
        let wanted = |t: u64| t == 1 || t == 2;

        let f0 = stream.next_frame(wanted).unwrap().unwrap();
        assert_eq!((f0.track, f0.timestamp_ticks, f0.keyframe), (1, 0, true));
        assert_eq!(f0.data, b"v0-kf");

        let f1 = stream.next_frame(wanted).unwrap().unwrap();
        let f2 = stream.next_frame(wanted).unwrap().unwrap();
        assert_eq!((f1.track, f1.data.as_slice()), (2, &b"a00"[..]));
        assert_eq!((f2.track, f2.data.as_slice()), (2, &b"a01"[..]));

        // Spur 9 wurde uebersprungen; naechstes Paket kommt aus Cluster 1.
        let f3 = stream.next_frame(wanted).unwrap().unwrap();
        assert_eq!(
            (f3.track, f3.timestamp_ticks, f3.keyframe),
            (1, 1000, false)
        );

        // Seek zu 1040 trotz CueRelativePosition=96: landet sauber am Keyframe in Cluster 1.
        stream.seek(1040).unwrap();
        let after = stream.next_frame(wanted).unwrap().unwrap();
        assert_eq!(
            (after.track, after.timestamp_ticks, after.keyframe),
            (1, 1040, true)
        );
        assert_eq!(after.data, b"v1-kf");
    }

    #[test]
    fn seeks_without_cues_via_cluster_scan() {
        let ebml = elem(&[0x1A, 0x45, 0xDF, 0xA3], &[0x42, 0x86, 0x81, 0x01]);
        let mut c0 = elem(&[0xE7], &[0]);
        c0.extend_from_slice(&simple_block(1, 0, true, b"first"));
        let mut c1 = elem(&[0xE7], &500u16.to_be_bytes());
        c1.extend_from_slice(&simple_block(1, 0, true, b"second"));

        let mut seg = Vec::new();
        seg.extend_from_slice(&elem(&[0x1F, 0x43, 0xB6, 0x75], &c0));
        seg.extend_from_slice(&elem(&[0x1F, 0x43, 0xB6, 0x75], &c1));

        let mut file = ebml;
        file.extend_from_slice(&elem(&[0x18, 0x53, 0x80, 0x67], &seg));

        let mut stream = MkvStream::new(Cursor::new(file), 1).unwrap();
        stream.seek(500).unwrap();
        let f = stream.next_frame(|t| t == 1).unwrap().unwrap();
        assert_eq!(
            (f.timestamp_ticks, f.data.as_slice()),
            (500, &b"second"[..])
        );
    }
}
