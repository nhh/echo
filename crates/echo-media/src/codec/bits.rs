//! Bitweises Lesen eines Rahmens, das hoechstwertige Bit zuerst (A/52,
//! Abschnitt 5.3; DTS liest genauso).

/// Liest einen Rahmen Bit fuer Bit. Hinter dem Ende kommen Nullen; ob ein
/// Rahmen zu kurz war, sagt `overrun`, damit der Decoder ihn verwerfen kann,
/// statt mitten im Block abzubrechen.
///
/// Die Bytes werden in einen eigenen Puffer kopiert, der ueber die Rahmen
/// hinweg wiederverwendet wird: nach dem ersten Rahmen allokiert `reset`
/// nichts mehr.
#[derive(Debug, Default)]
pub(crate) struct BitReader {
    data: Vec<u8>,
    position: usize,
}

impl BitReader {
    /// Beginnt einen neuen Rahmen.
    pub(crate) fn reset(&mut self, frame: &[u8]) {
        self.data.clear();
        self.data.extend_from_slice(frame);
        self.position = 0;
    }

    /// Die Zahl der gelesenen Bits.
    #[cfg(test)]
    pub(crate) fn position(&self) -> usize {
        self.position
    }

    /// Wurde ueber das Ende des Rahmens hinaus gelesen?
    pub(crate) fn overrun(&self) -> bool {
        self.position > self.data.len() * 8
    }

    /// Liest `bits` (0 bis 32) Bits als vorzeichenlose Zahl. Wie beim
    /// C#-Vorgaenger bleiben bei mehr als 32 Bits die letzten 32.
    pub(crate) fn read(&mut self, bits: u32) -> u32 {
        let mut value = 0u64;
        let mut remaining = bits;
        while remaining > 0 {
            let offset = u32::try_from(self.position & 7).unwrap_or(0);
            let available = 8 - offset;
            let take = available.min(remaining);
            let byte = self.data.get(self.position >> 3).copied().unwrap_or(0);
            let chunk = (u32::from(byte) >> (available - take)) & ((1 << take) - 1);
            value = (value << take) | u64::from(chunk);
            self.position = self.position.saturating_add(take as usize);
            remaining -= take;
        }
        // Gewollt: nur die unteren 32 Bits zaehlen (siehe oben).
        #[allow(clippy::cast_possible_truncation)]
        let low = value as u32;
        low
    }

    /// Liest `bits` Bits als Index.
    pub(crate) fn read_index(&mut self, bits: u32) -> usize {
        self.read(bits) as usize
    }

    /// Liest `bits` Bits als kleine Zahl mit Vorzeichen-freiem Wert (bis 31
    /// Bits), fuer Rechnungen in `i32`.
    pub(crate) fn read_int(&mut self, bits: u32) -> i32 {
        i32::try_from(self.read(bits)).unwrap_or(i32::MAX)
    }

    /// Liest `bits` Bits als Zweierkomplement.
    pub(crate) fn read_signed(&mut self, bits: u32) -> i32 {
        let value = self.read(bits);
        if bits == 0 || bits >= 32 {
            return i32::from_ne_bytes(value.to_ne_bytes());
        }
        let shift = 32 - bits;
        i32::from_ne_bytes((value << shift).to_ne_bytes()) >> shift
    }

    pub(crate) fn read_flag(&mut self) -> bool {
        self.read(1) == 1
    }

    pub(crate) fn skip(&mut self, bits: usize) {
        self.position = self.position.saturating_add(bits);
    }

    /// Ueberliest `bits` Bits, wenn das Flag davor gesetzt ist.
    pub(crate) fn skip_if(&mut self, bits: usize) {
        if self.read_flag() {
            self.skip(bits);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn reader(bytes: &[u8]) -> BitReader {
        let mut bits = BitReader::default();
        bits.reset(bytes);
        bits
    }

    #[test]
    fn reads_the_highest_bit_first() {
        let mut bits = reader(&[0b1010_0000, 0xff]);
        assert!(bits.read_flag());
        assert_eq!(bits.read(3), 0b010);
        assert_eq!(bits.read(8), 0b0000_1111);
        assert_eq!(bits.position(), 12);
    }

    #[test]
    fn behind_the_end_come_zeros_and_an_overrun() {
        let mut bits = reader(&[0xff]);
        assert_eq!(bits.read(12), 0xff0);
        assert!(bits.overrun());
    }

    #[test]
    fn signed_values_are_twos_complement() {
        let mut bits = reader(&[0b1110_0111, 0x80, 0, 0, 0]);
        assert_eq!(bits.read_signed(3), -1);
        assert_eq!(bits.read_signed(5), 7);
        assert_eq!(bits.read_signed(32), i32::MIN);
        assert_eq!(bits.read_signed(0), 0);
    }

    #[test]
    fn skipping_counts_like_reading() {
        let mut bits = reader(&[0x0f]);
        bits.skip(4);
        assert_eq!(bits.read(4), 0xf);
        assert!(!bits.overrun());
        bits.skip_if(100);
        assert_eq!(bits.position(), 9);
        assert!(bits.overrun());
    }

    /// Bitweise gelesen wie im C#-Vorgaenger: jedes Bit einzeln.
    fn read_slowly(bytes: &[u8], position: usize, bits: u32) -> u32 {
        let mut value = 0u32;
        for i in 0..bits as usize {
            let p = position + i;
            let bit = bytes.get(p >> 3).map_or(0, |b| (b >> (7 - (p & 7))) & 1);
            value = (value << 1) | u32::from(bit);
        }
        value
    }

    proptest! {
        #[test]
        fn reads_like_bit_by_bit(bytes in proptest::collection::vec(any::<u8>(), 0..16),
                                 widths in proptest::collection::vec(0u32..=32, 0..12)) {
            let mut bits = reader(&bytes);
            let mut position = 0;
            for width in widths {
                prop_assert_eq!(bits.read(width), read_slowly(&bytes, position, width));
                position += width as usize;
            }
        }
    }
}
