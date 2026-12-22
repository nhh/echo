//! Die Timeline (echo-285) aus Sicht des Clients: Posts mit Bildern,
//! Kommentaren und Reaktionen, getrennt vom Chat. Unveraenderliche Werte;
//! die Session macht sie aus dem, was der Server schickt.

use std::time::SystemTime;

use echo_protocol::{CommentDto, PostDto, ReactionDto};

use crate::chat::{ChatImage, ChatVideo, Reaction, group_reactions, unix_millis};

/// Ein Post der Timeline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Post {
    pub id: i64,
    pub time: SystemTime,
    pub author: String,
    /// Fingerabdruck, fuer das Profilbild.
    pub author_key: String,
    pub own: bool,
    pub text: String,
    pub images: Vec<ChatImage>,
    pub videos: Vec<ChatVideo>,
    pub reactions: Vec<Reaction>,
    /// Alle Kommentare, aelteste zuerst.
    pub comments: Vec<Comment>,
    /// Der Kanal als Tag (echo-295): Kennung (0 ohne) und Name, der auch
    /// nach dem Loeschen des Kanals stehen bleibt.
    pub channel: u64,
    pub channel_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comment {
    pub id: i64,
    pub time: SystemTime,
    pub author: String,
    /// Fingerabdruck, fuer das Profilbild.
    pub author_key: String,
    pub own: bool,
    pub text: String,
    pub images: Vec<ChatImage>,
    pub videos: Vec<ChatVideo>,
    pub reactions: Vec<Reaction>,
}

impl Post {
    /// Macht aus dem, was der Server schickt, einen Post aus Sicht von
    /// `own_fingerprint`.
    #[must_use]
    pub fn from_wire(dto: &PostDto, own_fingerprint: &str) -> Self {
        Self {
            id: dto.id,
            time: unix_millis(dto.time),
            author: dto.author_name.clone(),
            author_key: dto.author.clone(),
            own: dto.author == own_fingerprint,
            text: dto.text.clone(),
            images: dto.images.iter().cloned().map(ChatImage::from).collect(),
            videos: dto.videos.iter().cloned().map(ChatVideo::from).collect(),
            reactions: reactions(&dto.reactions, own_fingerprint),
            comments: dto
                .comments
                .iter()
                .map(|c| comment(c, own_fingerprint))
                .collect(),
            channel: dto.channel,
            channel_name: dto.channel_name.clone(),
        }
    }

    /// Die letzten `count` Kommentare, fuer die Timeline; der Rest steht im
    /// Thread.
    #[must_use]
    pub fn latest_comments(&self, count: usize) -> &[Comment] {
        let start = self.comments.len().saturating_sub(count);
        &self.comments[start..]
    }
}

fn comment(dto: &CommentDto, own: &str) -> Comment {
    Comment {
        id: dto.id,
        time: unix_millis(dto.time),
        author: dto.author_name.clone(),
        author_key: dto.author.clone(),
        own: dto.author == own,
        text: dto.text.clone(),
        images: dto.images.iter().cloned().map(ChatImage::from).collect(),
        videos: dto.videos.iter().cloned().map(ChatVideo::from).collect(),
        reactions: reactions(&dto.reactions, own),
    }
}

fn reactions(dtos: &[ReactionDto], own: &str) -> Vec<Reaction> {
    group_reactions(dtos.iter().flat_map(|r| {
        r.by.iter()
            .map(move |by| (r.emoji.as_str(), by.name.as_str(), by.fingerprint == own))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_protocol::{ChatImageDto, ReactorDto};

    fn dto() -> PostDto {
        let thumbs = vec![ReactionDto {
            emoji: "👍".into(),
            by: vec![
                ReactorDto {
                    fingerprint: "me".into(),
                    name: "Ich".into(),
                },
                ReactorDto {
                    fingerprint: "b".into(),
                    name: "Bob".into(),
                },
            ],
        }];
        let comment = |id| CommentDto {
            id,
            time: 0,
            author: "b".into(),
            author_name: "Bob".into(),
            text: format!("k{id}"),
            images: Vec::new(),
            videos: Vec::new(),
            reactions: Vec::new(),
        };
        PostDto {
            id: 1,
            time: 1000,
            author: "me".into(),
            author_name: "Ich".into(),
            text: "Hallo".into(),
            images: vec![ChatImageDto {
                id: "i".into(),
                width: 2,
                height: 3,
                size: 4,
            }],
            videos: Vec::new(),
            reactions: thumbs,
            comments: (1..=5).map(comment).collect(),
            channel: 4,
            channel_name: "Battlefield".into(),
        }
    }

    #[test]
    fn posts_know_what_is_ones_own() {
        let post = Post::from_wire(&dto(), "me");
        assert!(post.own);
        assert_eq!(post.reactions[0].by, ["Ich", "Bob"]);
        assert!(post.reactions[0].mine);
        assert_eq!(post.images[0].height, 3);
        assert!(!post.comments[0].own);
        let latest: Vec<_> = post.latest_comments(3).iter().map(|c| c.id).collect();
        assert_eq!(latest, [3, 4, 5]);
        assert_eq!(post.latest_comments(9).len(), 5);
    }
}
