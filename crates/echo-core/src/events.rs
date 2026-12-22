//! Was die Session der Oberflaeche meldet. Die UI leert die Queue je Frame;
//! Ereignisse sind unveraenderlich und tragen alles, was zum Anzeigen noetig
//! ist — die UI muss nicht zurueckfragen.

use std::time::SystemTime;

use echo_protocol::{ApprovalDto, CinemaCommand, CinemaStateDto, ShapeDto, StreamKind};

use crate::chat::{ChatArchive, ChatLine};
use crate::session::ConnectOptions;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionState {
    Disconnected,
    Connecting,
    Connected,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SessionEvent {
    pub time: SystemTime,
    pub kind: EventKind,
}

impl SessionEvent {
    pub(crate) fn now(kind: EventKind) -> Self {
        Self {
            time: SystemTime::now(),
            kind,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum EventKind {
    Connected {
        server_name: String,
    },
    Disconnected {
        reason: crate::DisconnectReason,
        was_error: bool,
    },
    /// Der Server zeigt einen anderen Host-Schluessel als beim letzten Mal; die
    /// Verbindung ist abgelehnt. Die UI fragt wie SSH nach (echo-2) und
    /// verbindet mit `options` neu, wenn der Nutzer `offered` annimmt.
    HostKeyChanged {
        host: String,
        known: String,
        offered: String,
        options: Box<ConnectOptions>,
    },
    Chat(ChatLine),
    /// Aeltere Nachrichten, nachgeladen beim Hochscrollen (echo-182); leer
    /// heisst: es gibt nichts Aelteres.
    /// Eine Seite der Timeline (echo-285); `before` wie angefragt, 0 heisst
    /// die neuesten.
    Posts {
        before: i64,
        posts: Vec<crate::timeline::Post>,
        more: bool,
    },
    /// Ein Post ist neu oder hat sich geaendert.
    PostChanged(crate::timeline::Post),
    PostDeleted(i64),
    /// Die eigenen Emojis des Servers (echo-284), nach dem Verbinden und
    /// nach jeder Aenderung.
    Emojis(Vec<crate::CustomEmoji>),
    /// Wer welches Profilbild hat (echo-372), nach dem Verbinden; bei
    /// vielen kommen mehrere, sie ergaenzen sich.
    Avatars(Vec<(String, crate::ChatImage)>),
    /// Ein Profil hat sich geaendert; `avatar` ist der neue Stand.
    ProfileChanged {
        fingerprint: String,
        avatar: Option<crate::ChatImage>,
    },
    /// Die Antwort auf `load_profile`; `None`, wenn es keins gab.
    Profile {
        fingerprint: String,
        profile: Option<Box<crate::Profile>>,
    },
    /// Das eigene Profil ist gespeichert oder nicht.
    ProfileSaved(Result<(), crate::TransferError>),
    /// Das Bild des Servers (echo-379), nach dem Verbinden und nach jeder
    /// Aenderung; `None` ohne Bild.
    ServerPicture(Option<crate::ChatImage>),
    /// Das Serverbild ist gespeichert oder nicht.
    ServerPictureSaved(Result<(), crate::TransferError>),
    /// Neue Reaktionen auf eine Nachricht (echo-283).
    Reactions {
        archive: ChatArchive,
        seq: i64,
        reactions: Vec<crate::Reaction>,
    },
    OlderHistory {
        archive: ChatArchive,
        lines: Vec<ChatLine>,
    },
    ClientJoined {
        client_id: u16,
        name: String,
        channel: String,
    },
    ClientLeft {
        client_id: u16,
        name: String,
        reason: echo_protocol::LeaveReason,
        /// Der Grund beim Werfen oder Bannen, wie ihn der Werfende schrieb.
        detail: String,
    },
    ClientMoved {
        client_id: u16,
        name: String,
        from: String,
        to: String,
        invoker: Option<String>,
        is_self: bool,
    },
    Poke {
        from_id: u16,
        from: String,
        text: String,
    },
    /// Ein Ordner des Dateibereichs, nach `Session::load_files`.
    Files(crate::session::FileListing),
    FilesChanged {
        channel: u64,
    },
    BoardsChanged {
        channel: u64,
    },
    BoardOpened {
        board_id: String,
        name: String,
        participants: Vec<u16>,
    },
    /// `own`: das Echo einer eigenen Aenderung.
    BoardEdited {
        board_id: String,
        by: u16,
        own: bool,
        changes: Vec<ShapeDto>,
    },
    BoardPresence {
        board_id: String,
        participants: Vec<u16>,
    },
    BoardPointer {
        board_id: String,
        by: u16,
        x: f32,
        y: f32,
        laser: bool,
    },
    /// Ein Zuschauer braucht ein ganzes Bild von einem eigenen Stream
    /// (echo-83); der Encoder dieses Streams schickt als Naechstes ein
    /// Keyframe.
    KeyframeRequested {
        stream_id: u16,
        kind: StreamKind,
    },
    /// Aktueller Zustand eines laufenden Kinofilms im Kanal.
    CinemaState(CinemaStateDto),
    /// WatchTogether-Steuerbefehl eines Kanalmitglieds an den eigenen Kinostream.
    CinemaControl {
        stream_id: u16,
        by_name: String,
        command: CinemaCommand,
    },
    /// Freigabeliste des Servers (echo-39), nach `Session::load_approvals`.
    Approvals(Vec<ApprovalDto>),
    /// Die Freigabeliste hat sich geaendert, `pending` Schluessel warten noch.
    ApprovalsChanged {
        pending: u32,
    },
    Error(crate::Failure),
    Info(crate::Notice),
}
