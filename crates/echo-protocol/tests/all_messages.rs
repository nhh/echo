//! Jede Nachricht einmal durch Framing und zurueck. Faellt eine aus der
//! Liste, faellt das hier auf: der Zaehler am Ende muss zur Zahl der
//! Varianten passen.

// Hilfsfunktionen ausserhalb von #[test] zaehlen fuer clippy nicht als Test.
#![allow(clippy::unwrap_used)]

use std::net::Ipv4Addr;

use echo_protocol::{
    ApprovalDto, ApprovalState, ArchiveRef, AvatarDto, BoardDto, ChannelDto, ChatImageDto,
    ChatMessageDto, ChatScope, ClientDto, CommentDto, DmSummary, EmojiDto, Envelope, FileEntryDto,
    LeaveReason, Message, PostDto, ProfileDto, ProfilePart, ProfilePostDto, ReactionDto,
    ReactorDto, Role, ShapeDto, StreamDto, StreamKind, VideoDto, VideoRefDto, Wire, decode, encode,
};

fn channel() -> ChannelDto {
    ChannelDto {
        id: 2,
        parent: 1,
        order: 0,
        name: "Lobby".into(),
        topic: Some("Thema".into()),
        has_password: true,
        is_default: false,
        permanent: true,
        is_deep: true,
        max_clients: 10,
        created_by: 0,
        needed_talk_power: 0,
    }
}

fn client() -> ClientDto {
    ClientDto {
        id: 7,
        channel: 2,
        name: "Alice".into(),
        fingerprint: "SHA256:alice".into(),
        role: Role::Admin,
        input_muted: false,
        output_muted: true,
        away_message: None,
        talk_power: 5,
        vpn_address: Some(Ipv4Addr::new(10, 77, 0, 7)),
        vpn_active: true,
    }
}

fn stream() -> StreamDto {
    StreamDto {
        id: 3,
        owner: 7,
        kind: StreamKind::Screen,
        title: "Bildschirm".into(),
    }
}

fn archive() -> ArchiveRef {
    ArchiveRef {
        scope: ChatScope::Private,
        channel: 0,
        peer: "SHA256:bob".into(),
    }
}

fn post() -> PostDto {
    let message = chat_message();
    PostDto {
        id: 3,
        time: message.time,
        author: message.author.clone(),
        author_name: message.author_name.clone(),
        text: "Post".into(),
        images: message.images.clone(),
        videos: message.videos.clone(),
        reactions: message.reactions.clone(),
        comments: vec![CommentDto {
            id: 4,
            time: message.time,
            author: message.author,
            author_name: message.author_name,
            text: "Kommentar".into(),
            images: message.images,
            videos: message.videos.clone(),
            reactions: message.reactions,
        }],
        channel: 7,
        channel_name: "Battlefield".into(),
    }
}

fn video_ref() -> VideoRefDto {
    VideoRefDto {
        file_id: "film".into(),
        width: 1920,
        height: 1080,
        duration_ms: 12_500,
        poster: String::new(),
    }
}

fn chat_message() -> ChatMessageDto {
    ChatMessageDto {
        seq: 41,
        time: 1_760_000_000_000,
        author: "SHA256:alice".into(),
        author_name: "Alice".into(),
        text: String::new(),
        images: vec![ChatImageDto {
            id: "img".into(),
            width: 640,
            height: 480,
            size: 1234,
        }],
        videos: vec![VideoDto {
            file_id: "film".into(),
            name: "clip.mp4".into(),
            size: 9_000_000,
            width: 1920,
            height: 1080,
            duration_ms: 12_500,
            poster: "bild".into(),
        }],
        reactions: vec![ReactionDto {
            emoji: "👍".into(),
            by: vec![ReactorDto {
                fingerprint: "SHA256:bob".into(),
                name: "Bob".into(),
            }],
        }],
    }
}

fn shapes() -> Vec<ShapeDto> {
    vec![
        ShapeDto {
            id: "s1".into(),
            json: Some(r#"{"kind":"rect"}"#.into()),
        },
        ShapeDto {
            id: "s2".into(),
            json: None,
        },
    ]
}

#[allow(clippy::too_many_lines)]
fn every_message() -> Vec<Message> {
    vec![
        Message::Open { version: 22 },
        Message::Challenge {
            nonce: "n".into(),
            server_name: "Server".into(),
            version: 22,
            app_version: "0.1.0".into(),
            needs_password: true,
        },
        Message::Hello {
            nickname: "Alice".into(),
            public_key: "pk".into(),
            signature: "sig".into(),
            password_proof: Some("proof".into()),
            default_channel: 2,
            default_channel_password: None,
            input_muted: true,
            output_muted: false,
        },
        Message::Welcome {
            client_id: 7,
            server_name: "Server".into(),
            welcome_message: "Hallo äöü 🎧".into(),
            role: Role::Owner,
            channels: vec![channel()],
            clients: vec![client()],
            streams: vec![stream()],
        },
        Message::Reply {
            ok: false,
            error: Some("nein".into()),
        },
        Message::Ping,
        Message::Pong,
        Message::JoinChannel {
            channel_id: 2,
            password: Some("pw".into()),
        },
        Message::SendChat {
            scope: ChatScope::Server,
            target: 0,
            text: "hi".into(),
            images: vec!["img".into()],
            videos: vec![video_ref()],
        },
        Message::SetState {
            input_muted: Some(true),
            output_muted: None,
            away: Some(false),
            away_message: None,
            nickname: Some("Al".into()),
        },
        Message::Poke {
            client_id: 8,
            text: "hey".into(),
        },
        Message::Kick {
            client_id: 8,
            from_server: true,
            reason: "spam".into(),
        },
        Message::Ban {
            client_id: 8,
            reason: "spam".into(),
            duration_seconds: 3600,
        },
        Message::CreateChannel {
            name: "Neu".into(),
            parent: 0,
            permanent: false,
            is_deep: false,
            password: None,
            max_clients: 0,
            topic: None,
        },
        Message::EditChannel {
            channel_id: 2,
            name: "Lobby".into(),
            topic: None,
            change_password: true,
            password: Some(String::new()),
            needed_talk_power: 3,
            max_clients: 25,
            is_deep: true,
        },
        Message::DeleteChannel { channel_id: 2 },
        Message::MoveChannel {
            channel_id: 2,
            parent: 1,
            after: 3,
        },
        Message::MoveClient {
            client_id: 8,
            channel_id: 3,
        },
        Message::SetRole {
            fingerprint: "SHA256:bob".into(),
            role: Role::Member,
        },
        Message::ListFiles {
            folder: String::new(),
        },
        Message::FileList {
            folder: "a/b".into(),
            entries: vec![FileEntryDto {
                id: "f".into(),
                name: "x.bin".into(),
                is_folder: false,
                size: 10,
                uploaded_by_name: "Alice".into(),
                uploaded_at: 1_760_000_000_000,
            }],
            used: 10,
            limit: 100,
        },
        Message::CreateFolder {
            folder: String::new(),
            name: "a".into(),
        },
        Message::RenameFile {
            file_id: "f".into(),
            name: "y.bin".into(),
        },
        Message::DeleteFile {
            file_id: "f".into(),
        },
        Message::MoveFile {
            file_id: "f".into(),
            folder: "a".into(),
        },
        Message::FilesChanged,
        Message::RequestUpload {
            folder: String::new(),
            name: "x".into(),
            size: 5,
        },
        Message::RequestDownload {
            file_id: "f".into(),
            offset: 3,
            stream: true,
        },
        Message::RequestChatImage {
            scope: ChatScope::Channel,
            target: 0,
            size: 99,
            width: 10,
            height: 20,
        },
        Message::RequestImageDownload {
            archive: archive(),
            image_id: "img".into(),
        },
        Message::SyncChat {
            archive: archive(),
            after_seq: 40,
        },
        Message::LoadHistory {
            archive: archive(),
            before_seq: 40,
        },
        Message::React {
            archive: archive(),
            seq: 41,
            emoji: ":pog:".into(),
            on: true,
        },
        Message::RequestEmojiUpload {
            name: "pog".into(),
            size: 900,
            width: 64,
            height: 64,
        },
        Message::DeleteEmoji { name: "pog".into() },
        Message::Emojis {
            emojis: vec![EmojiDto {
                name: "pog".into(),
                image: chat_message().images[0].clone(),
            }],
        },
        Message::RequestAvatarUpload {
            size: 900,
            width: 256,
            height: 256,
        },
        Message::SetProfile {
            color: Some([31, 122, 128]),
            bio: "Heiler".into(),
        },
        Message::RemoveProfilePart {
            fingerprint: "SHA256:bob".into(),
            part: ProfilePart::Avatar,
        },
        Message::LoadProfile {
            fingerprint: "SHA256:bob".into(),
        },
        Message::Profile {
            profile: ProfileDto {
                fingerprint: "SHA256:bob".into(),
                name: "Bob".into(),
                role: Role::Member,
                avatar: Some(chat_message().images[0].clone()),
                color: None,
                bio: String::new(),
                joined_at: Some(5),
                last_seen: 9,
                online_since: None,
                posts: vec![ProfilePostDto {
                    id: 3,
                    time: 8,
                    text: "Neu".into(),
                }],
            },
        },
        Message::Avatars {
            avatars: vec![AvatarDto {
                fingerprint: "SHA256:bob".into(),
                image: chat_message().images[0].clone(),
            }],
        },
        Message::ProfileChanged {
            fingerprint: "SHA256:bob".into(),
            avatar: None,
        },
        Message::LoadPosts { before: 9 },
        Message::Posts {
            posts: vec![post()],
            more: true,
        },
        Message::CreatePost {
            text: "Neu".into(),
            channel: 7,
            videos: vec![video_ref()],
        },
        Message::PostCreated { id: 3 },
        Message::RequestPostImage {
            post: 3,
            comment: 4,
            size: 99,
            width: 10,
            height: 20,
        },
        Message::CommentPost {
            post: 3,
            text: "Schön".into(),
            videos: vec![video_ref()],
        },
        Message::CommentCreated { id: 4 },
        Message::DeletePost { post: 3 },
        Message::DeleteComment { comment: 4 },
        Message::ReactPost {
            post: 3,
            comment: 0,
            emoji: "🎉".into(),
            on: true,
        },
        Message::PostChanged { post: post() },
        Message::PostDeleted { post: 3 },
        Message::Reactions {
            archive: archive(),
            seq: 41,
            reactions: chat_message().reactions,
        },
        Message::ChatHistory {
            archive: archive(),
            messages: vec![chat_message()],
            more: true,
        },
        Message::DmConversations {
            conversations: vec![DmSummary {
                peer: "SHA256:bob".into(),
                peer_name: "Bob".into(),
                last_seq: 3,
            }],
        },
        Message::ListBoards { channel: 2 },
        Message::BoardList {
            channel: 2,
            boards: vec![BoardDto {
                id: "b".into(),
                name: "Tafel".into(),
            }],
        },
        Message::CreateBoard {
            channel: 2,
            name: "Tafel".into(),
        },
        Message::RenameBoard {
            board_id: "b".into(),
            name: "Neu".into(),
        },
        Message::DeleteBoard {
            board_id: "b".into(),
        },
        Message::BoardsChanged { channel: 2 },
        Message::OpenBoard {
            board_id: "b".into(),
        },
        Message::BoardSnapshot {
            board_id: "b".into(),
            name: "Tafel".into(),
            participants: vec![7],
        },
        Message::CloseBoard {
            board_id: "b".into(),
        },
        Message::JoinBoard {
            board_id: "b".into(),
            join: true,
        },
        Message::BoardPresence {
            board_id: "b".into(),
            participants: vec![7, 8],
        },
        Message::EditBoard {
            board_id: "b".into(),
            changes: shapes(),
        },
        Message::BoardEdited {
            board_id: "b".into(),
            by: 7,
            changes: shapes(),
        },
        Message::BoardPointer {
            board_id: "b".into(),
            x: 1.5,
            y: -2.0,
            laser: true,
        },
        Message::BoardPointerMoved {
            board_id: "b".into(),
            by: 7,
            x: 1.5,
            y: -2.0,
            laser: false,
        },
        Message::RequestStream {
            kind: StreamKind::Kino,
            title: "Film".into(),
        },
        Message::StreamTicket {
            token: "t".into(),
            stream_id: 3,
        },
        Message::StreamHello { token: "t".into() },
        Message::TransferTicket {
            token: "t".into(),
            name: "x".into(),
            size: 5,
            file_id: Some("f".into()),
        },
        Message::RequestVideoPoster {
            size: 99,
            width: 640,
            height: 360,
        },
        Message::TransferHello { token: "t".into() },
        Message::ChannelAdded { channel: channel() },
        Message::ChannelRemoved { channel_id: 2 },
        Message::ChannelChanged { channel: channel() },
        Message::ClientJoined { client: client() },
        Message::ClientLeft {
            client_id: 7,
            reason: LeaveReason::Banned,
            detail: Some("x".into()),
        },
        Message::ClientMoved {
            client_id: 7,
            channel_id: 3,
            invoker_id: 1,
        },
        Message::ClientChanged { client: client() },
        Message::StreamStarted { stream: stream() },
        Message::StreamEnded { stream_id: 3 },
        Message::KeyframeRequest { stream_id: 3 },
        Message::WatchStream { stream_id: 3 },
        Message::UnwatchStream { stream_id: 3 },
        Message::ChatEvent {
            archive: archive(),
            from_id: 7,
            message: chat_message(),
        },
        Message::Poked {
            from_id: 7,
            from_name: "Alice".into(),
            text: "hey".into(),
        },
        Message::Kicked {
            from_server: false,
            reason: "weg".into(),
            invoker_id: 1,
            invoker_name: None,
        },
        Message::ListApprovals,
        Message::ApprovalList {
            entries: vec![ApprovalDto {
                fingerprint: "SHA256:guest".into(),
                name: "Gast".into(),
                requested: 1_760_000_000_000,
                state: ApprovalState::Pending,
            }],
        },
        Message::DecideApproval {
            fingerprint: "SHA256:guest".into(),
            allow: true,
        },
        Message::ApprovalsChanged { pending: 1 },
        Message::RequestServerPictureUpload {
            size: 900,
            width: 256,
            height: 256,
        },
        Message::RemoveServerPicture,
        Message::ServerPicture {
            image: chat_message().images.first().cloned(),
        },
        Message::RequestVpn,
        Message::VpnTicket {
            token: "t".into(),
            address: Ipv4Addr::new(10, 77, 0, 7),
            prefix: Wire::VPN_PREFIX,
            mtu: Wire::VPN_MTU,
        },
        Message::VpnHello { token: "t".into() },
    ]
}

#[test]
fn every_message_survives_the_wire() {
    let messages = every_message();
    // 73 Nachrichten im C#-Vorgaenger, ohne DatagramOffer (echo-231), mit
    // MoveChannel (echo-275), React und Reactions (echo-283), die drei zu
    // eigenen Emojis (echo-284), die elf der Timeline (echo-285), mit
    // CommentCreated (echo-293), den vier der Freigaben (echo-39), den sieben
    // der Profile (echo-372) den dreien zum Serverbild (echo-379)
    // und RequestVideoPoster (echo-386) und den dreien zum privaten Netz
    // (echo-388).
    assert_eq!(messages.len(), 104);
    for (index, message) in messages.into_iter().enumerate() {
        let envelope = Envelope {
            request_id: u32::try_from(index).unwrap() + 1,
            message,
        };
        let frame = encode(&envelope).unwrap();
        let length = u32::from_le_bytes(frame[..4].try_into().unwrap());
        assert_eq!(length as usize, frame.len() - 4);
        assert_eq!(decode(&frame[4..]).unwrap(), envelope);
    }
}
