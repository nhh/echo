//! Die Verbindung der Oberflaeche zum Server: was sie liest (Zustand,
//! Schnappschuss, Ereignisse) und was sie will ([`Action`]). Die App kennt
//! nur [`Link`]; im Fenster steht dahinter die echte Session auf tokio
//! ([`LiveLink`]), in `--shot` der erfundene Server (`demo`), in Tests eine
//! Aufzeichnung. So blockiert der Frame nie auf dem Netz: Aktionen laufen
//! als Task, ihr Ergebnis kommt als Ereignis zurueck.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use echo_core::{
    ChannelDraft, ChatArchive, ChatLine, ConnectOptions, ConnectionState, EventKind,
    ServerSnapshot, Session,
};
use echo_protocol::{ChatScope, Role};

use crate::chat_images::{check_image, refusal_line};

/// Wohin eine Chatnachricht geht.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatTarget {
    Server,
    Channel,
    /// Ein Nutzer, solange er online ist.
    Client(u16),
}

/// Was die Oberflaeche vom Server will. Ergebnisse und Fehler kommen als
/// Ereignis zurueck (`EventKind::Error` mit dem Grund).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Connect(ConnectOptions),
    Disconnect,
    JoinChannel {
        channel: u64,
        password: Option<String>,
    },
    SendChat {
        target: ChatTarget,
        text: String,
    },
    /// Ein Bild in den Chat; geprueft wird es im Hintergrund.
    SendImage {
        target: ChatTarget,
        path: PathBuf,
    },
    /// Die Seite vor `before`; kommt als `OlderHistory` zurueck.
    LoadOlder {
        archive: ChatArchive,
        before: i64,
    },
    SetInputMuted(bool),
    SetOutputMuted(bool),
    SetAway {
        away: bool,
        message: String,
    },
    /// Legt einen Kanal an.
    CreateChannel(ChannelDraft),
    /// Aendert Name, Thema und Passwort; `password` `None` laesst es,
    /// `Some("")` entfernt es (echo-30).
    EditChannel {
        channel: u64,
        name: String,
        topic: Option<String>,
        password: Option<String>,
        needed_talk_power: i32,
        max_clients: i32,
    },
    DeleteChannel {
        channel: u64,
    },
    /// Unter `parent` hinter `after` (0 = an den Anfang).
    MoveChannel {
        channel: u64,
        parent: u64,
        after: u64,
    },
    Poke {
        client: u16,
        text: String,
    },
    Kick {
        client: u16,
        from_server: bool,
        reason: String,
    },
    /// `duration_seconds` 0 heisst fuer immer.
    Ban {
        client: u16,
        reason: String,
        duration_seconds: u32,
    },
    MoveClient {
        client: u16,
        channel: u64,
    },
    SetRole {
        fingerprint: String,
        role: Role,
    },
    /// Holt die Liste der Anklopfenden; sie kommt als `EventKind::Approvals`.
    LoadApprovals,
    DecideApproval {
        fingerprint: String,
        allow: bool,
    },
    /// Nimmt nach `HostKeyChanged` den gezeigten Schluessel an und
    /// verbindet neu (echo-2).
    TrustHostKey {
        host: String,
        offered: String,
        options: ConnectOptions,
    },
}

/// Was die App vom Server liest und wohin sie ihre Absichten schickt.
pub trait Link {
    fn state(&self) -> ConnectionState;
    fn snapshot(&self) -> Arc<ServerSnapshot>;
    fn round_trip(&self) -> Option<Duration>;
    /// Das naechste Ereignis; die App leert die Queue je Frame.
    fn next_event(&mut self) -> Option<EventKind>;
    /// Der Verlauf, wie er beim Verbinden schon da ist.
    fn history(&self) -> Vec<ChatLine>;
    fn perform(&mut self, action: Action);
}

/// Die echte Session; Aktionen laufen auf der tokio-Laufzeit des Clients.
#[derive(Debug)]
pub struct LiveLink {
    session: Session,
    runtime: tokio::runtime::Handle,
    /// Fehler, die nicht aus der Session kommen (die Datei `known_hosts`).
    local: VecDeque<EventKind>,
    /// Fehler aus Hintergrund-Tasks des Clients (Bilder pruefen).
    failures: mpsc::Sender<EventKind>,
    failed: mpsc::Receiver<EventKind>,
}

impl LiveLink {
    #[must_use]
    pub fn new(session: Session, runtime: tokio::runtime::Handle) -> Self {
        let (failures, failed) = mpsc::channel();
        Self {
            session,
            runtime,
            local: VecDeque::new(),
            failures,
            failed,
        }
    }

    /// Prueft das Bild abseits der UI und schickt es dann.
    fn send_image(&self, target: ChatTarget, path: PathBuf) {
        let session = self.session.clone();
        let failures = self.failures.clone();
        self.runtime.spawn(async move {
            let checked = {
                let path = path.clone();
                tokio::task::spawn_blocking(move || check_image(&path)).await
            };
            let size = match checked {
                Ok(Ok(size)) => size,
                Ok(Err(refusal)) => {
                    let _ = failures.send(EventKind::Error(refusal_line(&path, &refusal)));
                    return;
                }
                Err(_) => return,
            };
            let (scope, to) = match target {
                ChatTarget::Server => (ChatScope::Server, 0),
                ChatTarget::Channel => (ChatScope::Channel, 0),
                ChatTarget::Client(id) => (ChatScope::Private, id),
            };
            let progress = echo_core::TransferProgress::new();
            if let Err(e) = session.send_image(scope, to, &path, size, &progress).await {
                let _ = failures.send(EventKind::Error(format!(
                    "„{}“: {e}",
                    path.file_name().unwrap_or_default().to_string_lossy()
                )));
            }
        });
    }

    /// Faehrt eine Anfrage im Hintergrund. Ihr Fehler steht schon als
    /// `EventKind::Error` in der Queue der Session; das `Result` hier ist
    /// nur fuer Aufrufer, die warten.
    fn spawn<F>(&self, task: impl FnOnce(Session) -> F)
    where
        F: Future<Output = Result<(), String>> + Send + 'static,
    {
        let future = task(self.session.clone());
        self.runtime.spawn(async move {
            let _ = future.await;
        });
    }
}

impl Link for LiveLink {
    fn state(&self) -> ConnectionState {
        self.session.state()
    }

    fn snapshot(&self) -> Arc<ServerSnapshot> {
        self.session.snapshot()
    }

    fn round_trip(&self) -> Option<Duration> {
        self.session.round_trip()
    }

    fn next_event(&mut self) -> Option<EventKind> {
        self.local
            .pop_front()
            .or_else(|| self.failed.try_recv().ok())
            .or_else(|| self.session.next_event().map(|e| e.kind))
    }

    fn history(&self) -> Vec<ChatLine> {
        self.session.history()
    }

    fn perform(&mut self, action: Action) {
        match action {
            Action::Connect(options) => self.spawn(|s| async move { s.connect(options).await }),
            Action::Disconnect => self.spawn(|s| async move {
                s.disconnect().await;
                Ok(())
            }),
            Action::JoinChannel { channel, password } => {
                self.spawn(|s| async move { s.join_channel(channel, password).await });
            }
            Action::SendChat { target, text } => self.spawn(|s| async move {
                match target {
                    ChatTarget::Server => s.send_server_message(&text).await,
                    ChatTarget::Channel => s.send_channel_message(&text).await,
                    ChatTarget::Client(id) => s.send_private_message(id, &text).await,
                }
            }),
            Action::SendImage { target, path } => self.send_image(target, path),
            Action::LoadOlder { archive, before } => {
                let session = self.session.clone();
                self.runtime
                    .spawn(async move { session.load_older(archive, before).await });
            }
            Action::SetInputMuted(muted) => {
                self.spawn(|s| async move { s.set_input_muted(muted).await });
            }
            Action::SetOutputMuted(muted) => {
                self.spawn(|s| async move { s.set_output_muted(muted).await });
            }
            Action::SetAway { away, message } => {
                self.spawn(|s| async move { s.set_away(away, &message).await });
            }
            Action::CreateChannel(draft) => {
                self.spawn(|s| async move { s.create_channel(draft).await });
            }
            Action::EditChannel {
                channel,
                name,
                topic,
                password,
                needed_talk_power,
                max_clients,
            } => self.spawn(|s| async move {
                s.edit_channel(
                    channel,
                    &name,
                    topic,
                    password,
                    needed_talk_power,
                    max_clients,
                )
                .await
            }),
            Action::MoveChannel {
                channel,
                parent,
                after,
            } => self.spawn(|s| async move { s.move_channel(channel, parent, after).await }),
            Action::DeleteChannel { channel } => {
                self.spawn(|s| async move { s.delete_channel(channel).await });
            }
            Action::Poke { client, text } => {
                self.spawn(|s| async move { s.poke(client, &text).await });
            }
            Action::Kick {
                client,
                from_server,
                reason,
            } => self.spawn(|s| async move { s.kick(client, from_server, &reason).await }),
            Action::Ban {
                client,
                reason,
                duration_seconds,
            } => self.spawn(|s| async move { s.ban(client, &reason, duration_seconds).await }),
            Action::MoveClient { client, channel } => {
                self.spawn(|s| async move { s.move_client(client, channel).await });
            }
            Action::SetRole { fingerprint, role } => {
                self.spawn(|s| async move { s.set_role(&fingerprint, role).await });
            }
            Action::LoadApprovals => self.spawn(|s| async move { s.load_approvals().await }),
            Action::DecideApproval { fingerprint, allow } => {
                self.spawn(|s| async move { s.decide_approval(&fingerprint, allow).await });
            }
            // Der Schluessel geht vor dem Verbinden in die eigene Datei; das
            // ist ein kurzer Schreibzugriff auf der Platte, kein Netz.
            Action::TrustHostKey {
                host,
                offered,
                options,
            } => match self.session.trust_host_key(&host, &offered) {
                Ok(()) => self.spawn(|s| async move { s.connect(options).await }),
                Err(e) => self
                    .local
                    .push_back(EventKind::Error(format!("Serverschlüssel merken: {e}"))),
            },
        }
    }
}
