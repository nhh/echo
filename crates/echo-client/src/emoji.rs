//! Die Emojis des Pickers (echo-283) mit deutschen Suchwoertern. Eine
//! feste, kleine Auswahl statt der ganzen Unicode-Tabelle: die reicht fuer
//! Reaktionen und haelt den Client klein. Eigene Emojis des Servers kommen
//! mit echo-284 dazu.

/// Die Schnellauswahl ueber der Liste.
pub const QUICK: [&str; 6] = ["👍", "❤️", "😂", "🎉", "😮", "😢"];

/// Emoji und Suchwoerter, nach Gruppen geordnet.
pub const EMOJIS: &[(&str, &str)] = &[
    // Gesichter
    ("😀", "grinsen lachen froh"),
    ("😃", "grinsen freude"),
    ("😄", "lachen augen"),
    ("😁", "strahlen zaehne"),
    ("😆", "lachen zugekniffen"),
    ("😅", "schweiss erleichtert"),
    ("🤣", "rofl boden lachen"),
    ("😂", "traenen lachen lol"),
    ("🙂", "laecheln"),
    ("🙃", "kopfueber ironie"),
    ("😉", "zwinkern"),
    ("😊", "laecheln rot"),
    ("😇", "engel heiligenschein"),
    ("🥰", "verliebt herzen"),
    ("😍", "herzaugen verliebt"),
    ("🤩", "sterne begeistert"),
    ("😘", "kuss"),
    ("😋", "lecker zunge"),
    ("😛", "zunge"),
    ("😜", "zunge zwinkern"),
    ("🤪", "verrueckt"),
    ("🤑", "geld"),
    ("🤗", "umarmen"),
    ("🤭", "hand mund kichern"),
    ("🤫", "psst leise"),
    ("🤔", "denken nachdenken hmm"),
    ("🤐", "mund zu"),
    ("🤨", "skeptisch augenbraue"),
    ("😐", "neutral"),
    ("😑", "ausdruckslos"),
    ("😶", "sprachlos"),
    ("😏", "grinsen schief"),
    ("😒", "genervt"),
    ("🙄", "augen rollen"),
    ("😬", "grimasse peinlich"),
    ("😌", "erleichtert"),
    ("😔", "nachdenklich traurig"),
    ("😪", "muede"),
    ("😴", "schlafen zzz afk"),
    ("😷", "maske krank"),
    ("🤒", "fieber krank"),
    ("🤢", "uebel"),
    ("🤮", "kotzen"),
    ("🥵", "heiss"),
    ("🥶", "kalt frieren"),
    ("😵", "schwindelig"),
    ("🤯", "kopf explodiert"),
    ("🤠", "cowboy"),
    ("🥳", "party feiern"),
    ("😎", "cool sonnenbrille"),
    ("🤓", "nerd brille"),
    ("🧐", "monokel"),
    ("😕", "verwirrt"),
    ("😟", "besorgt"),
    ("🙁", "traurig"),
    ("😮", "staunen wow oh"),
    ("😯", "still staunen"),
    ("😲", "erstaunt"),
    ("😳", "rot erroetet"),
    ("🥺", "bitte"),
    ("😨", "angst"),
    ("😰", "angstschweiss"),
    ("😢", "weinen traurig"),
    ("😭", "heulen"),
    ("😱", "schreien schock"),
    ("😖", "verwirrt"),
    ("😞", "enttaeuscht"),
    ("😓", "schweiss"),
    ("😩", "erschoepft"),
    ("😫", "muede fertig"),
    ("🥱", "gaehnen"),
    ("😤", "schnauben triumph"),
    ("😡", "wut wuetend"),
    ("😠", "aerger"),
    ("🤬", "fluchen"),
    ("😈", "teufel"),
    ("💀", "totenkopf tot"),
    ("💩", "kacke"),
    ("🤡", "clown"),
    ("👻", "geist"),
    ("👽", "alien"),
    ("🤖", "roboter bot"),
    // Gesten
    ("👍", "daumen hoch gut ja ok"),
    ("👎", "daumen runter schlecht nein"),
    ("👌", "ok"),
    ("✌️", "frieden sieg"),
    ("🤞", "daumen druecken glueck"),
    ("🤘", "rock"),
    ("🤙", "ruf an"),
    ("👋", "winken hallo tschuess"),
    ("👏", "klatschen applaus"),
    ("🙌", "hurra jubel"),
    ("👐", "offene haende"),
    ("🤝", "handschlag deal"),
    ("🙏", "danke bitte beten"),
    ("💪", "stark muskel"),
    ("👀", "augen schauen"),
    ("🫡", "salut"),
    ("🤷", "achselzucken egal"),
    ("🤦", "facepalm"),
    // Herzen und Zeichen
    ("❤️", "herz liebe rot"),
    ("🧡", "herz orange"),
    ("💛", "herz gelb"),
    ("💚", "herz gruen"),
    ("💙", "herz blau"),
    ("💜", "herz lila"),
    ("🖤", "herz schwarz"),
    ("💔", "gebrochenes herz"),
    ("💯", "hundert perfekt"),
    ("🔥", "feuer heiss"),
    ("✨", "glitzer"),
    ("⭐", "stern"),
    ("⚡", "blitz"),
    ("💥", "knall"),
    ("💤", "schlafen zzz"),
    ("✅", "haken erledigt ja"),
    ("❌", "kreuz nein falsch"),
    ("❗", "ausrufezeichen wichtig"),
    ("❓", "fragezeichen frage"),
    ("⚠️", "warnung achtung"),
    ("🚫", "verboten"),
    ("➕", "plus"),
    ("➖", "minus"),
    // Dinge und Spiele
    ("🎉", "party feiern konfetti"),
    ("🎊", "konfetti"),
    ("🎁", "geschenk"),
    ("🏆", "pokal sieg gewonnen"),
    ("🥇", "gold erster"),
    ("🎮", "spielen controller gaming"),
    ("🕹️", "joystick"),
    ("🎲", "wuerfel"),
    ("⚔️", "schwerter kampf raid"),
    ("🛡️", "schild tank"),
    ("🏹", "bogen jaeger"),
    ("🪄", "zauberstab magier"),
    ("💎", "edelstein loot"),
    ("💰", "geld gold"),
    ("🔔", "glocke"),
    ("🎵", "musik note"),
    ("🎧", "kopfhoerer"),
    ("🎤", "mikrofon"),
    ("📢", "megafon ansage"),
    ("📌", "pin anheften"),
    ("📎", "bueroklammer"),
    ("📷", "kamera foto"),
    ("💻", "laptop"),
    ("🖥️", "bildschirm"),
    ("⏰", "wecker zeit"),
    ("🚀", "rakete"),
    // Essen und Natur
    ("☕", "kaffee"),
    ("🍺", "bier prost"),
    ("🍻", "prost anstossen"),
    ("🍕", "pizza"),
    ("🍔", "burger"),
    ("🍿", "popcorn kino"),
    ("🍰", "kuchen"),
    ("🎂", "geburtstag torte"),
    ("🌞", "sonne"),
    ("🌙", "mond nacht"),
    ("🌈", "regenbogen"),
    ("❄️", "schnee kalt"),
    ("🌹", "rose blume"),
    ("🍀", "kleeblatt glueck"),
    ("🐉", "drache"),
    ("🐺", "wolf"),
    ("🐱", "katze"),
    ("🐶", "hund"),
    ("🦄", "einhorn"),
    ("🐢", "schildkroete langsam lag"),
];

/// Die Emojis zu einer Suche: alle Woerter der Suche muessen in den
/// Suchwoertern vorkommen; Umlaute zaehlen wie ae/oe/ue.
#[must_use]
pub fn search(query: &str) -> Vec<&'static str> {
    let words: Vec<String> = query.split_whitespace().map(fold).collect();
    EMOJIS
        .iter()
        .filter(|(_, keys)| words.iter().all(|w| keys.contains(w.as_str())))
        .map(|(emoji, _)| *emoji)
        .collect()
}

fn fold(word: &str) -> String {
    word.to_lowercase()
        .replace('ä', "ae")
        .replace('ö', "oe")
        .replace('ü', "ue")
        .replace('ß', "ss")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_search_lists_everything() {
        assert_eq!(search("  ").len(), EMOJIS.len());
    }

    #[test]
    fn search_folds_case_and_umlauts() {
        assert_eq!(search("Glück"), ["🤞", "🍀"]);
        assert_eq!(search("herz gruen"), ["💚"]);
        assert!(search("gibtsnicht").is_empty());
    }

    #[test]
    fn quick_picks_are_in_the_list_and_nothing_repeats() {
        let all: Vec<_> = EMOJIS.iter().map(|(e, _)| *e).collect();
        assert!(QUICK.iter().all(|q| all.contains(q)));
        let mut unique = all.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), all.len());
    }
}
