//! Der Kern des echo-Clients ohne Oberflaeche: die Session zum eigenen
//! Server, der Serverbaum als Schnappschuss, Chat und Verlauf, Dateien und
//! Chatbilder ueber die Datenverbindung, die Tafel und die Texte der
//! Oberflaeche. Kennt weder Fenster noch Grafik; die Oberflaeche liest
//! Schnappschuss und Ereignisse je Frame.

mod address;
mod avatar;
pub mod board;
mod channel_tree;
mod chat;
mod events;
mod failures;
mod images;
mod link_history;
mod mirror;
mod profile;
mod round_trip;
mod session;
mod snapshot;
pub mod text;
pub mod timeline;
mod transfer_rate;

pub use address::{is_echo_address, parse_address};
pub use avatar::{AVATAR_COLORS, avatar_color, avatar_initial};
pub use channel_tree::{
    children_of, clients_in, deep_breadcrumb, enclosing_deep_channel, parent_deep_root, path_to,
    subtree_clients, subtree_has_streams,
};
pub use chat::{
    Attachments, ChatArchive, ChatImage, ChatLine, ChatScope, ChatVideo, CustomEmoji,
    MAX_GROUP_GAP, Reaction, SystemKind, custom_name, group, group_reactions, starts_group,
};
pub use events::{ConnectionState, EventKind, SessionEvent};
pub use failures::{Command, DisconnectReason, Failure, Notice, RequestError};
pub use images::{
    CacheError, ChatImageCache, ChatImageLoader, ChatImageState, ImageFailure, RETRY_AFTER,
    THUMB_SIDE, full_path, is_gif, make_thumbnail, thumbnail_path,
};
pub use link_history::{LINK_SAMPLE_INTERVAL, LINK_SAMPLES, LinkSample};
pub use profile::{AvatarChange, Profile, ProfilePost};
pub use round_trip::{RoundTripMeter, SMOOTHING};
pub use session::{
    ChannelDraft, ChannelUpdate, ConnectOptions, FileListing, PacketDevice, Queued, ReceivedVideo,
    ReceivedVoice, RemoteFile, RemoteRead, Session, SessionConfig, StreamTicket, TransferError,
    TransferProgress, TunnelEnd, VideoUplink, VoiceSender, VpnTicket, VpnTunnel,
};
pub use snapshot::{ChannelInfo, ClientInfo, ServerSnapshot, StreamInfo, VpnMember};
pub use transfer_rate::{RATE_WINDOW, TransferRate};
