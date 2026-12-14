use std::path::PathBuf;

/// Was beim Zugriff auf ein Archiv schiefgehen kann. Der Text ist Englisch
/// und fuer Logs; die Oberflaeche nennt ihn hoechstens als Detail (echo-326).
#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("file not reachable: {0}")]
    Io(#[from] std::io::Error),

    #[error("SQLite: {0}")]
    Engine(#[from] turso_core::LimboError),

    /// turso nimmt Pfade nur als Text.
    #[error("path is not valid unicode: {0}")]
    PathNotUnicode(PathBuf),

    #[error("column {index} is not {expected}")]
    Column {
        index: usize,
        expected: &'static str,
    },

    /// Namen kommen aus Kennungen des Programms; dieser zeigte aus dem Archiv
    /// heraus oder in den Bereich der Stuecke.
    #[error("invalid archive name \"{0}\"")]
    InvalidName(String),

    /// Fremd geschriebene, gepackte Zeilen lassen sich nicht an beliebiger
    /// Stelle lesen.
    #[error("\"{0}\" is compressed in the archive and cannot be streamed")]
    Compressed(String),

    #[error("content for \"{name}\" ends after {written} of {length} bytes")]
    ShortContent {
        name: String,
        written: u64,
        length: u64,
    },

    #[error("\"{0}\" does not match the state of the move")]
    MoveMismatch(PathBuf),

    #[error("cancelled")]
    Canceled,

    /// Eine neuere echo-Version hat die Datei geschrieben; lieber nicht anfassen.
    #[error("{path} was written by a newer echo version (schema {version})")]
    NewerSchema { path: PathBuf, version: i64 },
}
