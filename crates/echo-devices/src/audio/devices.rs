//! Welches Geraet geoeffnet wird. Standardgeraete sind die
//! "Kommunikation"-Rollen von Windows, wie beim Originalclient.

use echo_media::dsp::DeviceFormat;

/// Aufnahme oder Wiedergabe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Direction {
    Capture,
    Render,
}

impl std::fmt::Display for Direction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Capture => "capture",
            Self::Render => "playback",
        })
    }
}

/// Ein Endpunkt, wie ihn die Einstellungen anbieten.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioDevice {
    /// Die ID von Windows; bleibt ueber Neustarts gleich.
    pub id: String,
    pub name: String,
    /// Das Standardgeraet fuer Kommunikation.
    pub is_default: bool,
}

/// Ein offener Strom: welches Geraet, in welchem Format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenedDevice {
    pub id: String,
    pub name: String,
    pub format: DeviceFormat,
}

/// Was der `DeviceWatcher` meldet. Danach fragt der Client mit
/// `should_reopen`, ob er den Strom neu oeffnen muss.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceEvent {
    /// Das Standardgeraet fuer Kommunikation hat gewechselt.
    DefaultChanged(Direction),
    /// Ein Geraet kam dazu, fiel weg oder wurde an- oder abgeschaltet.
    DevicesChanged,
}

/// Das Geraet zur gewaehlten ID, sonst das Standardgeraet, sonst keins.
/// Ein abgestecktes Geraet faellt so von selbst auf den Standard zurueck.
#[must_use]
pub fn choose_device<'a>(
    devices: &'a [AudioDevice],
    wanted: Option<&str>,
) -> Option<&'a AudioDevice> {
    let chosen = wanted
        .filter(|id| !id.is_empty())
        .and_then(|id| devices.iter().find(|d| d.id == id));
    chosen.or_else(|| devices.iter().find(|d| d.is_default))
}

/// Ob nach einer Aenderung der Geraete (Standard gewechselt, Geraet
/// angesteckt oder abgezogen) neu geoeffnet werden muss: dann, wenn die Wahl
/// jetzt auf ein anderes Geraet faellt als das laufende.
#[must_use]
pub fn should_reopen(devices: &[AudioDevice], wanted: Option<&str>, running: Option<&str>) -> bool {
    choose_device(devices, wanted).map(|d| d.id.as_str()) != running
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(id: &str, is_default: bool) -> AudioDevice {
        AudioDevice {
            id: id.into(),
            name: format!("Gerät {id}"),
            is_default,
        }
    }

    fn devices() -> Vec<AudioDevice> {
        vec![device("a", false), device("b", true), device("c", false)]
    }

    #[test]
    fn the_chosen_device_wins_over_the_default() {
        let list = devices();
        assert_eq!(choose_device(&list, Some("c")).unwrap().id, "c");
    }

    #[test]
    fn a_missing_or_empty_choice_falls_back_to_the_default() {
        let list = devices();
        assert_eq!(choose_device(&list, Some("weg")).unwrap().id, "b");
        assert_eq!(choose_device(&list, Some("")).unwrap().id, "b");
        assert_eq!(choose_device(&list, None).unwrap().id, "b");
    }

    #[test]
    fn without_a_default_there_is_nothing_to_open() {
        let list = vec![device("a", false)];
        assert!(choose_device(&list, None).is_none());
        assert!(choose_device(&[], Some("a")).is_none());
    }

    #[test]
    fn a_new_default_reopens_only_when_following_the_default() {
        let mut list = devices();
        assert!(!should_reopen(&list, None, Some("b")));
        list[1].is_default = false;
        list[0].is_default = true;
        assert!(should_reopen(&list, None, Some("b")), "folgt dem Standard");
        assert!(!should_reopen(&list, Some("c"), Some("c")), "fest gewaehlt");
    }

    #[test]
    fn unplugging_the_chosen_device_reopens_the_default() {
        let mut list = devices();
        list.remove(2);
        assert!(should_reopen(&list, Some("c"), Some("c")));
        assert!(should_reopen(&list, None, None), "Standard erschienen");
        assert!(!should_reopen(&[], None, None), "nichts da, nichts offen");
    }
}
