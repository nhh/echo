//! Der Zustand eines Servers: er fuehrt Kanalbaum und Clientliste zusammen,
//! prueft Rechte und verschickt die Ereignisse. Alles hinter einer Sperre,
//! jede oeffentliche Methode ist eine atomare Aenderung; die Verbindungen
//! puffern ihre Sendungen, hier blockiert nichts.
//!
//! Sprachpakete, Bilder und Ton der Streams gehen nicht durch diese Sperre:
//! [`ServerState::members`] liest den unveraenderlichen Schnappschuss der
//! Clientliste.

mod boards;
mod files;
mod profiles;
mod streams;
mod timeline;
mod videos;
mod vpn;

pub(crate) use files::{EmojiRequest, ImageRequest, UploadRequest};

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use arc_swap::{ArcSwap, Guard};
use echo_protocol::{
    ApprovalState, ArchiveRef, ChatImageDto, ChatMessageDto, ChatScope, DmSummary, EmojiDto,
    Envelope, LeaveReason, Message, PasswordProof, ReactionDto, ReactorDto, Rights, Role,
    VideoRefDto, Wire, encode,
};
use echo_storage::{
    ArchivedMessage, ArchivedReaction, ArchivedVideo, ChannelArchive, StorageError,
};
use parking_lot::Mutex;

use crate::archives::ArchiveSet;
use crate::boards::BoardRegistry;
use crate::channel_files;
use crate::channels::{Channel, ChannelRegistry, NewChannel, UNLIMITED};
use crate::client::{Client, ClientLink, Frame, NewClient};
use crate::clients::{ClientRegistry, Members};
use crate::files::FileStore;
use crate::held_images::HeldImages;
use crate::stores::{ApprovalEntry, BanEntry, Member, ServerDatabase, ServerSettings};
use crate::streams::StreamRegistry;
use crate::ticks;
use crate::transfers::TransferRegistry;
use crate::vpn::{TunnelRegistry, VpnRoutes};

const MAX_CHAT_LENGTH: usize = 4000;
/// Laenger ist kein Emoji, auch kein zusammengesetztes oder `:name:`.
const MAX_EMOJI_LENGTH: usize = 64;

/// So viele Nachrichten hat eine Seite des Verlaufs (echo-182).
const HISTORY_PAGE: u32 = 200;

/// Was ein Client beim Verbinden verlangt, schon mit gepruefter Signatur.
#[derive(Debug, Clone)]
pub(crate) struct Admission {
    pub(crate) fingerprint: String,
    pub(crate) nickname: String,
    pub(crate) password_proof: Option<String>,
    pub(crate) default_channel: u64,
    pub(crate) default_channel_password: Option<String>,
    pub(crate) input_muted: bool,
    pub(crate) output_muted: bool,
    /// Die Nonce der Challenge; sie bindet den Passwortbeweis an diese Verbindung.
    pub(crate) nonce: String,
}

/// Was ein Client an seinem Zustand aendert; `None` laesst ein Feld, wie es ist.
#[derive(Debug, Clone, Default)]
pub(crate) struct StateChange {
    pub(crate) input_muted: Option<bool>,
    pub(crate) output_muted: Option<bool>,
    pub(crate) away: Option<bool>,
    pub(crate) away_message: Option<String>,
    pub(crate) nickname: Option<String>,
}

/// Ein neuer Kanal aus `CreateChannel`.
#[derive(Debug, Clone)]
pub(crate) struct ChannelRequest {
    pub(crate) name: String,
    pub(crate) parent: u64,
    pub(crate) permanent: bool,
    pub(crate) is_deep: bool,
    pub(crate) password: Option<String>,
    pub(crate) max_clients: i32,
    pub(crate) topic: Option<String>,
}

/// Eine Aenderung aus `EditChannel`.
#[derive(Debug, Clone)]
pub(crate) struct ChannelEdit {
    pub(crate) channel_id: u64,
    pub(crate) name: String,
    pub(crate) topic: Option<String>,
    pub(crate) change_password: bool,
    pub(crate) password: Option<String>,
    pub(crate) needed_talk_power: i32,
    pub(crate) max_clients: i32,
    pub(crate) is_deep: bool,
}

/// Ein Grund fuer den Nutzer, warum etwas nicht ging.
pub(crate) type Refusal = String;

type Log = Box<dyn Fn(&str) + Send + Sync>;

struct Inner {
    settings: ServerSettings,
    db: ServerDatabase,
    archives: Arc<ArchiveSet>,
    channels: ChannelRegistry,
    clients: ClientRegistry,
    files: FileStore,
    transfers: TransferRegistry,
    boards: BoardRegistry,
    streams: StreamRegistry,
    tunnels: TunnelRegistry,
    /// Hochgeladene Chatbilder vor ihrer Nachricht (echo-345).
    held_images: HeldImages,
    /// Wer zuletzt wann sein Profilbild gewechselt hat (echo-372); unter
    /// dem leeren Schluessel das Serverbild (echo-379).
    portrait_changes: HashMap<String, Instant>,
}

pub(crate) struct ServerState {
    inner: Mutex<Inner>,
    members: Arc<ArcSwap<Members>>,
    vpn_routes: Arc<VpnRoutes>,
    log: Log,
}

impl std::fmt::Debug for ServerState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerState").finish_non_exhaustive()
    }
}

impl ServerState {
    pub(crate) fn new(
        settings: ServerSettings,
        mut db: ServerDatabase,
        archives: Arc<ArchiveSet>,
        incoming: PathBuf,
        log: Log,
    ) -> Result<Self, StorageError> {
        let (channels, changed) = ChannelRegistry::load(db.channels()?);
        if changed {
            db.save_channels(&channels.stored())?;
        }
        let permanent: HashSet<u64> = channels
            .all()
            .filter(|c| c.permanent)
            .map(|c| c.id)
            .collect();
        archives.retire_orphans(&permanent);
        let mut boards = BoardRegistry::default();
        for channel in channels.all() {
            for board in archives.channel(channel.id)?.boards()? {
                boards.add(&board.id, channel.id);
            }
        }
        if db.lacks_profiles() {
            let first_seen = first_seen(&archives, channels.all().map(|c| c.id))?;
            db.fill_profiles(&first_seen)?;
        }
        channel_files::adopt(&archives, channels.all().map(|c| c.id))?;
        let files = FileStore::load(Arc::clone(&archives), incoming)?;

        let members = Arc::new(ArcSwap::from_pointee(Members::new()));
        let vpn_routes = Arc::new(VpnRoutes::new(settings.vpn_subnet));
        Ok(Self {
            inner: Mutex::new(Inner {
                settings,
                db,
                archives,
                channels,
                clients: ClientRegistry::new(Arc::clone(&members)),
                files,
                transfers: TransferRegistry::default(),
                boards,
                streams: StreamRegistry::default(),
                tunnels: TunnelRegistry::new(Arc::clone(&vpn_routes)),
                held_images: HeldImages::default(),
                portrait_changes: HashMap::new(),
            }),
            members,
            vpn_routes,
            log,
        })
    }

    /// Wer in welchem Kanal ist — ohne Sperre, fuer die Sprachverteilung.
    #[must_use]
    pub(crate) fn members(&self) -> Guard<Arc<Members>> {
        self.members.load()
    }

    #[must_use]
    pub(crate) fn server_name(&self) -> String {
        self.inner.lock().settings.name.clone()
    }

    /// Steht schon in der Challenge, damit der Client nach dem Passwort
    /// fragen kann, statt blind abgewiesen zu werden.
    #[must_use]
    pub(crate) fn needs_password(&self) -> bool {
        self.inner
            .lock()
            .settings
            .password
            .as_ref()
            .is_some_and(|p| !p.is_empty())
    }

    #[must_use]
    pub(crate) fn client_count(&self) -> usize {
        self.inner.lock().clients.count()
    }

    pub(crate) fn log(&self, line: &str) {
        (self.log)(line);
    }

    // --- Verbinden und Trennen ------------------------------------------------

    /// Prueft Bann, Passwort und Platz, vergibt ID, Name und Rolle
    /// und setzt den Client in seinen Startkanal. Liefert den Client und sein
    /// `Welcome`.
    pub(crate) fn admit(
        &self,
        admission: &Admission,
        link: ClientLink,
    ) -> Result<(Arc<Client>, Message), Refusal> {
        let mut inner = self.inner.lock();
        if let Some(ban) = inner.db.active_ban(&admission.fingerprint) {
            return Err(format!(
                "Gebannt bis {}: {}",
                ticks::display(ban.until),
                ban.reason
            ));
        }

        if let Some(password) = inner.settings.password.as_deref().filter(|p| !p.is_empty()) {
            let expected = PasswordProof::compute(&admission.nonce, password);
            if !PasswordProof::matches(admission.password_proof.as_deref(), &expected) {
                return Err("Falsches Serverpasswort.".into());
            }
        }

        if inner.clients.count() >= inner.settings.max_clients as usize {
            return Err("Der Server ist voll.".into());
        }

        self.check_approval(&mut inner, admission)?;

        let role = resolve_role(&inner, &admission.fingerprint);
        let channel = choose_start_channel(&inner, admission);
        let id = inner.clients.next_id().ok_or("Der Server ist voll.")?;
        let name = inner.clients.unique_name(&admission.nickname, None);
        let vpn_address = self.vpn_address(&mut inner, &admission.fingerprint);
        let client = Arc::new(Client::new(
            NewClient {
                id,
                fingerprint: admission.fingerprint.clone(),
                name: name.clone(),
                role,
                channel,
                input_muted: admission.input_muted,
                output_muted: admission.output_muted,
                vpn_address,
            },
            link,
        ));
        inner.clients.add(Arc::clone(&client));
        self.save_member(&mut inner, &client);
        let joined = inner
            .db
            .note_joined(&admission.fingerprint, ticks::unix_millis_now());
        if let Err(error) = joined {
            self.log(&format!("Profil nicht gespeichert: {error}"));
        }

        broadcast(
            &inner,
            &Message::ClientJoined {
                client: client.to_dto(),
            },
            Some(id),
        );
        let channel_name = inner
            .channels
            .get(channel)
            .map_or_default(|c| c.name.clone());
        inner.db.log_event(
            "join",
            &format!("{name} ({}) -> {channel_name}", admission.fingerprint),
        );

        let welcome = Message::Welcome {
            client_id: id,
            server_name: inner.settings.name.clone(),
            welcome_message: inner.settings.welcome_message.clone(),
            role,
            channels: inner
                .channels
                .sorted()
                .into_iter()
                .map(crate::channels::Channel::to_dto)
                .collect(),
            clients: inner.clients.all().iter().map(|c| c.to_dto()).collect(),
            streams: inner.streams.active().iter().map(|s| s.to_dto()).collect(),
        };
        Ok((client, welcome))
    }

    /// Prueft bei aktiviertem `require_approval`, ob ein unbekannter Schluessel
    /// bereits freigeschaltet wurde; ansonsten klopft er an (echo-39).
    fn check_approval(&self, inner: &mut Inner, admission: &Admission) -> Result<(), Refusal> {
        if !inner.settings.require_approval
            || !inner.db.has_owner()
            || inner.db.member(&admission.fingerprint).is_some()
        {
            return Ok(());
        }
        match inner.db.approval(&admission.fingerprint).map(|a| a.state) {
            Some(ApprovalState::Allowed) => Ok(()),
            Some(ApprovalState::Denied) => {
                Err("Dein Zugang zu diesem Server wurde abgelehnt.".into())
            }
            existing => {
                let requested = inner
                    .db
                    .approval(&admission.fingerprint)
                    .map_or_else(ticks::now, |a| a.requested);
                let entry = ApprovalEntry {
                    fingerprint: admission.fingerprint.clone(),
                    name: admission.nickname.clone(),
                    state: ApprovalState::Pending,
                    requested,
                    decided: 0,
                    decided_by: String::new(),
                };
                if let Err(e) = inner.db.save_approval(entry) {
                    self.log(&format!("Freigabe nicht gespeichert: {e}"));
                }
                if existing.is_none() {
                    inner.db.log_event(
                        "approval",
                        &format!(
                            "{} ({}) klopft an",
                            admission.nickname, admission.fingerprint
                        ),
                    );
                }
                notify_approvals(inner);
                Err(
                    "Wartet auf Freigabe durch einen Moderator. Versuche es gleich noch einmal."
                        .into(),
                )
            }
        }
    }

    /// Nach dem `Welcome`: die eigenen Emojis und
    /// welche privaten Gespraeche es gibt, damit der Client nachholen kann.
    pub(crate) fn greet(&self, client: &Client) {
        let inner = self.inner.lock();
        client.send(emojis_message(&inner));
        profiles::send_avatars(&inner, client);
        client.send(profiles::server_picture(&inner));

        let conversations = inner
            .archives
            .peers_of(client.fingerprint())
            .into_iter()
            .map(|peer| {
                let last_seq = inner
                    .archives
                    .dm(client.fingerprint(), &peer, false)
                    .ok()
                    .flatten()
                    .and_then(|dm| dm.last_seq().ok())
                    .unwrap_or(0);
                DmSummary {
                    peer_name: inner
                        .db
                        .member(&peer)
                        .map_or_else(|| "Unbekannt".into(), |m| m.last_name.clone()),
                    peer,
                    last_seq,
                }
            })
            .collect();
        client.send(Message::DmConversations { conversations });
        streams::send_channel_cinema_states(&inner, client);
        if Rights::may_manage_approvals(client.role()) {
            let pending = inner.db.pending_approvals();
            if pending > 0 {
                client.send(Message::ApprovalsChanged { pending });
            }
        }
    }

    /// Alle anklopfenden und entschiedenen Schluessel (echo-39); nur Moderation.
    pub(crate) fn list_approvals(&self, by: &Client) -> Result<Message, Refusal> {
        let inner = self.inner.lock();
        if !Rights::may_manage_approvals(by.role()) {
            return Err("Keine Berechtigung.".into());
        }
        let entries = inner
            .db
            .all_approvals()
            .into_iter()
            .map(ApprovalEntry::to_dto)
            .collect();
        Ok(Message::ApprovalList { entries })
    }

    /// Schaltet einen anklopfenden Schluessel frei oder weist ihn ab (echo-39).
    pub(crate) fn decide_approval(
        &self,
        by: &Client,
        fingerprint: &str,
        allow: bool,
    ) -> Result<(), Refusal> {
        let mut inner = self.inner.lock();
        if !Rights::may_manage_approvals(by.role()) {
            return Err("Keine Berechtigung.".into());
        }
        let existing = inner
            .db
            .approval(fingerprint)
            .cloned()
            .ok_or("Dieser Schlüssel steht nicht in der Freigabeliste.")?;
        let state = if allow {
            ApprovalState::Allowed
        } else {
            ApprovalState::Denied
        };
        let updated = ApprovalEntry {
            state,
            decided: ticks::now(),
            decided_by: by.fingerprint().to_owned(),
            ..existing
        };
        inner
            .db
            .save_approval(updated.clone())
            .map_err(|e| e.to_string())?;
        inner.db.log_event(
            "approval",
            &format!(
                "{} {} {} ({})",
                by.name(),
                if allow { "schaltet frei:" } else { "lehnt ab:" },
                updated.name,
                updated.fingerprint
            ),
        );
        notify_approvals(&inner);
        Ok(())
    }

    pub(crate) fn remove(&self, client: &Client, reason: LeaveReason, detail: Option<String>) {
        let mut inner = self.inner.lock();
        if !inner.clients.remove(client.id()) {
            return;
        }
        // "Zuletzt online" ist, wann jemand ging, nicht wann er kam.
        self.save_member(&mut inner, client);
        // Erst die Streams des Gehenden, dann er selbst.
        streams::end_streams_of(&mut inner, client.id());
        streams::stop_watching(&inner, client.id());
        inner.tunnels.close(client.id());
        inner.held_images.forget(client.id());
        boards::leave_boards(&mut inner, client.id(), None);
        broadcast(
            &inner,
            &Message::ClientLeft {
                client_id: client.id(),
                reason,
                detail: detail.clone(),
            },
            None,
        );
        inner.db.log_event(
            "leave",
            &format!(
                "{}: {reason:?} {}",
                client.name(),
                detail.unwrap_or_default()
            ),
        );
        cleanup_temporary(&mut inner, client.channel());
    }

    // --- Kanaele --------------------------------------------------------------

    pub(crate) fn join(
        &self,
        client: &Client,
        channel_id: u64,
        password: Option<&str>,
    ) -> Result<(), Refusal> {
        let mut inner = self.inner.lock();
        join_locked(&mut inner, client, channel_id, password, 0)
    }

    pub(crate) fn create_channel(
        &self,
        by: &Client,
        request: ChannelRequest,
    ) -> Result<(), Refusal> {
        let mut inner = self.inner.lock();
        if !Rights::may_create_channel(by.role(), request.permanent) {
            return Err(if request.permanent {
                "Dauerhafte Kanäle darf nur ein Admin anlegen.".into()
            } else {
                "Gäste dürfen keine Kanäle anlegen.".into()
            });
        }
        if request.parent != 0 && !inner.channels.exists(request.parent) {
            return Err("Elternkanal existiert nicht.".into());
        }
        if request.permanent && !permanent_parent(&inner, request.parent) {
            return Err(TEMPORARY_PARENT.into());
        }
        if request.is_deep && !Rights::may_set_deep_channel(by.role(), request.permanent) {
            return Err(
                "Nur dauerhafte Kanäle dürfen von Admins als Deep Channel angelegt werden.".into(),
            );
        }
        let name = request.name.trim().to_owned();
        if !ChannelRegistry::is_valid_name(&name) {
            return Err("Ungültiger Kanalname.".into());
        }
        if request.is_deep && ChannelRegistry::is_spacer_name(&name) {
            return Err("Ein Spacer kann kein Deep Channel sein.".into());
        }

        let channel = inner
            .channels
            .add(NewChannel {
                name,
                parent: request.parent,
                permanent: request.permanent,
                is_deep: request.is_deep,
                password: request.password,
                max_clients: request.max_clients,
                topic: request.topic,
                created_by: by.id(),
            })
            .clone();
        if channel.permanent {
            persist_channels(&inner)?;
        }
        broadcast(
            &inner,
            &Message::ChannelAdded {
                channel: channel.to_dto(),
            },
            None,
        );
        let kind = if channel.permanent {
            "dauerhaft"
        } else {
            "temporaer"
        };
        inner.db.log_event(
            "channel",
            &format!("{} legt '{}' an ({kind})", by.name(), channel.name),
        );
        Ok(())
    }

    pub(crate) fn edit_channel(&self, by: &Client, edit: ChannelEdit) -> Result<(), Refusal> {
        let mut inner = self.inner.lock();
        let channel = inner
            .channels
            .get(edit.channel_id)
            .ok_or("Kanal existiert nicht.")?;
        let own = !channel.permanent && channel.created_by == by.id();
        if !Rights::may_edit_channel(by.role(), own) {
            return Err("Keine Berechtigung.".into());
        }
        let name = edit.name.trim().to_owned();
        if !ChannelRegistry::is_valid_name(&name) {
            return Err("Ungültiger Kanalname.".into());
        }
        if edit.is_deep != channel.is_deep
            && !Rights::may_set_deep_channel(by.role(), channel.permanent)
        {
            return Err("Nur dauerhafte Kanäle dürfen Deep Channels sein.".into());
        }
        if edit.is_deep && ChannelRegistry::is_spacer_name(&name) {
            return Err("Ein Spacer kann kein Deep Channel sein.".into());
        }

        let Some(channel) = inner.channels.get_mut(edit.channel_id) else {
            return Err("Kanal existiert nicht.".into());
        };
        channel.name = name;
        channel.topic = edit
            .topic
            .map(|t| t.trim().to_owned())
            .filter(|t| !t.is_empty());
        channel.needed_talk_power = edit.needed_talk_power.max(0);
        channel.max_clients = edit.max_clients.max(UNLIMITED);
        channel.is_deep = edit.is_deep;
        if edit.change_password {
            channel.password = edit.password.filter(|p| !p.is_empty());
        }
        let dto = channel.to_dto();
        persist_channels(&inner)?;
        broadcast(
            &inner,
            &Message::ChannelChanged {
                channel: dto.clone(),
            },
            None,
        );
        inner
            .db
            .log_event("channel", &format!("{} ändert '{}'", by.name(), dto.name));
        Ok(())
    }

    /// Haengt einen Kanal um (`MoveChannel`); dieselben Rechte wie beim
    /// Aendern.
    pub(crate) fn move_channel(
        &self,
        by: &Client,
        channel_id: u64,
        parent: u64,
        after: u64,
    ) -> Result<(), Refusal> {
        let mut inner = self.inner.lock();
        let channel = inner
            .channels
            .get(channel_id)
            .ok_or("Kanal existiert nicht.")?;
        let own = !channel.permanent && channel.created_by == by.id();
        if !Rights::may_edit_channel(by.role(), own) {
            return Err("Keine Berechtigung.".into());
        }
        let permanent = channel.permanent;
        if parent != 0 && !inner.channels.exists(parent) {
            return Err("Elternkanal existiert nicht.".into());
        }
        if parent != 0 && inner.channels.is_within(parent, channel_id) {
            return Err("Ein Kanal kann nicht in sich selbst liegen.".into());
        }
        let after_fits = after == 0
            || (after != channel_id
                && inner
                    .channels
                    .get(after)
                    .is_some_and(|c| c.parent == parent));
        if !after_fits {
            return Err("Dieser Platz liegt nicht unter dem Elternkanal.".into());
        }
        if permanent && !permanent_parent(&inner, parent) {
            return Err(TEMPORARY_PARENT.into());
        }
        let changed = inner.channels.move_to(channel_id, parent, after);
        if changed.is_empty() {
            return Ok(());
        }
        persist_channels(&inner)?;
        for id in changed {
            if let Some(dto) = inner.channels.get(id).map(Channel::to_dto) {
                broadcast(&inner, &Message::ChannelChanged { channel: dto }, None);
            }
        }
        Ok(())
    }

    pub(crate) fn delete_channel(&self, by: &Client, channel_id: u64) -> Result<(), Refusal> {
        let mut inner = self.inner.lock();
        let channel = inner
            .channels
            .get(channel_id)
            .ok_or("Kanal existiert nicht.")?;
        if channel.is_default {
            return Err("Der Standardkanal bleibt.".into());
        }
        let own = !channel.permanent && channel.created_by == by.id();
        if !Rights::may_delete_channel(by.role(), own) {
            return Err("Keine Berechtigung.".into());
        }
        delete_recursive(&mut inner, channel_id);
        persist_channels(&inner)
    }

    // --- Chat und Zustand -----------------------------------------------------

    /// Eine Chatnachricht mit Text, Bildern oder beidem (echo-345). Die
    /// Bilder hat der Absender vorher hochgeladen; die Nachricht erscheint im
    /// Kanal, in dem er das erste davon hochgeladen hat, weil dort alle liegen.
    pub(crate) fn chat(
        &self,
        from: &Client,
        scope: ChatScope,
        target: u16,
        text: &str,
        images: &[String],
        videos: &[VideoRefDto],
    ) {
        let clean = text.trim();
        if clean.chars().count() > MAX_CHAT_LENGTH
            || (clean.is_empty() && images.is_empty() && videos.is_empty())
        {
            return;
        }
        // Den Serverchat ersetzt die Timeline (echo-287). Abgewiesen wird vor
        // `route()`, sonst bekaeme der Absender ein irrefuehrendes
        // "nicht mehr online". Das Protokoll laesst den Wert noch zu, darum
        // steht der Verwurf im Log: ein alter Client faellt so auf.
        if scope == ChatScope::Server {
            self.log(&format!(
                "Serverchat von {} verworfen: den gibt es nicht mehr (echo-287)",
                from.name()
            ));
            return;
        }
        let mut inner = self.inner.lock();
        let held = inner
            .held_images
            .take(from.id(), scope, target, images, Wire::MAX_CHAT_IMAGES);
        let videos = videos::resolve(&inner, videos);
        if clean.is_empty() && held.is_empty() && videos.is_empty() {
            return;
        }
        let channel = held.first().map_or_else(|| from.channel(), |h| h.channel);
        let Some(route) = route(&inner, from, scope, channel, target) else {
            from.send(Message::ClientLeft {
                client_id: target,
                reason: LeaveReason::Left,
                detail: Some("nicht mehr online".into()),
            });
            return;
        };
        let ids: Vec<String> = held.into_iter().map(|h| h.id).collect();
        if let Err(error) = publish(&route, from, clean, &ids, &videos) {
            self.log(&format!("Chat nicht gespeichert: {error}"));
        }
    }

    /// Eine Seite eines Archivs: nach `after` (Nachholen) oder, wenn `before`
    /// groesser 0 ist, direkt davor (Hochscrollen).
    pub(crate) fn history(
        &self,
        by: &Client,
        archive: ArchiveRef,
        after: i64,
        before: i64,
    ) -> Result<Message, Refusal> {
        let inner = self.inner.lock();
        let Some(store) = readable(&inner, by, &archive)? else {
            return Ok(Message::ChatHistory {
                archive,
                messages: Vec::new(),
                more: false,
            });
        };

        let page = if before > 0 {
            store.before(before, HISTORY_PAGE + 1)
        } else {
            store.after(after, HISTORY_PAGE + 1)
        }
        .map_err(storage_refusal)?;
        let more = page.len() > HISTORY_PAGE as usize;
        let shown: Vec<_> = match (more, before > 0) {
            (false, _) => page,
            // Beim Hochscrollen fehlt die aelteste, beim Nachholen die neueste.
            (true, true) => page.into_iter().skip(1).collect(),
            (true, false) => page.into_iter().take(HISTORY_PAGE as usize).collect(),
        };
        let messages = page_dtos(&store, &shown);
        Ok(Message::ChatHistory {
            archive,
            messages,
            more,
        })
    }

    /// Setzt oder nimmt eine Reaktion und schickt allen, die das Archiv
    /// sehen, den neuen Stand der Nachricht.
    pub(crate) fn react(
        &self,
        by: &Client,
        archive: &ArchiveRef,
        seq: i64,
        emoji: &str,
        on: bool,
    ) -> Result<(), Refusal> {
        let emoji = emoji.trim();
        if emoji.is_empty() || emoji.len() > MAX_EMOJI_LENGTH {
            return Err("Das ist kein Emoji.".into());
        }
        let inner = self.inner.lock();
        let store = readable(&inner, by, archive)?.ok_or("Gespräch existiert nicht.")?;
        if seq < 1 || seq > store.last_seq().map_err(storage_refusal)? {
            return Err("Nachricht existiert nicht.".into());
        }
        let reaction = ArchivedReaction {
            seq,
            emoji: emoji.to_owned(),
            author: by.fingerprint().to_owned(),
            author_name: by.name(),
        };
        store
            .react(&reaction, on, ticks::unix_millis_now())
            .map_err(storage_refusal)?;
        let reactions = reactions(&store, seq);
        for (to, archive) in audience(&inner, by, archive) {
            to.send(Message::Reactions {
                archive,
                seq,
                reactions: reactions.clone(),
            });
        }
        Ok(())
    }

    pub(crate) fn set_state(&self, client: &Client, change: StateChange) {
        let mut inner = self.inner.lock();
        if let Some(muted) = change.input_muted {
            client.set_input_muted(muted);
        }
        if let Some(muted) = change.output_muted {
            client.set_output_muted(muted);
        }
        if let Some(away) = change.away {
            client.set_away(away.then(|| change.away_message.clone().unwrap_or_default()));
        }
        if let Some(name) = change
            .nickname
            .filter(|n| !n.trim().is_empty() && *n != client.name())
        {
            let unique = inner.clients.unique_name(&name, Some(client.id()));
            client.set_name(unique);
            self.save_member(&mut inner, client);
        }
        broadcast(
            &inner,
            &Message::ClientChanged {
                client: client.to_dto(),
            },
            None,
        );
    }

    pub(crate) fn poke(&self, from: &Client, target: u16, text: &str) -> Result<(), Refusal> {
        let inner = self.inner.lock();
        let to = inner
            .clients
            .get(target)
            .ok_or("Client ist nicht online.")?;
        to.send(Message::Poked {
            from_id: from.id(),
            from_name: from.name(),
            text: text.trim().to_owned(),
        });
        Ok(())
    }

    // --- Moderation -----------------------------------------------------------

    pub(crate) fn kick(
        &self,
        by: &Client,
        target: u16,
        from_server: bool,
        reason: &str,
    ) -> Result<(), Refusal> {
        let mut inner = self.inner.lock();
        let victim = find_victim(&inner, by, target, true)?;
        victim.send(Message::Kicked {
            from_server,
            reason: reason.to_owned(),
            invoker_id: by.id(),
            invoker_name: Some(by.name()),
        });
        if !from_server {
            let lobby = inner.channels.default_channel().id;
            return join_locked(&mut inner, &victim, lobby, None, by.id());
        }
        inner.db.log_event(
            "kick",
            &format!("{} wirft {} vom Server: {reason}", by.name(), victim.name()),
        );
        victim.close_later(LeaveReason::Kicked, format!("{}: {reason}", by.name()));
        Ok(())
    }

    pub(crate) fn ban(
        &self,
        by: &Client,
        target: u16,
        reason: &str,
        duration_seconds: u32,
    ) -> Result<(), Refusal> {
        let mut inner = self.inner.lock();
        let victim = find_victim(&inner, by, target, false)?;
        let until = if duration_seconds == 0 {
            ticks::FOREVER
        } else {
            ticks::after_seconds(duration_seconds)
        };
        inner
            .db
            .add_ban(BanEntry {
                fingerprint: victim.fingerprint().to_owned(),
                name: victim.name(),
                reason: reason.to_owned(),
                until,
                by: by.fingerprint().to_owned(),
            })
            .map_err(storage_refusal)?;
        victim.send(Message::Kicked {
            from_server: true,
            reason: reason.to_owned(),
            invoker_id: by.id(),
            invoker_name: Some(by.name()),
        });
        inner.db.log_event(
            "ban",
            &format!(
                "{} bannt {} bis {}: {reason}",
                by.name(),
                victim.name(),
                ticks::display(until)
            ),
        );
        victim.close_later(LeaveReason::Banned, format!("{}: {reason}", by.name()));
        Ok(())
    }

    pub(crate) fn move_client(
        &self,
        by: &Client,
        target: u16,
        channel_id: u64,
    ) -> Result<(), Refusal> {
        let mut inner = self.inner.lock();
        if target != by.id() && !Rights::may_move_others(by.role()) {
            return Err("Keine Berechtigung.".into());
        }
        let client = inner
            .clients
            .get(target)
            .ok_or("Client ist nicht online.")?;
        join_locked(&mut inner, &client, channel_id, None, by.id())
    }

    pub(crate) fn set_role(
        &self,
        by: &Client,
        fingerprint: &str,
        role: Role,
    ) -> Result<(), Refusal> {
        let mut inner = self.inner.lock();
        if !Rights::may_assign_role(by.role(), role) {
            return Err("Keine Berechtigung.".into());
        }
        let existing = inner
            .db
            .member(fingerprint)
            .cloned()
            .ok_or("Unbekannter Schlüssel.")?;
        if !Rights::outranks(by.role(), existing.role) && existing.fingerprint != by.fingerprint() {
            return Err("Gleiche oder höhere Rolle.".into());
        }
        let name = existing.last_name.clone();
        inner
            .db
            .save_member(Member { role, ..existing })
            .map_err(storage_refusal)?;
        for online in inner.clients.with_fingerprint(fingerprint) {
            online.set_role(role);
            if !Rights::may_use_vpn(role) {
                vpn::close_tunnel(&mut inner, &online);
            }
            broadcast(
                &inner,
                &Message::ClientChanged {
                    client: online.to_dto(),
                },
                None,
            );
        }
        inner
            .db
            .log_event("role", &format!("{} setzt {name} auf {role:?}", by.name()));
        Ok(())
    }

    fn save_member(&self, inner: &mut Inner, client: &Client) {
        let saved = inner.db.save_member(Member {
            fingerprint: client.fingerprint().to_owned(),
            role: client.role(),
            last_name: client.name(),
            last_seen: ticks::now(),
        });
        if let Err(error) = saved {
            self.log(&format!("Mitglied nicht gespeichert: {error}"));
        }
    }
}

// --- Hilfen unter der Sperre --------------------------------------------------

/// Das aelteste Lebenszeichen je Schluessel in allen oeffentlichen Archiven;
/// private Gespraeche bleiben aussen vor.
fn first_seen(
    archives: &ArchiveSet,
    channels: impl Iterator<Item = u64>,
) -> Result<HashMap<String, i64>, StorageError> {
    let mut first = HashMap::new();
    let mut note = |store: &ChannelArchive| -> Result<(), StorageError> {
        for (author, time) in store.first_seen()? {
            first
                .entry(author)
                .and_modify(|t: &mut i64| *t = time.min(*t))
                .or_insert(time);
        }
        Ok(())
    };
    note(archives.server())?;
    for channel in channels {
        if let Some(store) = archives.existing_channel(channel)? {
            note(&store)?;
        }
    }
    Ok(first)
}

fn resolve_role(inner: &Inner, fingerprint: &str) -> Role {
    if let Some(member) = inner.db.member(fingerprint) {
        return member.role;
    }
    // Der erste Schluessel, den ein frischer Server sieht, ist der Besitzer.
    if inner.db.has_owner() {
        inner.settings.default_role
    } else {
        Role::Owner
    }
}

/// Der gewuenschte Kanal, wenn es ihn gibt, das Passwort stimmt und Platz
/// ist; sonst der Standardkanal. Das verhindert das Verbinden nicht — man
/// landet einfach in der Lobby.
fn choose_start_channel(inner: &Inner, admission: &Admission) -> u64 {
    let lobby = inner.channels.default_channel().id;
    let Some(wanted) = inner.channels.get(admission.default_channel) else {
        return lobby;
    };
    let password_ok = wanted.password.is_none()
        || wanted.password.as_deref() == admission.default_channel_password.as_deref();
    if password_ok && !is_full(inner, wanted.id) {
        wanted.id
    } else {
        lobby
    }
}

fn is_full(inner: &Inner, channel: u64) -> bool {
    inner.channels.get(channel).is_some_and(|c| {
        usize::try_from(c.max_clients)
            .is_ok_and(|limit| inner.clients.in_channel(channel).len() >= limit)
    })
}

fn join_locked(
    inner: &mut Inner,
    client: &Client,
    channel_id: u64,
    password: Option<&str>,
    invoker: u16,
) -> Result<(), Refusal> {
    let channel = inner
        .channels
        .get(channel_id)
        .ok_or("Kanal existiert nicht.")?;
    if channel.id == client.channel() {
        return Ok(());
    }

    // Verschiebt ein Admin jemanden, gelten Passwort und Limit nicht.
    let by_admin = invoker != 0 && invoker != client.id();
    let password_ok = channel.password.is_none() || channel.password.as_deref() == password;
    if !password_ok && !by_admin && !Rights::may_bypass_channel_password(client.role()) {
        return Err("Falsches Kanalpasswort.".into());
    }
    if is_full(inner, channel_id) && !by_admin {
        return Err("Der Kanal ist voll.".into());
    }

    let previous = client.channel();
    inner.clients.move_to(client, channel_id);
    boards::leave_boards(inner, client.id(), Some(channel_id));
    broadcast(
        inner,
        &Message::ClientMoved {
            client_id: client.id(),
            channel_id,
            invoker_id: invoker,
        },
        None,
    );
    streams::move_streams_of(inner, client);
    streams::send_channel_cinema_states(inner, client);
    cleanup_temporary(inner, previous);
    Ok(())
}

/// Loescht den Kanal samt Unterkanaelen, holt die Anwesenden in den
/// Standardkanal und schliesst die Luecke in der Reihenfolge.
fn delete_recursive(inner: &mut Inner, channel_id: u64) {
    for child in inner.channels.children(channel_id) {
        delete_recursive(inner, child);
    }

    let lobby = inner.channels.default_channel().id;
    for member in inner.clients.in_channel(channel_id) {
        inner.clients.move_to(&member, lobby);
        // Anders als im Vorgaenger ziehen die Streams auch hier mit; sonst
        // liefen sie im geloeschten Kanal ins Leere.
        streams::move_streams_of(inner, &member);
        broadcast(
            inner,
            &Message::ClientMoved {
                client_id: member.id(),
                channel_id: lobby,
                invoker_id: 0,
            },
            None,
        );
    }

    let Some(removed) = inner.channels.get(channel_id).cloned() else {
        return;
    };
    for next in inner.channels.successors(channel_id) {
        if let Some(channel) = inner.channels.get_mut(next) {
            channel.order = removed.order;
            let dto = channel.to_dto();
            broadcast(inner, &Message::ChannelChanged { channel: dto }, None);
        }
    }
    inner.channels.remove(channel_id);
    inner.boards.remove_channel(channel_id);
    inner.archives.retire_channel(channel_id, removed.permanent);
    broadcast(inner, &Message::ChannelRemoved { channel_id }, None);
}

/// Ein temporaerer Kanal verschwindet, sobald ihn der Letzte verlaesst und
/// kein Unterkanal mehr daran haengt.
fn cleanup_temporary(inner: &mut Inner, channel_id: u64) {
    let empty_temporary = inner.channels.get(channel_id).is_some_and(|c| !c.permanent)
        && inner.clients.in_channel(channel_id).is_empty()
        && inner.channels.children(channel_id).is_empty();
    if empty_temporary {
        delete_recursive(inner, channel_id);
    }
}

const TEMPORARY_PARENT: &str = "Ein dauerhafter Kanal kann nicht unter einem temporären liegen: er wäre nach einem Neustart verwaist.";

/// Ob unter `parent` ein dauerhafter Kanal liegen darf; die oberste Ebene
/// ist immer dauerhaft.
fn permanent_parent(inner: &Inner, parent: u64) -> bool {
    parent == 0 || inner.channels.get(parent).is_some_and(|c| c.permanent)
}

fn persist_channels(inner: &Inner) -> Result<(), Refusal> {
    inner
        .db
        .save_channels(&inner.channels.stored())
        .map_err(storage_refusal)
}

/// Gemeinsame Pruefung von Kick und Bann: darf moderieren, ist online, und
/// steht echt hoeher. `allow_self` fuer den Kick aus dem eigenen Kanal.
fn find_victim(
    inner: &Inner,
    by: &Client,
    target: u16,
    allow_self: bool,
) -> Result<Arc<Client>, Refusal> {
    if !Rights::may_moderate(by.role()) {
        return Err("Keine Berechtigung.".into());
    }
    let victim = inner
        .clients
        .get(target)
        .ok_or("Client ist nicht online.")?;
    let against_self = allow_self && victim.id() == by.id();
    if !(Rights::outranks(by.role(), victim.role()) || against_self) {
        return Err("Gleiche oder höhere Rolle.".into());
    }
    Ok(victim)
}

/// Kodiert einmal und schickt allen, ausser `except`.
fn broadcast(inner: &Inner, message: &Message, except: Option<u16>) {
    let Ok(frame) = encode(&Envelope::event(message.clone())) else {
        return;
    };
    let frame = Frame::from(frame);
    for client in inner.clients.all() {
        if Some(client.id()) != except {
            client.send_frame(frame.clone());
        }
    }
}

/// Benachrichtigt alle verbundenen Moderatoren ueber die Zahl wartender Freigaben.
fn notify_approvals(inner: &Inner) {
    let pending = inner.db.pending_approvals();
    let Ok(frame) = encode(&Envelope::event(Message::ApprovalsChanged { pending })) else {
        return;
    };
    let frame = Frame::from(frame);
    for client in inner.clients.all() {
        if Rights::may_manage_approvals(client.role()) {
            client.send_frame(frame.clone());
        }
    }
}

/// Wohin eine Nachricht gehoert (echo-182): in welches Archiv, und wer sie
/// bekommt, jeweils mit dem Archiv aus seiner Sicht. `None`, wenn es den
/// Empfaenger nicht mehr gibt.
struct Route {
    archive: Arc<ChannelArchive>,
    recipients: Vec<(Arc<Client>, ArchiveRef)>,
}

fn route(
    inner: &Inner,
    from: &Client,
    scope: ChatScope,
    channel: u64,
    target: u16,
) -> Option<Route> {
    match scope {
        // Den Serverchat ersetzt die Timeline (echo-287); `chat()` und
        // `begin_chat_image()` weisen ihn schon vorher ab. Der Arm bleibt,
        // weil `ChatScope` auch das Archiv adressiert.
        ChatScope::Server => None,
        ChatScope::Channel => {
            let room = ArchiveRef {
                scope,
                channel,
                peer: String::new(),
            };
            Some(Route {
                archive: inner.archives.channel(channel).ok()?,
                recipients: inner
                    .clients
                    .in_channel(channel)
                    .into_iter()
                    .map(|c| (c, room.clone()))
                    .collect(),
            })
        }
        ChatScope::Private => {
            let to = inner.clients.get(target)?;
            let archive = inner
                .archives
                .dm(from.fingerprint(), to.fingerprint(), true)
                .ok()??;
            let mut recipients = vec![(
                Arc::clone(&to),
                ArchiveRef {
                    scope,
                    channel: 0,
                    peer: from.fingerprint().to_owned(),
                },
            )];
            if to.id() != from.id()
                && let Some(me) = inner.clients.get(from.id())
            {
                let peer = to.fingerprint().to_owned();
                recipients.push((
                    me,
                    ArchiveRef {
                        scope,
                        channel: 0,
                        peer,
                    },
                ));
            }
            Some(Route {
                archive,
                recipients,
            })
        }
    }
}

/// Haengt die Nachricht an ihr Archiv und verteilt sie mit ihrer Nummer. Der
/// Absender bekommt sie immer, auch wenn er inzwischen den Kanal gewechselt
/// hat: erst mit ihr weiss er, dass sie angekommen ist.
fn publish(
    route: &Route,
    from: &Client,
    text: &str,
    images: &[String],
    videos: &[ArchivedVideo],
) -> Result<(), StorageError> {
    let message = route.archive.append(
        ticks::unix_millis_now(),
        from.fingerprint(),
        &from.name(),
        text,
        images,
        videos,
    )?;
    // Eine neue Nachricht hat noch keine Reaktionen.
    let dto = to_dto(&route.archive, &message, Vec::new());
    for (to, archive) in &route.recipients {
        to.send(Message::ChatEvent {
            archive: archive.clone(),
            from_id: from.id(),
            message: dto.clone(),
        });
    }
    let sender_included = route.recipients.iter().any(|(to, _)| to.id() == from.id());
    if let (false, Some((_, archive))) = (sender_included, route.recipients.first()) {
        from.send(Message::ChatEvent {
            archive: archive.clone(),
            from_id: from.id(),
            message: dto,
        });
    }
    Ok(())
}

/// Eine Seite des Verlaufs, aufsteigend nach Nummer. Die Reaktionen kommen
/// in einer Abfrage: der Abruf haelt die Sperre des ganzen Servers. Ein
/// Lesefehler zeigt keine.
fn page_dtos(store: &ChannelArchive, page: &[ArchivedMessage]) -> Vec<ChatMessageDto> {
    let (Some(first), Some(last)) = (page.first(), page.last()) else {
        return Vec::new();
    };
    let mut by_message: HashMap<i64, Vec<ArchivedReaction>> = HashMap::new();
    for reaction in store
        .reactions_between(first.seq, last.seq)
        .unwrap_or_default()
    {
        by_message.entry(reaction.seq).or_default().push(reaction);
    }
    page.iter()
        .map(|message| {
            let reactions = by_message.remove(&message.seq).unwrap_or_default();
            to_dto(store, message, reaction_dtos(reactions))
        })
        .collect()
}

fn to_dto(
    store: &ChannelArchive,
    message: &ArchivedMessage,
    reactions: Vec<ReactionDto>,
) -> ChatMessageDto {
    ChatMessageDto {
        seq: message.seq,
        time: message.time,
        author: message.author.clone(),
        author_name: message.author_name.clone(),
        text: message.text.clone(),
        images: image_dtos(store, &message.images),
        videos: videos::dtos(&message.videos),
        reactions,
    }
}

/// Die Bilder zu den Kennungen; was im Archiv fehlt, faellt heraus.
pub(super) fn image_dtos(store: &ChannelArchive, ids: &[String]) -> Vec<ChatImageDto> {
    ids.iter()
        .filter_map(|id| store.image(id).ok().flatten())
        .map(|i| ChatImageDto {
            id: i.id,
            width: u32::try_from(i.width).unwrap_or(0),
            height: u32::try_from(i.height).unwrap_or(0),
            size: i.size,
        })
        .collect()
}

/// Alle eigenen Emojis mit ihren Bildern; ein Lesefehler zeigt keine.
fn emojis_message(inner: &Inner) -> Message {
    let server = inner.archives.server();
    let emojis = server
        .emojis()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|e| {
            let image = server.image(&e.image).ok().flatten()?;
            Some(EmojiDto {
                name: e.name,
                image: ChatImageDto {
                    id: image.id,
                    width: u32::try_from(image.width).unwrap_or(0),
                    height: u32::try_from(image.height).unwrap_or(0),
                    size: image.size,
                },
            })
        })
        .collect();
    Message::Emojis { emojis }
}

/// Je Emoji, wer reagiert hat; ein Lesefehler zeigt keine.
fn reactions(store: &ChannelArchive, seq: i64) -> Vec<ReactionDto> {
    reaction_dtos(store.reactions(seq).unwrap_or_default())
}

/// Fasst Reaktionen je Emoji zusammen, in der Reihenfolge des ersten.
fn reaction_dtos(all: Vec<ArchivedReaction>) -> Vec<ReactionDto> {
    let mut out: Vec<ReactionDto> = Vec::new();
    for r in all {
        let reactor = ReactorDto {
            fingerprint: r.author,
            name: r.author_name,
        };
        match out.iter_mut().find(|d| d.emoji == r.emoji) {
            Some(dto) => dto.by.push(reactor),
            None => out.push(ReactionDto {
                emoji: r.emoji,
                by: vec![reactor],
            }),
        }
    }
    out
}

/// das Server-Archiv (alte Serverchat-Nachrichten, echo-287) alle, einen
/// Kanal wer darin ist, ein privates Gespraech
/// das Server-Archiv (alte Serverchat-Nachrichten, echo-287) alle, einen Kanal wer darin ist, ein privates Gespraech
/// beide Seiten mit allen ihren Verbindungen.
fn audience(inner: &Inner, by: &Client, archive: &ArchiveRef) -> Vec<(Arc<Client>, ArchiveRef)> {
    let same = |c: Arc<Client>| (c, archive.clone());
    match archive.scope {
        ChatScope::Server => inner.clients.all().into_iter().map(same).collect(),
        ChatScope::Channel => inner
            .clients
            .in_channel(archive.channel)
            .into_iter()
            .map(same)
            .collect(),
        ChatScope::Private => {
            let mine = inner.clients.with_fingerprint(by.fingerprint());
            let theirs = inner.clients.with_fingerprint(&archive.peer);
            let seen_by = |peer: &str| ArchiveRef {
                scope: ChatScope::Private,
                channel: 0,
                peer: peer.to_owned(),
            };
            let mut out: Vec<_> = mine
                .into_iter()
                .map(|c| (c, seen_by(&archive.peer)))
                .collect();
            if archive.peer != by.fingerprint() {
                out.extend(theirs.into_iter().map(|c| (c, seen_by(by.fingerprint()))));
            }
            out
        }
    }
}

/// Wer welches Archiv lesen darf: das Server-Archiv (alte
/// Serverchat-Nachrichten, nur lesbar, echo-287) jeder, einen Kanal nur, wer
/// gerade darin ist, ein privates Gespraech nur die beiden. `None`, wenn es
/// das Gespraech noch nicht gibt.
fn readable(
    inner: &Inner,
    by: &Client,
    archive: &ArchiveRef,
) -> Result<Option<Arc<ChannelArchive>>, Refusal> {
    match archive.scope {
        ChatScope::Server => Ok(Some(Arc::clone(inner.archives.server()))),
        ChatScope::Channel => {
            if !inner.channels.exists(archive.channel) {
                return Err("Kanal existiert nicht.".into());
            }
            if by.channel() != archive.channel {
                return Err("Den Verlauf eines Kanals sieht nur, wer darin ist.".into());
            }
            inner
                .archives
                .channel(archive.channel)
                .map(Some)
                .map_err(storage_refusal)
        }
        ChatScope::Private => inner
            .archives
            .dm(by.fingerprint(), &archive.peer, false)
            .map_err(storage_refusal),
    }
}

#[allow(clippy::needless_pass_by_value)]
fn storage_refusal(error: StorageError) -> Refusal {
    format!("Speicherfehler: {error}")
}
