//! Die zweite Leitung zum Server (echo-20): eine eigene QUIC-Verbindung nur
//! fuer eine Datei. Sie meldet sich mit der Eintrittskarte an, die der
//! Steuerkanal vorher besorgt hat, schiebt die Bytes und legt wieder auf.
//! Dadurch bremst eine grosse Datei weder Sprache noch Chat.

use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use echo_protocol::{Envelope, Message, Wire, read_message, write_message};
use socket2::{Domain, Protocol, Socket, Type};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

use crate::images::PARTIAL_EXTENSION;
use crate::link_history::{Traffic, TrafficGuard};

/// So lange darf der Aufbau der Datenverbindung dauern.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);

/// So lange darf ein einzelner Leseschritt stocken.
const IDLE_TIMEOUT: Duration = Duration::from_secs(45);

/// Haelt die Verbindung am Leben, auch wenn sie gerade nichts traegt (wer
/// direkt liest, liest erst, wenn er etwas braucht). Weniger als ein Drittel
/// des Timeouts, damit auch ein verlorenes Ping nicht reicht (echo-169).
const KEEP_ALIVE: Duration = Duration::from_secs(10);

/// Im Tunnel haelt das Ping auch die Freigabe im Router offen, damit andere
/// einen jederzeit erreichen.
const TUNNEL_KEEP_ALIVE: Duration = Duration::from_secs(5);

/// Pakete, die in kein Datagramm passen, kommen je auf einem Stream.
const TUNNEL_STREAMS: u32 = 1024;

/// So lange wird nach dem Auflegen gewartet, bis der Server alles gelesen
/// hat; sein Verbindungsabbau verwuerfe sonst die letzte Nachricht (echo-41).
const CLOSE_GRACE: Duration = Duration::from_secs(5);

/// Ein Block, wenn nicht gebremst wird (wie `BulkCopy` im C#-Vorgaenger).
const BLOCK_BYTES: usize = 1024 * 1024;

/// Mit Ratenbegrenzung in kleinen Bloecken, damit das Tempo gleichmaessig
/// bleibt und der Fortschritt nicht in Megabyte-Spruengen kommt (echo-132).
const PACED_BLOCK_BYTES: usize = 64 * 1024;

/// Ein Stream traegt hoechstens ein Fenster je Laufzeit: mit 16 MB gut
/// 100 MB/s bei 150 ms (echo-176). Belegt wird nur, was noch nicht gelesen
/// ist, und gelesen wird sofort.
const STREAM_WINDOW_BYTES: u32 = 16 * 1024 * 1024;
const CONNECTION_WINDOW_BYTES: u32 = 32 * 1024 * 1024;
/// Kernel-UDP-Puffer fuer Client-Sockets: Windows vergibt sonst nur 64 KB,
/// womit ein einzelnes 1080p-Keyframe (100-300 KB) direkt im Kernel tropft.
const UDP_SOCKET_BUFFER_BYTES: usize = 4 * 1024 * 1024;
/// Start-CWND fuer BBR (128 KB statt 12 KB), damit Video sofort anlaeuft.
const BBR_INITIAL_WINDOW_BYTES: u64 = 128 * 1024;
/// Realistische Start-RTT statt 333 ms RFC-Vorgabe fuer schnelles BBR-Pacing.
pub(super) const INITIAL_RTT: Duration = Duration::from_millis(40);
/// Grosszuegige Datagramm-Puffer fuer Sprache und Begleitton.
pub(super) const DATAGRAM_BUFFER_BYTES: usize = 256 * 1024;

/// BBR-Staukontrolle mit groesserem Startfenster fuer Live-Video.
pub(super) fn bbr_config() -> Arc<quinn::congestion::BbrConfig> {
    let mut cfg = quinn::congestion::BbrConfig::default();
    cfg.initial_window(BBR_INITIAL_WINDOW_BYTES);
    Arc::new(cfg)
}

/// Bindet einen UDP-Socket in der Adressfamilie von `target` mit 4-MB-Kernel-
/// Puffern (best-effort, falls das OS eine kleinere Grenze setzt).
pub(super) fn bind_udp_socket(target: SocketAddr) -> std::io::Result<std::net::UdpSocket> {
    let bind: SocketAddr = if target.is_ipv4() {
        (Ipv4Addr::UNSPECIFIED, 0).into()
    } else {
        (Ipv6Addr::UNSPECIFIED, 0).into()
    };
    let socket = Socket::new(Domain::for_address(bind), Type::DGRAM, Some(Protocol::UDP))?;
    let _ = socket.set_recv_buffer_size(UDP_SOCKET_BUFFER_BYTES);
    let _ = socket.set_send_buffer_size(UDP_SOCKET_BUFFER_BYTES);
    socket.bind(&bind.into())?;
    Ok(socket.into())
}

/// Transportprofil einer Nebenverbindung: Dateitransfer optimiert auf
/// Durchsatz, Live-Video auf geringe Pufferlatenz und BBR.
#[derive(Debug, Clone, Copy)]
pub(super) enum DataProfile {
    Bulk,
    LiveMedia {
        send_window: u64,
    },
    /// Pakete des privaten Netzes: klein, eilig und in beide Richtungen.
    Tunnel,
}

/// Was bei einer Uebertragung schiefgehen kann. Der Text ist Englisch und
/// fuer Logs; die Oberflaeche setzt die Variante in Worte (echo-326).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TransferError {
    #[error("not connected")]
    NotConnected,
    /// Die Anfrage nach dem Ticket scheiterte.
    #[error("{0}")]
    Request(crate::RequestError),
    /// Der Server lehnt die Datenverbindung ab, mit seinem Grund.
    #[error("refused: {}", .0.as_deref().unwrap_or("no reason"))]
    Refused(Option<String>),
    /// Der Server antwortete auf die Datenverbindung nicht mit einer Quittung.
    #[error("the server did not accept the transfer")]
    NotAccepted,
    /// Das Archiv hat keine Form, in der der Server es kennt.
    #[error("no archive")]
    NoArchive,
    #[error("cancelled")]
    Cancelled,
    #[error("the transfer stalled for too long")]
    Stalled,
    #[error("the transfer broke off")]
    Truncated,
    /// Die Datenleitung muss denselben Host-Schluessel zeigen wie der
    /// Steuerkanal, sonst redet da jemand anderes.
    #[error("the data connection shows another host key")]
    WrongHost,
    #[error("the file no longer exists")]
    MissingFile,
    #[error("the image no longer exists")]
    MissingImage,
    #[error("not an image (allowed are PNG, JPEG, GIF, WebP and BMP)")]
    NotAnImage,
    /// Ein Fehler der Platte, mit dem Text des Systems.
    #[error("{0}")]
    Io(String),
    #[error("QUIC: {0}")]
    Quic(String),
}

impl From<std::io::Error> for TransferError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error.to_string())
    }
}

impl From<tokio::time::error::Elapsed> for TransferError {
    fn from(_: tokio::time::error::Elapsed) -> Self {
        Self::Stalled
    }
}

impl From<echo_protocol::ProtocolError> for TransferError {
    fn from(error: echo_protocol::ProtocolError) -> Self {
        Self::Quic(error.to_string())
    }
}

fn quic(error: impl std::fmt::Display) -> TransferError {
    TransferError::Quic(error.to_string())
}

/// Wie weit eine Uebertragung ist, und der Knopf zum Abbrechen. Die
/// Oberflaeche liest je Frame; geschrieben wird vom Netzwerk.
#[derive(Debug, Default)]
pub struct TransferProgress {
    done: AtomicU64,
    total: AtomicU64,
    cancel: CancellationToken,
}

impl TransferProgress {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn done(&self) -> u64 {
        self.done.load(Ordering::Relaxed)
    }

    /// 0, solange die Groesse noch nicht feststeht.
    #[must_use]
    pub fn total(&self) -> u64 {
        self.total.load(Ordering::Relaxed)
    }

    /// Bricht ab; die Uebertragung endet mit [`TransferError::Cancelled`].
    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    fn start(&self, total: u64) {
        self.total.store(total, Ordering::Relaxed);
        self.done.store(0, Ordering::Relaxed);
    }

    fn advance(&self, done: u64) {
        self.done.store(done, Ordering::Relaxed);
    }
}

/// Wohin die Datenleitung geht und welchen Host-Schluessel sie erwartet.
#[derive(Debug, Clone)]
pub(super) struct DataTarget {
    pub(super) address: SocketAddr,
    pub(super) host: String,
    pub(super) fingerprint: String,
    /// Hier zaehlen die Bytes der Leitung mit.
    pub(super) traffic: Arc<Traffic>,
}

/// Eine angemeldete Daten- oder Medienverbindung.
pub(super) struct DataLink {
    // Haelt den Endpunkt am Leben, solange die Verbindung laeuft.
    _endpoint: quinn::Endpoint,
    pub(super) connection: quinn::Connection,
    send: quinn::SendStream,
    recv: quinn::RecvStream,
    _counted: TrafficGuard,
}

impl DataLink {
    /// Verbindung aufbauen und die Eintrittskarte einloesen.
    async fn open(target: &DataTarget, token: &str) -> Result<Self, TransferError> {
        let hello = Message::TransferHello {
            token: token.to_owned(),
        };
        Self::open_with(target, hello, DataProfile::Bulk).await
    }

    /// Verbindung aufbauen und mit `hello` anmelden; `refused` ist der
    /// Text, wenn der Server etwas anderes als eine Quittung schickt.
    pub(super) async fn open_with(
        target: &DataTarget,
        hello: Message,
        profile: DataProfile,
    ) -> Result<Self, TransferError> {
        let endpoint = data_endpoint(target.address, profile)?;
        let connecting = endpoint
            .connect(target.address, &target.host)
            .map_err(quic)?;
        let connection = tokio::time::timeout(HANDSHAKE_TIMEOUT, connecting)
            .await?
            .map_err(quic)?;
        if echo_quic::server_fingerprint(&connection).as_deref() != Some(&target.fingerprint) {
            connection.close(0u32.into(), b"");
            return Err(TransferError::WrongHost);
        }
        let (mut send, recv) = connection.open_bi().await.map_err(quic)?;
        let hello = Envelope {
            request_id: 1,
            message: hello,
        };
        write_message(&mut send, &hello).await?;
        let mut link = Self {
            _endpoint: endpoint,
            _counted: target.traffic.count(&connection),
            connection,
            send,
            recv,
        };
        link.expect_ok().await?;
        Ok(link)
    }

    /// Die Quittung des Servers; eine Ablehnung wird zum Fehler mit seinem Grund.
    async fn expect_ok(&mut self) -> Result<(), TransferError> {
        let answer = tokio::time::timeout(HANDSHAKE_TIMEOUT, read_message(&mut self.recv))
            .await??
            .ok_or(TransferError::Truncated)?;
        match answer.message {
            Message::Reply { ok: true, .. } => Ok(()),
            Message::Reply { ok: false, error } => Err(TransferError::Refused(error)),
            _ => Err(TransferError::NotAccepted),
        }
    }

    /// Erst wenn alles da ist, wird die eigene Seite geschlossen: daran
    /// erkennt der Server, dass er auflegen darf.
    async fn hang_up(mut self) {
        let _ = self.send.finish();
        let _ = tokio::time::timeout(CLOSE_GRACE, self.send.stopped()).await;
        self.connection.close(0u32.into(), b"");
    }
}

/// Ein eigener Endpunkt je Daten- oder Medienverbindung; so wartet das
/// Trennen des Steuerkanals nicht auf eine laufende Uebertragung.
fn data_endpoint(
    target: SocketAddr,
    profile: DataProfile,
) -> Result<quinn::Endpoint, TransferError> {
    let socket = bind_udp_socket(target)?;
    let endpoint_config = echo_quic::endpoint_config().map_err(quic)?;
    let mut endpoint =
        quinn::Endpoint::new(endpoint_config, None, socket, Arc::new(quinn::TokioRuntime))?;
    let mut config = echo_quic::client_config(Wire::ALPN).map_err(quic)?;
    let mut transport = quinn::TransportConfig::default();
    transport
        .max_idle_timeout(quinn::IdleTimeout::try_from(IDLE_TIMEOUT).ok())
        .keep_alive_interval(Some(KEEP_ALIVE))
        .stream_receive_window(STREAM_WINDOW_BYTES.into())
        .receive_window(CONNECTION_WINDOW_BYTES.into())
        .max_concurrent_bidi_streams(0u32.into())
        .max_concurrent_uni_streams(0u32.into());
    match profile {
        DataProfile::Bulk => {}
        DataProfile::LiveMedia { send_window } => {
            live_transport(&mut transport).send_window(send_window);
        }
        DataProfile::Tunnel => {
            live_transport(&mut transport)
                .max_concurrent_uni_streams(TUNNEL_STREAMS.into())
                // Sonst kappt die Gegenseite einen Tunnel, in dem gerade
                // niemand spielt.
                .keep_alive_interval(Some(TUNNEL_KEEP_ALIVE));
        }
    }
    config.transport_config(Arc::new(transport));
    endpoint.set_default_client_config(config);
    Ok(endpoint)
}

/// Kleine Puffer, zuegiger Start und BBR fuer alles, was sofort ankommen soll.
fn live_transport(transport: &mut quinn::TransportConfig) -> &mut quinn::TransportConfig {
    transport
        .initial_rtt(INITIAL_RTT)
        .datagram_receive_buffer_size(Some(DATAGRAM_BUFFER_BYTES))
        .datagram_send_buffer_size(DATAGRAM_BUFFER_BYTES)
        .congestion_controller_factory(bbr_config())
}

/// Laedt `path` hoch. `bytes_per_second` begrenzt die Geschwindigkeit
/// (echo-132); gefragt wird je Block, so wirkt eine neue Einstellung auch
/// mitten im Hochladen. 0 ist unbegrenzt.
pub(super) async fn upload(
    target: &DataTarget,
    token: &str,
    path: &Path,
    progress: &TransferProgress,
    bytes_per_second: &AtomicU64,
) -> Result<(), TransferError> {
    let mut file = tokio::fs::File::open(path).await?;
    let size = file.metadata().await?.len();
    progress.start(size);
    let mut link = DataLink::open(target, token).await?;
    let mut pace = Pace::new(Instant::now());
    let mut buffer = vec![0u8; BLOCK_BYTES];
    let mut done: u64 = 0;
    while done < size {
        let rate = bytes_per_second.load(Ordering::Relaxed);
        let block = if rate > 0 {
            PACED_BLOCK_BYTES
        } else {
            BLOCK_BYTES
        };
        let wanted = usize::try_from(size - done).unwrap_or(block).min(block);
        let read = file.read(&mut buffer[..wanted]).await?;
        if read == 0 {
            return Err(TransferError::Truncated);
        }
        cancellable(progress, link.send.write_all(&buffer[..read]))
            .await?
            .map_err(quic)?;
        done += read as u64;
        progress.advance(done);
        if let Some(wait) = pace.wait(read as u64, rate, Instant::now()) {
            cancellable(progress, tokio::time::sleep(wait)).await?;
        }
    }
    let finished = cancellable(progress, link.expect_ok()).await?;
    link.hang_up().await;
    finished
}

/// Laedt in eine Datei neben dem Ziel und benennt erst am Ende um, damit
/// ein Abbruch keine halbe Datei hinterlaesst, die fertig aussieht.
pub(super) async fn download(
    target: &DataTarget,
    token: &str,
    path: &Path,
    size: u64,
    progress: &TransferProgress,
) -> Result<(), TransferError> {
    progress.start(size);
    let mut link = DataLink::open(target, token).await?;
    let partial = partial_path(path);
    let received = receive_into(&mut link, &partial, size, progress).await;
    if let Err(error) = received {
        let _ = tokio::fs::remove_file(&partial).await;
        return Err(error);
    }
    tokio::fs::rename(&partial, path).await?;
    link.hang_up().await;
    Ok(())
}

async fn receive_into(
    link: &mut DataLink,
    partial: &Path,
    size: u64,
    progress: &TransferProgress,
) -> Result<(), TransferError> {
    let mut file = tokio::fs::File::create(partial).await?;
    let mut done: u64 = 0;
    while done < size {
        let left = usize::try_from(size - done)
            .unwrap_or(BLOCK_BYTES)
            .min(BLOCK_BYTES);
        let chunk = cancellable(
            progress,
            tokio::time::timeout(IDLE_TIMEOUT, link.recv.read_chunk(left, true)),
        )
        .await??
        .map_err(quic)?
        .ok_or(TransferError::Truncated)?;
        file.write_all(&chunk.bytes).await?;
        done += chunk.bytes.len() as u64;
        progress.advance(done);
    }
    file.flush().await?;
    Ok(())
}

fn partial_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(".");
    name.push(PARTIAL_EXTENSION);
    path.with_file_name(name)
}

/// Bricht ab, sobald der Nutzer abbricht.
async fn cancellable<T>(
    progress: &TransferProgress,
    work: impl Future<Output = T>,
) -> Result<T, TransferError> {
    tokio::select! {
        () = progress.cancel.cancelled() => Err(TransferError::Cancelled),
        result = work => Ok(result),
    }
}

/// Oeffnet die Datenverbindung zum Lesen (echo-178): die Bytes kommen, so
/// wie der Aufrufer sie liest, statt in eine Datei.
pub(super) async fn open_read(
    target: &DataTarget,
    token: &str,
    length: u64,
) -> Result<RemoteRead, TransferError> {
    let link = DataLink::open(target, token).await?;
    Ok(RemoteRead {
        link: Some(link),
        length,
        read: 0,
    })
}

/// Die Bytes einer Datei auf dem Server ab einer Stelle, nur vorwaerts.
/// Wer alles gelesen hat, legt sauber auf; wer vorher fallen laesst, bricht
/// den Stream ab — beim Springen im Film ist das kein Fehler.
#[derive(Debug)]
pub struct RemoteRead {
    link: Option<DataLink>,
    length: u64,
    read: u64,
}

impl std::fmt::Debug for DataLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DataLink")
            .field("remote", &self.connection.remote_address())
            .finish_non_exhaustive()
    }
}

impl RemoteRead {
    /// So viele Bytes kommen insgesamt, ab der Stelle, an der gelesen wurde.
    #[must_use]
    pub fn len(&self) -> u64 {
        self.length
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.length == 0
    }

    /// So viele davon sind gelesen.
    #[must_use]
    pub fn position(&self) -> u64 {
        self.read
    }

    /// Liest hoechstens `buffer.len()` Bytes; 0 heisst Ende.
    pub async fn read(&mut self, buffer: &mut [u8]) -> Result<usize, TransferError> {
        // Nie ueber das Ende hinaus: das letzte Lesen wartete sonst auf das
        // Ende des Streams, das der Server erst nach dem Auflegen schickt.
        let remaining = usize::try_from(self.length - self.read).unwrap_or(usize::MAX);
        let wanted = buffer.len().min(remaining);
        let Some(link) = self.link.as_mut() else {
            return Ok(0);
        };
        if wanted == 0 {
            return Ok(0);
        }
        let read = tokio::time::timeout(IDLE_TIMEOUT, link.recv.read(&mut buffer[..wanted]))
            .await?
            .map_err(quic)?;
        match read {
            Some(read) => {
                self.read += read as u64;
                Ok(read)
            }
            None => Err(TransferError::Truncated),
        }
    }

    /// Legt auf; ohne Aufruf tut das das Fallenlassen, nur ohne zu warten.
    pub async fn close(mut self) {
        if let Some(link) = self.link.take() {
            if self.read >= self.length {
                link.hang_up().await;
            } else {
                abort(link);
            }
        }
    }
}

impl Drop for RemoteRead {
    fn drop(&mut self) {
        if let Some(mut link) = self.link.take() {
            if self.read >= self.length {
                let _ = link.send.finish();
            }
            abort(link);
        }
    }
}

fn abort(mut link: DataLink) {
    let _ = link.recv.stop(0u32.into());
    link.connection.close(0u32.into(), b"");
}

/// Haelt eine Rate ein (echo-132): nach jedem Block wird so lange gewartet,
/// bis die Bytes seit dem Anfang zur Rate passen. Aendert sich die Rate,
/// zaehlt es von da an neu, sonst gaebe es einen Schwall oder eine lange
/// Pause.
#[derive(Debug)]
pub(super) struct Pace {
    since: Instant,
    rate: u64,
    bytes: u64,
}

impl Pace {
    pub(super) fn new(now: Instant) -> Self {
        Self {
            since: now,
            rate: 0,
            bytes: 0,
        }
    }

    /// Wie lange nach `bytes` weiteren Bytes zu warten ist; `None` heisst
    /// gar nicht.
    #[allow(clippy::cast_precision_loss)]
    pub(super) fn wait(
        &mut self,
        bytes: u64,
        bytes_per_second: u64,
        now: Instant,
    ) -> Option<Duration> {
        if bytes_per_second != self.rate {
            self.rate = bytes_per_second;
            self.bytes = 0;
            self.since = now;
        }
        if self.rate == 0 {
            return None;
        }
        self.bytes += bytes;
        let due = Duration::from_secs_f64(self.bytes as f64 / self.rate as f64);
        due.checked_sub(now.saturating_duration_since(self.since))
            .filter(|ahead| !ahead.is_zero())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MEGABYTE_PER_SECOND: u64 = 1_000_000;

    #[test]
    fn without_a_limit_nothing_waits() {
        let mut pace = Pace::new(Instant::now());
        assert_eq!(pace.wait(10 * MEGABYTE_PER_SECOND, 0, Instant::now()), None);
    }

    #[test]
    fn the_bytes_wait_for_their_time() {
        let start = Instant::now();
        let mut pace = Pace::new(start);
        let wait = pace.wait(MEGABYTE_PER_SECOND / 2, MEGABYTE_PER_SECOND, start);
        assert_eq!(wait, Some(Duration::from_millis(500)));
        // Was schon vergangen ist, zaehlt mit.
        let later = pace.wait(
            MEGABYTE_PER_SECOND / 2,
            MEGABYTE_PER_SECOND,
            start + Duration::from_millis(900),
        );
        assert_eq!(later, Some(Duration::from_millis(100)));
        assert_eq!(
            pace.wait(0, MEGABYTE_PER_SECOND, start + Duration::from_secs(5)),
            None
        );
    }

    #[test]
    fn a_new_limit_starts_counting_again() {
        let start = Instant::now();
        let mut pace = Pace::new(start);
        let _ = pace.wait(10 * MEGABYTE_PER_SECOND, MEGABYTE_PER_SECOND, start);
        let wait = pace
            .wait(MEGABYTE_PER_SECOND / 10, 10 * MEGABYTE_PER_SECOND, start)
            .unwrap();
        assert!(wait.abs_diff(Duration::from_millis(10)) < Duration::from_micros(1));
    }

    #[test]
    fn progress_counts_and_cancels() {
        let progress = TransferProgress::new();
        progress.start(10);
        progress.advance(4);
        assert_eq!((progress.done(), progress.total()), (4, 10));
        assert!(!progress.is_cancelled());
        progress.cancel();
        assert!(progress.is_cancelled());
    }

    #[test]
    fn partial_downloads_sit_next_to_their_target() {
        assert_eq!(
            partial_path(Path::new("a/film.mkv")),
            Path::new("a/film.mkv.part")
        );
    }

    #[test]
    fn errors_read_like_the_server_meant_them() {
        assert_eq!(
            TransferError::Refused(Some("full".into())).to_string(),
            "refused: full"
        );
        assert_eq!(
            TransferError::from(std::io::Error::other("disk full")).to_string(),
            "disk full"
        );
        assert!(TransferError::NotAnImage.to_string().contains("PNG"));
    }
}
