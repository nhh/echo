//! Fehler und Meldungen der Session.

use echo_core::{
    Command, DisconnectReason, Failure, ImageFailure, Notice, RequestError, TransferError,
};
use rust_i18n::t;

/// Warum eine Anfrage scheiterte; ein Grund des Servers steht, wie er kam.
#[must_use]
pub fn request_error(error: &RequestError) -> String {
    match error {
        RequestError::NotConnected => t!("session.not_connected"),
        RequestError::TooLarge => t!("session.too_large"),
        RequestError::NoAnswer => t!("session.no_answer"),
        RequestError::Unexpected => t!("session.unexpected"),
        RequestError::Refused(reason) => return refused(reason.as_deref()),
        RequestError::NotReactable => t!("session.not_reactable"),
    }
    .into_owned()
}

fn refused(reason: Option<&str>) -> String {
    reason.map_or_else(|| t!("session.refused").into_owned(), str::to_owned)
}

/// Was der Nutzer tun wollte, als Ueberschrift vor dem Grund.
#[must_use]
pub fn command(command: Command) -> String {
    match command {
        Command::JoinChannel => t!("commands.join_channel"),
        Command::SendMessage => t!("commands.send_message"),
        Command::Microphone => t!("commands.microphone"),
        Command::Speaker => t!("commands.speaker"),
        Command::Away => t!("commands.away"),
        Command::Nickname => t!("commands.nickname"),
        Command::Poke => t!("commands.poke"),
        Command::KickFromServer => t!("commands.kick_server"),
        Command::KickFromChannel => t!("commands.kick_channel"),
        Command::Ban => t!("commands.ban"),
        Command::MoveClient => t!("commands.move_client"),
        Command::CreateChannel => t!("commands.create_channel"),
        Command::EditChannel => t!("commands.edit_channel"),
        Command::MoveChannel => t!("commands.move_channel"),
        Command::DeleteChannel => t!("commands.delete_channel"),
        Command::SetRole => t!("commands.set_role"),
        Command::Files => t!("commands.files"),
        Command::Timeline => t!("commands.timeline"),
        Command::Post => t!("commands.post"),
        Command::Comment => t!("commands.comment"),
        Command::DeletePost => t!("commands.delete_post"),
        Command::DeleteComment => t!("commands.delete_comment"),
        Command::React => t!("commands.react"),
        Command::DeleteEmoji => t!("commands.delete_emoji"),
        Command::ClearProfile => t!("commands.clear_profile"),
        Command::CreateFolder => t!("commands.create_folder"),
        Command::Rename => t!("commands.rename"),
        Command::Delete => t!("commands.delete"),
        Command::Move => t!("commands.move"),
        Command::CreateBoard => t!("commands.create_board"),
        Command::RenameBoard => t!("commands.rename_board"),
        Command::DeleteBoard => t!("commands.delete_board"),
        Command::JoinBoard => t!("commands.join_board"),
        Command::WatchBoard => t!("commands.watch_board"),
        Command::Approvals => t!("commands.approvals"),
        Command::DecideApproval => t!("commands.decide_approval"),
    }
    .into_owned()
}

/// Ein Fehler, wie er im Toast und im Chat steht.
#[must_use]
pub fn failure(failure: &Failure) -> String {
    match failure {
        Failure::Command { command: c, error } => t!(
            "session.command_failed",
            command = command(*c),
            error = request_error(error)
        )
        .into_owned(),
        Failure::Text(text) => text.clone(),
    }
}

/// Warum die Verbindung endete.
#[must_use]
pub fn disconnect_reason(reason: &DisconnectReason) -> String {
    match reason {
        DisconnectReason::Closed => t!("disconnect.closed"),
        DisconnectReason::Lost(detail) => t!("disconnect.lost", detail = detail),
        DisconnectReason::NoAnswer => t!("session.no_answer"),
        DisconnectReason::NoPing => t!("disconnect.no_ping"),
        DisconnectReason::HungUp => t!("disconnect.hung_up"),
        DisconnectReason::NoCertificate => t!("disconnect.no_certificate"),
        DisconnectReason::HostKeyChanged { host, offered } => t!(
            "disconnect.host_key_changed",
            host = host,
            fingerprint = offered
        ),
        DisconnectReason::VersionMismatch {
            server,
            app_version,
            client,
        } => t!(
            "disconnect.version",
            server = server,
            app_version = app_version,
            client = client
        ),
        DisconnectReason::PasswordRequired => t!("disconnect.password"),
        DisconnectReason::Handshake => t!("disconnect.handshake"),
        DisconnectReason::Refused(reason) => return refused(reason.as_deref()),
        DisconnectReason::NotFound { host } => t!("disconnect.not_found", host = host),
        DisconnectReason::Network(detail) => t!("disconnect.network", detail = detail),
        DisconnectReason::Quic(detail) => t!("disconnect.quic", detail = detail),
        DisconnectReason::Protocol(detail) => t!("disconnect.protocol", detail = detail),
        DisconnectReason::Store(detail) => t!("disconnect.store", detail = detail),
        DisconnectReason::Kicked {
            invoker: Some(invoker),
            reason,
        } => t!("disconnect.kicked_by", invoker = invoker, reason = reason),
        DisconnectReason::Kicked {
            invoker: None,
            reason,
        } => t!("disconnect.kicked", reason = reason),
    }
    .into_owned()
}

/// Eine Meldung der Session fuer den Chat.
#[must_use]
pub fn notice(notice: &Notice) -> String {
    match notice {
        Notice::Connecting { host, port } => t!("notice.connecting", host = host, port = port),
        Notice::HostKeyRemembered { fingerprint } => {
            t!("notice.host_key_remembered", fingerprint = fingerprint)
        }
        Notice::KickedFromChannel {
            invoker: Some(invoker),
            reason,
        } => t!(
            "notice.kicked_from_channel_by",
            invoker = invoker,
            reason = reason
        ),
        Notice::KickedFromChannel {
            invoker: None,
            reason,
        } => t!("notice.kicked_from_channel", reason = reason),
    }
    .into_owned()
}

/// Warum eine Uebertragung scheiterte.
#[must_use]
pub fn transfer_error(error: &TransferError) -> String {
    match error {
        TransferError::NotConnected => t!("session.not_connected"),
        TransferError::Request(error) => return request_error(error),
        TransferError::Refused(reason) => return refused(reason.as_deref()),
        TransferError::NotAccepted => t!("transfer.not_accepted"),
        TransferError::NoArchive => t!("transfer.no_archive"),
        TransferError::Cancelled => t!("transfer.cancelled"),
        TransferError::Stalled => t!("transfer.stalled"),
        TransferError::Truncated => t!("transfer.truncated"),
        TransferError::WrongHost => t!("transfer.wrong_host"),
        TransferError::MissingFile => t!("transfer.missing_file"),
        TransferError::MissingImage => t!("transfer.missing_image"),
        TransferError::NotAnImage => t!("transfer.not_an_image"),
        TransferError::Io(detail) => return detail.clone(),
        TransferError::Quic(detail) => t!("disconnect.quic", detail = detail),
    }
    .into_owned()
}

/// Warum ein Chatbild fehlt.
#[must_use]
pub fn image_failure(failure: &ImageFailure) -> String {
    match failure {
        ImageFailure::InvalidId => t!("image.invalid_id").into_owned(),
        ImageFailure::Cancelled => t!("transfer.cancelled").into_owned(),
        ImageFailure::Unavailable => t!("client.image_unavailable").into_owned(),
        ImageFailure::Transfer(error) => transfer_error(error),
        ImageFailure::Local(detail) => detail.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_commands() -> [Command; 34] {
        use Command::*;
        [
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
            Files,
            Timeline,
            Post,
            Comment,
            DeletePost,
            DeleteComment,
            React,
            DeleteEmoji,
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
        ]
    }

    #[test]
    fn every_command_has_its_own_name() {
        crate::locale::german_for_tests();
        let names: std::collections::BTreeSet<_> =
            all_commands().into_iter().map(command).collect();
        assert_eq!(names.len(), all_commands().len());
        assert!(names.iter().all(|n| !n.starts_with("commands.")));
    }

    #[test]
    fn failures_name_the_command_and_the_reason() {
        crate::locale::german_for_tests();
        let failed = |error| Failure::Command {
            command: Command::JoinChannel,
            error,
        };
        assert_eq!(
            failure(&failed(RequestError::NotConnected)),
            "Kanal wechseln: Nicht verbunden."
        );
        assert_eq!(
            failure(&failed(RequestError::Refused(Some("Voll.".into())))),
            "Kanal wechseln: Voll."
        );
        assert_eq!(failure(&Failure::Text("fertig".into())), "fertig");
        for error in [
            RequestError::TooLarge,
            RequestError::NoAnswer,
            RequestError::Unexpected,
            RequestError::Refused(None),
            RequestError::NotReactable,
        ] {
            assert!(!request_error(&error).starts_with("session."), "{error}");
        }
    }

    #[test]
    fn every_disconnect_reason_reads_as_text() {
        crate::locale::german_for_tests();
        assert_eq!(
            disconnect_reason(&DisconnectReason::Kicked {
                invoker: Some("Alice".into()),
                reason: "raus".into()
            }),
            "Alice hat dich vom Server geworfen: raus"
        );
        assert_eq!(
            disconnect_reason(&DisconnectReason::Refused(Some("Gebannt.".into()))),
            "Gebannt."
        );
        let detail = || "x".to_owned();
        for reason in [
            DisconnectReason::Closed,
            DisconnectReason::Lost(detail()),
            DisconnectReason::NoAnswer,
            DisconnectReason::NoPing,
            DisconnectReason::HungUp,
            DisconnectReason::NoCertificate,
            DisconnectReason::HostKeyChanged {
                host: detail(),
                offered: detail(),
            },
            DisconnectReason::VersionMismatch {
                server: 1,
                app_version: detail(),
                client: 2,
            },
            DisconnectReason::PasswordRequired,
            DisconnectReason::Handshake,
            DisconnectReason::Refused(None),
            DisconnectReason::NotFound { host: detail() },
            DisconnectReason::Network(detail()),
            DisconnectReason::Quic(detail()),
            DisconnectReason::Protocol(detail()),
            DisconnectReason::Store(detail()),
            DisconnectReason::Kicked {
                invoker: None,
                reason: detail(),
            },
        ] {
            let text = disconnect_reason(&reason);
            assert!(
                !text.starts_with("disconnect.") && !text.contains("%{"),
                "{text}"
            );
        }
    }

    #[test]
    fn notices_and_transfers_read_as_text() {
        crate::locale::german_for_tests();
        assert_eq!(
            notice(&Notice::Connecting {
                host: "h".into(),
                port: 1
            }),
            "Verbinde mit h:1 …"
        );
        for n in [
            Notice::HostKeyRemembered {
                fingerprint: "f".into(),
            },
            Notice::KickedFromChannel {
                invoker: Some("A".into()),
                reason: "r".into(),
            },
            Notice::KickedFromChannel {
                invoker: None,
                reason: "r".into(),
            },
        ] {
            assert!(!notice(&n).contains("%{"));
        }
        for error in [
            TransferError::NotConnected,
            TransferError::Request(RequestError::NoAnswer),
            TransferError::Refused(None),
            TransferError::NotAccepted,
            TransferError::NoArchive,
            TransferError::Cancelled,
            TransferError::Stalled,
            TransferError::Truncated,
            TransferError::WrongHost,
            TransferError::MissingFile,
            TransferError::MissingImage,
            TransferError::NotAnImage,
            TransferError::Quic("q".into()),
        ] {
            let text = transfer_error(&error);
            assert!(
                !text.starts_with("transfer.") && !text.contains("%{"),
                "{text}"
            );
        }
        assert_eq!(
            transfer_error(&TransferError::Io("Platte".into())),
            "Platte"
        );
        for failure in [
            ImageFailure::InvalidId,
            ImageFailure::Cancelled,
            ImageFailure::Unavailable,
            ImageFailure::Transfer(TransferError::Stalled),
        ] {
            assert!(!image_failure(&failure).starts_with("image."));
        }
        assert_eq!(image_failure(&ImageFailure::Local("d".into())), "d");
    }
}
