//! Konstanten des Protokolls.

/// Feste Groessen und Kennungen der Leitung.
#[derive(Debug)]
pub struct Wire;

impl Wire {
    /// ALPN-Kennung, bewusst ohne Version: so kommt die Verbindung zustande,
    /// und die Versionen werden im Handschlag verglichen, wo der Server einen
    /// lesbaren Grund senden kann. Mit einer Version in der Kennung lehnte
    /// schon TLS ab, und der Nutzer saehe nur "no application protocol".
    pub const ALPN: &'static [u8] = b"echo";

    /// Steigt bei jeder Aenderung an den Nachrichten, weil postcard wie
    /// MemoryPack nicht versionstolerant ist. Server und Client werden
    /// zusammen ausgeliefert. Der Rust-Port setzt die Zaehlung des
    /// C#-Vorgaengers (21) fort, mit dem er nicht spricht.
    pub const VERSION: u32 = 41;

    pub const DEFAULT_PORT: u16 = 9988;

    /// Adress-Schema, an dem der Client den eigenen Server erkennt.
    pub const SCHEME: &'static str = "echo://";

    pub const MAX_MESSAGE_BYTES: usize = 1 << 20;
    pub const MAX_VOICE_FRAME_BYTES: usize = 1500;

    /// Ein Keyframe bei 720p liegt im Bereich von hunderttausend Byte; eine
    /// Million laesst Luft nach oben (echo-49).
    pub const MAX_VIDEO_FRAME_BYTES: usize = 1_000_000;

    /// Ein langes GIF liegt bei ein paar Megabyte; mehr gehoert in den
    /// Dateibereich (echo-166).
    pub const MAX_CHAT_IMAGE_BYTES: u64 = 16 * 1024 * 1024;

    /// Mehr zeigt kein Bildschirm, und der Empfaenger muss es dekodieren koennen.
    pub const MAX_CHAT_IMAGE_SIDE: u32 = 16384;

    /// So viele Bilder traegt eine Chatnachricht (echo-345): genug fuer einen
    /// Abend voller Screenshots, ohne dass eine Nachricht den Verlauf sprengt.
    pub const MAX_CHAT_IMAGES: usize = 50;

    /// So viele Videos traegt eine Nachricht, ein Post oder ein Kommentar
    /// (echo-386).
    pub const MAX_VIDEOS: usize = 10;

    /// Eigene Emojis (echo-284) sind klein; ein animiertes GIF wie auf
    /// slackmojis.com bleibt meist unter einem Megabyte.
    pub const MAX_EMOJI_BYTES: u64 = 2 * 1024 * 1024;
    pub const MAX_EMOJI_SIDE: u32 = 512;

    /// Profilbilder (echo-372) verkleinert schon der Client; das hier haelt
    /// nur Unfug fern.
    pub const MAX_AVATAR_BYTES: u64 = 4 * 1024 * 1024;
    pub const MAX_AVATAR_SIDE: u32 = 1024;
    /// Zeichen in „Über mich“.
    pub const MAX_BIO_CHARS: usize = 190;

    /// Praefixlaenge des privaten Netzes eines Servers (echo-388): Platz fuer
    /// jeden Schluessel, der je beitritt, damit Adressen nie neu vergeben
    /// werden muessen.
    pub const VPN_PREFIX: u8 = 16;

    /// MTU des Adapters im privaten Netz: das Mindeste, das viele Programme
    /// erwarten, und klein genug fuer ein Datagramm auf ueblichen Leitungen.
    pub const VPN_MTU: u16 = 1280;

    /// Damit schliesst der Server einen Tunnel, den derselbe Schluessel an
    /// einem anderen Rechner abgeloest hat. Der alte darf sich nicht von
    /// selbst neu verbinden, sonst loesen sich beide endlos ab.
    pub const VPN_REPLACED: u32 = 1;

    /// Ein Emoji-Name: 2 bis 32 Zeichen aus a-z, 0-9 und '_', wie in Slack.
    #[must_use]
    pub fn is_emoji_name(name: &str) -> bool {
        (2..=32).contains(&name.len())
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    }

    /// Macht aus einem Dateinamen einen Emoji-Namen: klein, Trenner werden
    /// '_', alles andere faellt weg. `None`, wenn nichts Brauchbares bleibt.
    #[must_use]
    pub fn emoji_name_from(stem: &str) -> Option<String> {
        let mut name = String::new();
        for c in stem.chars().flat_map(char::to_lowercase) {
            match c {
                'a'..='z' | '0'..='9' => name.push(c),
                'ä' => name.push_str("ae"),
                'ö' => name.push_str("oe"),
                'ü' => name.push_str("ue"),
                'ß' => name.push_str("ss"),
                '_' | '-' | ' ' | '.' if !name.ends_with('_') && !name.is_empty() => {
                    name.push('_');
                }
                _ => {}
            }
        }
        let name: String = name.trim_end_matches('_').chars().take(32).collect();
        Self::is_emoji_name(&name).then_some(name)
    }
}

#[cfg(test)]
mod emoji_name_tests {
    use super::Wire;

    #[test]
    fn names_follow_slack() {
        assert!(Wire::is_emoji_name("party_parrot"));
        assert!(!Wire::is_emoji_name("a"));
        assert!(!Wire::is_emoji_name("Pog"));
        assert!(!Wire::is_emoji_name(&"x".repeat(33)));
        assert_eq!(
            Wire::emoji_name_from("Party-Parrot (1)").as_deref(),
            Some("party_parrot_1")
        );
        assert_eq!(Wire::emoji_name_from("Grüße").as_deref(), Some("gruesse"));
        assert_eq!(Wire::emoji_name_from("!!"), None);
    }
}
