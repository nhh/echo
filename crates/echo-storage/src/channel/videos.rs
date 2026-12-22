//! Videos an Nachrichten, Posts und Kommentaren (echo-386): Verweise auf
//! Dateien im Dateibereich mit allem, was die Ansicht vor dem Abspielen
//! braucht. Der Inhalt liegt nicht hier; loescht jemand die Datei, bleibt
//! der Verweis.

use super::{check_id, signed, unsigned};
use crate::StorageError;
use crate::database::{Connection, param};

pub(super) const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS attached_videos(
        place TEXT NOT NULL,
        owner INTEGER NOT NULL,
        position INTEGER NOT NULL,
        file TEXT NOT NULL,
        name TEXT NOT NULL,
        size INTEGER NOT NULL,
        width INTEGER NOT NULL,
        height INTEGER NOT NULL,
        duration_ms INTEGER NOT NULL,
        poster TEXT NOT NULL,
        PRIMARY KEY(place, owner, position))";

/// Ein Video, wie es beim Senden war.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchivedVideo {
    pub file_id: String,
    pub name: String,
    pub size: u64,
    pub width: u32,
    pub height: u32,
    pub duration_ms: u64,
    /// Kennung des Standbilds im Server-Archiv, leer ohne.
    pub poster: String,
}

/// Woran ein Video haengt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    Message(i64),
    Post(i64),
    Comment(i64),
}

impl Place {
    fn key(self) -> (&'static str, i64) {
        match self {
            Self::Message(seq) => ("message", seq),
            Self::Post(id) => ("post", id),
            Self::Comment(id) => ("comment", id),
        }
    }
}

/// Haengt die Videos an; schon bekannte bleiben, damit der Spiegel eine
/// Seite zweimal uebernehmen kann.
pub(super) fn attach(
    c: &Connection,
    place: Place,
    videos: &[ArchivedVideo],
) -> Result<(), StorageError> {
    let (kind, owner) = place.key();
    for (position, video) in (0_i64..).zip(videos) {
        check_id(&video.file_id)?;
        c.execute(
            "INSERT OR IGNORE INTO attached_videos(place, owner, position, file, name, size,
                 width, height, duration_ms, poster)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            &[
                param::text(kind),
                param::int(owner),
                param::int(position),
                param::text(&video.file_id),
                param::text(&video.name),
                param::int(signed(video.size)?),
                param::int(i64::from(video.width)),
                param::int(i64::from(video.height)),
                param::int(signed(video.duration_ms)?),
                param::text(&video.poster),
            ],
        )?;
    }
    Ok(())
}

pub(super) fn of(c: &Connection, place: Place) -> Result<Vec<ArchivedVideo>, StorageError> {
    let (kind, owner) = place.key();
    let rows = c.query(
        "SELECT file, name, size, width, height, duration_ms, poster FROM attached_videos
         WHERE place = ?1 AND owner = ?2 ORDER BY position",
        &[param::text(kind), param::int(owner)],
    )?;
    rows.iter()
        .map(|row| {
            Ok(ArchivedVideo {
                file_id: row.text(0)?.to_owned(),
                name: row.text(1)?.to_owned(),
                size: unsigned(row, 2)?,
                width: u32::try_from(row.int(3)?).unwrap_or(0),
                height: u32::try_from(row.int(4)?).unwrap_or(0),
                duration_ms: unsigned(row, 5)?,
                poster: row.text(6)?.to_owned(),
            })
        })
        .collect()
}

/// Nummern werden neu vergeben, darum gehen die Verweise mit ihrem Besitzer.
pub(super) fn detach(c: &Connection, place: Place) -> Result<(), StorageError> {
    let (kind, owner) = place.key();
    c.execute(
        "DELETE FROM attached_videos WHERE place = ?1 AND owner = ?2",
        &[param::text(kind), param::int(owner)],
    )
}
