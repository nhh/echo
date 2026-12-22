//! Eine QUIC-Verbindung zu einem Client: Handschlag auf dem ersten
//! bidirektionalen Stream, danach dort Steuernachrichten in beide
//! Richtungen. Sprache kommt als Datagramm, sonst als unidirektionaler
//! Stream je Frame; beides geht ohne Sperre an die Kanalmitglieder weiter.
//! Sendungen laufen ueber eine Queue mit genau einem Schreiber, Bilder der
//! Streams ueber eine eigene. Daten- und Medienverbindungen melden sich mit
//! `TransferHello` oder `StreamHello` statt `Open`, Tunnel mit `VpnHello`.

use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use echo_protocol::{
    Envelope, FrameKind, Identity, LeaveReason, Message, VoiceFrame, Wire, hello_payload,
    new_nonce, read_message, write_message,
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::client::{Client, ClientLink, Frame, MAX_VIDEO_QUEUED};
use crate::media::{self, SoundStreams};
use crate::state::{Admission, ChannelEdit, ChannelRequest, ServerState, StateChange};
use crate::state::{EmojiRequest, ImageRequest, UploadRequest};
use crate::streams::SharedFrame;
use crate::transfer;
use crate::vpn;

/// Token einer Medien- oder Tunnelverbindung unbekannt oder zu alt.
const TICKET_EXPIRED: &str = "Die Eintrittskarte ist abgelaufen.";

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// So lange bekommt ein abgewiesener Client, um den Grund zu lesen und selbst
/// aufzulegen; direkt aufgelegt, las er oft nur "aborted" statt des Grundes
/// (echo-102).
const REFUSAL_GRACE: Duration = Duration::from_secs(2);

/// Groesster Sprachrahmen auf der Leitung.
const MAX_VOICE_PACKET: usize = Wire::MAX_VOICE_FRAME_BYTES + VoiceFrame::HEADER_SIZE;

/// Steuernachrichten, die auf einen langsamen Client warten duerfen.
const OUTBOX_CAPACITY: usize = 512;

/// Die Programmversion des Servers; sie steht in Fehlermeldungen, damit man
/// weiss, welche Seite aelter ist.
pub const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Wird ein Stream oder eine Nachricht nicht gelesen, liegt es am Client.
#[derive(Debug, thiserror::Error)]
enum ConnectionError {
    #[error("Zeit fuer den Handschlag abgelaufen")]
    Timeout,
    #[error("Verbindung: {0}")]
    Quic(#[from] quinn::ConnectionError),
    #[error("Protokoll: {0}")]
    Protocol(#[from] echo_protocol::ProtocolError),
    #[error("Stream: {0}")]
    Write(#[from] quinn::WriteError),
    #[error("{0}")]
    Unexpected(&'static str),
}

impl From<tokio::time::error::Elapsed> for ConnectionError {
    fn from(_: tokio::time::error::Elapsed) -> Self {
        Self::Timeout
    }
}

/// Fuehrt eine Verbindung vom Handschlag bis zum Ende.
pub(crate) async fn run(
    connection: quinn::Connection,
    state: Arc<ServerState>,
    host_fingerprint: Arc<str>,
    stopping: CancellationToken,
) {
    let remote = connection.remote_address();
    let closing = stopping.child_token();
    match accept(&connection, &state, &host_fingerprint, &closing).await {
        Ok(Some(accepted)) => {
            let client = Arc::clone(&accepted.client);
            serve(&connection, &state, accepted, &closing).await;
            let (reason, detail) = if stopping.is_cancelled() {
                (LeaveReason::ServerStopped, None)
            } else {
                client.leave_reason()
            };
            state.remove(&client, reason, detail);
        }
        Ok(None) => {}
        Err(error) => state.log(&format!("Handschlag von {remote} gescheitert: {error}")),
    }
    connection.close(0u32.into(), b"");
}

/// Ein angenommener Client mit seinem Steuerstream und seinen Warteschlangen.
struct Accepted {
    client: Arc<Client>,
    send: quinn::SendStream,
    recv: quinn::RecvStream,
    outbox: mpsc::Receiver<Frame>,
    video: mpsc::Receiver<SharedFrame>,
}

/// Der Handschlag: `Open`, `Challenge`, `Hello`, `Welcome`. `None`, wenn der
/// Client abgewiesen wurde; der Grund ist dann schon unterwegs.
async fn accept(
    connection: &quinn::Connection,
    state: &Arc<ServerState>,
    host_fingerprint: &str,
    closing: &CancellationToken,
) -> Result<Option<Accepted>, ConnectionError> {
    let (mut send, mut recv) =
        tokio::time::timeout(HANDSHAKE_TIMEOUT, connection.accept_bi()).await??;
    let first = tokio::time::timeout(HANDSHAKE_TIMEOUT, read_message(&mut recv))
        .await??
        .ok_or(ConnectionError::Unexpected("Stream endete vor Open"))?;
    if let Message::TransferHello { token } = &first.message {
        // Eine Datenverbindung, kein Client: Datei uebertragen und auflegen.
        transfer::run(state, send, recv, first.request_id, token).await;
        return Ok(None);
    }
    if let Message::StreamHello { token } = &first.message {
        // Eine Medienverbindung, kein Client: Bilder und Ton eines Streams.
        serve_media(
            connection,
            state,
            send,
            recv,
            first.request_id,
            token,
            closing,
        )
        .await?;
        return Ok(None);
    }
    if let Message::VpnHello { token } = &first.message {
        // Eine Tunnelverbindung, kein Client: Pakete des privaten Netzes.
        serve_tunnel(
            connection,
            state,
            send,
            recv,
            first.request_id,
            token,
            closing,
        )
        .await?;
        return Ok(None);
    }
    let Some(nonce) = challenge(state, &mut send, &mut recv, first).await? else {
        return Ok(None);
    };
    let Some((admission, request_id)) =
        read_hello(&mut send, &mut recv, nonce, host_fingerprint).await?
    else {
        return Ok(None);
    };

    let (outbox_sender, outbox) = mpsc::channel(OUTBOX_CAPACITY);
    let (video_sender, video) = mpsc::channel(MAX_VIDEO_QUEUED);
    let link = ClientLink {
        connection: connection.clone(),
        outbox: outbox_sender,
        video: video_sender,
        closing: closing.clone(),
    };
    match state.admit(&admission, link) {
        Ok((client, welcome)) => {
            let reply = Envelope {
                request_id,
                message: welcome,
            };
            write_message(&mut send, &reply).await?;
            state.greet(&client);
            Ok(Some(Accepted {
                client,
                send,
                recv,
                outbox,
                video,
            }))
        }
        Err(reason) => {
            refuse(&mut send, &mut recv, request_id, reason).await?;
            Ok(None)
        }
    }
}

/// Prueft die Version aus `Open` und schickt die `Challenge`; liefert ihre
/// Nonce, oder `None` nach einer Ablehnung.
async fn challenge(
    state: &ServerState,
    send: &mut quinn::SendStream,
    recv: &mut quinn::RecvStream,
    open: Envelope,
) -> Result<Option<String>, ConnectionError> {
    let version = match open.message {
        Message::Open { version } => Some(version),
        _ => None,
    };
    let Some(version) = version else {
        refuse(send, recv, open.request_id, not_a_client()).await?;
        return Ok(None);
    };
    if version != Wire::VERSION {
        refuse_version(state, send, recv, open.request_id).await?;
        return Ok(None);
    }

    let nonce = new_nonce()?;
    let challenge = Message::Challenge {
        nonce: nonce.clone(),
        server_name: state.server_name(),
        version: Wire::VERSION,
        app_version: SERVER_VERSION.into(),
        needs_password: state.needs_password(),
    };
    write_message(
        send,
        &Envelope {
            request_id: open.request_id,
            message: challenge,
        },
    )
    .await?;
    Ok(Some(nonce))
}

/// Liest `Hello` und prueft die Signatur; liefert, was der Client verlangt,
/// mit der Nummer seiner Anfrage, oder `None` nach einer Ablehnung.
async fn read_hello(
    send: &mut quinn::SendStream,
    recv: &mut quinn::RecvStream,
    nonce: String,
    host_fingerprint: &str,
) -> Result<Option<(Admission, u32)>, ConnectionError> {
    let hello = tokio::time::timeout(HANDSHAKE_TIMEOUT, read_message(recv))
        .await??
        .ok_or(ConnectionError::Unexpected("Stream endete vor Hello"))?;
    let Message::Hello {
        nickname,
        public_key,
        signature,
        password_proof,
        default_channel,
        default_channel_password,
        input_muted,
        output_muted,
    } = hello.message
    else {
        return Err(ConnectionError::Unexpected("Hello erwartet"));
    };

    let payload = hello_payload(&nonce, host_fingerprint, &nickname);
    let fingerprint = match Identity::fingerprint_of(&public_key) {
        Ok(fingerprint) if Identity::verify(&public_key, &payload, &signature) => fingerprint,
        _ => {
            refuse(send, recv, hello.request_id, "Signatur ungültig.".into()).await?;
            return Ok(None);
        }
    };
    let admission = Admission {
        fingerprint,
        nickname,
        password_proof,
        default_channel,
        default_channel_password,
        input_muted,
        output_muted,
        nonce,
    };
    Ok(Some((admission, hello.request_id)))
}

/// Loest das Token ein und liest die Medienverbindung bis zu ihrem Ende.
async fn serve_media(
    connection: &quinn::Connection,
    state: &Arc<ServerState>,
    mut send: quinn::SendStream,
    mut recv: quinn::RecvStream,
    request_id: u32,
    token: &str,
    closing: &CancellationToken,
) -> Result<(), ConnectionError> {
    let Some(stream) = state.start_stream(token) else {
        return refuse(&mut send, &mut recv, request_id, TICKET_EXPIRED.into()).await;
    };
    let accepted = Envelope {
        request_id,
        message: Message::Reply {
            ok: true,
            error: None,
        },
    };
    if let Err(error) = write_message(&mut send, &accepted).await {
        state.end_stream(&stream);
        return Err(error.into());
    }
    media::run(connection, state, &stream, closing).await;
    Ok(())
}

/// Loest das Token ein und fuehrt den Tunnel bis zu seinem Ende (echo-391).
async fn serve_tunnel(
    connection: &quinn::Connection,
    state: &Arc<ServerState>,
    mut send: quinn::SendStream,
    mut recv: quinn::RecvStream,
    request_id: u32,
    token: &str,
    closing: &CancellationToken,
) -> Result<(), ConnectionError> {
    let Some(tunnel) = state.start_tunnel(token, connection.clone()) else {
        return refuse(&mut send, &mut recv, request_id, TICKET_EXPIRED.into()).await;
    };
    let accepted = Envelope {
        request_id,
        message: Message::Reply {
            ok: true,
            error: None,
        },
    };
    let written = write_message(&mut send, &accepted).await;
    if written.is_ok() {
        vpn::run(state.vpn_routes(), &tunnel, closing).await;
    }
    state.end_tunnel(&tunnel);
    Ok(written?)
}

/// Schreibt die Ablehnung und wartet, bis der Client auflegt, hoechstens
/// [`REFUSAL_GRACE`]; sonst verwirft das Schliessen, was noch unterwegs ist.
async fn refuse(
    send: &mut quinn::SendStream,
    recv: &mut quinn::RecvStream,
    request_id: u32,
    reason: String,
) -> Result<(), ConnectionError> {
    let reply = Envelope {
        request_id,
        message: Message::Reply {
            ok: false,
            error: Some(reason),
        },
    };
    write_message(send, &reply).await?;
    let _ = send.finish();
    let _ = tokio::time::timeout(REFUSAL_GRACE, async {
        let mut rest = [0u8; 64];
        while let Ok(Some(_)) = recv.read(&mut rest).await {}
    })
    .await;
    Ok(())
}

/// Der Nutzer sieht den Text unveraendert im Client.
fn not_a_client() -> String {
    format!(
        "Der Server spricht Protokoll {} (echo-server {SERVER_VERSION}). Der Client hat sich nicht als echo-Client gemeldet.",
        Wire::VERSION
    )
}

/// Lehnt eine andere Protokollversion mit einer `Challenge` ab statt mit
/// Text (echo-358): `Open`, `Challenge` und `Reply` sind eingefroren, also
/// liest jeder Client daraus Version und App-Version des Servers und kann
/// anbieten, genau diese zu installieren. Die leere Nonce nimmt der Server
/// nie an; danach legt er auf wie bei [`refuse`].
async fn refuse_version(
    state: &ServerState,
    send: &mut quinn::SendStream,
    recv: &mut quinn::RecvStream,
    request_id: u32,
) -> Result<(), ConnectionError> {
    let challenge = Envelope {
        request_id,
        message: version_challenge(state),
    };
    write_message(send, &challenge).await?;
    let _ = send.finish();
    let _ = tokio::time::timeout(REFUSAL_GRACE, async {
        let mut rest = [0u8; 64];
        while let Ok(Some(_)) = recv.read(&mut rest).await {}
    })
    .await;
    Ok(())
}

fn version_challenge(state: &ServerState) -> Message {
    Message::Challenge {
        nonce: String::new(),
        server_name: state.server_name(),
        version: Wire::VERSION,
        app_version: SERVER_VERSION.into(),
        needs_password: state.needs_password(),
    }
}

/// Laeuft, bis eine Seite aufgibt: Steuerkanal, Sendequeue, Sprache, Bilder.
async fn serve(
    connection: &quinn::Connection,
    state: &Arc<ServerState>,
    accepted: Accepted,
    closing: &CancellationToken,
) {
    let Accepted {
        client,
        send,
        recv,
        outbox,
        video,
    } = accepted;
    tokio::select! {
        () = closing.cancelled() => {}
        () = send_loop(send, outbox) => {}
        () = control_loop(recv, state, &client) => {}
        () = datagram_loop(connection, state, &client) => {}
        () = voice_stream_loop(connection, state, &client) => {}
        () = media::video_loop(connection, state, &client, video) => {}
    }
}

async fn send_loop(mut send: quinn::SendStream, mut outbox: mpsc::Receiver<Frame>) {
    while let Some(frame) = outbox.recv().await {
        if send.write_chunk(frame).await.is_err() {
            return;
        }
    }
}

async fn control_loop(mut recv: quinn::RecvStream, state: &Arc<ServerState>, client: &Client) {
    while let Ok(Some(envelope)) = read_message(&mut recv).await {
        handle(state, client, envelope);
    }
}

/// Eine Anfrage ausfuehren. Anfragen mit `request_id` bekommen immer eine
/// Antwort: ihr Ergebnis oder `Reply`.
fn handle(state: &Arc<ServerState>, client: &Client, envelope: Envelope) {
    let id = envelope.request_id;
    // Die Antwort (`BoardSnapshot`) und die Formen danach schickt der Zustand
    // selbst, in dieser Reihenfolge.
    if let Message::OpenBoard { board_id } = &envelope.message {
        if let Err(error) = state.open_board(client, board_id, id) {
            client.reply(
                id,
                Message::Reply {
                    ok: false,
                    error: Some(error),
                },
            );
        }
        return;
    }
    let result = answer(state, client, envelope.message);
    match result {
        Ok(Some(answer)) => client.reply(id, answer),
        Ok(None) if id > 0 => client.reply(
            id,
            Message::Reply {
                ok: true,
                error: None,
            },
        ),
        Err(error) if id > 0 => client.reply(
            id,
            Message::Reply {
                ok: false,
                error: Some(error),
            },
        ),
        Ok(None) | Err(_) => {}
    }
}

/// `Ok(Some)` ist eine eigene Antwort, `Ok(None)` ein schlichtes "erledigt".
type Answer = Result<Option<Message>, String>;

fn answer(state: &Arc<ServerState>, client: &Client, message: Message) -> Answer {
    match message {
        Message::Ping => Ok(Some(Message::Pong)),
        Message::RequestVpn => state.request_vpn(client).map(Some),
        Message::SendChat {
            scope,
            target,
            text,
            images,
            videos,
        } => {
            state.chat(client, scope, target, &text, &images, &videos);
            Ok(None)
        }
        Message::SyncChat { archive, after_seq } => {
            state.history(client, archive, after_seq, 0).map(Some)
        }
        Message::LoadHistory {
            archive,
            before_seq,
        } => state.history(client, archive, 0, before_seq).map(Some),
        Message::React {
            archive,
            seq,
            emoji,
            on,
        } => done(state.react(client, &archive, seq, &emoji, on)),
        timeline @ (Message::LoadPosts { .. }
        | Message::CreatePost { .. }
        | Message::CommentPost { .. }
        | Message::DeletePost { .. }
        | Message::DeleteComment { .. }
        | Message::ReactPost { .. }) => answer_timeline(state, client, timeline),
        profile @ (Message::RequestAvatarUpload { .. }
        | Message::RequestServerPictureUpload { .. }
        | Message::RemoveServerPicture
        | Message::SetProfile { .. }
        | Message::RemoveProfilePart { .. }
        | Message::LoadProfile { .. }) => profile_request(state, client, profile),
        Message::SetState {
            input_muted,
            output_muted,
            away,
            away_message,
            nickname,
        } => {
            let change = StateChange {
                input_muted,
                output_muted,
                away,
                away_message,
                nickname,
            };
            state.set_state(client, change);
            Ok(None)
        }
        Message::Poke { client_id, text } => done(state.poke(client, client_id, &text)),
        request @ (Message::ListFiles { .. }
        | Message::CreateFolder { .. }
        | Message::RenameFile { .. }
        | Message::MoveFile { .. }
        | Message::DeleteFile { .. }
        | Message::RequestUpload { .. }
        | Message::RequestDownload { .. }
        | Message::RequestChatImage { .. }
        | Message::RequestEmojiUpload { .. }
        | Message::DeleteEmoji { .. }
        | Message::RequestPostImage { .. }
        | Message::RequestVideoPoster { .. }
        | Message::RequestImageDownload { .. }) => file_request(state, client, request),
        request @ (Message::ListBoards { .. }
        | Message::CreateBoard { .. }
        | Message::RenameBoard { .. }
        | Message::DeleteBoard { .. }
        | Message::CloseBoard { .. }
        | Message::JoinBoard { .. }
        | Message::EditBoard { .. }
        | Message::BoardPointer { .. }) => board_request(state, client, request),
        request @ (Message::JoinChannel { .. }
        | Message::CreateChannel { .. }
        | Message::EditChannel { .. }
        | Message::DeleteChannel { .. }
        | Message::MoveChannel { .. }) => channel_request(state, client, request),
        request @ (Message::Kick { .. }
        | Message::Ban { .. }
        | Message::MoveClient { .. }
        | Message::SetRole { .. }
        | Message::ListApprovals
        | Message::DecideApproval { .. }) => moderation_request(state, client, request),
        request @ (Message::RequestStream { .. }
        | Message::WatchStream { .. }
        | Message::UnwatchStream { .. }
        | Message::KeyframeRequest { .. }
        | Message::CinemaState { .. }
        | Message::CinemaControl { .. }) => stream_request(state, client, request),
        _ => Err(UNKNOWN.into()),
    }
}

const UNKNOWN: &str = "Unbekannte Anfrage.";

/// Kanaele betreten, anlegen, aendern, loeschen.
fn channel_request(state: &ServerState, client: &Client, message: Message) -> Answer {
    match message {
        Message::JoinChannel {
            channel_id,
            password,
        } => done(state.join(client, channel_id, password.as_deref())),
        Message::CreateChannel {
            name,
            parent,
            permanent,
            is_deep,
            password,
            max_clients,
            topic,
        } => {
            let request = ChannelRequest {
                name,
                parent,
                permanent,
                is_deep,
                password,
                max_clients,
                topic,
            };
            done(state.create_channel(client, request))
        }
        Message::EditChannel {
            channel_id,
            name,
            topic,
            change_password,
            password,
            needed_talk_power,
            max_clients,
            is_deep,
        } => {
            let edit = ChannelEdit {
                channel_id,
                name,
                topic,
                change_password,
                password,
                needed_talk_power,
                max_clients,
                is_deep,
            };
            done(state.edit_channel(client, edit))
        }
        Message::DeleteChannel { channel_id } => done(state.delete_channel(client, channel_id)),
        Message::MoveChannel {
            channel_id,
            parent,
            after,
        } => done(state.move_channel(client, channel_id, parent, after)),
        _ => Err(UNKNOWN.into()),
    }
}

/// Werfen, bannen, verschieben, Rollen.
fn moderation_request(state: &ServerState, client: &Client, message: Message) -> Answer {
    match message {
        Message::Kick {
            client_id,
            from_server,
            reason,
        } => done(state.kick(client, client_id, from_server, &reason)),
        Message::Ban {
            client_id,
            reason,
            duration_seconds,
        } => done(state.ban(client, client_id, &reason, duration_seconds)),
        Message::MoveClient {
            client_id,
            channel_id,
        } => done(state.move_client(client, client_id, channel_id)),
        Message::SetRole { fingerprint, role } => done(state.set_role(client, &fingerprint, role)),
        Message::ListApprovals => state.list_approvals(client).map(Some),
        Message::DecideApproval { fingerprint, allow } => {
            done(state.decide_approval(client, &fingerprint, allow))
        }
        _ => Err(UNKNOWN.into()),
    }
}

/// Radio, Kino und Bildschirm (echo-16, echo-62, echo-87).
fn stream_request(state: &ServerState, client: &Client, message: Message) -> Answer {
    match message {
        Message::RequestStream { kind, title } => {
            state.begin_stream(client, kind, &title).map(Some)
        }
        Message::WatchStream { stream_id } => done(state.watch(client, stream_id)),
        Message::UnwatchStream { stream_id } => {
            state.unwatch(client, stream_id);
            Ok(None)
        }
        Message::KeyframeRequest { stream_id } => {
            state.request_keyframe(Some(client), stream_id);
            Ok(None)
        }
        Message::CinemaState { state: cinema } => done(state.update_cinema_state(client, cinema)),
        Message::CinemaControl { stream_id, command } => {
            done(state.control_cinema(client, stream_id, command))
        }
        _ => Err(UNKNOWN.into()),
    }
}

/// Tafeln (echo-183).
fn board_request(state: &ServerState, client: &Client, message: Message) -> Answer {
    match message {
        Message::ListBoards { channel } => state.list_boards(client, channel).map(Some),
        Message::CreateBoard { channel, name } => done(state.create_board(client, channel, &name)),
        Message::RenameBoard { board_id, name } => {
            done(state.rename_board(client, &board_id, &name))
        }
        Message::DeleteBoard { board_id } => done(state.delete_board(client, &board_id)),
        Message::CloseBoard { board_id } => {
            state.close_board(client, &board_id);
            Ok(None)
        }
        Message::JoinBoard { board_id, join } => done(state.join_board(client, &board_id, join)),
        // Quittiert wie alles mit Id: ein Client, der eine Ablehnung nicht
        // hoert, zeichnet weiter, was niemand sonst sieht.
        Message::EditBoard { board_id, changes } => {
            done(state.edit_board(client, &board_id, changes))
        }
        Message::BoardPointer {
            board_id,
            x,
            y,
            laser,
        } => {
            state.move_pointer(client, &board_id, x, y, laser);
            Ok(None)
        }
        _ => Err(UNKNOWN.into()),
    }
}

/// Dateibereich, Uebertragungen und Chatbilder.
fn file_request(state: &Arc<ServerState>, client: &Client, message: Message) -> Answer {
    match message {
        Message::ListFiles { folder } => state.list_files(&folder).map(Some),
        Message::CreateFolder { folder, name } => done(state.create_folder(client, &folder, &name)),
        Message::RenameFile { file_id, name } => done(state.rename_file(client, &file_id, &name)),
        Message::MoveFile { file_id, folder } => done(state.move_file(client, &file_id, &folder)),
        Message::DeleteFile { file_id } => done(state.delete_file(client, &file_id)),
        Message::RequestUpload { folder, name, size } => state
            .begin_upload(client, UploadRequest { folder, name, size })
            .map(Some),
        Message::RequestDownload {
            file_id,
            offset,
            stream,
        } => state
            .begin_download(client, &file_id, offset, stream)
            .map(Some),
        Message::RequestChatImage {
            scope,
            target,
            size,
            width,
            height,
        } => state
            .begin_chat_image(
                client,
                &ImageRequest {
                    scope,
                    target,
                    size,
                    width,
                    height,
                },
            )
            .map(Some),
        Message::RequestEmojiUpload {
            name,
            size,
            width,
            height,
        } => state
            .begin_emoji_upload(
                client,
                &EmojiRequest {
                    name,
                    size,
                    width,
                    height,
                },
            )
            .map(Some),
        Message::RequestVideoPoster {
            size,
            width,
            height,
        } => state
            .begin_video_poster(client, size, (width, height))
            .map(Some),
        Message::DeleteEmoji { name } => done(state.delete_emoji(client, &name)),
        Message::RequestPostImage {
            post,
            comment,
            size,
            width,
            height,
        } => state
            .begin_post_image(client, (post, comment), size, (width, height))
            .map(Some),
        Message::RequestImageDownload { archive, image_id } => state
            .begin_image_download(client, &archive, &image_id)
            .map(Some),
        _ => Err(UNKNOWN.into()),
    }
}

/// Die Anfragen der Timeline (echo-285).
fn answer_timeline(state: &ServerState, client: &Client, message: Message) -> Answer {
    match message {
        Message::LoadPosts { before } => state.load_posts(before).map(Some),
        Message::CreatePost {
            text,
            channel,
            videos,
        } => state.create_post(client, &text, channel, &videos).map(Some),
        Message::CommentPost { post, text, videos } => {
            state.comment_post(client, post, &text, &videos).map(Some)
        }
        Message::DeletePost { post } => done(state.delete_post(client, post)),
        Message::DeleteComment { comment } => done(state.delete_comment(client, comment)),
        Message::ReactPost {
            post,
            comment,
            emoji,
            on,
        } => done(state.react_post(client, (post, comment), &emoji, on)),
        _ => Err(UNKNOWN.into()),
    }
}

/// Profile (echo-372) und Serverbild (echo-379).
fn profile_request(state: &ServerState, client: &Client, message: Message) -> Answer {
    match message {
        Message::RequestAvatarUpload {
            size,
            width,
            height,
        } => state.begin_avatar(client, size, (width, height)).map(Some),
        Message::RequestServerPictureUpload {
            size,
            width,
            height,
        } => state
            .begin_server_picture(client, size, (width, height))
            .map(Some),
        Message::RemoveServerPicture => done(state.remove_server_picture(client)),
        Message::SetProfile { color, bio } => done(state.set_profile(client, color, &bio)),
        Message::RemoveProfilePart { fingerprint, part } => {
            done(state.remove_profile_part(client, &fingerprint, part))
        }
        Message::LoadProfile { fingerprint } => state.load_profile(&fingerprint).map(Some),
        _ => Err(UNKNOWN.into()),
    }
}

fn done(result: Result<(), String>) -> Answer {
    result.map(|()| None)
}

async fn datagram_loop(connection: &quinn::Connection, state: &ServerState, client: &Client) {
    let mut sound = SoundStreams::new();
    while let Ok(datagram) = connection.read_datagram().await {
        on_datagram(state, client, &mut sound, datagram);
    }
}

/// Sprache des Clients, oder Ton eines seiner Streams mit dessen Kennung als
/// Absender (echo-146).
fn on_datagram(state: &ServerState, client: &Client, sound: &mut SoundStreams, packet: Bytes) {
    if packet.len() > MAX_VOICE_PACKET {
        return;
    }
    match VoiceFrame::parse(&packet) {
        Ok(frame) if frame.kind == FrameKind::Music => {
            media::forward_sound_datagram(state, client, sound, frame.sender, &packet);
        }
        Ok(frame) => forward_voice(state, client, frame.kind, packet),
        Err(_) => {}
    }
}

/// Sprache als eigener Stream je Frame, wenn Datagramme nicht gehen.
async fn voice_stream_loop(
    connection: &quinn::Connection,
    state: &Arc<ServerState>,
    client: &Arc<Client>,
) {
    while let Ok(mut stream) = connection.accept_uni().await {
        let state = Arc::clone(state);
        let client = Arc::clone(client);
        tokio::spawn(async move {
            // Ein abgebrochener Frame ist ein verlorener Frame, mehr nicht.
            if let Ok(bytes) = stream.read_to_end(MAX_VOICE_PACKET).await
                && let Ok(frame) = VoiceFrame::parse(&bytes)
            {
                let kind = frame.kind;
                forward_voice(&state, &client, kind, Bytes::from(bytes));
            }
        });
    }
}

/// An alle im selben Kanal, ohne Sperre aus dem Schnappschuss; der Sender
/// bleibt aussen vor, seine eigene Stimme waere ein Echo (echo-47). Nur
/// Sprache und nur mit offenem Mikrofon; Musik kommt ueber ihre eigenen
/// Wege, nie als Sprachstream (echo-16, echo-146). `packet` ist schon
/// gelesen und hoechstens [`MAX_VOICE_PACKET`] gross; `kind` steht darin.
fn forward_voice(state: &ServerState, client: &Client, kind: FrameKind, packet: Bytes) {
    if kind != FrameKind::Voice || client.input_muted() || !client.allow_voice() {
        return;
    }

    let members = state.members();
    let Some(listeners) = members.get(&client.channel()) else {
        return;
    };
    let mut eligible = listeners
        .iter()
        .filter(|listener| receives_voice(listener, client.id()));
    let Some(first) = eligible.next() else {
        return;
    };

    let Some(stamped) = media::stamp_audio_sender(packet, client.id()) else {
        return;
    };
    first.send_voice(&stamped);
    for listener in eligible {
        listener.send_voice(&stamped);
    }
}

fn receives_voice(listener: &Client, sender_id: u16) -> bool {
    listener.id() != sender_id && !listener.output_muted()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strangers_are_told_they_are_no_echo_client() {
        assert!(not_a_client().contains("nicht als echo-Client"));
    }
}
