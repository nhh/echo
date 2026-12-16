//! Extradata- und NAL-Hilfsfunktionen fuer H.264 (`avcC`) und H.265 (`hvcC`).
//!
//! Container wie MKV und MP4 speichern Video-Pakete laengenpraefixiert
//! (AVCC/HVCC) und legen SPS/PPS/VPS getrennt in `CodecPrivate` bzw.
//! `avcC`/`hvcC` ab. Hier werden sie sauber in einzelne NAL-Einheiten bzw.
//! Annex-B-Stroeme fuer die Decoder ueberfuehrt.

use crate::cinema::CinemaError;

/// Vier-Byte-Startcode nach Annex B (`00 00 00 01`).
pub(super) const START_CODE: [u8; 4] = [0, 0, 0, 1];

/// Zerlegte Parameter aus `avcC` oder `hvcC`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NalConfig {
    /// Laenge des Groessenfelds vor jeder NAL-Einheit (1, 2, 3 oder 4 Byte).
    pub length_size: usize,
    /// Parameter-Sets (SPS/PPS bzw. VPS/SPS/PPS) ohne Startcode.
    pub parameter_sets: Vec<Vec<u8>>,
}

/// Liest einen ISO/IEC 14496-15 `AVCDecoderConfigurationRecord` (`avcC`).
pub fn parse_avcc(data: &[u8]) -> Result<NalConfig, CinemaError> {
    if data.len() < 7 {
        return Err(CinemaError::Codec("avcC zu kurz".into()));
    }
    let length_size = usize::from(data[4] & 0x03) + 1;
    let mut pos = 5;
    let mut sets = Vec::new();

    let sps_count = usize::from(data[pos] & 0x1f);
    pos += 1;
    for _ in 0..sps_count {
        let nal = read_u16_nal(data, &mut pos, "avcC SPS")?;
        sets.push(nal);
    }

    if pos >= data.len() {
        return Err(CinemaError::Codec("avcC ohne PPS-Anzahl".into()));
    }
    let pps_count = usize::from(data[pos]);
    pos += 1;
    for _ in 0..pps_count {
        let nal = read_u16_nal(data, &mut pos, "avcC PPS")?;
        sets.push(nal);
    }

    Ok(NalConfig {
        length_size,
        parameter_sets: sets,
    })
}

/// Liest einen ISO/IEC 14496-15 `HEVCDecoderConfigurationRecord` (`hvcC`).
pub fn parse_hvcc(data: &[u8]) -> Result<NalConfig, CinemaError> {
    if data.len() < 23 {
        return Err(CinemaError::Codec("hvcC zu kurz".into()));
    }
    let length_size = usize::from(data[21] & 0x03) + 1;
    let num_arrays = usize::from(data[22]);
    let mut pos = 23;
    let mut sets = Vec::new();

    for _ in 0..num_arrays {
        if pos + 3 > data.len() {
            return Err(CinemaError::Codec("hvcC Array-Kopf abgeschnitten".into()));
        }
        // Byte 0: array_completeness + NAL-Typ, Bytes 1..3: Anzahl NALUs.
        let count = usize::from(u16::from_be_bytes([data[pos + 1], data[pos + 2]]));
        pos += 3;
        for _ in 0..count {
            let nal = read_u16_nal(data, &mut pos, "hvcC NALU")?;
            sets.push(nal);
        }
    }

    Ok(NalConfig {
        length_size,
        parameter_sets: sets,
    })
}

fn read_u16_nal(data: &[u8], pos: &mut usize, label: &str) -> Result<Vec<u8>, CinemaError> {
    if *pos + 2 > data.len() {
        return Err(CinemaError::Codec(format!("{label}: Laenge fehlt")));
    }
    let len = usize::from(u16::from_be_bytes([data[*pos], data[*pos + 1]]));
    *pos += 2;
    if *pos + len > data.len() {
        return Err(CinemaError::Codec(format!("{label}: Daten abgeschnitten")));
    }
    let nal = data[*pos..*pos + len].to_vec();
    *pos += len;
    Ok(nal)
}

/// Zerlegt ein Paket in einzelne NAL-Einheiten (ohne Startcodes).
/// Erkennt laengenpraefixierte Pakete (AVCC/HVCC) ebenso wie bereits
/// vorliegendes Annex B (Fallback fuer manche MKV-Muxer).
#[must_use]
pub fn split_nals(packet: &[u8], length_size: usize) -> Vec<&[u8]> {
    if length_size == 0 || length_size > 4 {
        return split_annex_b(packet);
    }
    if let Some(nals) = try_split_length_prefixed(packet, length_size) {
        return nals;
    }
    split_annex_b(packet)
}

fn try_split_length_prefixed(packet: &[u8], length_size: usize) -> Option<Vec<&[u8]>> {
    let mut pos = 0;
    let mut out = Vec::new();
    while pos < packet.len() {
        if pos + length_size > packet.len() {
            return None;
        }
        let mut len = 0usize;
        for &b in &packet[pos..pos + length_size] {
            len = (len << 8) | usize::from(b);
        }
        pos += length_size;
        if len == 0 || pos + len > packet.len() {
            return None;
        }
        out.push(&packet[pos..pos + len]);
        pos += len;
    }
    (!out.is_empty()).then_some(out)
}

/// Zerlegt einen Annex-B-Bytestrom (3- oder 4-Byte-Startcodes) in NAL-Slices.
#[must_use]
pub fn split_annex_b(data: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut i = 0;
    let mut nal_start: Option<usize> = None;
    while i < data.len() {
        let code_len = if i + 4 <= data.len() && data[i..i + 4] == [0, 0, 0, 1] {
            4
        } else if i + 3 <= data.len() && data[i..i + 3] == [0, 0, 1] {
            3
        } else {
            0
        };
        if code_len > 0 {
            if let Some(start) = nal_start {
                let slice = trim_trailing_zeros(&data[start..i]);
                if !slice.is_empty() {
                    out.push(slice);
                }
            }
            i += code_len;
            nal_start = Some(i);
        } else {
            i += 1;
        }
    }
    if let Some(start) = nal_start {
        let slice = trim_trailing_zeros(&data[start..]);
        if !slice.is_empty() {
            out.push(slice);
        }
    }
    out
}

fn trim_trailing_zeros(mut slice: &[u8]) -> &[u8] {
    while slice.last() == Some(&0) {
        slice = &slice[..slice.len() - 1];
    }
    slice
}

/// Schreibt NAL-Einheiten mit `00 00 00 01`-Startcodes in `out`.
pub fn write_annex_b<'a>(nals: impl IntoIterator<Item = &'a [u8]>, out: &mut Vec<u8>) {
    for nal in nals {
        if !nal.is_empty() {
            out.extend_from_slice(&START_CODE);
            out.extend_from_slice(nal);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_avcc_and_splits_length_prefixed_packets() {
        // Minimal gueltiges avcC: 1 SPS (3 Byte), 1 PPS (2 Byte), length_size = 4.
        let avcc = [
            1, 0x64, 0x00, 0x1f, 0xff, // version, profile, compat, level, len_size=4
            0xe1, 0x00, 0x03, 0x67, 0x64, 0x00, // 1 SPS
            0x01, 0x00, 0x02, 0x68, 0xee, // 1 PPS
        ];
        let cfg = parse_avcc(&avcc).unwrap();
        assert_eq!(cfg.length_size, 4);
        assert_eq!(
            cfg.parameter_sets,
            vec![vec![0x67, 0x64, 0x00], vec![0x68, 0xee]]
        );

        let packet = [
            0, 0, 0, 3, 0x65, 0x88, 0x84, // IDR
            0, 0, 0, 2, 0x06, 0x05, // SEI
        ];
        let nals = split_nals(&packet, cfg.length_size);
        assert_eq!(nals, vec![&[0x65, 0x88, 0x84][..], &[0x06, 0x05][..]]);

        let mut annex = Vec::new();
        write_annex_b(nals, &mut annex);
        assert_eq!(
            split_annex_b(&annex),
            vec![&[0x65, 0x88, 0x84][..], &[0x06, 0x05][..]]
        );
    }

    #[test]
    fn parses_hvcc_and_falls_back_to_annex_b() {
        let mut hvcc = vec![0u8; 23];
        hvcc[0] = 1;
        hvcc[21] = 0xff; // length_size = 4
        hvcc[22] = 2; // 2 arrays (VPS + SPS)
        hvcc.extend_from_slice(&[32, 0, 1, 0, 2, 0x40, 0x01]);
        hvcc.extend_from_slice(&[33, 0, 1, 0, 3, 0x42, 0x01, 0xaa]);
        let cfg = parse_hvcc(&hvcc).unwrap();
        assert_eq!(cfg.length_size, 4);
        assert_eq!(
            cfg.parameter_sets,
            vec![vec![0x40, 0x01], vec![0x42, 0x01, 0xaa]]
        );

        // Annex-B-Paket mit 3-Byte-Startcode wird ueber Fallback erkannt.
        let annex = [0, 0, 1, 0x26, 0x01, 0xaf];
        assert_eq!(split_nals(&annex, 4), vec![&[0x26, 0x01, 0xaf][..]]);
    }

    #[test]
    fn rejects_truncated_records() {
        assert!(parse_avcc(&[1, 2, 3]).is_err());
        assert!(parse_hvcc(&[1; 10]).is_err());
    }
}
