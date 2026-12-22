//! Das Profil eines Mitglieds (echo-372) aus Sicht des Clients: Bild,
//! Farbe, Text und was der Server sonst ueber die Person weiss. Gilt je
//! Server; ein unveraenderlicher Wert.

use std::path::PathBuf;
use std::time::SystemTime;

use echo_protocol::{ProfileDto, Role};

use crate::chat::{ChatImage, unix_millis};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub fingerprint: String,
    /// Der zuletzt benutzte Name.
    pub name: String,
    pub role: Role,
    pub avatar: Option<ChatImage>,
    /// Der Banner der Karte; `None` heisst grau.
    pub color: Option<[u8; 3]>,
    pub bio: String,
    /// `None`, wenn der Server es nicht mehr weiss.
    pub joined: Option<SystemTime>,
    pub last_seen: SystemTime,
    /// `None`, wenn die Person gerade nicht verbunden ist.
    pub online_since: Option<SystemTime>,
    /// Die letzten Posts der Timeline, neueste zuerst.
    pub posts: Vec<ProfilePost>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfilePost {
    pub id: i64,
    pub time: SystemTime,
    /// Leer bei einem Post nur aus Bildern.
    pub text: String,
}

/// Was beim Speichern des eigenen Profils mit dem Bild geschieht.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum AvatarChange {
    #[default]
    Keep,
    Remove,
    /// Eine fertig zugeschnittene Datei mit ihrer Kantenlaenge.
    Set {
        path: PathBuf,
        side: u32,
    },
}

impl Profile {
    #[must_use]
    pub fn from_wire(dto: ProfileDto) -> Self {
        Self {
            fingerprint: dto.fingerprint,
            name: dto.name,
            role: dto.role,
            avatar: dto.avatar.map(ChatImage::from),
            color: dto.color,
            bio: dto.bio,
            joined: dto.joined_at.map(unix_millis),
            last_seen: unix_millis(dto.last_seen),
            online_since: dto.online_since.map(unix_millis),
            posts: dto
                .posts
                .into_iter()
                .map(|p| ProfilePost {
                    id: p.id,
                    time: unix_millis(p.time),
                    text: p.text,
                })
                .collect(),
        }
    }
}
