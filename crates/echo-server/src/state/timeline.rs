//! Die Timeline (echo-285): Posts mit Bildern, Kommentaren und Reaktionen
//! im Server-Archiv, getrennt vom Chat. Jeder sieht alles; jede Aenderung
//! geht als ganzer Post an alle (`PostChanged`).

use std::path::Path;

use echo_protocol::{CommentDto, Message, PostDto, Rights, VideoRefDto, Wire};
use echo_storage::{
    ArchivedComment, ArchivedImage, ArchivedPost, ArchivedReaction, Byline, ChannelArchive,
    ChannelTag,
};

use super::files::{MEGABYTE, issue, sniff, ticket};
use super::videos;
use super::{Inner, Refusal, ServerState, broadcast, image_dtos, reaction_dtos, storage_refusal};
use crate::client::Client;
use crate::files::new_id;
use crate::ticks;
use crate::transfers::{Direction, PendingImage, PendingTransfer, TransferRequest};

/// So viele Posts kommen auf einmal.
const POSTS_PAGE: u32 = 20;
const MAX_POST_LENGTH: usize = 8000;
const MAX_COMMENT_LENGTH: usize = 2000;
const MAX_IMAGES_PER_POST: usize = 20;
const MAX_IMAGES_PER_COMMENT: usize = 4;
const MAX_EMOJI_LENGTH: usize = 64;

impl ServerState {
    pub(crate) fn load_posts(&self, before: i64) -> Result<Message, Refusal> {
        let inner = self.inner.lock();
        let store = inner.archives.server();
        let page = store
            .posts_before(before, POSTS_PAGE + 1)
            .map_err(storage_refusal)?;
        let more = page.len() > POSTS_PAGE as usize;
        let posts = page
            .iter()
            .take(POSTS_PAGE as usize)
            .map(|p| post_dto(store, p))
            .collect();
        Ok(Message::Posts { posts, more })
    }

    pub(crate) fn create_post(
        &self,
        by: &Client,
        text: &str,
        channel: u64,
        videos: &[VideoRefDto],
    ) -> Result<Message, Refusal> {
        let text = text.trim();
        if text.chars().count() > MAX_POST_LENGTH {
            return Err("Der Post ist zu lang.".into());
        }
        let inner = self.inner.lock();
        let name = by.name();
        // Ein unbekannter Kanal wird kein Tag: lieber ohne als mit leerem Namen.
        let tag = inner
            .channels
            .get(channel)
            .map_or_else(ChannelTag::default, |c| ChannelTag {
                id: i64::try_from(c.id).unwrap_or(0),
                name: c.name.clone(),
            });
        let post = inner
            .archives
            .server()
            .create_post(
                byline(by, &name),
                text,
                &tag,
                &videos::resolve(&inner, videos),
            )
            .map_err(storage_refusal)?;
        announce(&inner, &post);
        Ok(Message::PostCreated { id: post.id })
    }

    pub(crate) fn begin_post_image(
        &self,
        by: &Client,
        (post, comment): (i64, i64),
        size: u64,
        (width, height): (u32, u32),
    ) -> Result<Message, Refusal> {
        let mut inner = self.inner.lock();
        if !Rights::may_send_images(by.role()) {
            return Err("Keine Berechtigung.".into());
        }
        if comment == 0 {
            let found = own_post(&inner, by, post)?;
            if found.images.len() >= MAX_IMAGES_PER_POST {
                return Err(format!(
                    "Ein Post hat höchstens {MAX_IMAGES_PER_POST} Bilder."
                ));
            }
        } else {
            let found = own_comment(&inner, by, post, comment)?;
            if found.images.len() >= MAX_IMAGES_PER_COMMENT {
                return Err(format!(
                    "Ein Kommentar hat höchstens {MAX_IMAGES_PER_COMMENT} Bilder."
                ));
            }
        }
        if size == 0 || size > Wire::MAX_CHAT_IMAGE_BYTES {
            return Err(format!(
                "Bilder dürfen höchstens {} MB groß sein.",
                Wire::MAX_CHAT_IMAGE_BYTES / MEGABYTE
            ));
        }
        let side_ok = |side: u32| (1..=Wire::MAX_CHAT_IMAGE_SIDE).contains(&side);
        if !side_ok(width) || !side_ok(height) {
            return Err("Das Bild ist zu groß.".into());
        }
        let image = PendingImage {
            id: new_id(),
            scope: echo_protocol::ChatScope::Server,
            channel: 0,
            target: 0,
            from: by.id(),
            width,
            height,
            peer: String::new(),
            emoji: None,
            post: Some((post, comment)),
            portrait: None,
        };
        let transfer = issue(
            &mut inner,
            TransferRequest {
                direction: Direction::Upload,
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

    /// Das Bild ist da: ins Server-Archiv, an den Post oder Kommentar und
    /// an alle.
    pub(super) fn complete_post_image(
        &self,
        transfer: &PendingTransfer,
        image: &PendingImage,
        (post, comment): (i64, i64),
        temp: &Path,
    ) -> Result<(), Refusal> {
        if sniff(temp).is_none() {
            return Err("Das ist kein Bild (erlaubt sind PNG, JPEG, GIF, WebP und BMP).".into());
        }
        let inner = self.inner.lock();
        let store = inner.archives.server();
        let found = store
            .post(post)
            .map_err(storage_refusal)?
            .filter(|p| comment != 0 || p.author == transfer.by)
            .ok_or("Der Post existiert nicht mehr.")?;
        if comment != 0 {
            store
                .comment(comment)
                .map_err(storage_refusal)?
                .filter(|c| c.post == found.id && c.author == transfer.by)
                .ok_or("Der Kommentar existiert nicht mehr.")?;
        }
        let archived = ArchivedImage {
            id: image.id.clone(),
            width: i64::from(image.width),
            height: i64::from(image.height),
            size: transfer.size,
        };
        let mut content = std::fs::File::open(temp).map_err(|e| e.to_string())?;
        store
            .put_image(&archived, &mut content)
            .map_err(storage_refusal)?;
        if comment == 0 {
            store.add_post_image(found.id, &archived.id)
        } else {
            store.add_comment_image(comment, &archived.id)
        }
        .map_err(storage_refusal)?;
        let updated = store
            .post(found.id)
            .map_err(storage_refusal)?
            .ok_or("Der Post existiert nicht mehr.")?;
        announce(&inner, &updated);
        Ok(())
    }

    /// Legt den Kommentar an und nennt seine Nummer; leer ist er nur, wenn
    /// Bilder folgen (echo-293).
    pub(crate) fn comment_post(
        &self,
        by: &Client,
        post: i64,
        text: &str,
        videos: &[VideoRefDto],
    ) -> Result<Message, Refusal> {
        let text = text.trim();
        if text.chars().count() > MAX_COMMENT_LENGTH {
            return Err("Kommentare haben höchstens 2000 Zeichen.".into());
        }
        let inner = self.inner.lock();
        let store = inner.archives.server();
        let found = existing_post(store, post)?;
        let name = by.name();
        let comment = store
            .add_comment(
                found.id,
                byline(by, &name),
                text,
                &videos::resolve(&inner, videos),
            )
            .map_err(storage_refusal)?;
        announce(&inner, &found);
        Ok(Message::CommentCreated { id: comment.id })
    }

    pub(crate) fn delete_post(&self, by: &Client, post: i64) -> Result<(), Refusal> {
        let inner = self.inner.lock();
        let store = inner.archives.server();
        let found = existing_post(store, post)?;
        allowed(by, &found.author)?;
        store.delete_post(found.id).map_err(storage_refusal)?;
        broadcast(&inner, &Message::PostDeleted { post: found.id }, None);
        Ok(())
    }

    pub(crate) fn delete_comment(&self, by: &Client, comment: i64) -> Result<(), Refusal> {
        let inner = self.inner.lock();
        let store = inner.archives.server();
        let found: ArchivedComment = store
            .comment(comment)
            .map_err(storage_refusal)?
            .ok_or("Der Kommentar existiert nicht mehr.")?;
        allowed(by, &found.author)?;
        store.delete_comment(found.id).map_err(storage_refusal)?;
        if let Some(post) = store.post(found.post).map_err(storage_refusal)? {
            announce(&inner, &post);
        }
        Ok(())
    }

    pub(crate) fn react_post(
        &self,
        by: &Client,
        target: (i64, i64),
        emoji: &str,
        on: bool,
    ) -> Result<(), Refusal> {
        let (post, comment) = target;
        let emoji = emoji.trim();
        if emoji.is_empty() || emoji.len() > MAX_EMOJI_LENGTH {
            return Err("Das ist kein Emoji.".into());
        }
        let inner = self.inner.lock();
        let store = inner.archives.server();
        let found = existing_post(store, post)?;
        if comment != 0
            && store
                .comment(comment)
                .map_err(storage_refusal)?
                .is_none_or(|c| c.post != found.id)
        {
            return Err("Der Kommentar existiert nicht mehr.".into());
        }
        let reaction = ArchivedReaction {
            seq: comment,
            emoji: emoji.to_owned(),
            author: by.fingerprint().to_owned(),
            author_name: by.name(),
        };
        store
            .react_to_post(found.id, &reaction, on, ticks::unix_millis_now())
            .map_err(storage_refusal)?;
        announce(&inner, &found);
        Ok(())
    }
}

fn byline<'a>(by: &'a Client, name: &'a str) -> Byline<'a> {
    Byline {
        time: ticks::unix_millis_now(),
        author: by.fingerprint(),
        author_name: name,
    }
}

fn existing_post(store: &ChannelArchive, post: i64) -> Result<ArchivedPost, Refusal> {
    store
        .post(post)
        .map_err(storage_refusal)?
        .ok_or_else(|| "Der Post existiert nicht mehr.".into())
}

fn own_post(inner: &Inner, by: &Client, post: i64) -> Result<ArchivedPost, Refusal> {
    let found = existing_post(inner.archives.server(), post)?;
    if found.author == by.fingerprint() {
        Ok(found)
    } else {
        Err("Bilder kommen nur an eigene Posts.".into())
    }
}

fn own_comment(
    inner: &Inner,
    by: &Client,
    post: i64,
    comment: i64,
) -> Result<ArchivedComment, Refusal> {
    let found = inner
        .archives
        .server()
        .comment(comment)
        .map_err(storage_refusal)?
        .filter(|c| c.post == post)
        .ok_or("Der Kommentar existiert nicht mehr.")?;
    if found.author == by.fingerprint() {
        Ok(found)
    } else {
        Err("Bilder kommen nur an eigene Kommentare.".into())
    }
}

/// Eigenes loescht der Autor, Fremdes die Moderation.
fn allowed(by: &Client, author: &str) -> Result<(), Refusal> {
    if author == by.fingerprint() || Rights::may_moderate(by.role()) {
        Ok(())
    } else {
        Err("Keine Berechtigung.".into())
    }
}

/// Der neue Stand eines Posts an alle.
fn announce(inner: &Inner, post: &ArchivedPost) {
    let store = inner.archives.server();
    // Neu gelesen: Bilder und Kommentare koennen sich gerade geaendert haben.
    let fresh = store.post(post.id).ok().flatten();
    let dto = post_dto(store, fresh.as_ref().unwrap_or(post));
    broadcast(inner, &Message::PostChanged { post: dto }, None);
}

fn post_dto(store: &ChannelArchive, post: &ArchivedPost) -> PostDto {
    let images = image_dtos(store, &post.images);
    let comments = store
        .comments(post.id)
        .unwrap_or_default()
        .into_iter()
        .map(|c| CommentDto {
            reactions: reaction_dtos(store.post_reactions(post.id, c.id).unwrap_or_default()),
            images: image_dtos(store, &c.images),
            videos: videos::dtos(&c.videos),
            id: c.id,
            time: c.time,
            author: c.author,
            author_name: c.author_name,
            text: c.text,
        })
        .collect();
    PostDto {
        id: post.id,
        time: post.time,
        author: post.author.clone(),
        author_name: post.author_name.clone(),
        text: post.text.clone(),
        images,
        videos: videos::dtos(&post.videos),
        reactions: reaction_dtos(store.post_reactions(post.id, 0).unwrap_or_default()),
        comments,
        channel: u64::try_from(post.tag.id).unwrap_or(0),
        channel_name: post.tag.name.clone(),
    }
}
