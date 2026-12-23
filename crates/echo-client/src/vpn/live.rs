//! Der echte Tunnel: holt die Eintrittskarte, laesst den Prozess mit dem
//! Adapter ihn aufbauen und baut ihn nach einem Abbruch neu auf, solange er
//! eingeschaltet ist.
//!
//! Der Prozess bleibt nach dem Ausschalten bis zum Ende von echo stehen,
//! damit Windows nur einmal nach den Rechten fragt.

use std::pin::Pin;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use echo_core::{Session, VpnTicket};
use echo_devices::DeviceError;
use echo_devices::tunnel::{Network, local_networks};
use parking_lot::Mutex;
use rust_i18n::t;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::wire::{Command, Down, News, Reader, Report, write};
use super::{Vpn, VpnState};
use crate::voice::WakeCell;

/// So lange nach einem Abbruch, bis der Tunnel neu aufgebaut wird.
const RETRY_PAUSE: Duration = Duration::from_secs(3);

/// Das Praefix, das nur eine Adresse meint.
const SINGLE_HOST: u8 = 32;

/// Was eine Pipe koennen muss.
trait Stream: AsyncRead + AsyncWrite + Send + Unpin {}
impl<S: AsyncRead + AsyncWrite + Send + Unpin> Stream for S {}

type Launching = Pin<Box<dyn Future<Output = Result<Box<dyn Stream>, DeviceError>> + Send>>;
/// Startet den Prozess mit dem Adapter und liefert die Leitung zu ihm.
type Launch = dyn Fn() -> Launching + Send + Sync;

#[cfg(windows)]
fn launch() -> Launching {
    Box::pin(async {
        let pipe = super::elevated::launch().await?;
        Ok(Box::new(pipe) as Box<dyn Stream>)
    })
}

#[cfg(not(windows))]
fn launch() -> Launching {
    Box::pin(async { Err(DeviceError::Unsupported) })
}

/// Die Leitung zum laufenden Prozess.
struct Helper {
    commands: tokio::sync::mpsc::UnboundedSender<Command>,
    reports: Reader<tokio::io::ReadHalf<Box<dyn Stream>>>,
    run: u32,
}

impl Helper {
    fn new(stream: Box<dyn Stream>) -> Self {
        let (read, mut to_helper) = tokio::io::split(stream);
        let (commands, mut waiting) = tokio::sync::mpsc::unbounded_channel();
        // Ein eigener Task schreibt, damit ein Abbruch keine Zeile zerteilt.
        // Er endet mit dem `Sender` und schliesst damit die Leitung.
        tokio::spawn(async move {
            while let Some(command) = waiting.recv().await {
                if write(&mut to_helper, &command).await.is_err() {
                    return;
                }
            }
        });
        Self {
            commands,
            reports: Reader::new(read),
            run: 0,
        }
    }

    fn open(&mut self, ticket: VpnTicket) {
        self.run += 1;
        let run = self.run;
        let _ = self.commands.send(Command::Open { run, ticket });
    }

    fn close(&self) {
        let _ = self.commands.send(Command::Close);
    }

    /// Die naechste Meldung zum laufenden Auftrag; `None`, wenn der Prozess
    /// weg ist.
    async fn news(&mut self) -> Option<News> {
        loop {
            let report: Report = self.reports.next().await?;
            if report.run == self.run {
                return Some(report.news);
            }
        }
    }
}

/// Was die Aufgabe im Hintergrund und die Oberflaeche teilen.
struct Shared {
    session: Session,
    wake: Arc<WakeCell>,
    state: Mutex<VpnState>,
    errors: mpsc::Sender<String>,
    launch: Box<Launch>,
    retry_pause: Duration,
    /// Gehoert der Aufgabe, die gerade den Tunnel haelt; die naechste wartet
    /// hier, bis die vorige aufgeraeumt hat.
    helper: tokio::sync::Mutex<Option<Helper>>,
}

impl Shared {
    /// Aendert den Zustand, ausser inzwischen wurde ausgeschaltet.
    fn set(&self, state: VpnState, stopped: &CancellationToken) {
        {
            let mut current = self.state.lock();
            if stopped.is_cancelled() {
                return;
            }
            *current = state;
        }
        self.wake.wake();
    }

    async fn run(&self, min: Duration, stopped: &CancellationToken) {
        let shown_until = Instant::now() + min;
        let mut helper = self.helper.lock().await;
        let result = tokio::select! {
            () = stopped.cancelled() => Ok(()),
            result = self.keep_up(&mut helper, shown_until, stopped) => result,
        };
        if let Some(helper) = helper.as_ref() {
            helper.close();
        }
        if let Err(error) = result {
            tokio::time::sleep_until(shown_until).await;
            if !stopped.is_cancelled() {
                let _ = self.errors.send(error);
            }
        }
        self.set(VpnState::Off, stopped);
    }

    /// Haelt den Tunnel, bis es nicht mehr geht. Beim ersten Mal ist jeder
    /// Fehler das Ende; stand er schon, wird er neu aufgebaut.
    async fn keep_up(
        &self,
        helper: &mut Option<Helper>,
        shown_until: Instant,
        stopped: &CancellationToken,
    ) -> Result<(), String> {
        let mut was_up = false;
        loop {
            let ticket = self
                .session
                .request_vpn()
                .await
                .map_err(|e| crate::texts::request_error(&e))?;
            if let Some(network) = conflict(&ticket, &local_networks()) {
                return Err(conflict_text(&ticket, network));
            }
            let link = self.helper(helper).await?;
            link.open(ticket);
            let down = loop {
                match link.news().await {
                    Some(News::Up) => {
                        was_up = true;
                        tokio::time::sleep_until(shown_until).await;
                        self.set(VpnState::On, stopped);
                    }
                    Some(News::Down(down)) => break down,
                    None => {
                        *helper = None;
                        return Err(t!("vpn.helper_gone").into_owned());
                    }
                }
            };
            if !was_up || !matches!(down, Down::Connection(_)) {
                return Err(down_text(&down));
            }
            self.set(VpnState::Starting, stopped);
            tokio::time::sleep(self.retry_pause).await;
        }
    }

    /// Der laufende Prozess, sonst ein neuer.
    async fn helper<'a>(&self, slot: &'a mut Option<Helper>) -> Result<&'a mut Helper, String> {
        // Der schreibende Task endet mit dem Prozess.
        if slot.as_ref().is_some_and(|h| h.commands.is_closed()) {
            *slot = None;
        }
        if slot.is_none() {
            let stream = (self.launch)().await.map_err(|e| launch_text(&e))?;
            return Ok(slot.insert(Helper::new(stream)));
        }
        slot.as_mut()
            .ok_or_else(|| t!("vpn.helper_gone").into_owned())
    }
}

/// Das Netz des Rechners, das dem privaten in die Quere kaeme. Auch der
/// Server selbst darf nicht darin liegen, sonst liefe der Tunnel in sich.
fn conflict(ticket: &VpnTicket, local: &[Network]) -> Option<Network> {
    let private = Network::new(ticket.address, ticket.prefix);
    let server = match ticket.server.ip() {
        std::net::IpAddr::V4(address) => Some(Network::new(address, SINGLE_HOST)),
        std::net::IpAddr::V6(address) => address
            .to_ipv4_mapped()
            .map(|address| Network::new(address, SINGLE_HOST)),
    };
    local
        .iter()
        .copied()
        .chain(server)
        .find(|network| private.overlaps(*network))
}

fn conflict_text(ticket: &VpnTicket, network: Network) -> String {
    t!(
        "vpn.conflict",
        own = network.address,
        private = ticket.address
    )
    .into_owned()
}

fn down_text(down: &Down) -> String {
    match down {
        Down::Replaced => t!("vpn.replaced"),
        Down::Connection(detail) => t!("vpn.connection_failed", detail = detail),
        Down::Adapter(detail) => t!("vpn.adapter_failed", detail = detail),
    }
    .into_owned()
}

fn launch_text(error: &DeviceError) -> String {
    match error {
        DeviceError::Timeout => t!("vpn.helper_gone").into_owned(),
        error => crate::texts::device_error(error),
    }
}

/// Der eigene Tunnel an der Session.
pub struct LiveVpn {
    shared: Arc<Shared>,
    runtime: tokio::runtime::Handle,
    /// Schaltet die laufende Aufgabe ab.
    running: Option<CancellationToken>,
    error_inbox: mpsc::Receiver<String>,
}

impl std::fmt::Debug for LiveVpn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveVpn")
            .field("state", &self.state())
            .finish_non_exhaustive()
    }
}

impl LiveVpn {
    #[must_use]
    pub fn new(session: Session, runtime: tokio::runtime::Handle, wake: Arc<WakeCell>) -> Self {
        Self::with_launch(session, runtime, wake, Box::new(launch), RETRY_PAUSE)
    }

    fn with_launch(
        session: Session,
        runtime: tokio::runtime::Handle,
        wake: Arc<WakeCell>,
        launch: Box<Launch>,
        retry_pause: Duration,
    ) -> Self {
        let (errors, error_inbox) = mpsc::channel();
        Self {
            shared: Arc::new(Shared {
                session,
                wake,
                state: Mutex::default(),
                errors,
                launch,
                retry_pause,
                helper: tokio::sync::Mutex::new(None),
            }),
            runtime,
            running: None,
            error_inbox,
        }
    }
}

impl Vpn for LiveVpn {
    fn supported(&self) -> bool {
        cfg!(windows)
    }

    fn state(&self) -> VpnState {
        *self.shared.state.lock()
    }

    fn start(&mut self, min: Duration) {
        if self.state() != VpnState::Off {
            return;
        }
        let stopped = CancellationToken::new();
        self.running = Some(stopped.clone());
        *self.shared.state.lock() = VpnState::Starting;
        let shared = Arc::clone(&self.shared);
        self.runtime
            .spawn(async move { shared.run(min, &stopped).await });
    }

    fn stop(&mut self) {
        if let Some(running) = self.running.take() {
            running.cancel();
        }
        *self.shared.state.lock() = VpnState::Off;
    }

    fn poll(&mut self) -> Option<String> {
        self.error_inbox.try_recv().ok()
    }
}

impl Drop for LiveVpn {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::net::{Ipv4Addr, SocketAddr};
    use std::sync::atomic::{AtomicUsize, Ordering};

    use echo_core::{ConnectOptions, PacketDevice, SessionConfig};
    use echo_protocol::Identity;
    use echo_server::{EchoServer, ServerOptions, ServerPaths, ServerSettings};
    use echo_storage::ClientDatabase;
    use tempfile::TempDir;

    use super::super::helper;
    use super::*;

    const TIMEOUT: Duration = Duration::from_secs(10);
    const PIPE: usize = 4096;
    const SOON: Duration = Duration::from_millis(10);

    /// Was mit dem Adapter geschah, der Reihe nach.
    type Handling = Arc<Mutex<Vec<&'static str>>>;

    /// Ein Adapter, an dem nichts passiert.
    struct IdleDevice(Handling);

    impl helper::Pluggable for IdleDevice {
        fn plug_in(&self, _ticket: &VpnTicket) -> Result<(), DeviceError> {
            self.0.lock().push("plug in");
            Ok(())
        }

        fn unplug(&self) -> Result<(), DeviceError> {
            self.0.lock().push("unplug");
            Ok(())
        }
    }

    impl PacketDevice for IdleDevice {
        async fn receive(&self, _buffer: &mut [u8]) -> io::Result<usize> {
            std::future::pending().await
        }

        fn send(&self, _packet: &[u8]) -> impl Future<Output = io::Result<()>> + Send {
            std::future::ready(Ok(()))
        }
    }

    struct Fixture {
        server: EchoServer,
        dir: TempDir,
        identity: Arc<Identity>,
    }

    impl Fixture {
        fn new() -> Self {
            crate::locale::german_for_tests();
            let dir = TempDir::new().unwrap();
            let paths = ServerPaths::new(Some(dir.path().join("server"))).unwrap();
            let options = ServerOptions {
                bind: Some(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))),
                idle_timeout: TIMEOUT,
            };
            let settings = ServerSettings {
                vpn_subnet: Some("10.231.0.0/16".parse().unwrap()),
                ..ServerSettings::default()
            };
            let log = Arc::new(|_: &str| {});
            Self {
                server: EchoServer::start(&paths, Some(settings), &options, log).unwrap(),
                dir,
                identity: Arc::new(Identity::generate().unwrap()),
            }
        }

        /// Eine Session; alle haben denselben Schluessel.
        async fn session(&self, name: &str) -> Session {
            let db = ClientDatabase::open(&self.dir.path().join(format!("{name}.sqlite"))).unwrap();
            let session = Session::new(SessionConfig {
                identity: Arc::clone(&self.identity),
                client_db: Arc::new(db),
                mirror_root: None,
                image_cache: None,
            });
            let address = self.server.local_addr().unwrap().to_string();
            session
                .connect(ConnectOptions::new(&address, name))
                .await
                .unwrap();
            session
        }
    }

    fn vpn(session: &Session, launch: Box<Launch>) -> LiveVpn {
        let runtime = tokio::runtime::Handle::current();
        LiveVpn::with_launch(session.clone(), runtime, WakeCell::new(), launch, SOON)
    }

    /// Startet den Hilfsprozess als Task und zaehlt die Starts.
    fn in_process(starts: &Arc<AtomicUsize>) -> Box<Launch> {
        in_process_with(starts, &Handling::default())
    }

    fn in_process_with(starts: &Arc<AtomicUsize>, handling: &Handling) -> Box<Launch> {
        let starts = Arc::clone(starts);
        let handling = Arc::clone(handling);
        Box::new(move || {
            starts.fetch_add(1, Ordering::Relaxed);
            let (ours, theirs) = tokio::io::duplex(PIPE);
            let handling = Arc::clone(&handling);
            tokio::spawn(helper::serve(theirs, move |_| {
                handling.lock().push("create");
                Ok(IdleDevice(Arc::clone(&handling)))
            }));
            Box::pin(async { Ok(Box::new(ours) as Box<dyn Stream>) })
        })
    }

    async fn reaches(vpn: &LiveVpn, state: VpnState) {
        let waiting = async {
            while vpn.state() != state {
                tokio::time::sleep(SOON).await;
            }
        };
        tokio::time::timeout(TIMEOUT, waiting).await.unwrap();
    }

    async fn online(session: &Session, expected: bool) {
        let active = || {
            let snapshot = session.snapshot();
            snapshot
                .me()
                .and_then(|me| me.vpn)
                .is_some_and(|v| v.active)
        };
        let waiting = async {
            while active() != expected {
                tokio::time::sleep(SOON).await;
            }
        };
        tokio::time::timeout(TIMEOUT, waiting).await.unwrap();
    }

    #[tokio::test]
    async fn switching_on_and_off_asks_for_rights_only_once() {
        let fixture = Fixture::new();
        let session = fixture.session("Alice").await;
        let starts = Arc::default();
        let mut vpn = vpn(&session, in_process(&starts));
        for _ in 0..2 {
            vpn.start(Duration::ZERO);
            assert_eq!(vpn.state(), VpnState::Starting);
            reaches(&vpn, VpnState::On).await;
            online(&session, true).await;
            vpn.stop();
            assert_eq!(vpn.state(), VpnState::Off);
            online(&session, false).await;
        }
        assert_eq!(starts.load(Ordering::Relaxed), 1);
        assert_eq!(vpn.poll(), None);
    }

    #[tokio::test]
    async fn connecting_to_the_server_again_keeps_the_adapter() {
        let fixture = Fixture::new();
        let session = fixture.session("Alice").await;
        let handling = Handling::default();
        let mut vpn = vpn(&session, in_process_with(&Arc::default(), &handling));
        vpn.start(Duration::ZERO);
        reaches(&vpn, VpnState::On).await;

        vpn.stop();
        session.disconnect().await;
        let address = fixture.server.local_addr().unwrap().to_string();
        session
            .connect(ConnectOptions::new(&address, "Alice"))
            .await
            .unwrap();
        vpn.start(Duration::ZERO);
        reaches(&vpn, VpnState::On).await;
        online(&session, true).await;
        assert_eq!(*handling.lock(), ["create", "unplug", "plug in"]);
        assert_eq!(vpn.poll(), None);
    }

    #[tokio::test]
    async fn starting_is_visible_for_a_moment() {
        const MIN: Duration = Duration::from_millis(400);
        let fixture = Fixture::new();
        let session = fixture.session("Alice").await;
        let mut vpn = vpn(&session, in_process(&Arc::default()));
        let begun = Instant::now();
        vpn.start(MIN);
        reaches(&vpn, VpnState::On).await;
        assert!(begun.elapsed() >= MIN);
    }

    #[tokio::test]
    async fn declining_the_rights_is_an_error_and_switches_off() {
        let fixture = Fixture::new();
        let session = fixture.session("Alice").await;
        let declined = || -> Launching { Box::pin(async { Err(DeviceError::Declined) }) };
        let mut vpn = vpn(&session, Box::new(declined));
        vpn.start(Duration::ZERO);
        reaches(&vpn, VpnState::Off).await;
        let error = vpn.poll().unwrap();
        assert!(error.contains("Zustimmung"), "{error}");
    }

    #[tokio::test]
    async fn a_second_computer_takes_over_without_a_fight() {
        let fixture = Fixture::new();
        let home = fixture.session("Alice").await;
        let laptop = fixture.session("Laptop").await;
        let mut at_home = vpn(&home, in_process(&Arc::default()));
        let mut on_laptop = vpn(&laptop, in_process(&Arc::default()));
        at_home.start(Duration::ZERO);
        reaches(&at_home, VpnState::On).await;
        on_laptop.start(Duration::ZERO);
        reaches(&on_laptop, VpnState::On).await;
        reaches(&at_home, VpnState::Off).await;
        assert!(at_home.poll().unwrap().contains("anderen Rechner"));
        tokio::time::sleep(SOON * 10).await;
        assert_eq!(on_laptop.state(), VpnState::On);
    }

    #[tokio::test]
    async fn a_lost_connection_comes_back_and_old_news_do_not_count() {
        let fixture = Fixture::new();
        let session = fixture.session("Alice").await;
        let (ours, theirs) = tokio::io::duplex(PIPE);
        let slot = Mutex::new(Some(ours));
        let launch = move || -> Launching {
            let stream = slot.lock().take().ok_or(DeviceError::Unsupported);
            Box::pin(async move { stream.map(|s| Box::new(s) as Box<dyn Stream>) })
        };
        let mut vpn = vpn(&session, Box::new(launch));
        vpn.start(Duration::ZERO);

        let (read, mut reports) = tokio::io::split(theirs);
        let mut commands = Reader::new(read);
        let lost = || News::Down(Down::Connection("weg".into()));
        for expected in 1..=2 {
            let Some(Command::Open { run, .. }) = commands.next().await else {
                panic!("Auftrag erwartet");
            };
            assert_eq!(run, expected);
            // Eine verspaetete Meldung zum vorigen Versuch.
            let old = Report {
                run: run - 1,
                news: lost(),
            };
            write(&mut reports, &old).await.unwrap();
            let up = Report {
                run,
                news: News::Up,
            };
            write(&mut reports, &up).await.unwrap();
            reaches(&vpn, VpnState::On).await;
            if expected == 1 {
                let down = Report { run, news: lost() };
                write(&mut reports, &down).await.unwrap();
            }
        }
        // Der Prozess stirbt: das ist kein Aussetzer mehr.
        drop((commands, reports));
        reaches(&vpn, VpnState::Off).await;
        assert!(vpn.poll().unwrap().contains("Hilfsprozess"));
    }

    #[test]
    fn overlapping_networks_are_found_before_anything_starts() {
        crate::locale::german_for_tests();
        let ticket = |server: &str| VpnTicket {
            token: String::new(),
            address: Ipv4Addr::new(10, 77, 0, 5),
            prefix: 16,
            mtu: 1280,
            server: server.parse().unwrap(),
            host: String::new(),
            fingerprint: String::new(),
        };
        let home = Network::new(Ipv4Addr::new(192, 168, 1, 2), 24);
        let office = Network::new(Ipv4Addr::new(10, 1, 2, 3), 8);
        let public = ticket("203.0.113.9:9987");
        assert_eq!(conflict(&public, &[home]), None);
        assert_eq!(conflict(&public, &[home, office]), Some(office));
        assert!(conflict_text(&public, office).contains("10.1.2.3"));
        for inside in ["10.77.9.9:9987", "[::ffff:10.77.9.9]:9987"] {
            assert!(conflict(&ticket(inside), &[]).is_some(), "{inside}");
        }
        assert_eq!(conflict(&ticket("[2001:db8::1]:9987"), &[home]), None);
    }
}
