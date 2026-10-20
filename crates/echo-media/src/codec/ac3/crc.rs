//! Die Pruefsumme der AC-3-Rahmen (A/52, Abschnitt 7.10.1).

/// Polynom x^16 + x^15 + x^2 + 1, ohne Spiegelung, Startwert 0.
const POLYNOMIAL: u16 = 0x8005;

const TABLE: [u16; 256] = make_table();

/// crc1 und crc2 sind so gewaehlt, dass der ganze Rahmen hinter dem
/// Sync-Wort den Rest 0 ergibt.
pub(crate) fn is_intact(data: &[u8]) -> bool {
    checksum(data) == 0
}

/// Der Rest von `data`. Haengt man ihn (hoechstes Byte zuerst) an, ist der
/// Rest des Ganzen 0.
pub(crate) fn checksum(data: &[u8]) -> u16 {
    data.iter().fold(0u16, |crc, &b| {
        let high = crc.to_be_bytes()[0];
        (crc << 8) ^ TABLE[usize::from(high ^ b)]
    })
}

const fn make_table() -> [u16; 256] {
    let mut table = [0u16; 256];
    let mut i = 0;
    while i < 256 {
        // Gewollt abgeschnitten: der Rest hat 16 Bit.
        #[allow(clippy::cast_possible_truncation)]
        let mut crc = (i << 8) as u16;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ POLYNOMIAL
            } else {
                crc << 1
            };
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_with_its_checksum_appended_is_intact() {
        let mut data = b"echo AC-3".to_vec();
        let crc = checksum(&data);
        data.extend_from_slice(&crc.to_be_bytes());
        assert!(is_intact(&data));
        data[0] ^= 1;
        assert!(!is_intact(&data));
    }
}
