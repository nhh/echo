//! Videos an Nachrichten, Posts und Kommentaren (echo-386). Der Client laedt
//! sie zuerst in den Dateibereich und nennt dann ihre Kennung; hier wird
//! daraus der Verweis, den alle sehen.

use echo_protocol::{Message, Rights, VideoDto, VideoRefDto, Wire};
use echo_storage::ArchivedVideo;

use super::{Inner, Refusal, ServerState};
use crate::client::Client;
use crate::transfers::Portrait;

impl ServerState {
    /// Platz fuer das Standbild eines Videos.
    pub(crate) fn begin_video_poster(
        &self,
        by: &Client,
        size: u64,
        sides: (u32, u32),
    ) -> Result<Message, Refusal> {
        if !Rights::may_upload(by.role()) {
            return Err("Keine Berechtigung.".into());
        }
        self.issue_portrait(by, Portrait::Poster, size, sides)
    }
}

/// Macht aus den Angaben des Absenders Verweise. Was nicht im Dateibereich
/// steht, faellt heraus; Name und Groesse kommen von dort, nicht von ihm.
pub(super) fn resolve(inner: &Inner, videos: &[VideoRefDto]) -> Vec<ArchivedVideo> {
    videos
        .iter()
        .take(Wire::MAX_VIDEOS)
        .filter_map(|video| {
            let file = inner.files.find(&video.file_id).filter(|r| !r.is_folder)?;
            let side = |side: u32| side.min(Wire::MAX_CHAT_IMAGE_SIDE);
            let poster = inner.archives.server().image(&video.poster).ok().flatten();
            Some(ArchivedVideo {
                file_id: file.id.clone(),
                name: file.name.clone(),
                size: file.size,
                width: side(video.width),
                height: side(video.height),
                duration_ms: video.duration_ms.min(i64::MAX.unsigned_abs()),
                poster: poster.map_or_else(String::new, |image| image.id),
            })
        })
        .collect()
}

pub(super) fn dtos(videos: &[ArchivedVideo]) -> Vec<VideoDto> {
    videos
        .iter()
        .map(|v| VideoDto {
            file_id: v.file_id.clone(),
            name: v.name.clone(),
            size: v.size,
            width: v.width,
            height: v.height,
            duration_ms: v.duration_ms,
            poster: v.poster.clone(),
        })
        .collect()
}
