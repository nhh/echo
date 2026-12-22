//! Profile je Server (echo-372): Bild, Farbe und Text. Das Bild liegt wie
//! die eigenen Emojis im Server-Archiv und wird auch so geladen.

use std::path::Path;
use std::time::{Duration, Instant};

use echo_protocol::{
    AvatarDto, ChatImageDto, ChatScope, Message, ProfileDto, ProfilePart, ProfilePostDto, Rights,
    Wire,
};
use echo_storage::ArchivedImage;

use super::files::{MEGABYTE, issue, sniff, ticket};
use super::{Inner, Refusal, ServerState, broadcast, image_dtos, storage_refusal};
use crate::client::Client;
use crate::files::new_id;
use crate::stores::Profile;
use crate::ticks;
use crate::transfers::{Direction, PendingImage, PendingTransfer, TransferRequest};

/// Jeder Wechsel laesst alle das neue Bild laden.
const AVATAR_INTERVAL: Duration = Duration::from_secs(30);
/// So viele Posts zeigt die Karte.
const PROFILE_POSTS: u32 = 2;
/// Bilder je Nachricht beim Verbinden; bleibt weit unter
/// [`Wire::MAX_MESSAGE_BYTES`].
const AVATARS_PER_MESSAGE: usize = 1000;

impl ServerState {
    /// Platz fuer das eigene Profilbild.
    pub(crate) fn begin_avatar(
        &self,
        by: &Client,
        size: u64,
        (width, height): (u32, u32),
    ) -> Result<Message, Refusal> {
        if !Rights::may_edit_profile(by.role()) {
            return Err("Keine Berechtigung.".into());
        }
        if size == 0 || size > Wire::MAX_AVATAR_BYTES {
            return Err(format!(
                "Profilbilder dürfen höchstens {} MB groß sein.",
                Wire::MAX_AVATAR_BYTES / MEGABYTE
            ));
        }
        let side_ok = |side: u32| (1..=Wire::MAX_AVATAR_SIDE).contains(&side);
        if !side_ok(width) || !side_ok(height) {
            return Err(format!(
                "Profilbilder dürfen höchstens {0} × {0} Pixel groß sein.",
                Wire::MAX_AVATAR_SIDE
            ));
        }
        let mut inner = self.inner.lock();
        inner
            .avatar_changes
            .retain(|_, changed| changed.elapsed() < AVATAR_INTERVAL);
        if inner.avatar_changes.contains_key(by.fingerprint()) {
            return Err("Warte kurz, bevor du das Bild noch einmal wechselst.".into());
        }
        let image = PendingImage {
            id: new_id(),
            scope: ChatScope::Server,
            channel: 0,
            target: 0,
            from: by.id(),
            width,
            height,
            peer: String::new(),
            emoji: None,
            post: None,
            avatar: true,
        };
        let transfer = issue(
            &mut inner,
            TransferRequest {
                direction: Direction::Upload,
                channel: 0,
                folder: String::new(),
                name: image.id.clone(),
                size,
                file_id: None,
                by: by.fingerprint().to_owned(),
                by_name: by.name(),
                image: Some(image),
            },
        )?;
        Ok(ticket(&transfer))
    }

    /// Das Bild ist da: ablegen, das alte loeschen und allen sagen.
    pub(super) fn complete_avatar(
        &self,
        transfer: &PendingTransfer,
        image: &PendingImage,
        temp: &Path,
    ) -> Result<(), Refusal> {
        if sniff(temp).is_none() {
            return Err("Das ist kein Bild (erlaubt sind PNG, JPEG, GIF, WebP und BMP).".into());
        }
        let mut inner = self.inner.lock();
        let archived = ArchivedImage {
            id: image.id.clone(),
            width: i64::from(image.width),
            height: i64::from(image.height),
            size: transfer.size,
        };
        let mut content = std::fs::File::open(temp).map_err(|e| e.to_string())?;
        inner
            .archives
            .server()
            .put_image(&archived, &mut content)
            .map_err(storage_refusal)?;
        replace_avatar(&mut inner, &transfer.by, archived.id)?;
        inner
            .avatar_changes
            .insert(transfer.by.clone(), Instant::now());
        inner
            .db
            .log_event("avatar", &format!("{} wechselt das Bild", transfer.by_name));
        Ok(())
    }

    /// Farbe und Text des eigenen Profils.
    pub(crate) fn set_profile(
        &self,
        by: &Client,
        color: Option<[u8; 3]>,
        bio: &str,
    ) -> Result<(), Refusal> {
        if !Rights::may_edit_profile(by.role()) {
            return Err("Keine Berechtigung.".into());
        }
        let bio = clean_bio(bio);
        if bio.chars().count() > Wire::MAX_BIO_CHARS {
            return Err(format!(
                "Der Text darf höchstens {} Zeichen haben.",
                Wire::MAX_BIO_CHARS
            ));
        }
        let mut inner = self.inner.lock();
        let profile = Profile {
            color,
            bio,
            ..inner.db.profile(by.fingerprint())
        };
        inner
            .db
            .save_profile(by.fingerprint(), profile)
            .map_err(storage_refusal)?;
        announce(&inner, by.fingerprint());
        Ok(())
    }

    /// Eigenes entfernt jeder, Fremdes die Moderation bei niedrigerer Rolle.
    pub(crate) fn remove_profile_part(
        &self,
        by: &Client,
        fingerprint: &str,
        part: ProfilePart,
    ) -> Result<(), Refusal> {
        let mut inner = self.inner.lock();
        let member = inner
            .db
            .member(fingerprint)
            .ok_or("Unbekannter Schlüssel.")?;
        let own = fingerprint == by.fingerprint();
        if !own && !Rights::may_clear_profile(by.role(), member.role) {
            return Err("Keine Berechtigung.".into());
        }
        let name = member.last_name.clone();
        match part {
            ProfilePart::Avatar => replace_avatar(&mut inner, fingerprint, String::new())?,
            ProfilePart::Bio => {
                let profile = Profile {
                    bio: String::new(),
                    ..inner.db.profile(fingerprint)
                };
                inner
                    .db
                    .save_profile(fingerprint, profile)
                    .map_err(storage_refusal)?;
                announce(&inner, fingerprint);
            }
        }
        inner.db.log_event(
            "profile",
            &format!("{} entfernt {part:?} von {name}", by.name()),
        );
        Ok(())
    }

    /// Das Profil fuer die Karte, auch von jemandem, der offline ist.
    pub(crate) fn load_profile(&self, fingerprint: &str) -> Result<Message, Refusal> {
        let inner = self.inner.lock();
        let member = inner
            .db
            .member(fingerprint)
            .ok_or("Unbekannter Schlüssel.")?;
        let profile = inner.db.profile(fingerprint);
        let online_since = inner
            .clients
            .with_fingerprint(fingerprint)
            .iter()
            .map(|c| c.connected_at())
            .min();
        let posts = inner
            .archives
            .server()
            .posts_by(fingerprint, PROFILE_POSTS)
            .map_err(storage_refusal)?
            .into_iter()
            .map(|p| ProfilePostDto {
                id: p.id,
                time: p.time,
                text: p.text,
            })
            .collect();
        Ok(Message::Profile {
            profile: ProfileDto {
                fingerprint: fingerprint.to_owned(),
                name: member.last_name.clone(),
                role: member.role,
                avatar: avatar_image(&inner, &profile.avatar),
                color: profile.color,
                bio: profile.bio,
                joined_at: (profile.joined_at > 0).then_some(profile.joined_at),
                last_seen: ticks::to_unix_millis(member.last_seen),
                online_since,
                posts,
            },
        })
    }
}

/// Nach dem `Welcome`: wer welches Bild hat, auch die gerade nicht da sind;
/// ihre Nachrichten stehen ja im Verlauf.
pub(super) fn send_avatars(inner: &Inner, client: &Client) {
    let avatars: Vec<AvatarDto> = inner
        .db
        .avatars()
        .filter_map(|(fingerprint, id)| {
            Some(AvatarDto {
                fingerprint: fingerprint.to_owned(),
                image: avatar_image(inner, id)?,
            })
        })
        .collect();
    for part in avatars.chunks(AVATARS_PER_MESSAGE) {
        client.send(Message::Avatars {
            avatars: part.to_vec(),
        });
    }
}

/// Setzt das Bild (leer: keins), raeumt das alte weg und sagt es allen.
fn replace_avatar(inner: &mut Inner, fingerprint: &str, id: String) -> Result<(), Refusal> {
    let old = inner.db.profile(fingerprint);
    let replaced = old.avatar.clone();
    inner
        .db
        .save_profile(fingerprint, Profile { avatar: id, ..old })
        .map_err(storage_refusal)?;
    if !replaced.is_empty() {
        inner
            .archives
            .server()
            .delete_image(&replaced)
            .map_err(storage_refusal)?;
    }
    announce(inner, fingerprint);
    Ok(())
}

fn announce(inner: &Inner, fingerprint: &str) {
    let message = Message::ProfileChanged {
        fingerprint: fingerprint.to_owned(),
        avatar: avatar_image(inner, &inner.db.profile(fingerprint).avatar),
    };
    broadcast(inner, &message, None);
}

fn avatar_image(inner: &Inner, id: &str) -> Option<ChatImageDto> {
    if id.is_empty() {
        return None;
    }
    image_dtos(inner.archives.server(), &[id.to_owned()]).pop()
}

/// Ohne Steuerzeichen und Leerraum am Rand; Zeilenumbrueche bleiben.
fn clean_bio(bio: &str) -> String {
    let visible: String = bio
        .chars()
        .filter(|c| *c == '\n' || !c.is_control())
        .collect();
    visible.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bios_lose_control_characters_but_keep_lines() {
        assert_eq!(clean_bio("  Hallo\r\nWelt\u{7}  "), "Hallo\nWelt");
        assert_eq!(clean_bio(" \n\t "), "");
    }
}
