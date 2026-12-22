//! Fehler und Meldungen der Session als Werte. Die Bibliothek kennt keine
//! Sprache: der `Display`-Text ist Englisch und fuer Logs, die Oberflaeche
//! setzt die Variante in die Sprache des Nutzers (echo-326). Gruende, die
//! der Server als Text schickt, reisen als `Option<String>` mit.

use std::fmt;

/// Warum eine Anfrage an den Server scheiterte.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RequestError {
    #[error("not connected")]
    NotConnected,
    #[error("message too large")]
    TooLarge,
    #[error("the server does not answer")]
    NoAnswer,
    #[error("unexpected answer")]
    Unexpected,
    /// Der Server lehnt ab, mit seinem Grund, wenn er einen nennt.
    #[error("refused: {}", .0.as_deref().unwrap_or("no reason"))]
    Refused(Option<String>),
    /// Die Nachricht hat keine Stelle, an der eine Reaktion haengen kann.
    #[error("this cannot be reacted to")]
    NotReactable,
}

/// Was der Nutzer gerade tun wollte, als eine Anfrage scheiterte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    JoinChannel,
    SendMessage,
    Microphone,
    Speaker,
    Away,
    Nickname,
    Poke,
    KickFromServer,
    KickFromChannel,
    Ban,
    MoveClient,
    CreateChannel,
    EditChannel,
    MoveChannel,
    DeleteChannel,
    SetRole,
    /// Einen Ordner des Dateibereichs laden.
    Files,
    Timeline,
    Post,
    Comment,
    DeletePost,
    DeleteComment,
    React,
    DeleteEmoji,
    /// Bild oder Text eines anderen entfernen (echo-372).
    ClearProfile,
    CreateFolder,
    Rename,
    Delete,
    Move,
    CreateBoard,
    RenameBoard,
    DeleteBoard,
    JoinBoard,
    WatchBoard,
    /// Freigabeliste laden (echo-39).
    Approvals,
    /// Anklopfenden Schluessel freischalten oder ablehnen (echo-39).
    DecideApproval,
}

impl fmt::Display for Command {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Der Name der Variante reicht fuer das Log.
        fmt::Debug::fmt(self, f)
    }
}

/// Ein Fehler fuer den Toast.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    Command {
        command: Command,
        error: RequestError,
    },
    /// Ein Text, den die Oberflaeche schon in Worte gesetzt hat.
    Text(String),
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Command { command, error } => write!(f, "{command}: {error}"),
            Self::Text(text) => f.write_str(text),
        }
    }
}

/// Warum die Verbindung endete oder nicht zustande kam.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DisconnectReason {
    /// Ordentlich getrennt, von uns oder vom Server.
    #[error("disconnected")]
    Closed,
    #[error("connection lost: {0}")]
    Lost(String),
    #[error("the server does not answer")]
    NoAnswer,
    #[error("no answer to ping")]
    NoPing,
    #[error("the server hung up")]
    HungUp,
    #[error("server without certificate")]
    NoCertificate,
    #[error("the host key of {host} has changed ({offered})")]
    HostKeyChanged { host: String, offered: String },
    #[error(
        "the server speaks protocol {server} (echo-server {app_version}), this client {client}"
    )]
    VersionMismatch {
        server: u32,
        app_version: String,
        client: u32,
    },
    #[error("this server requires a password")]
    PasswordRequired,
    /// Der Server hielt sich nicht an den Ablauf des Handschlags.
    #[error("unexpected handshake")]
    Handshake,
    #[error("refused: {}", .0.as_deref().unwrap_or("no reason"))]
    Refused(Option<String>),
    #[error("{host} not found")]
    NotFound { host: String },
    #[error("network: {0}")]
    Network(String),
    #[error("QUIC: {0}")]
    Quic(String),
    #[error("line: {0}")]
    Protocol(String),
    /// Die eigene Datenbank (`known_hosts`) liess sich nicht lesen oder schreiben.
    #[error("store: {0}")]
    Store(String),
    /// Vom Server geworfen; ohne `invoker` war es der Server selbst.
    #[error("kicked from the server by {}: {reason}", .invoker.as_deref().unwrap_or("the server"))]
    Kicked {
        invoker: Option<String>,
        reason: String,
    },
}

/// Eine Meldung der Session fuer den Chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    Connecting {
        host: String,
        port: u16,
    },
    /// Ein neuer Server; sein Schluessel ist jetzt bekannt.
    HostKeyRemembered {
        fingerprint: String,
    },
    KickedFromChannel {
        invoker: Option<String>,
        reason: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_texts_name_the_cause() {
        let failure = Failure::Command {
            command: Command::Files,
            error: RequestError::Refused(Some("no access".into())),
        };
        assert_eq!(failure.to_string(), "Files: refused: no access");
        assert_eq!(Failure::Text("x".into()).to_string(), "x");
        assert_eq!(
            RequestError::Refused(None).to_string(),
            "refused: no reason"
        );
        assert_eq!(
            DisconnectReason::Kicked {
                invoker: None,
                reason: "spam".into()
            }
            .to_string(),
            "kicked from the server by the server: spam"
        );
    }
}
