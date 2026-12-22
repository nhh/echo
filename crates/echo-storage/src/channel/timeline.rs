//! Die Timeline des Servers (echo-285): Posts mit Bildern, Kommentaren und
//! Reaktionen. Eigene Tabellen im Server-Archiv, getrennt vom Chat: ein
//! Post ist keine Nachricht. Die Bilder liegen wie Chatbilder unter
//! `images/`. Der C#-Vorgaenger kennt nichts davon und liest die Tabellen
//! nicht.

use super::videos::{self, ArchivedVideo, Place};
use super::{ChannelArchive, check_id, scalar};
use crate::database::{Connection, Row, param};
use crate::{ArchivedReaction, StorageError};

pub(super) const SCHEMA: [&str; 5] = [
    "CREATE TABLE IF NOT EXISTS posts(
        id INTEGER PRIMARY KEY,
        time INTEGER NOT NULL,
        author TEXT NOT NULL,
        author_name TEXT NOT NULL,
        text TEXT NOT NULL,
        channel INTEGER NOT NULL DEFAULT 0,
        channel_name TEXT NOT NULL DEFAULT '')",
    "CREATE TABLE IF NOT EXISTS post_images(
        post INTEGER NOT NULL,
        position INTEGER NOT NULL,
        image TEXT NOT NULL,
        PRIMARY KEY(post, position))",
    "CREATE TABLE IF NOT EXISTS post_comments(
        id INTEGER PRIMARY KEY,
        post INTEGER NOT NULL,
        time INTEGER NOT NULL,
        author TEXT NOT NULL,
        author_name TEXT NOT NULL,
        text TEXT NOT NULL)",
    "CREATE TABLE IF NOT EXISTS comment_images(
        comment INTEGER NOT NULL,
        position INTEGER NOT NULL,
        image TEXT NOT NULL,
        PRIMARY KEY(comment, position))",
    // `comment` ist 0 fuer den Post selbst.
    "CREATE TABLE IF NOT EXISTS post_reactions(
        post INTEGER NOT NULL,
        comment INTEGER NOT NULL,
        emoji TEXT NOT NULL,
        author TEXT NOT NULL,
        author_name TEXT NOT NULL,
        time INTEGER NOT NULL,
        PRIMARY KEY(post, comment, emoji, author))",
];

/// Ein Post mit den Kennungen seiner Bilder in ihrer Reihenfolge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchivedPost {
    pub id: i64,
    pub time: i64,
    pub author: String,
    pub author_name: String,
    pub text: String,
    pub images: Vec<String>,
    pub videos: Vec<ArchivedVideo>,
    pub tag: ChannelTag,
}

/// Der Kanal, dem ein Post zugeordnet ist (echo-295): nur ein Tag. Der Name
/// steht mit drin, damit der Tag einen geloeschten Kanal ueberlebt;
/// `id` 0 heisst ohne Kanal.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChannelTag {
    pub id: i64,
    pub name: String,
}

/// Archive aus der Zeit vor echo-295 haben die Spalten des Tags noch nicht.
pub(super) fn add_tag_columns(c: &Connection) -> Result<(), StorageError> {
    let present = c.query(
        "SELECT 1 FROM pragma_table_info('posts') WHERE name = 'channel'",
        &[],
    )?;
    if !present.is_empty() {
        return Ok(());
    }
    c.execute(
        "ALTER TABLE posts ADD COLUMN channel INTEGER NOT NULL DEFAULT 0",
        &[],
    )?;
    c.execute(
        "ALTER TABLE posts ADD COLUMN channel_name TEXT NOT NULL DEFAULT ''",
        &[],
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchivedComment {
    pub id: i64,
    pub post: i64,
    pub time: i64,
    pub author: String,
    pub author_name: String,
    pub text: String,
    pub images: Vec<String>,
    pub videos: Vec<ArchivedVideo>,
}

/// Wer etwas schreibt: Zeit, Fingerabdruck und Name zu der Zeit.
#[derive(Debug, Clone, Copy)]
pub struct Byline<'a> {
    pub time: i64,
    pub author: &'a str,
    pub author_name: &'a str,
}

impl ChannelArchive {
    pub fn create_post(
        &self,
        by: Byline<'_>,
        text: &str,
        tag: &ChannelTag,
        videos: &[ArchivedVideo],
    ) -> Result<ArchivedPost, StorageError> {
        let id = self.archive.write(|c| {
            let id = scalar(c, "SELECT coalesce(max(id), 0) + 1 FROM posts")?;
            c.execute(
                "INSERT INTO posts(id, time, author, author_name, text, channel, channel_name)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                &[
                    param::int(id),
                    param::int(by.time),
                    param::text(by.author),
                    param::text(by.author_name),
                    param::text(text),
                    param::int(tag.id),
                    param::text(&tag.name),
                ],
            )?;
            videos::attach(c, Place::Post(id), videos)?;
            Ok(id)
        })?;
        Ok(ArchivedPost {
            id,
            time: by.time,
            author: by.author.to_owned(),
            author_name: by.author_name.to_owned(),
            text: text.to_owned(),
            images: Vec::new(),
            videos: videos.to_vec(),
            tag: tag.clone(),
        })
    }

    /// Haengt ein schon abgelegtes Bild hinten an den Post.
    pub fn add_post_image(&self, post: i64, image: &str) -> Result<(), StorageError> {
        check_id(image)?;
        self.archive.write(|c| {
            c.execute(
                "INSERT INTO post_images(post, position, image)
                 SELECT ?1, coalesce(max(position), 0) + 1, ?2 FROM post_images WHERE post = ?1",
                &[param::int(post), param::text(image)],
            )
        })
    }

    pub fn post(&self, id: i64) -> Result<Option<ArchivedPost>, StorageError> {
        let row = self.archive.read(|c| {
            c.query_row(
                "SELECT id, time, author, author_name, text, channel, channel_name FROM posts WHERE id = ?1",
                &[param::int(id)],
            )
        })?;
        row.map(|row| self.with_images(&row)).transpose()
    }

    /// Bis zu `limit` Posts vor `before` (0: die neuesten), neueste zuerst.
    pub fn posts_before(&self, before: i64, limit: u32) -> Result<Vec<ArchivedPost>, StorageError> {
        let before = if before > 0 { before } else { i64::MAX };
        let rows = self.archive.read(|c| {
            c.query(
                "SELECT id, time, author, author_name, text, channel, channel_name FROM posts
                 WHERE id < ?1 ORDER BY id DESC LIMIT ?2",
                &[param::int(before), param::int(i64::from(limit))],
            )
        })?;
        rows.iter().map(|row| self.with_images(row)).collect()
    }

    /// Die letzten `limit` Posts eines Autors, neueste zuerst.
    pub fn posts_by(&self, author: &str, limit: u32) -> Result<Vec<ArchivedPost>, StorageError> {
        let rows = self.archive.read(|c| {
            c.query(
                "SELECT id, time, author, author_name, text, channel, channel_name FROM posts
                 WHERE author = ?1 ORDER BY id DESC LIMIT ?2",
                &[param::text(author), param::int(i64::from(limit))],
            )
        })?;
        rows.iter().map(|row| self.with_images(row)).collect()
    }

    fn with_images(&self, row: &Row) -> Result<ArchivedPost, StorageError> {
        let id = row.int(0)?;
        let (images, videos) = self.archive.read(|c| {
            let images = c.query(
                "SELECT image FROM post_images WHERE post = ?1 ORDER BY position",
                &[param::int(id)],
            )?;
            Ok((images, videos::of(c, Place::Post(id))?))
        })?;
        Ok(ArchivedPost {
            id,
            time: row.int(1)?,
            author: row.text(2)?.to_owned(),
            author_name: row.text(3)?.to_owned(),
            text: row.text(4)?.to_owned(),
            images: images
                .iter()
                .map(|r| r.text(0).map(str::to_owned))
                .collect::<Result<_, _>>()?,
            videos,
            tag: ChannelTag {
                id: row.int(5)?,
                name: row.text(6)?.to_owned(),
            },
        })
    }

    /// Der Post mit Kommentaren und Reaktionen; die Bilder bleiben im
    /// Archiv, weil sie im Cache anderer noch stehen duerfen.
    pub fn delete_post(&self, id: i64) -> Result<(), StorageError> {
        self.archive.write(|c| {
            c.execute(
                "DELETE FROM attached_videos WHERE place = 'comment'
                 AND owner IN (SELECT id FROM post_comments WHERE post = ?1)",
                &[param::int(id)],
            )?;
            videos::detach(c, Place::Post(id))?;
            c.execute(
                "DELETE FROM comment_images
                 WHERE comment IN (SELECT id FROM post_comments WHERE post = ?1)",
                &[param::int(id)],
            )?;
            for table in ["post_reactions", "post_comments", "post_images"] {
                c.execute(
                    &format!("DELETE FROM {table} WHERE post = ?1"),
                    &[param::int(id)],
                )?;
            }
            c.execute("DELETE FROM posts WHERE id = ?1", &[param::int(id)])
        })
    }

    pub fn add_comment(
        &self,
        post: i64,
        by: Byline<'_>,
        text: &str,
        videos: &[ArchivedVideo],
    ) -> Result<ArchivedComment, StorageError> {
        let id = self.archive.write(|c| {
            let id = scalar(c, "SELECT coalesce(max(id), 0) + 1 FROM post_comments")?;
            c.execute(
                "INSERT INTO post_comments(id, post, time, author, author_name, text)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
                &[
                    param::int(id),
                    param::int(post),
                    param::int(by.time),
                    param::text(by.author),
                    param::text(by.author_name),
                    param::text(text),
                ],
            )?;
            videos::attach(c, Place::Comment(id), videos)?;
            Ok(id)
        })?;
        Ok(ArchivedComment {
            id,
            post,
            time: by.time,
            author: by.author.to_owned(),
            author_name: by.author_name.to_owned(),
            text: text.to_owned(),
            images: Vec::new(),
            videos: videos.to_vec(),
        })
    }

    /// Haengt ein schon abgelegtes Bild hinten an den Kommentar (echo-293).
    pub fn add_comment_image(&self, comment: i64, image: &str) -> Result<(), StorageError> {
        check_id(image)?;
        self.archive.write(|c| {
            c.execute(
                "INSERT INTO comment_images(comment, position, image)
                 SELECT ?1, coalesce(max(position), 0) + 1, ?2 FROM comment_images
                 WHERE comment = ?1",
                &[param::int(comment), param::text(image)],
            )
        })
    }

    /// Die Kommentare eines Posts, aelteste zuerst.
    pub fn comments(&self, post: i64) -> Result<Vec<ArchivedComment>, StorageError> {
        let rows = self.archive.read(|c| {
            c.query(
                "SELECT id, post, time, author, author_name, text FROM post_comments
                 WHERE post = ?1 ORDER BY id",
                &[param::int(post)],
            )
        })?;
        rows.iter()
            .map(|row| self.comment_with_images(row))
            .collect()
    }

    pub fn comment(&self, id: i64) -> Result<Option<ArchivedComment>, StorageError> {
        let row = self.archive.read(|c| {
            c.query_row(
                "SELECT id, post, time, author, author_name, text FROM post_comments WHERE id = ?1",
                &[param::int(id)],
            )
        })?;
        row.as_ref()
            .map(|row| self.comment_with_images(row))
            .transpose()
    }

    pub fn delete_comment(&self, id: i64) -> Result<(), StorageError> {
        self.archive.write(|c| {
            c.execute(
                "DELETE FROM post_reactions WHERE comment = ?1",
                &[param::int(id)],
            )?;
            c.execute(
                "DELETE FROM comment_images WHERE comment = ?1",
                &[param::int(id)],
            )?;
            videos::detach(c, Place::Comment(id))?;
            c.execute("DELETE FROM post_comments WHERE id = ?1", &[param::int(id)])
        })
    }

    /// Setzt oder nimmt eine Reaktion auf einen Post (`comment` 0) oder
    /// einen seiner Kommentare. `reaction.seq` traegt hier den Kommentar.
    pub fn react_to_post(
        &self,
        post: i64,
        reaction: &ArchivedReaction,
        on: bool,
        time: i64,
    ) -> Result<(), StorageError> {
        self.archive
            .write(|c| set_reaction(c, post, reaction, on, time))
    }

    /// Die Reaktionen auf einen Post oder Kommentar, in der Reihenfolge,
    /// in der sie kamen; `seq` ist der Kommentar.
    pub fn post_reactions(
        &self,
        post: i64,
        comment: i64,
    ) -> Result<Vec<ArchivedReaction>, StorageError> {
        let rows = self.archive.read(|c| {
            c.query(
                "SELECT emoji, author, author_name FROM post_reactions
                 WHERE post = ?1 AND comment = ?2 ORDER BY time, emoji, author",
                &[param::int(post), param::int(comment)],
            )
        })?;
        rows.iter()
            .map(|row| {
                Ok(ArchivedReaction {
                    seq: comment,
                    emoji: row.text(0)?.to_owned(),
                    author: row.text(1)?.to_owned(),
                    author_name: row.text(2)?.to_owned(),
                })
            })
            .collect()
    }
}

fn set_reaction(
    c: &Connection,
    post: i64,
    r: &ArchivedReaction,
    on: bool,
    time: i64,
) -> Result<(), StorageError> {
    if on {
        c.execute(
            "INSERT OR IGNORE INTO post_reactions(post, comment, emoji, author, author_name, time)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
            &[
                param::int(post),
                param::int(r.seq),
                param::text(&r.emoji),
                param::text(&r.author),
                param::text(&r.author_name),
                param::int(time),
            ],
        )
    } else {
        c.execute(
            "DELETE FROM post_reactions WHERE post = ?1 AND comment = ?2 AND emoji = ?3 AND author = ?4",
            &[
                param::int(post),
                param::int(r.seq),
                param::text(&r.emoji),
                param::text(&r.author),
            ],
        )
    }
}

impl ChannelArchive {
    fn comment_with_images(&self, row: &Row) -> Result<ArchivedComment, StorageError> {
        let id = row.int(0)?;
        let (images, videos) = self.archive.read(|c| {
            let images = c.query(
                "SELECT image FROM comment_images WHERE comment = ?1 ORDER BY position",
                &[param::int(id)],
            )?;
            Ok((images, videos::of(c, Place::Comment(id))?))
        })?;
        Ok(ArchivedComment {
            id,
            post: row.int(1)?,
            time: row.int(2)?,
            author: row.text(3)?.to_owned(),
            author_name: row.text(4)?.to_owned(),
            text: row.text(5)?.to_owned(),
            images: images
                .iter()
                .map(|r| r.text(0).map(str::to_owned))
                .collect::<Result<_, _>>()?,
            videos,
        })
    }
}
