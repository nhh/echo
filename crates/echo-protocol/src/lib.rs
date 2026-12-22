//! Das Protokoll von echo: was zwischen Client und Server ueber die Leitung
//! geht, und wer was darf. Kennt kein Netz und keine Sockets; das Framing
//! liest und schreibt nur ueber `AsyncRead`/`AsyncWrite`.
//!
//! Gegenueber dem C#-Vorgaenger fehlen `DatagramOffer` und die zweite
//! Verbindung fuer Datagramme: die gab es nur, weil System.Net.Quic keine
//! Datagramme durchreicht. Mit quinn gehen Sprachframes als Datagramm ueber
//! die Steuerverbindung (echo-231).

mod error;
mod framing;
mod identity;
mod image_formats;
mod ipv4_packet;
mod messages;
mod rights;
mod video_frame;
mod voice_frame;
mod wire;

pub use error::ProtocolError;
pub use framing::{decode, encode, read_message, write_message};
pub use identity::{Identity, PasswordProof, hello_payload, new_nonce};
pub use image_formats::ImageFormat;
pub use ipv4_packet::Ipv4Packet;
pub use messages::{
    ApprovalDto, ApprovalState, ArchiveRef, AudioTrackDto, AvatarDto, BoardDto, ChannelDto,
    ChatImageDto, ChatMessageDto, ChatScope, CinemaActionDto, CinemaCommand, CinemaStateDto,
    ClientDto, CommentDto, DmSummary, EmojiDto, Envelope, FileEntryDto, LeaveReason, Message,
    PostDto, ProfileDto, ProfilePart, ProfilePostDto, ReactionDto, ReactorDto, Role, ShapeDto,
    StreamDto, StreamKind, VideoDto, VideoRefDto,
};
pub use rights::Rights;
pub use video_frame::{VideoCodec, VideoFrame};
pub use voice_frame::{FrameKind, VoiceFrame};
pub use wire::Wire;
