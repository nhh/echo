//! Opus-Pakete vom Netz zum Render-Thread, ohne Lock und ohne Allokation
//! (echo-85).
//!
//! Vorher dekodierte der Netz-Thread unter einem Lock, den auch der
//! Render-Thread alle 10 ms nahm. Wurde der Netz-Thread mitten darin
//! verdraengt, stand die Wiedergabe eine ganze Zeitscheibe lang, und das
//! knackte. Jetzt legt das Netz das Paket nur ab; dekodiert wird beim
//! Abspielen, vom Render-Thread allein.

use rtrb::{Consumer, Producer, RingBuffer};

use super::codec::MAX_PACKET_BYTES;

/// Ein Paket in festem Speicher: so wandert es ohne Allokation durch
/// Ringpuffer und Jitter-Puffer.
#[derive(Clone)]
pub(crate) struct Packet {
    len: u16,
    bytes: [u8; MAX_PACKET_BYTES],
}

impl std::fmt::Debug for Packet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Packet")
            .field("len", &self.len)
            .finish_non_exhaustive()
    }
}

impl Packet {
    pub(crate) const EMPTY: Self = Self {
        len: 0,
        bytes: [0; MAX_PACKET_BYTES],
    };

    /// `None`, wenn `bytes` laenger ist als jedes Opus-Paket.
    pub(crate) fn new(bytes: &[u8]) -> Option<Self> {
        let mut packet = Self::EMPTY;
        packet.set(bytes).then_some(packet)
    }

    /// Ueberschreibt den Inhalt; false, wenn `bytes` nicht passt.
    pub(crate) fn set(&mut self, bytes: &[u8]) -> bool {
        let Ok(len) = u16::try_from(bytes.len()) else {
            return false;
        };
        let Some(target) = self.bytes.get_mut(..bytes.len()) else {
            return false;
        };
        target.copy_from_slice(bytes);
        self.len = len;
        true
    }

    pub(crate) fn as_slice(&self) -> &[u8] {
        &self.bytes[..usize::from(self.len)]
    }
}

/// Was im Postfach liegt. Die Sequenznummer reist mit, fuer den
/// Jitter-Puffer (echo-141), und die Sendezeit, nach der Filmton zum Bild
/// spielt (echo-163). Eine leere Nutzlast ist die Endmarke.
#[derive(Debug, Clone)]
pub(crate) struct Posted {
    pub(crate) sequence: u16,
    pub(crate) stamp: u32,
    pub(crate) packet: Packet,
}

/// Legt ein Postfach mit Platz fuer `capacity` Pakete an: ein Schreiber
/// (Netz), ein Leser (Render-Thread).
pub(crate) fn inbox(capacity: usize) -> (InboxWriter, InboxReader) {
    let (producer, consumer) = RingBuffer::new(capacity);
    (InboxWriter(producer), InboxReader(consumer))
}

/// Die Netz-Seite.
#[derive(Debug)]
pub(crate) struct InboxWriter(Producer<Posted>);

impl InboxWriter {
    /// Kopiert das Paket hinein. False, wenn es zu gross ist oder das
    /// Postfach voll.
    ///
    /// Anders als im C#-Vorbild faellt bei vollem Postfach das neue Paket
    /// weg, nicht das aelteste: im lockfreien Ringpuffer darf nur der Leser
    /// vorn entnehmen. Voll wird es nur, wenn gerade nichts abspielt; der
    /// Jitter-Puffer behandelt den Sprung danach als neuen Anfang.
    pub(crate) fn post(&mut self, bytes: &[u8], sequence: u16, stamp: u32) -> bool {
        let Some(packet) = Packet::new(bytes) else {
            return false;
        };
        self.0
            .push(Posted {
                sequence,
                stamp,
                packet,
            })
            .is_ok()
    }
}

/// Die Seite des Render-Threads.
#[derive(Debug)]
pub(crate) struct InboxReader(Consumer<Posted>);

impl InboxReader {
    pub(crate) fn take(&mut self) -> Option<Posted> {
        self.0.pop().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packets_pass_in_order_with_sequence_and_stamp() {
        let (mut writer, mut reader) = inbox(4);
        assert!(writer.post(b"one", 1, 10));
        assert!(writer.post(b"two", 2, 30));

        let first = reader.take().unwrap();
        assert_eq!(
            (first.packet.as_slice(), first.sequence, first.stamp),
            (&b"one"[..], 1, 10)
        );
        assert_eq!(reader.take().unwrap().packet.as_slice(), b"two");
        assert!(reader.take().is_none());
    }

    #[test]
    fn a_full_inbox_and_an_oversized_packet_are_refused() {
        let (mut writer, mut reader) = inbox(2);
        assert!(writer.post(b"a", 0, 0));
        assert!(writer.post(b"b", 1, 0));
        assert!(!writer.post(b"c", 2, 0));
        assert!(!writer.post(&[0; MAX_PACKET_BYTES + 1], 3, 0));

        while reader.take().is_some() {}
        assert!(writer.post(&[0; MAX_PACKET_BYTES], 4, 0));
        assert_eq!(
            reader.take().unwrap().packet.as_slice().len(),
            MAX_PACKET_BYTES
        );
    }

    #[test]
    fn an_empty_packet_is_the_end_marker() {
        let (mut writer, mut reader) = inbox(1);
        assert!(writer.post(&[], 9, 0));
        assert!(reader.take().unwrap().packet.as_slice().is_empty());
        assert!(format!("{:?}", Packet::EMPTY).contains("len"));
    }
}
