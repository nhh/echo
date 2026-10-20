//! Die Huffman-Codebuecher des DTS-Kerns (Anhang D.5).

use super::tables;
use crate::codec::bits::BitReader;
use std::sync::LazyLock;

/// Ein Codebuch, wie es in der Norm steht: `values[i]` hat den Code
/// `codes[i]` mit `lengths[i]` Bits.
#[derive(Debug)]
pub(crate) struct HuffmanSpec {
    values: &'static [i16],
    lengths: &'static [u8],
    codes: &'static [u16],
}

impl HuffmanSpec {
    pub(crate) const fn new(
        values: &'static [i16],
        lengths: &'static [u8],
        codes: &'static [u16],
    ) -> Self {
        Self {
            values,
            lengths,
            codes,
        }
    }
}

/// Ein Codebuch als Binaerbaum: Bit fuer Bit von der Wurzel bis zu einem
/// Blatt. Die laengsten Codes haben 16 Bit.
#[derive(Debug)]
pub(crate) struct Huffman {
    /// Kinder je Knoten; negativ ist ein Blatt mit dem Wert -(n + 1) + Versatz,
    /// 0 heisst: kein Kind.
    nodes: Vec<[i32; 2]>,
    minimum: i32,
}

impl Huffman {
    fn build(spec: &HuffmanSpec) -> Self {
        let minimum = spec.values.iter().map(|&v| i32::from(v)).min().unwrap_or(0);
        let mut nodes = vec![[0i32; 2]];
        for ((&value, &length), &code) in spec.values.iter().zip(spec.lengths).zip(spec.codes) {
            let mut node = 0usize;
            for bit in (0..u32::from(length)).rev() {
                let side = usize::from((code >> bit) & 1);
                if bit == 0 {
                    nodes[node][side] = -(i32::from(value) - minimum + 1);
                    break;
                }

                if nodes[node][side] == 0 {
                    nodes.push([0, 0]);
                    nodes[node][side] = i32::try_from(nodes.len() - 1).unwrap_or(0);
                }

                // Ein Blatt mitten im Pfad hiesse: das Codebuch ist nicht
                // praefixfrei. Die Tabellen sind es; der Test prueft das.
                match usize::try_from(nodes[node][side]) {
                    Ok(next) => node = next,
                    Err(_) => break,
                }
            }
        }

        Self { nodes, minimum }
    }

    /// Liest ein Symbol. Ein Pfad ins Leere kommt nur in kaputten Rahmen vor
    /// und liefert `None`.
    pub(crate) fn read(&self, bits: &mut BitReader) -> Option<i32> {
        let mut node = 0usize;
        loop {
            let next = self.nodes.get(node)?[usize::from(bits.read_flag())];
            if next < 0 {
                return Some(-next - 1 + self.minimum);
            }

            if next == 0 || bits.overrun() {
                return None;
            }

            node = usize::try_from(next).ok()?;
        }
    }
}

/// Alle Codebuecher, einmal je Prozess gebaut.
#[derive(Debug)]
pub(crate) struct Codebooks {
    /// Je ABITS 1 bis 10 die Varianten nach SEL.
    pub(crate) samples: Vec<Vec<Huffman>>,
    pub(crate) transient_mode: Vec<Huffman>,
    pub(crate) bit_allocation: Vec<Huffman>,
    pub(crate) scales: Vec<Huffman>,
}

pub(crate) static CODEBOOKS: LazyLock<Codebooks> = LazyLock::new(|| Codebooks {
    samples: tables::SAMPLES
        .iter()
        .map(|books| books.iter().map(Huffman::build).collect())
        .collect(),
    transient_mode: tables::TRANSIENT_MODE.iter().map(Huffman::build).collect(),
    bit_allocation: tables::BIT_ALLOCATION.iter().map(Huffman::build).collect(),
    scales: tables::SCALES.iter().map(Huffman::build).collect(),
});

#[cfg(test)]
mod tests {
    use super::*;

    /// Jeder Code jedes Buchs liest genau seinen Wert zurueck.
    #[test]
    fn every_code_reads_back_its_value() {
        let specs = tables::SAMPLES
            .iter()
            .flat_map(|b| b.iter())
            .chain(&tables::TRANSIENT_MODE)
            .chain(&tables::BIT_ALLOCATION)
            .chain(&tables::SCALES);
        for spec in specs {
            assert_eq!(spec.values.len(), spec.lengths.len());
            assert_eq!(spec.values.len(), spec.codes.len());
            let book = Huffman::build(spec);
            for ((&value, &length), &code) in spec.values.iter().zip(spec.lengths).zip(spec.codes) {
                let aligned = u32::from(code) << (32 - u32::from(length));
                let mut bits = BitReader::default();
                bits.reset(&aligned.to_be_bytes());
                assert_eq!(book.read(&mut bits), Some(i32::from(value)));
            }
        }
    }

    #[test]
    fn a_path_into_nothing_is_none() {
        // Die Buecher der Norm sind vollstaendig; ein unvollstaendiges zeigt,
        // was ein kaputter Rahmen liest.
        static GAPPY: HuffmanSpec = HuffmanSpec::new(&[5, 6], &[2, 2], &[0b10, 0b11]);
        static DEEP: HuffmanSpec = HuffmanSpec::new(&[5, 6], &[3, 3], &[0b000, 0b001]);
        let book = Huffman::build(&GAPPY);
        let mut bits = BitReader::default();
        bits.reset(&[0x00]);
        assert_eq!(book.read(&mut bits), None);
        bits.reset(&[0b1100_0000]);
        assert_eq!(book.read(&mut bits), Some(6));

        // Hinter dem Ende des Rahmens endet auch der Pfad.
        let book = Huffman::build(&DEEP);
        bits.reset(&[]);
        assert_eq!(book.read(&mut bits), None);
        assert_eq!(CODEBOOKS.samples.len(), 10);
    }
}
