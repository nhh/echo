//! Die parametrische Bitzuteilung aus A/52, Abschnitt 7.2.2.

use super::eac3_tables::HIGH_EFFICIENCY_POINTER;
use super::tables::{
    BAND_OF, BAND_SIZE, BAND_START, BINS, BIT_ALLOCATION_POINTER, HEARING_THRESHOLD, LOG_ADD,
};

const BANDS: usize = 50;

/// Bis zu diesem Band gilt die Tiefenkompensation (lowcomp).
const LOW_COMP_BANDS: usize = 22;

/// Beim LFE-Kanal endet die Zuteilung hinter Band 6.
const LFE_BAND_END: usize = 7;

/// Die Parameter der Bitzuteilung, die fuer alle Kanaele eines Blocks gelten
/// (baie, Abschnitt 5.4.3.30 ff.).
/// Bei den halben Abtastraten von E-AC-3 (`sample_rate_shift` 1) gilt die
/// Hoerschwelle der vollen Rate fuer halb so hohe Baender.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct BitAllocationParameters {
    pub(crate) slow_decay: i32,
    pub(crate) fast_decay: i32,
    pub(crate) slow_gain: i32,
    pub(crate) db_knee: i32,
    pub(crate) floor: i32,
    pub(crate) sample_rate_code: usize,
    pub(crate) sample_rate_shift: u32,
}

/// Die Anpassungen der Maskierungskurve eines Kanals (delta bit allocation,
/// Abschnitt 7.2.2.6). Leer, wenn keine gelten.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct DeltaAllocation {
    pub(crate) offset: [usize; Self::MAX_SEGMENTS],
    pub(crate) length: [usize; Self::MAX_SEGMENTS],
    pub(crate) adjustment: [i32; Self::MAX_SEGMENTS],
    pub(crate) segments: usize,
}

impl DeltaAllocation {
    pub(crate) const MAX_SEGMENTS: usize = 8;

    pub(crate) fn clear(&mut self) {
        self.segments = 0;
    }
}

/// Was `compute` fuer einen Kanal braucht, ausser den Exponenten.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ChannelAllocation<'a> {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) fast_gain: i32,
    pub(crate) snr_offset: i32,
    pub(crate) fast_leak: i32,
    pub(crate) slow_leak: i32,
    pub(crate) delta: Option<&'a DeltaAllocation>,
    /// hebap statt bap, fuer Kanaele mit AHT (Anhang E, 3.4.3).
    pub(crate) high_efficiency: bool,
}

/// Rechnet `bap[start..end)` fuer einen Kanal. Encoder und Decoder muessen
/// bitgenau dasselbe rechnen, darum steht hier alles in Ganzzahlen und in
/// der Reihenfolge der Norm. Die Sonderfaelle des LFE-Kanals erkennt die
/// Rechnung an seinen sieben Koeffizienten; beim Kopplungskanal beginnen die
/// Lecks bei `fast_leak`/`slow_leak`, sonst werden sie aus den Baendern
/// abgeleitet. Verlangt `start < end <= 256`.
pub(crate) fn compute(
    exponents: &[u8; BINS],
    channel: &ChannelAllocation<'_>,
    p: &BitAllocationParameters,
    bap: &mut [u8; BINS],
) {
    let (start, end) = (channel.start, channel.end);
    if start >= end || end > BINS {
        return;
    }
    let mut psd = [0i32; BINS];
    let mut band_psd = [0i32; BANDS];
    let mut excite = [0i32; BANDS];
    let mut mask = [0i32; BANDS];

    for bin in start..end {
        psd[bin] = 3072 - (i32::from(exponents[bin]) << 7);
    }

    integrate(&psd, start, end, &mut band_psd);
    let band_start = BAND_OF[start];
    let band_end = BAND_OF[end - 1] + 1;
    excite_bands(&band_psd, band_start, band_end, p, channel, &mut excite);
    mask_bands(&band_psd, &mut excite, band_start, band_end, p, &mut mask);
    apply_delta(channel.delta, &mut mask);
    let pointers = if channel.high_efficiency {
        &HIGH_EFFICIENCY_POINTER
    } else {
        &BIT_ALLOCATION_POINTER
    };
    allocate(
        &psd,
        &mask,
        start,
        end,
        channel.snr_offset,
        p.floor,
        pointers,
        bap,
    );
}

/// Schritt 7.2.2.3: die Leistungsdichte je Band, logarithmisch addiert.
fn integrate(psd: &[i32; BINS], start: usize, end: usize, band_psd: &mut [i32; BANDS]) {
    let mut bin = start;
    let mut band = BAND_OF[start];
    loop {
        let last = (BAND_START[band] + BAND_SIZE[band]).min(end);
        band_psd[band] = psd[bin];
        bin += 1;
        while bin < last {
            band_psd[band] = log_add(band_psd[band], psd[bin]);
            bin += 1;
        }
        band += 1;
        if end <= last {
            break;
        }
    }
}

fn log_add(a: i32, b: i32) -> i32 {
    let c = a - b;
    let address = usize::try_from(c.unsigned_abs() >> 1).map_or(255, |a| a.min(255));
    if c >= 0 {
        a + LOG_ADD[address]
    } else {
        b + LOG_ADD[address]
    }
}

/// Schritt 7.2.2.4: die Erregung. Vollband- und LFE-Kanaele beginnen bei
/// Band 0 mit der Tiefenkompensation; der Kopplungskanal beginnt weiter
/// oben mit den uebertragenen Lecks.
fn excite_bands(
    band_psd: &[i32; BANDS],
    band_start: usize,
    band_end: usize,
    p: &BitAllocationParameters,
    channel: &ChannelAllocation<'_>,
    excite: &mut [i32; BANDS],
) {
    let fast_gain = channel.fast_gain;
    let mut fast_leak = channel.fast_leak;
    let mut slow_leak = channel.slow_leak;
    let begin = if band_start == 0 {
        // Beim LFE-Kanal (band_end 7) gibt es kein Band 7, mit dem Band 6
        // verglichen werden koennte.
        let lfe = band_end == LFE_BAND_END;
        let mut low_comp = 0;
        low_comp = low_comp_of(low_comp, band_psd[0], band_psd[1], 0);
        excite[0] = band_psd[0] - fast_gain - low_comp;
        low_comp = low_comp_of(low_comp, band_psd[1], band_psd[2], 1);
        excite[1] = band_psd[1] - fast_gain - low_comp;
        let mut begin = 7;
        for band in 2..7 {
            let last_of_lfe = lfe && band == 6;
            if !last_of_lfe {
                low_comp = low_comp_of(low_comp, band_psd[band], band_psd[band + 1], band);
            }

            fast_leak = band_psd[band] - fast_gain;
            slow_leak = band_psd[band] - p.slow_gain;
            excite[band] = fast_leak - low_comp;
            if !last_of_lfe && band_psd[band] <= band_psd[band + 1] {
                begin = band + 1;
                break;
            }
        }

        for band in begin..band_end.min(LOW_COMP_BANDS) {
            if !(lfe && band == 6) {
                low_comp = low_comp_of(low_comp, band_psd[band], band_psd[band + 1], band);
            }

            fast_leak = (fast_leak - p.fast_decay).max(band_psd[band] - fast_gain);
            slow_leak = (slow_leak - p.slow_decay).max(band_psd[band] - p.slow_gain);
            excite[band] = (fast_leak - low_comp).max(slow_leak);
        }

        LOW_COMP_BANDS
    } else {
        band_start
    };

    for band in begin..band_end {
        fast_leak = (fast_leak - p.fast_decay).max(band_psd[band] - fast_gain);
        slow_leak = (slow_leak - p.slow_decay).max(band_psd[band] - p.slow_gain);
        excite[band] = fast_leak.max(slow_leak);
    }
}

fn low_comp_of(a: i32, b0: i32, b1: i32, band: usize) -> i32 {
    if band < 7 {
        if b0 + 256 == b1 {
            return 384;
        }
        return if b0 > b1 { (a - 64).max(0) } else { a };
    }

    if band < 20 {
        if b0 + 256 == b1 {
            return 320;
        }
        return if b0 > b1 { (a - 64).max(0) } else { a };
    }

    (a - 128).max(0)
}

/// Schritt 7.2.2.5: die Maskierungskurve aus Erregung und Hoerschwelle.
fn mask_bands(
    band_psd: &[i32; BANDS],
    excite: &mut [i32; BANDS],
    band_start: usize,
    band_end: usize,
    p: &BitAllocationParameters,
    mask: &mut [i32; BANDS],
) {
    let threshold = &HEARING_THRESHOLD[p.sample_rate_code.min(HEARING_THRESHOLD.len() - 1)];
    for band in band_start..band_end {
        if band_psd[band] < p.db_knee {
            excite[band] += (p.db_knee - band_psd[band]) >> 2;
        }

        mask[band] = excite[band].max(threshold[band >> p.sample_rate_shift]);
    }
}

/// Schritt 7.2.2.6: die uebertragenen Anpassungen, in Schritten von 6 dB.
fn apply_delta(delta: Option<&DeltaAllocation>, mask: &mut [i32; BANDS]) {
    let Some(delta) = delta else {
        return;
    };

    let mut band = 0usize;
    for segment in 0..delta.segments.min(DeltaAllocation::MAX_SEGMENTS) {
        band += delta.offset[segment];
        let code = delta.adjustment[segment];
        let change = (if code >= 4 { code - 3 } else { code - 4 }) << 7;
        let mut k = 0;
        while k < delta.length[segment] && band < BANDS {
            mask[band] += change;
            band += 1;
            k += 1;
        }
    }
}

/// Schritt 7.2.2.7: Abstand von Leistungsdichte und Maske, in bap uebersetzt.
#[allow(clippy::too_many_arguments)]
fn allocate(
    psd: &[i32; BINS],
    mask: &[i32; BANDS],
    start: usize,
    end: usize,
    snr_offset: i32,
    floor: i32,
    pointers: &[u8; 64],
    bap: &mut [u8; BINS],
) {
    let mut bin = start;
    let mut band = BAND_OF[start];
    loop {
        let last = (BAND_START[band] + BAND_SIZE[band]).min(end);
        let m = (mask[band] - snr_offset - floor).max(0);
        let m = (m & 0x1fe0) + floor;
        while bin < last {
            let address = ((psd[bin] - m) >> 5).clamp(0, 63);
            bap[bin] = pointers[address.unsigned_abs() as usize];
            bin += 1;
        }
        band += 1;
        if end <= last {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tables::{DB_PER_BIT, FAST_DECAY, FAST_GAIN, FLOOR, SLOW_DECAY, SLOW_GAIN};
    use super::*;

    fn parameters() -> BitAllocationParameters {
        BitAllocationParameters {
            slow_decay: SLOW_DECAY[2],
            fast_decay: FAST_DECAY[1],
            slow_gain: SLOW_GAIN[1],
            db_knee: DB_PER_BIT[2],
            floor: FLOOR[7],
            sample_rate_code: 0,
            sample_rate_shift: 0,
        }
    }

    fn channel(start: usize, end: usize, snr_offset: i32) -> ChannelAllocation<'static> {
        ChannelAllocation {
            start,
            end,
            fast_gain: FAST_GAIN[4],
            snr_offset,
            fast_leak: 0,
            slow_leak: 0,
            delta: None,
            high_efficiency: false,
        }
    }

    #[test]
    fn loud_bins_get_more_bits_than_quiet_ones() {
        let mut exponents = [24u8; BINS];
        exponents[10] = 0;
        let mut bap = [0u8; BINS];
        compute(&exponents, &channel(0, 100, 0), &parameters(), &mut bap);
        assert!(bap[10] > bap[50]);
        assert!(bap[100..].iter().all(|&b| b == 0));
    }

    #[test]
    fn a_delta_raises_the_mask() {
        let exponents = [4u8; BINS];
        let mut plain = [0u8; BINS];
        let mut lowered = [0u8; BINS];
        compute(&exponents, &channel(0, 253, 0), &parameters(), &mut plain);
        let delta = DeltaAllocation {
            offset: [0; 8],
            length: [50, 0, 0, 0, 0, 0, 0, 0],
            adjustment: [7, 0, 0, 0, 0, 0, 0, 0],
            segments: 1,
        };
        let with_delta = ChannelAllocation {
            delta: Some(&delta),
            ..channel(0, 253, 0)
        };
        compute(&exponents, &with_delta, &parameters(), &mut lowered);
        assert!(lowered.iter().zip(plain.iter()).all(|(l, p)| l <= p));
        assert!(lowered.iter().zip(plain.iter()).any(|(l, p)| l < p));
    }

    #[test]
    fn the_lfe_channel_and_coupling_take_their_own_paths() {
        let exponents = [6u8; BINS];
        let mut bap = [0u8; BINS];
        compute(&exponents, &channel(0, 7, 0), &parameters(), &mut bap);
        assert!(bap[..7].iter().any(|&b| b > 0));
        let coupling = ChannelAllocation {
            fast_leak: 768,
            slow_leak: 768,
            high_efficiency: true,
            ..channel(37, 253, 0)
        };
        compute(&exponents, &coupling, &parameters(), &mut bap);
        assert!(bap[37..253].iter().any(|&b| b > 0));
        // Ein leerer Bereich aendert nichts.
        let before = bap;
        compute(&exponents, &channel(10, 10, 0), &parameters(), &mut bap);
        assert_eq!(before, bap);
    }
}
