//! Befehle an den Server. Jeder liefert den Fehler als Wert; die
//! Befehle der Oberflaeche melden ihn zusaetzlich als `Error`-Ereignis fuer
//! den Toast.

use std::sync::atomic::Ordering;

use echo_protocol::{ChatScope, Envelope, FileEntryDto, Message, ProfilePart, Role, ShapeDto};
use tokio::sync::oneshot;

use super::{REQUEST_TIMEOUT, Session, frame};
use crate::board::BoardInfo;
use crate::events::EventKind;
use crate::timeline::Post;
use crate::{ChatArchive, Command, Failure, Profile, RequestError};

/// Ein neuer Kanal, wie `CreateChannel` ihn braucht. `max_clients` -1 ist
/// unbegrenzt; ein leeres Passwort heisst keins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelDraft {
    pub name: String,
    pub parent: u64,
    pub permanent: bool,
    pub is_deep: bool,
    pub password: Option<String>,
    pub max_clients: i32,
    pub topic: Option<String>,
}

/// Eine Aenderung an einem Kanal, wie `EditChannel` sie braucht. `password`
/// `None` laesst das Passwort unberuehrt, `Some` setzt es — leer entfernt es.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelUpdate {
    pub channel_id: u64,
    pub name: String,
    pub topic: Option<String>,
    pub password: Option<String>,
    pub needed_talk_power: i32,
    pub max_clients: i32,
    pub is_deep: bool,
}

/// Der Inhalt eines Ordners im Dateibereich (echo-20); `used` und `limit`
/// gelten fuer den ganzen Server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileListing {
    pub channel: u64,
    pub folder: String,
    pub entries: Vec<FileEntryDto>,
    pub used: u64,
    pub limit: u64,
}

impl Session {
    // --- Grundlagen -----------------------------------------------------------

    /// Eine Anfrage mit Antwort. Eine Ablehnung des Servers kommt als
    /// `Reply { ok: false }` zurueck, nicht als `Err`.
    pub(super) async fn ask(&self, message: Message) -> Result<Message, RequestError> {
        let live = self.live().ok_or(RequestError::NotConnected)?;
        let request_id = live.next_request.fetch_add(1, Ordering::Relaxed);
        let bytes = frame(&Envelope {
            request_id,
            message,
        })
        .ok_or(RequestError::TooLarge)?;
        let (sender, receiver) = oneshot::channel();
        live.pending.lock().insert(request_id, sender);
        if live.outbox.send(bytes).is_err() {
            live.pending.lock().remove(&request_id);
            return Err(RequestError::NotConnected);
        }
        let answer = tokio::time::timeout(REQUEST_TIMEOUT, receiver).await;
        live.pending.lock().remove(&request_id);
        match answer {
            Ok(Ok(message)) => Ok(message),
            Ok(Err(_)) => Err(RequestError::NotConnected),
            Err(_) => Err(RequestError::NoAnswer),
        }
    }

    /// Eine Anfrage, deren Antwort nur `Reply` ist.
    pub(super) async fn request(&self, message: Message) -> Result<(), RequestError> {
        match self.ask(message).await? {
            Message::Reply { ok: true, .. } => Ok(()),
            answer => Err(refusal(answer)),
        }
    }

    /// Wie `request`, meldet den Fehler aber auch als Toast.
    async fn run(&self, message: Message, command: Command) -> Result<(), RequestError> {
        self.request(message)
            .await
            .inspect_err(|error| self.report(command, error))
    }

    /// Meldet einen Fehler als Toast.
    fn report(&self, command: Command, error: &RequestError) {
        self.publish(EventKind::Error(Failure::Command {
            command,
            error: error.clone(),
        }));
    }

    /// Eine Nachricht ohne Antwort.
    pub(super) fn tell(&self, message: Message) {
        if let Some(live) = self.live()
            && let Some(bytes) = frame(&Envelope::event(message))
        {
            // Ohne Leitung ist die Nachricht verloren; sie war fluechtig.
            let _ = live.outbox.send(bytes);
        }
    }

    // --- Kanaele und Nutzer ---------------------------------------------------

    pub async fn join_channel(
        &self,
        channel_id: u64,
        password: Option<String>,
    ) -> Result<(), RequestError> {
        self.run(
            Message::JoinChannel {
                channel_id,
                password,
            },
            Command::JoinChannel,
        )
        .await
    }

    /// `images` sind Kennungen aus [`Session::send_image`] (echo-345): sie
    /// erscheinen alle zusammen in dieser einen Nachricht.
    pub async fn send_channel_message(
        &self,
        text: &str,
        images: &[String],
    ) -> Result<(), RequestError> {
        self.send_chat(ChatScope::Channel, 0, text, images).await
    }

    /// Die eigene Zeile kommt als `Chat` vom Server zurueck, mit ihrer Nummer.
    pub async fn send_private_message(
        &self,
        client_id: u16,
        text: &str,
        images: &[String],
    ) -> Result<(), RequestError> {
        self.send_chat(ChatScope::Private, client_id, text, images)
            .await
    }

    async fn send_chat(
        &self,
        scope: ChatScope,
        target: u16,
        text: &str,
        images: &[String],
    ) -> Result<(), RequestError> {
        let message = Message::SendChat {
            scope,
            target,
            text: text.to_owned(),
            images: images.to_vec(),
        };
        self.run(message, Command::SendMessage).await
    }

    pub async fn set_input_muted(&self, muted: bool) -> Result<(), RequestError> {
        self.run(state(Some(muted), None, None), Command::Microphone)
            .await
    }

    pub async fn set_output_muted(&self, muted: bool) -> Result<(), RequestError> {
        self.run(state(None, Some(muted), None), Command::Speaker)
            .await
    }

    pub async fn set_away(&self, away: bool, message: &str) -> Result<(), RequestError> {
        let request = Message::SetState {
            input_muted: None,
            output_muted: None,
            away: Some(away),
            away_message: Some(message.to_owned()),
            nickname: None,
        };
        self.run(request, Command::Away).await
    }

    pub async fn change_nickname(&self, name: &str) -> Result<(), RequestError> {
        self.run(state(None, None, Some(name.to_owned())), Command::Nickname)
            .await
    }

    pub async fn poke(&self, client_id: u16, text: &str) -> Result<(), RequestError> {
        self.run(
            Message::Poke {
                client_id,
                text: text.to_owned(),
            },
            Command::Poke,
        )
        .await
    }

    pub async fn kick(
        &self,
        client_id: u16,
        from_server: bool,
        reason: &str,
    ) -> Result<(), RequestError> {
        let what = if from_server {
            Command::KickFromServer
        } else {
            Command::KickFromChannel
        };
        self.run(
            Message::Kick {
                client_id,
                from_server,
                reason: reason.to_owned(),
            },
            what,
        )
        .await
    }

    /// `duration_seconds` 0 heisst: fuer immer.
    pub async fn ban(
        &self,
        client_id: u16,
        reason: &str,
        duration_seconds: u32,
    ) -> Result<(), RequestError> {
        let request = Message::Ban {
            client_id,
            reason: reason.to_owned(),
            duration_seconds,
        };
        self.run(request, Command::Ban).await
    }

    pub async fn move_client(&self, client_id: u16, channel_id: u64) -> Result<(), RequestError> {
        self.run(
            Message::MoveClient {
                client_id,
                channel_id,
            },
            Command::MoveClient,
        )
        .await
    }

    pub async fn create_channel(&self, draft: ChannelDraft) -> Result<(), RequestError> {
        let request = Message::CreateChannel {
            name: draft.name,
            parent: draft.parent,
            permanent: draft.permanent,
            is_deep: draft.is_deep,
            password: draft.password,
            max_clients: draft.max_clients,
            topic: draft.topic,
        };
        self.run(request, Command::CreateChannel).await
    }

    /// Aendert einen Kanal (echo-30).
    pub async fn edit_channel(&self, update: ChannelUpdate) -> Result<(), RequestError> {
        let request = Message::EditChannel {
            channel_id: update.channel_id,
            name: update.name,
            topic: update.topic,
            change_password: update.password.is_some(),
            password: update.password,
            needed_talk_power: update.needed_talk_power,
            max_clients: update.max_clients,
            is_deep: update.is_deep,
        };
        self.run(request, Command::EditChannel).await
    }

    /// Haengt einen Kanal unter `parent` hinter `after` (0 = an den Anfang).
    pub async fn move_channel(
        &self,
        channel_id: u64,
        parent: u64,
        after: u64,
    ) -> Result<(), RequestError> {
        let request = Message::MoveChannel {
            channel_id,
            parent,
            after,
        };
        self.run(request, Command::MoveChannel).await
    }

    pub async fn delete_channel(&self, channel_id: u64) -> Result<(), RequestError> {
        self.run(
            Message::DeleteChannel { channel_id },
            Command::DeleteChannel,
        )
        .await
    }

    pub async fn set_role(&self, fingerprint: &str, role: Role) -> Result<(), RequestError> {
        self.run(
            Message::SetRole {
                fingerprint: fingerprint.to_owned(),
                role,
            },
            Command::SetRole,
        )
        .await
    }

    // --- Dateien (echo-20) ----------------------------------------------------

    /// Wie [`Self::list_files`], die Antwort kommt als `EventKind::Files`,
    /// ein Fehler als `EventKind::Error`.
    pub async fn load_files(&self, channel: u64, folder: &str) -> Result<(), RequestError> {
        let listing = self
            .list_files(channel, folder)
            .await
            .inspect_err(|error| self.report(Command::Files, error))?;
        self.publish(EventKind::Files(listing));
        Ok(())
    }

    pub async fn list_files(
        &self,
        channel: u64,
        folder: &str,
    ) -> Result<FileListing, RequestError> {
        match self
            .ask(Message::ListFiles {
                channel,
                folder: folder.to_owned(),
            })
            .await?
        {
            Message::FileList {
                channel,
                folder,
                entries,
                used,
                limit,
            } => Ok(FileListing {
                channel,
                folder,
                entries,
                used,
                limit,
            }),
            answer => Err(refusal(answer)),
        }
    }

    /// Eine Seite der Timeline (echo-285) als `Posts`-Ereignis.
    pub async fn load_posts(&self, before: i64) -> Result<(), RequestError> {
        let answer = self.ask(Message::LoadPosts { before }).await;
        match answer {
            Ok(Message::Posts { posts, more }) => {
                let own = self.own_fingerprint();
                let posts = posts.iter().map(|p| Post::from_wire(p, own)).collect();
                self.publish(EventKind::Posts {
                    before,
                    posts,
                    more,
                });
                Ok(())
            }
            other => {
                let error = other.map_or_else(|e| e, refusal);
                self.report(Command::Timeline, &error);
                Err(error)
            }
        }
    }

    /// Legt einen Post an und nennt seine Nummer; die Bilder folgen mit
    /// `upload_post_image`.
    /// `channel` ist der Kanal als Tag (echo-295), 0 ohne.
    pub async fn create_post(&self, text: &str, channel: u64) -> Result<i64, RequestError> {
        let answer = self
            .ask(Message::CreatePost {
                text: text.to_owned(),
                channel,
            })
            .await;
        match answer {
            Ok(Message::PostCreated { id }) => Ok(id),
            other => {
                let error = other.map_or_else(|e| e, refusal);
                self.report(Command::Post, &error);
                Err(error)
            }
        }
    }

    /// Legt einen Kommentar an und nennt seine Nummer; Bilder folgen mit
    /// `upload_post_image` (echo-293).
    pub async fn comment_post(&self, post: i64, text: &str) -> Result<i64, RequestError> {
        let answer = self
            .ask(Message::CommentPost {
                post,
                text: text.to_owned(),
            })
            .await;
        match answer {
            Ok(Message::CommentCreated { id }) => Ok(id),
            other => {
                let error = other.map_or_else(|e| e, refusal);
                self.report(Command::Comment, &error);
                Err(error)
            }
        }
    }

    pub async fn delete_post(&self, post: i64) -> Result<(), RequestError> {
        self.run(Message::DeletePost { post }, Command::DeletePost)
            .await
    }

    pub async fn delete_comment(&self, comment: i64) -> Result<(), RequestError> {
        self.run(Message::DeleteComment { comment }, Command::DeleteComment)
            .await
    }

    /// Reaktion auf einen Post (`comment` 0) oder Kommentar.
    pub async fn react_post(
        &self,
        post: i64,
        comment: i64,
        emoji: &str,
        on: bool,
    ) -> Result<(), RequestError> {
        let request = Message::ReactPost {
            post,
            comment,
            emoji: emoji.to_owned(),
            on,
        };
        self.run(request, Command::React).await
    }

    /// Loescht ein eigenes Emoji (echo-284).
    pub async fn delete_emoji(&self, name: &str) -> Result<(), RequestError> {
        let request = Message::DeleteEmoji {
            name: name.to_owned(),
        };
        self.run(request, Command::DeleteEmoji).await
    }

    /// Das Profil eines Mitglieds (echo-372) als `Profile`-Ereignis. Ein
    /// Fehlschlag ist keiner Meldung wert: die Karte zeigt dann nur, was
    /// der Client schon weiss.
    pub async fn load_profile(&self, fingerprint: String) {
        let request = Message::LoadProfile {
            fingerprint: fingerprint.clone(),
        };
        let profile = match self.ask(request).await {
            Ok(Message::Profile { profile }) => Some(Box::new(Profile::from_wire(profile))),
            _ => None,
        };
        self.publish(EventKind::Profile {
            fingerprint,
            profile,
        });
    }

    /// Entfernt Bild oder Text aus dem Profil eines anderen.
    pub async fn clear_profile(
        &self,
        fingerprint: &str,
        part: ProfilePart,
    ) -> Result<(), RequestError> {
        let request = Message::RemoveProfilePart {
            fingerprint: fingerprint.to_owned(),
            part,
        };
        self.run(request, Command::ClearProfile).await
    }

    /// Laedt die Freigabeliste fuer Moderatoren (echo-39) als `Approvals`-Ereignis.
    pub async fn load_approvals(&self) -> Result<(), RequestError> {
        let entries = self
            .list_approvals()
            .await
            .inspect_err(|error| self.report(Command::Approvals, error))?;
        self.publish(EventKind::Approvals(entries));
        Ok(())
    }

    pub async fn list_approvals(&self) -> Result<Vec<echo_protocol::ApprovalDto>, RequestError> {
        match self.ask(Message::ListApprovals).await? {
            Message::ApprovalList { entries } => Ok(entries),
            answer => Err(refusal(answer)),
        }
    }

    /// Schaltet einen anklopfenden Schluessel frei oder weist ihn ab (echo-39).
    pub async fn decide_approval(
        &self,
        fingerprint: &str,
        allow: bool,
    ) -> Result<(), RequestError> {
        let request = Message::DecideApproval {
            fingerprint: fingerprint.to_owned(),
            allow,
        };
        self.run(request, Command::DecideApproval).await
    }

    /// Reaktion setzen oder zuruecknehmen (echo-283); der neue Stand kommt
    /// als `Reactions`-Ereignis.
    pub async fn react(
        &self,
        archive: &ChatArchive,
        seq: i64,
        emoji: &str,
        on: bool,
    ) -> Result<(), RequestError> {
        let archive = archive.to_wire().ok_or(RequestError::NotReactable)?;
        let request = Message::React {
            archive,
            seq,
            emoji: emoji.to_owned(),
            on,
        };
        self.run(request, Command::React).await
    }

    pub async fn create_folder(
        &self,
        channel: u64,
        folder: &str,
        name: &str,
    ) -> Result<(), RequestError> {
        let request = Message::CreateFolder {
            channel,
            folder: folder.to_owned(),
            name: name.to_owned(),
        };
        self.run(request, Command::CreateFolder).await
    }

    pub async fn rename_file(&self, file_id: &str, name: &str) -> Result<(), RequestError> {
        let request = Message::RenameFile {
            file_id: file_id.to_owned(),
            name: name.to_owned(),
        };
        self.run(request, Command::Rename).await
    }

    pub async fn delete_file(&self, file_id: &str) -> Result<(), RequestError> {
        self.run(
            Message::DeleteFile {
                file_id: file_id.to_owned(),
            },
            Command::Delete,
        )
        .await
    }

    pub async fn move_file(
        &self,
        file_id: &str,
        channel: u64,
        folder: &str,
    ) -> Result<(), RequestError> {
        let request = Message::MoveFile {
            file_id: file_id.to_owned(),
            channel,
            folder: folder.to_owned(),
        };
        self.run(request, Command::Move).await
    }

    // --- Tafeln (echo-183) ----------------------------------------------------

    pub async fn list_boards(&self, channel: u64) -> Result<Vec<BoardInfo>, RequestError> {
        match self.ask(Message::ListBoards { channel }).await? {
            Message::BoardList { boards, .. } => {
                Ok(boards.into_iter().map(BoardInfo::from).collect())
            }
            answer => Err(refusal(answer)),
        }
    }

    pub async fn create_board(&self, channel: u64, name: &str) -> Result<(), RequestError> {
        self.run(
            Message::CreateBoard {
                channel,
                name: name.to_owned(),
            },
            Command::CreateBoard,
        )
        .await
    }

    pub async fn rename_board(&self, board_id: &str, name: &str) -> Result<(), RequestError> {
        let request = Message::RenameBoard {
            board_id: board_id.to_owned(),
            name: name.to_owned(),
        };
        self.run(request, Command::RenameBoard).await
    }

    pub async fn delete_board(&self, board_id: &str) -> Result<(), RequestError> {
        self.run(
            Message::DeleteBoard {
                board_id: board_id.to_owned(),
            },
            Command::DeleteBoard,
        )
        .await
    }

    /// Oeffnet eine Tafel zum Ansehen; der Stand kommt als `BoardOpened` und
    /// danach als `BoardEdited`.
    pub async fn open_board(&self, board_id: &str) -> Result<(), RequestError> {
        match self
            .ask(Message::OpenBoard {
                board_id: board_id.to_owned(),
            })
            .await?
        {
            Message::BoardSnapshot { .. } => Ok(()),
            answer => Err(refusal(answer)),
        }
    }

    pub fn close_board(&self, board_id: &str) {
        self.tell(Message::CloseBoard {
            board_id: board_id.to_owned(),
        });
    }

    pub async fn join_board(&self, board_id: &str, join: bool) -> Result<(), RequestError> {
        let what = if join {
            Command::JoinBoard
        } else {
            Command::WatchBoard
        };
        self.run(
            Message::JoinBoard {
                board_id: board_id.to_owned(),
                join,
            },
            what,
        )
        .await
    }

    /// Eigene Aenderungen; das Echo kommt als `BoardEdited` mit `own`. Lehnt
    /// der Server ab, gilt keine davon.
    pub async fn edit_board(
        &self,
        board_id: &str,
        changes: Vec<ShapeDto>,
    ) -> Result<(), RequestError> {
        self.request(Message::EditBoard {
            board_id: board_id.to_owned(),
            changes,
        })
        .await
    }

    pub fn board_pointer(&self, board_id: &str, x: f32, y: f32, laser: bool) {
        self.tell(Message::BoardPointer {
            board_id: board_id.to_owned(),
            x,
            y,
            laser,
        });
    }
}

fn state(
    input_muted: Option<bool>,
    output_muted: Option<bool>,
    nickname: Option<String>,
) -> Message {
    Message::SetState {
        input_muted,
        output_muted,
        away: None,
        away_message: None,
        nickname,
    }
}

/// Der Grund einer Ablehnung, oder dass die Antwort nicht passt.
pub(super) fn refusal(answer: Message) -> RequestError {
    match answer {
        Message::Reply { ok: false, error } => RequestError::Refused(error),
        _ => RequestError::Unexpected,
    }
}
