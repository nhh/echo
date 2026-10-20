//! Die Programme, deren Ton sich teilen laesst (echo-221): jede
//! Audio-Sitzung auf einem der Wiedergabegeraete, je Prozess einmal. Ohne
//! echo selbst, damit niemand die Stimmen im Kanal zurueckschickt, und ohne
//! die Systemklaenge.

use std::collections::BTreeMap;

/// Ein Programm mit Ton.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioProgram {
    pub process_id: u32,
    pub name: String,
    /// Es gibt gerade Ton aus, statt nur eine Sitzung offen zu halten.
    pub playing: bool,
}

/// Eine Audio-Sitzung, wie Windows sie meldet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionInfo {
    /// 0 bei den Systemklaengen.
    pub process_id: u32,
    pub display_name: String,
    pub active: bool,
}

/// Der Name der Sitzung, wenn er einer ist. "@%SystemRoot%\..." ist ein
/// Verweis auf eine Ressource, kein Name.
#[must_use]
pub fn session_name(display_name: &str) -> Option<&str> {
    let name = display_name.trim();
    (!name.is_empty() && !name.starts_with('@')).then_some(name)
}

/// Der Name einer Exe ohne Pfad und Endung ("firefox"), wenn die
/// Beschreibung in der Versionsinfo fehlt.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn exe_stem(path: &str) -> Option<String> {
    let file = path.rsplit(['\\', '/']).next()?;
    let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem).trim();
    (!stem.is_empty()).then(|| stem.to_owned())
}

/// Der Schluessel der Beschreibung in der Versionsinfo einer Exe, fuer
/// Sprache und Codepage aus `\VarFileInfo\Translation`.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn description_key(language: u16, codepage: u16) -> String {
    format!("\\StringFileInfo\\{language:04x}{codepage:04x}\\FileDescription")
}

/// Macht aus den Sitzungen aller Geraete die Liste fuer die Auswahl:
/// spielende zuerst, sonst nach Namen. `name_of` fragt das System nach
/// dem Namen eines Prozesses, wenn die Sitzung keinen hat; `None` heisst,
/// der Prozess ist schon weg.
pub fn collect_programs(
    sessions: impl IntoIterator<Item = SessionInfo>,
    own_process: u32,
    name_of: &mut dyn FnMut(u32) -> Option<String>,
) -> Vec<AudioProgram> {
    let mut found: BTreeMap<u32, AudioProgram> = BTreeMap::new();
    for session in sessions {
        let pid = session.process_id;
        if pid == 0 || pid == own_process {
            continue;
        }
        if let Some(known) = found.get_mut(&pid) {
            known.playing |= session.active;
            continue;
        }
        let name = session_name(&session.display_name)
            .map(str::to_owned)
            .or_else(|| name_of(pid));
        if let Some(name) = name {
            found.insert(
                pid,
                AudioProgram {
                    process_id: pid,
                    name,
                    playing: session.active,
                },
            );
        }
    }
    let mut programs: Vec<AudioProgram> = found.into_values().collect();
    programs.sort_by_cached_key(|p| (!p.playing, p.name.to_lowercase(), p.process_id));
    programs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(process_id: u32, display_name: &str, active: bool) -> SessionInfo {
        SessionInfo {
            process_id,
            display_name: display_name.into(),
            active,
        }
    }

    #[test]
    fn resource_references_and_blanks_are_no_names() {
        assert_eq!(session_name(" Spotify "), Some("Spotify"));
        assert_eq!(
            session_name("@%SystemRoot%\\System32\\AudioSrv.Dll,-202"),
            None
        );
        assert_eq!(session_name("  "), None);
    }

    #[test]
    fn exe_names_and_version_keys() {
        assert_eq!(
            exe_stem("C:\\Program Files\\Mozilla Firefox\\firefox.exe").as_deref(),
            Some("firefox")
        );
        assert_eq!(exe_stem("spiel").as_deref(), Some("spiel"));
        assert_eq!(exe_stem("C:\\x\\").as_deref(), None);
        assert_eq!(
            description_key(0x0407, 0x04b0),
            "\\StringFileInfo\\040704b0\\FileDescription"
        );
    }

    #[test]
    fn echo_system_sounds_and_vanished_processes_are_left_out() {
        let sessions = vec![
            session(0, "Systemklänge", true),
            session(10, "", true),
            session(20, "", false),
            session(30, "Spiel", false),
        ];
        let mut asked = Vec::new();
        let programs = collect_programs(sessions, 10, &mut |pid| {
            asked.push(pid);
            None
        });
        assert_eq!(asked, vec![20], "echo selbst wird nicht gefragt");
        assert_eq!(programs.len(), 1);
        assert_eq!(programs[0].name, "Spiel");
    }

    #[test]
    fn one_entry_per_process_playing_first_then_by_name() {
        let sessions = vec![
            session(1, "zoom", false),
            session(2, "", false),
            session(3, "Browser", false),
            session(3, "Browser", true),
            session(4, "Anki", false),
        ];
        let programs = collect_programs(sessions, 99, &mut |pid| Some(format!("prozess {pid}")));
        let names: Vec<_> = programs.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Browser", "Anki", "prozess 2", "zoom"]);
        assert!(programs[0].playing, "eine aktive Sitzung reicht");
    }
}
