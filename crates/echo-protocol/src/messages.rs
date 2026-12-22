//! Die Steuernachrichten. Jede geht in einem [`Envelope`] ueber den Stream;
//! Anfragen tragen eine `request_id` (> 0), und jede Antwort darauf —
//! `Reply`, `Pong`, `FileList` und so weiter — traegt dieselbe zurueck.
//! Ereignisse tragen 0.
//!
//! postcard schreibt die Variante als Index in Deklarationsreihenfolge:
//! neue Nachrichten gehoeren ans Ende, und jede Aenderung erhoeht
//! [`crate::Wire::VERSION`].

use std::net::Ipv4Addr;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ChatScope {
    Server,
    Channel,
    Private,
}

/// Rollen statt Rechte-Matrix; die Reihenfolge ist die Rangfolge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Role {
    Guest,
    Member,
    Admin,
    Owner,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LeaveReason {
    Left,
    Timeout,
    Kicked,
    Banned,
    ServerStopped,
}

/// Was ein Nutzer in seinen Kanal streamt (echo-62). Je Nutzer laeuft von
/// jeder Art hoechstens einer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum StreamKind {
    Radio,
    Kino,
    /// Der geteilte Bildschirm (echo-18).
    Screen,
}

/// Ein Kanal, wie beide Seiten ihn sehen. `order` ist die ID des Vorgaengers
/// unter demselben Elternkanal (0 = erster), damit die Sortierung des
/// Clients sich nicht von der des Servers unterscheidet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools)] // Vier unabhaengige Kanaleigenschaften im Drahtformat.
pub struct ChannelDto {
    pub id: u64,
    pub parent: u64,
    pub order: u64,
    pub name: String,
    pub topic: Option<String>,
    pub has_password: bool,
    pub is_default: bool,
    pub permanent: bool,
    /// Sub-Community-Grenze: Unterkanaele werden erst nach dem Betreten als
    /// eigener Wurzelbaum gezeigt.
    pub is_deep: bool,
    pub max_clients: i32,
    pub needed_talk_power: i32,
    /// Wer einen temporaeren Kanal angelegt hat (Client-ID); er darf ihn
    /// aendern und loeschen. 0 bei dauerhaften Kanaelen.
    pub created_by: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientDto {
    pub id: u16,
    pub channel: u64,
    pub name: String,
    pub fingerprint: String,
    pub role: Role,
    pub input_muted: bool,
    pub output_muted: bool,
    pub away_message: Option<String>,
    pub talk_power: i32,
    /// Die feste Adresse im privaten Netz (echo-388); `None`, wenn der
    /// Server keins anbietet.
    pub vpn_address: Option<Ipv4Addr>,
    /// Steht der Tunnel gerade, ist die Adresse also zu erreichen?
    pub vpn_active: bool,
}

/// Ein laufender Stream. Er gehoert seinem Besitzer und laeuft in dessen
/// Kanal. `id` steht als Absender in seinen Ton- und Bildrahmen, damit jeder
/// Zuhoerer ihn einzeln regeln kann.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamDto {
    pub id: u16,
    pub owner: u16,
    pub kind: StreamKind,
    pub title: String,
}

/// Eine waehlbare Tonspur eines laufenden Kinofilms.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioTrackDto {
    pub id: u32,
    pub label: String,
}

/// Steuerbefehl im gemeinsamen Kino (WatchTogether).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CinemaCommand {
    Play,
    Pause,
    Seek { position_ms: u64 },
    SelectAudio { track_id: u32 },
}

/// Wer die letzte Steueraktion im gemeinsamen Kino ausgeloest hat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CinemaActionDto {
    pub by_name: String,
    pub command: CinemaCommand,
}

/// Aktueller Zustand eines laufenden Kinofilms fuer alle im Kanal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CinemaStateDto {
    pub stream_id: u16,
    pub title: String,
    pub duration_ms: u64,
    pub position_ms: u64,
    pub paused: bool,
    pub audio_tracks: Vec<AudioTrackDto>,
    pub active_audio: Option<u32>,
    pub last_action: Option<CinemaActionDto>,
    /// Ob alle im Kanal steuern duerfen; sonst nur der Host (echo-383).
    pub shared_control: bool,
}

/// Ein Eintrag im Dateibereich des Servers (echo-20, echo-384). Ordner tragen keine Groesse.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntryDto {
    pub id: String,
    pub name: String,
    pub is_folder: bool,
    pub size: u64,
    pub uploaded_by_name: String,
    /// Unix-Millisekunden.
    pub uploaded_at: i64,
}

/// Ein privates Gespraech auf dem Server: mit wem, unter welchem Namen
/// zuletzt, und bis wohin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DmSummary {
    pub peer: String,
    pub peer_name: String,
    pub last_seq: i64,
}

/// Eine Tafel eines Kanals (echo-183).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardDto {
    pub id: String,
    pub name: String,
}

/// Eine Form: ihr JSON, oder `None` fuer "geloescht". Der Server liest es nicht.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShapeDto {
    pub id: String,
    pub json: Option<String>,
}

/// Ein Bild im Chat (echo-166). `id` vergibt der Server; Breite und Hoehe
/// nennt der Absender, damit der Verlauf den Platz reserviert, bevor das
/// Bild geladen ist.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatImageDto {
    pub id: String,
    pub width: u32,
    pub height: u32,
    pub size: u64,
}

/// Ein Video an einer Nachricht, einem Post oder einem Kommentar (echo-386).
/// Es liegt als Datei `file_id` im Dateibereich und wird von dort gestreamt;
/// Name und Groesse sind die beim Senden. Loescht jemand die Datei, bleibt
/// der Verweis stehen und das Abspielen schlaegt fehl.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoDto {
    pub file_id: String,
    pub name: String,
    pub size: u64,
    pub width: u32,
    pub height: u32,
    pub duration_ms: u64,
    /// Kennung des Standbilds im Server-Archiv, leer ohne.
    pub poster: String,
}

/// Was der Absender ueber sein hochgeladenes Video weiss; Name und Groesse
/// kennt der Server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoRefDto {
    pub file_id: String,
    pub width: u32,
    pub height: u32,
    pub duration_ms: u64,
    /// Kennung aus `RequestVideoPoster`, leer ohne.
    pub poster: String,
}

/// Timeline, alte Serverchat-Nachrichten, nur lesbar, echo-287), Kanal
/// oder privates Gespraech.
/// Timeline, alte Serverchat-Nachrichten, nur lesbar, echo-287), Kanal oder privates Gespraech.
/// `peer` ist bei privaten Gespraechen der Fingerabdruck des Gegenuebers aus
/// Sicht des Empfaengers, sonst leer.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ArchiveRef {
    pub scope: ChatScope,
    pub channel: u64,
    pub peer: String,
}

/// Eine gespeicherte Nachricht. `seq` ist lueckenlos je Archiv, `time`
/// Serverzeit in Unix-Millisekunden, `author` der Fingerabdruck. Text und
/// Bilder duerfen zusammen stehen (echo-345).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMessageDto {
    pub seq: i64,
    pub time: i64,
    pub author: String,
    pub author_name: String,
    pub text: String,
    pub images: Vec<ChatImageDto>,
    pub videos: Vec<VideoDto>,
    /// Je Emoji, wer reagiert hat, in der Reihenfolge des ersten Mals.
    pub reactions: Vec<ReactionDto>,
}

/// Ein Emoji unter einer Nachricht (echo-283): ein Unicode-Emoji oder
/// `:name:` fuer ein eigenes des Servers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReactionDto {
    pub emoji: String,
    pub by: Vec<ReactorDto>,
}

/// Ein Post der Timeline (echo-285) mit allem, was dazugehoert. Kein
/// Chat: eigene Nummern, eigene Anfragen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostDto {
    pub id: i64,
    pub time: i64,
    pub author: String,
    pub author_name: String,
    pub text: String,
    pub images: Vec<ChatImageDto>,
    pub videos: Vec<VideoDto>,
    pub reactions: Vec<ReactionDto>,
    pub comments: Vec<CommentDto>,
    /// Der Kanal als Tag (echo-295), 0 ohne; der Name bleibt, auch wenn der
    /// Kanal geloescht ist.
    pub channel: u64,
    pub channel_name: String,
}

/// Ein Kommentar unter einem Post.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommentDto {
    pub id: i64,
    pub time: i64,
    pub author: String,
    pub author_name: String,
    pub text: String,
    /// Bilder und GIFs des Kommentars (echo-293), wie bei Posts.
    pub images: Vec<ChatImageDto>,
    pub videos: Vec<VideoDto>,
    pub reactions: Vec<ReactionDto>,
}

/// Ein eigenes Emoji des Servers (echo-284): `:name:` zeigt das Bild, das
/// wie ein Chatbild im Server-Archiv liegt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmojiDto {
    pub name: String,
    pub image: ChatImageDto,
}

/// Wer welches Profilbild hat (echo-372). Das Bild liegt im Server-Archiv
/// und wird wie ein eigenes Emoji geladen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AvatarDto {
    pub fingerprint: String,
    pub image: ChatImageDto,
}

/// Das Profil eines Mitglieds auf diesem Server. Zeiten sind
/// Unix-Millisekunden.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileDto {
    pub fingerprint: String,
    /// Der zuletzt benutzte Name.
    pub name: String,
    pub role: Role,
    pub avatar: Option<ChatImageDto>,
    pub color: Option<[u8; 3]>,
    pub bio: String,
    /// `None`, wenn der Server es nicht mehr weiss.
    pub joined_at: Option<i64>,
    pub last_seen: i64,
    /// `None`, wenn gerade niemand mit diesem Schluessel verbunden ist.
    pub online_since: Option<i64>,
    /// Die letzten Posts der Timeline, neueste zuerst.
    pub posts: Vec<ProfilePostDto>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfilePostDto {
    pub id: i64,
    pub time: i64,
    /// Leer bei einem Post nur aus Bildern.
    pub text: String,
}

/// Was `RemoveProfilePart` entfernt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProfilePart {
    Avatar,
    Bio,
}

/// Wer reagiert hat: Fingerabdruck und Name zu der Zeit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReactorDto {
    pub fingerprint: String,
    pub name: String,
}

/// Stand eines anklopfenden Schluessels, wenn der Server Freigaben verlangt (echo-39).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ApprovalState {
    Pending,
    Allowed,
    Denied,
}

/// Ein Eintrag in der Freigabeliste (echo-39). `requested` sind Unix-Millisekunden.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalDto {
    pub fingerprint: String,
    pub name: String,
    pub requested: i64,
    pub state: ApprovalState,
}

/// Eine Nachricht mit der Nummer der Anfrage, zu der sie gehoert.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Envelope {
    /// > 0 bei Anfragen und ihren Antworten, 0 bei Ereignissen.
    pub request_id: u32,
    pub message: Message,
}

impl Envelope {
    /// Ein Ereignis ohne Anfrage.
    #[must_use]
    pub fn event(message: Message) -> Self {
        Self {
            request_id: 0,
            message,
        }
    }
}

/// Alle Steuernachrichten. Die Reihenfolge ist Teil des Formats.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Message {
    // --- Handschlag ---------------------------------------------------------
    /// Client -> Server, die erste Nachricht ueberhaupt: ein QUIC-Stream
    /// existiert fuer die Gegenseite erst, wenn Daten fliessen.
    Open {
        version: u32,
    },
    /// Server -> Client, Antwort auf `Open`. `app_version` steht in
    /// Fehlermeldungen, damit man weiss, welche Seite aelter ist.
    Challenge {
        nonce: String,
        server_name: String,
        version: u32,
        app_version: String,
        needs_password: bool,
    },
    /// Client -> Server: Identitaet beweisen. `signature` ist ECDSA ueber
    /// [`crate::hello_payload`], damit die Antwort weder auf einen anderen
    /// Server noch auf einen anderen Namen passt. Das Serverpasswort selbst
    /// verlaesst den Client nicht, nur sein Beweis (echo-37).
    Hello {
        nickname: String,
        public_key: String,
        signature: String,
        password_proof: Option<String>,
        default_channel: u64,
        default_channel_password: Option<String>,
        input_muted: bool,
        output_muted: bool,
    },
    /// Server -> Client: angenommen, mit dem kompletten Anfangszustand.
    Welcome {
        client_id: u16,
        server_name: String,
        welcome_message: String,
        role: Role,
        channels: Vec<ChannelDto>,
        clients: Vec<ClientDto>,
        streams: Vec<StreamDto>,
    },
    /// Antwort auf eine Anfrage.
    Reply {
        ok: bool,
        error: Option<String>,
    },
    Ping,
    Pong,

    // --- Anfragen des Clients -----------------------------------------------
    JoinChannel {
        channel_id: u64,
        password: Option<String>,
    },
    /// Eine Chatzeile schicken. `ChatScope::Server` nimmt der Server nicht
    /// mehr an, den Serverchat ersetzt die Timeline (echo-287). `images` sind
    /// Kennungen schon hochgeladener Bilder (`RequestChatImage`, echo-345):
    /// alle erscheinen zusammen in dieser einen Nachricht, `text` darf dann
    /// leer sein.
    SendChat {
        scope: ChatScope,
        target: u16,
        text: String,
        images: Vec<String>,
        videos: Vec<VideoRefDto>,
    },
    SetState {
        input_muted: Option<bool>,
        output_muted: Option<bool>,
        away: Option<bool>,
        away_message: Option<String>,
        nickname: Option<String>,
    },
    Poke {
        client_id: u16,
        text: String,
    },
    Kick {
        client_id: u16,
        from_server: bool,
        reason: String,
    },
    Ban {
        client_id: u16,
        reason: String,
        duration_seconds: u32,
    },
    CreateChannel {
        name: String,
        parent: u64,
        permanent: bool,
        is_deep: bool,
        password: Option<String>,
        max_clients: i32,
        topic: Option<String>,
    },
    /// Einen bestehenden Kanal aendern (echo-30). Das Passwort verraet der
    /// Server nie, der Client kann es also nicht vorbelegen: `change_password`
    /// false laesst es, true setzt `password` — leer heisst "kein Passwort".
    EditChannel {
        channel_id: u64,
        name: String,
        topic: Option<String>,
        change_password: bool,
        password: Option<String>,
        needed_talk_power: i32,
        /// -1 = unbegrenzt.
        max_clients: i32,
        is_deep: bool,
    },
    DeleteChannel {
        channel_id: u64,
    },
    /// Haengt einen Kanal um: unter `parent` (0 = oberste Ebene), direkt
    /// hinter `after` (0 = an den Anfang). Unterkanaele ziehen mit.
    MoveChannel {
        channel_id: u64,
        parent: u64,
        after: u64,
    },
    MoveClient {
        client_id: u16,
        channel_id: u64,
    },
    SetRole {
        fingerprint: String,
        role: Role,
    },

    // --- Dateien (echo-20) --------------------------------------------------
    // Ein Bereich fuer den ganzen Server (echo-384).
    /// `folder` ist "" fuer die Wurzel, sonst ein Pfad mit `/`.
    ListFiles {
        folder: String,
    },
    /// `used` und `limit` sind die serverweiten Zahlen.
    FileList {
        folder: String,
        entries: Vec<FileEntryDto>,
        used: u64,
        limit: u64,
    },
    CreateFolder {
        folder: String,
        name: String,
    },
    RenameFile {
        file_id: String,
        name: String,
    },
    DeleteFile {
        file_id: String,
    },
    /// Einen Eintrag in einen Ordner legen; ein Ordner nimmt seinen Inhalt
    /// mit.
    MoveFile {
        file_id: String,
        folder: String,
    },
    /// Im Dateibereich hat sich etwas geaendert.
    FilesChanged,
    /// Platz fuer eine Datei anfragen; die Antwort ist ein `TransferTicket`.
    RequestUpload {
        folder: String,
        name: String,
        size: u64,
    },
    /// Eine Datei ab `offset` holen. `stream` heisst, dass Kino, Radio oder
    /// Bildbetrachter sie direkt lesen und oft mittendrin auflegen (echo-178);
    /// das ist dann kein Abbruch.
    RequestDownload {
        file_id: String,
        offset: u64,
        stream: bool,
    },
    /// Ein Bild fuer den Chat hochladen (echo-166); die Antwort ist ein
    /// `TransferTicket`, dessen `name` die Kennung des Bildes ist. Sichtbar
    /// wird es erst mit dem `SendChat`, das diese Kennung nennt (echo-345).
    /// `ChatScope::Server` lehnt der Server ab (echo-287).
    RequestChatImage {
        scope: ChatScope,
        target: u16,
        size: u64,
        width: u32,
        height: u32,
    },
    /// Das Standbild eines Videos hochladen (echo-386); die Antwort ist ein
    /// `TransferTicket`, dessen `name` die Kennung ist.
    RequestVideoPoster {
        size: u64,
        width: u32,
        height: u32,
    },
    RequestImageDownload {
        archive: ArchiveRef,
        image_id: String,
    },

    // --- Verlauf (echo-182) -------------------------------------------------
    /// Alles nach `after_seq`, zum Nachholen; `ChatHistory::more` sagt, dass
    /// danach noch etwas kommt.
    SyncChat {
        archive: ArchiveRef,
        after_seq: i64,
    },
    /// Reaktion setzen (`on`) oder zuruecknehmen (echo-283).
    React {
        archive: ArchiveRef,
        seq: i64,
        emoji: String,
        on: bool,
    },
    /// Ein eigenes Emoji hochladen (Admins); die Antwort ist ein
    /// `TransferTicket`. Ein vorhandener Name bekommt das neue Bild.
    RequestEmojiUpload {
        name: String,
        size: u64,
        width: u32,
        height: u32,
    },
    DeleteEmoji {
        name: String,
    },
    /// Alle eigenen Emojis: nach dem `Welcome` und nach jeder Aenderung.
    Emojis {
        emojis: Vec<EmojiDto>,
    },
    // --- Timeline (echo-285) ------------------------------------------------
    /// Die Posts vor `before` (0: die neuesten), neueste zuerst.
    LoadPosts {
        before: i64,
    },
    Posts {
        posts: Vec<PostDto>,
        more: bool,
    },
    /// Ein neuer Post; die Antwort `PostCreated` nennt seine Nummer, damit
    /// die Bilder folgen koennen.
    CreatePost {
        text: String,
        /// Der Kanal als Tag (echo-295), 0 ohne.
        channel: u64,
        /// Videos liegen schon im Dateibereich, anders als die Bilder.
        videos: Vec<VideoRefDto>,
    },
    PostCreated {
        id: i64,
    },
    /// Ein Bild an einen eigenen Post oder, mit `comment` ungleich 0, an
    /// einen eigenen Kommentar darunter (echo-293); die Antwort ist ein
    /// `TransferTicket`.
    RequestPostImage {
        post: i64,
        comment: i64,
        size: u64,
        width: u32,
        height: u32,
    },
    /// Die Antwort `CommentCreated` nennt die Nummer, damit Bilder folgen
    /// koennen; der Text darf leer sein, wenn welche folgen.
    CommentPost {
        post: i64,
        text: String,
        videos: Vec<VideoRefDto>,
    },
    CommentCreated {
        id: i64,
    },
    /// Eigene Posts und Kommentare loescht der Autor, fremde ein Admin.
    DeletePost {
        post: i64,
    },
    DeleteComment {
        comment: i64,
    },
    /// Reaktion auf einen Post (`comment` 0) oder einen Kommentar.
    ReactPost {
        post: i64,
        comment: i64,
        emoji: String,
        on: bool,
    },
    /// Ein Post ist neu oder hat sich geaendert; an alle.
    PostChanged {
        post: PostDto,
    },
    PostDeleted {
        post: i64,
    },
    /// Alle Reaktionen einer Nachricht nach einer Aenderung.
    Reactions {
        archive: ArchiveRef,
        seq: i64,
        reactions: Vec<ReactionDto>,
    },
    /// Die Seite direkt vor `before_seq`, beim Hochscrollen.
    LoadHistory {
        archive: ArchiveRef,
        before_seq: i64,
    },
    ChatHistory {
        archive: ArchiveRef,
        messages: Vec<ChatMessageDto>,
        more: bool,
    },
    /// Nach dem `Welcome`: die eigenen privaten Gespraeche zum Nachholen.
    DmConversations {
        conversations: Vec<DmSummary>,
    },

    // --- Tafeln (echo-183) --------------------------------------------------
    ListBoards {
        channel: u64,
    },
    BoardList {
        channel: u64,
        boards: Vec<BoardDto>,
    },
    CreateBoard {
        channel: u64,
        name: String,
    },
    RenameBoard {
        board_id: String,
        name: String,
    },
    DeleteBoard {
        board_id: String,
    },
    BoardsChanged {
        channel: u64,
    },
    /// Eine Tafel ansehen. Antwort ist `BoardSnapshot`; die Formen folgen als
    /// `BoardEdited` mit `by` 0 in Portionen, weil eine volle Tafel groesser
    /// sein kann als eine Nachricht.
    OpenBoard {
        board_id: String,
    },
    BoardSnapshot {
        board_id: String,
        name: String,
        participants: Vec<u16>,
    },
    CloseBoard {
        board_id: String,
    },
    /// Mitmachen oder wieder nur zusehen; erst wer mitmacht, darf zeichnen.
    JoinBoard {
        board_id: String,
        join: bool,
    },
    BoardPresence {
        board_id: String,
        participants: Vec<u16>,
    },
    /// Aenderungen an Formen; das Echo ist `BoardEdited`.
    EditBoard {
        board_id: String,
        changes: Vec<ShapeDto>,
    },
    /// Aenderungen in der Reihenfolge des Servers, auch an den, der sie machte.
    BoardEdited {
        board_id: String,
        by: u16,
        changes: Vec<ShapeDto>,
    },
    /// Wo der eigene Zeiger ist; `laser` zieht eine kurze Spur. Fluechtig.
    BoardPointer {
        board_id: String,
        x: f32,
        y: f32,
        laser: bool,
    },
    BoardPointerMoved {
        board_id: String,
        by: u16,
        x: f32,
        y: f32,
        laser: bool,
    },

    // --- Medien und Daten ---------------------------------------------------
    /// Eine Medienverbindung fuer Radio, Kino oder Bildschirm anmelden
    /// (echo-16, echo-62); die Antwort ist ein `StreamTicket`.
    RequestStream {
        kind: StreamKind,
        title: String,
    },
    /// `stream_id` steht spaeter als Absender in den Rahmen dieses Streams.
    StreamTicket {
        token: String,
        stream_id: u16,
    },
    /// Die erste Nachricht auf einer Medienverbindung, statt `Open`.
    StreamHello {
        token: String,
    },
    /// Die Eintrittskarte fuer die Datenverbindung: einmal gueltig, kurz haltbar.
    TransferTicket {
        token: String,
        name: String,
        size: u64,
        /// Unter welcher Kennung die Datei im Dateibereich steht; beim
        /// Hochladen erst, wenn sie angekommen ist. Bilder haben keine.
        file_id: Option<String>,
    },
    /// Die erste Nachricht auf einer Datenverbindung, statt `Open`. Danach
    /// fliessen auf demselben Stream die reinen Bytes.
    TransferHello {
        token: String,
    },

    // --- Ereignisse des Servers ---------------------------------------------
    ChannelAdded {
        channel: ChannelDto,
    },
    ChannelRemoved {
        channel_id: u64,
    },
    ChannelChanged {
        channel: ChannelDto,
    },
    ClientJoined {
        client: ClientDto,
    },
    ClientLeft {
        client_id: u16,
        reason: LeaveReason,
        detail: Option<String>,
    },
    ClientMoved {
        client_id: u16,
        channel_id: u64,
        invoker_id: u16,
    },
    ClientChanged {
        client: ClientDto,
    },
    StreamStarted {
        stream: StreamDto,
    },
    StreamEnded {
        stream_id: u16,
    },
    /// Bitte um ein Keyframe (echo-83): wer einsteigt oder den Faden verlor,
    /// braucht ein ganzes Bild. Vom Zuschauer an den Server, von dort an den
    /// Besitzer des Streams.
    KeyframeRequest {
        stream_id: u16,
    },
    /// Einem Kino- oder Bildschirm-Stream zuschauen (echo-87); Bilder und
    /// Filmton gehen nur an Zuschauer.
    WatchStream {
        stream_id: u16,
    },
    UnwatchStream {
        stream_id: u16,
    },
    /// Eine neue Nachricht, schon im Archiv. Auch der Absender bekommt sie,
    /// erst damit hat er ihre Nummer.
    ChatEvent {
        archive: ArchiveRef,
        from_id: u16,
        message: ChatMessageDto,
    },
    Poked {
        from_id: u16,
        from_name: String,
        text: String,
    },
    /// Geworfen oder gebannt; die Verbindung schliesst danach.
    Kicked {
        from_server: bool,
        reason: String,
        invoker_id: u16,
        invoker_name: Option<String>,
    },
    /// WatchTogether-Steuerung im gemeinsamen Kino: wer im Kanal ist, darf
    /// steuern, solange der Host es freigibt (echo-383). Der Server prueft
    /// beides und reicht an den Host weiter.
    CinemaControl {
        stream_id: u16,
        command: CinemaCommand,
    },
    /// Vom Server bestaetigte Steueraktion an den Host des Kinostreams.
    CinemaControlEvent {
        stream_id: u16,
        by_name: String,
        command: CinemaCommand,
    },
    /// Filmzustand vom Host an alle Kanalmitglieder (Position, Pause, Spuren).
    CinemaState {
        state: CinemaStateDto,
    },

    // --- Freigaben / Anklopfen (echo-39) ------------------------------------
    /// Client -> Server: wer klopft an / wurde entschieden? Nur Moderation.
    ListApprovals,
    /// Server -> Client: Antwort auf `ListApprovals`.
    ApprovalList {
        entries: Vec<ApprovalDto>,
    },
    /// Client -> Server: einen anklopfenden Schluessel freischalten oder ablehnen.
    DecideApproval {
        fingerprint: String,
        allow: bool,
    },
    /// Server -> Moderation: die Freigabeliste hat sich geaendert, `pending` warten noch.
    ApprovalsChanged {
        pending: u32,
    },

    // --- Profile (echo-372) -------------------------------------------------
    /// Das eigene Profilbild hochladen; die Antwort ist ein `TransferTicket`.
    RequestAvatarUpload {
        size: u64,
        width: u32,
        height: u32,
    },
    /// Farbe und Text des eigenen Profils setzen.
    SetProfile {
        color: Option<[u8; 3]>,
        bio: String,
    },
    /// Eigenes entfernt jeder, Fremdes die Moderation.
    RemoveProfilePart {
        fingerprint: String,
        part: ProfilePart,
    },
    /// Die Antwort ist `Profile`, auch fuer jemanden, der offline ist.
    LoadProfile {
        fingerprint: String,
    },
    Profile {
        profile: ProfileDto,
    },
    /// Nach dem `Welcome`: alle Profilbilder, bei vielen in Portionen.
    Avatars {
        avatars: Vec<AvatarDto>,
    },
    /// Ein Profil hat sich geaendert; an alle. `avatar` ist der neue Stand.
    ProfileChanged {
        fingerprint: String,
        avatar: Option<ChatImageDto>,
    },

    // --- Serverbild (echo-379) ----------------------------------------------
    /// Das Bild des Servers hochladen, mit den Grenzen eines Profilbilds;
    /// die Antwort ist ein `TransferTicket`.
    RequestServerPictureUpload {
        size: u64,
        width: u32,
        height: u32,
    },
    RemoveServerPicture,
    /// Nach dem `Welcome` und nach jeder Aenderung; `None` ohne Bild.
    ServerPicture {
        image: Option<ChatImageDto>,
    },

    // --- Privates Netz (echo-388) -------------------------------------------
    /// Den eigenen Tunnel anmelden; die Antwort ist ein `VpnTicket`.
    RequestVpn,
    /// Die Eintrittskarte und womit der Adapter eingerichtet wird.
    VpnTicket {
        token: String,
        address: Ipv4Addr,
        prefix: u8,
        mtu: u16,
    },
    /// Die erste Nachricht auf einer Tunnelverbindung, statt `Open`. Danach
    /// geht je Datagramm (oder je unidirektionalem Stream) ein IPv4-Paket.
    VpnHello {
        token: String,
    },
}
