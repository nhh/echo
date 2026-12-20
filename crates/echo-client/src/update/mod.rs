//! Update auf die Version des Servers (echo-358). Lehnt ein Server die
//! eigene Protokollversion ab, nennt er in seiner `Challenge` seine
//! App-Version; ist sie neuer, bietet der Client per Klick an, genau diese
//! Version aus dem GitHub-Release zu installieren. Der Client sucht nie von
//! sich aus und stuft nie zurueck.
//!
//! Hier steht nur Logik ohne Geraet: Versionen, Dateinamen, Pruefsumme und
//! der Ablauf hinter den Traits [`Fetch`] und [`Swap`]. Den Download und
//! den Austausch der laufenden Datei machen [`curl`] und [`live`].

pub mod curl;
mod live;

pub use live::LiveUpdater;

use std::io::Read as _;
use std::path::Path;

use rust_i18n::t;
use sha2::{Digest as _, Sha256};

/// Woher die Releases kommen; dieselbe Adresse wie im Release-Workflow.
pub const REPOSITORY: &str = "https://github.com/nhh/echo";

/// Eine Version `major.minor.patch`; ein Vorabzusatz (`-rc.1`) zaehlt nicht.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Version {
    major: u64,
    minor: u64,
    patch: u64,
}

impl Version {
    #[must_use]
    pub const fn new(major: u64, minor: u64, patch: u64) -> Self {
        Self {
            major,
            minor,
            patch,
        }
    }

    /// Die naechste Minor-Version, etwa 0.7.0 nach 0.6.3.
    #[must_use]
    pub const fn next_minor(self) -> Self {
        Self::new(self.major, self.minor + 1, 0)
    }

    /// Liest `0.7.0` oder `v0.7.0`; alles andere ist `None`.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let core = text
            .trim()
            .trim_start_matches('v')
            .split(['-', '+'])
            .next()?;
        let mut parts = core.split('.').map(str::parse::<u64>);
        let version = Self {
            major: parts.next()?.ok()?,
            minor: parts.next()?.ok()?,
            patch: parts.next()?.ok()?,
        };
        parts.next().is_none().then_some(version)
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// Was der Client einem Server mit anderer Protokollversion anbieten kann.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Offer {
    /// Der Server ist neuer: auf seine Version aktualisieren.
    Update(Version),
    /// Der Server ist aelter oder gleich alt; das loest nur sein Betreiber.
    None,
}

/// Vergleicht die eigene Version mit der des Servers.
#[must_use]
pub fn offer(own: &str, server: &str) -> Offer {
    match (Version::parse(own), Version::parse(server)) {
        (Some(own), Some(server)) if server > own => Offer::Update(server),
        _ => Offer::None,
    }
}

/// Der Dateiname im Release fuer diese Plattform; `None`, wo der
/// Release-Workflow keinen Client baut.
#[must_use]
pub fn asset_name(version: Version) -> Option<String> {
    cfg!(all(target_os = "windows", target_arch = "x86_64"))
        .then(|| format!("echo-{version}-windows-x64.exe"))
}

#[must_use]
pub fn download_url(version: Version, name: &str) -> String {
    format!("{REPOSITORY}/releases/download/v{version}/{name}")
}

/// Fuer Plattformen ohne eigene Datei: dort laedt man von Hand.
#[must_use]
pub fn release_page(version: Version) -> String {
    format!("{REPOSITORY}/releases/tag/v{version}")
}

/// Warum ein Update scheiterte; der Text steht im Dialog.
#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error("{}", t!("update.error_no_build"))]
    NoBuild,
    #[error("{}", t!("update.error_download", detail = .0))]
    Download(String),
    #[error("{}", t!("update.error_checksum_file"))]
    ChecksumFile,
    #[error("{}", t!("update.error_checksum"))]
    ChecksumMismatch,
    #[error("{}", t!("update.error_replace", detail = .0))]
    Replace(String),
    #[error("{}", t!("update.error_io", detail = .0))]
    Io(#[from] std::io::Error),
}

/// Liest die Pruefsumme fuer `name` aus einer Datei im Format von
/// `sha256sum` (`<hex>  <name>`, auch `*<name>`).
pub fn parse_checksum(text: &str, name: &str) -> Result<[u8; 32], UpdateError> {
    text.lines()
        .filter_map(|line| line.split_once(char::is_whitespace))
        .find(|(_, file)| file.trim().trim_start_matches('*') == name)
        .and_then(|(hex, _)| decode_hex(hex))
        .ok_or(UpdateError::ChecksumFile)
}

fn decode_hex(hex: &str) -> Option<[u8; 32]> {
    let mut out = [0u8; 32];
    if hex.len() != out.len() * 2 {
        return None;
    }
    let (pairs, _) = hex.as_bytes().as_chunks::<2>();
    for (byte, pair) in out.iter_mut().zip(pairs) {
        let pair = std::str::from_utf8(pair).ok()?;
        *byte = u8::from_str_radix(pair, 16).ok()?;
    }
    Some(out)
}

/// SHA-256 einer Datei, ohne sie ganz in den Speicher zu laden.
pub fn sha256_of(path: &Path) -> Result<[u8; 32], UpdateError> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher.finalize().into())
}

/// Laedt eine Adresse in eine Datei und meldet dabei Prozent.
pub trait Fetch {
    fn fetch(
        &self,
        url: &str,
        dest: &Path,
        progress: &mut dyn FnMut(f32),
    ) -> Result<(), UpdateError>;
}

/// Ersetzt die laufende Datei durch `new_exe`.
pub trait Swap {
    fn swap(&self, new_exe: &Path) -> Result<(), UpdateError>;
}

/// Was der Ablauf unterwegs meldet.
#[derive(Debug, Clone, PartialEq)]
pub enum UpdateEvent {
    Progress(f32),
    Verifying,
    Ready,
    Failed(String),
}

/// Laedt Pruefsumme und Datei von `version` nach `dir`, prueft sie und
/// tauscht die laufende Datei aus. Erst die Pruefsumme, damit ein
/// Release ohne sie gar nicht erst den grossen Download kostet.
pub fn install(
    version: Version,
    dir: &Path,
    fetch: &dyn Fetch,
    swap: &dyn Swap,
    report: &mut dyn FnMut(UpdateEvent),
) -> Result<(), UpdateError> {
    let name = asset_name(version).ok_or(UpdateError::NoBuild)?;
    let url = download_url(version, &name);
    let sums = dir.join(format!("{name}.sha256"));
    fetch.fetch(&format!("{url}.sha256"), &sums, &mut |_| {})?;
    let expected = parse_checksum(&std::fs::read_to_string(&sums)?, &name)?;
    let exe = dir.join(&name);
    fetch.fetch(&url, &exe, &mut |percent| {
        report(UpdateEvent::Progress(percent));
    })?;
    report(UpdateEvent::Verifying);
    if sha256_of(&exe)? != expected {
        return Err(UpdateError::ChecksumMismatch);
    }
    swap.swap(&exe)
}

/// Was die UI vom Update zeigt.
#[derive(Debug, Clone, PartialEq)]
pub enum UpdateState {
    Idle,
    Downloading {
        to: Version,
        percent: f32,
    },
    Verifying {
        to: Version,
    },
    /// Ausgetauscht; der Neustart startet die neue Version.
    Ready {
        to: Version,
    },
    Failed {
        to: Version,
        reason: String,
    },
}

impl UpdateState {
    /// Die Zielversion, solange ein Update laeuft oder lief.
    #[must_use]
    pub fn target(&self) -> Option<Version> {
        match self {
            Self::Idle => None,
            Self::Downloading { to, .. }
            | Self::Verifying { to }
            | Self::Ready { to }
            | Self::Failed { to, .. } => Some(*to),
        }
    }

    /// Der Zustand nach `event`; ohne laufendes Update bleibt es `Idle`.
    #[must_use]
    pub fn apply(self, event: UpdateEvent) -> Self {
        let Some(to) = self.target() else {
            return self;
        };
        match event {
            UpdateEvent::Progress(percent) => Self::Downloading { to, percent },
            UpdateEvent::Verifying => Self::Verifying { to },
            UpdateEvent::Ready => Self::Ready { to },
            UpdateEvent::Failed(reason) => Self::Failed { to, reason },
        }
    }
}

/// Die Seite des Clients: startet das Update im Hintergrund, liefert seine
/// Meldungen und startet am Ende neu.
pub trait Updater {
    fn start(&mut self, to: Version);
    fn poll(&mut self) -> Option<UpdateEvent>;
    /// Startet die ausgetauschte Datei; die UI beendet sich danach.
    fn restart(&self) -> Result<(), UpdateError>;
}

/// Updater und Zustand zusammen, wie der Client sie haelt: genau ein
/// Eigentuemer fuer alles, was ein Update veraendert.
pub struct UpdateModel {
    updater: Box<dyn Updater>,
    state: UpdateState,
    /// Einmal wahr, sobald die neue Version bereitsteht; die UI startet neu.
    restart_due: bool,
}

impl std::fmt::Debug for UpdateModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UpdateModel")
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

impl Default for UpdateModel {
    fn default() -> Self {
        Self::new(Box::new(NoUpdater))
    }
}

impl UpdateModel {
    #[must_use]
    pub fn new(updater: Box<dyn Updater>) -> Self {
        Self {
            updater,
            state: UpdateState::Idle,
            restart_due: false,
        }
    }

    #[must_use]
    pub fn state(&self) -> &UpdateState {
        &self.state
    }

    /// Startet `to`; ein laufendes oder fertiges Update startet nicht doppelt.
    pub fn start(&mut self, to: Version) {
        if matches!(
            self.state,
            UpdateState::Downloading { .. }
                | UpdateState::Verifying { .. }
                | UpdateState::Ready { .. }
        ) {
            return;
        }
        self.state = UpdateState::Downloading { to, percent: 0.0 };
        self.updater.start(to);
    }

    /// Uebernimmt die Meldungen des Updaters.
    pub fn pump(&mut self) {
        while let Some(event) = self.updater.poll() {
            self.restart_due |= event == UpdateEvent::Ready;
            self.state = std::mem::replace(&mut self.state, UpdateState::Idle).apply(event);
        }
    }

    /// Wahr genau einmal, wenn die neue Version bereitsteht.
    pub fn take_restart_due(&mut self) -> bool {
        std::mem::take(&mut self.restart_due)
    }

    pub fn restart(&self) -> Result<(), UpdateError> {
        self.updater.restart()
    }
}

/// Ohne Updater (Tests, `--shot`): es passiert nichts.
#[derive(Debug, Default)]
pub struct NoUpdater;

impl Updater for NoUpdater {
    fn start(&mut self, _: Version) {}

    fn poll(&mut self) -> Option<UpdateEvent> {
        None
    }

    fn restart(&self) -> Result<(), UpdateError> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn v(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    #[test]
    fn versions_parse_with_and_without_prefix() {
        assert_eq!(v("0.7.0"), v("v0.7.0"));
        assert_eq!(v("1.2.3-rc.1").to_string(), "1.2.3");
        assert!(Version::parse("1.2").is_none());
        assert!(Version::parse("1.2.3.4").is_none());
        assert!(Version::parse("eins").is_none());
        assert!(v("0.10.0") > v("0.9.9"));
        assert_eq!(v("0.6.3").next_minor(), v("0.7.0"));
    }

    #[test]
    fn only_newer_servers_are_offered() {
        assert_eq!(offer("0.6.0", "0.7.0"), Offer::Update(v("0.7.0")));
        assert_eq!(offer("0.7.0", "0.6.0"), Offer::None);
        assert_eq!(offer("0.7.0", "0.7.0"), Offer::None);
        assert_eq!(offer("0.7.0", "kaputt"), Offer::None);
    }

    #[test]
    fn urls_point_at_the_tag() {
        assert_eq!(
            download_url(v("0.7.0"), "x.exe"),
            "https://github.com/nhh/echo/releases/download/v0.7.0/x.exe"
        );
        assert!(release_page(v("0.7.0")).ends_with("/releases/tag/v0.7.0"));
    }

    #[test]
    fn checksum_is_found_by_name() {
        let hex = "ab".repeat(32);
        let text = format!("{}  other.exe\n{hex} *echo.exe\n", "00".repeat(32));
        assert_eq!(parse_checksum(&text, "echo.exe").unwrap(), [0xab; 32]);
        assert!(parse_checksum(&text, "fehlt.exe").is_err());
        assert!(parse_checksum("zz  echo.exe", "echo.exe").is_err());
        assert!(decode_hex(&"g0".repeat(32)).is_none());
    }

    #[test]
    fn sha256_of_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x");
        std::fs::write(&path, b"abc").unwrap();
        let digest = sha256_of(&path).unwrap();
        assert_eq!(digest[..4], [0xba, 0x78, 0x16, 0xbf]);
    }

    #[test]
    fn state_follows_events_only_while_updating() {
        let to = v("0.7.0");
        assert_eq!(
            UpdateState::Idle.apply(UpdateEvent::Ready),
            UpdateState::Idle
        );
        let start = UpdateState::Downloading { to, percent: 0.0 };
        let at = start.apply(UpdateEvent::Progress(40.0));
        assert_eq!(at, UpdateState::Downloading { to, percent: 40.0 });
        assert_eq!(
            at.clone().apply(UpdateEvent::Verifying),
            UpdateState::Verifying { to }
        );
        assert_eq!(
            at.clone().apply(UpdateEvent::Ready),
            UpdateState::Ready { to }
        );
        assert_eq!(
            at.apply(UpdateEvent::Failed("x".into())),
            UpdateState::Failed {
                to,
                reason: "x".into()
            }
        );
    }

    /// Liefert feste Inhalte je Adresse statt zu laden.
    struct FakeFetch {
        files: Vec<(String, Vec<u8>)>,
    }

    impl Fetch for FakeFetch {
        fn fetch(
            &self,
            url: &str,
            dest: &Path,
            progress: &mut dyn FnMut(f32),
        ) -> Result<(), UpdateError> {
            let (_, body) = self
                .files
                .iter()
                .find(|(u, _)| u == url)
                .ok_or_else(|| UpdateError::Download(url.into()))?;
            progress(100.0);
            std::fs::write(dest, body)?;
            Ok(())
        }
    }

    #[derive(Default)]
    struct FakeSwap(RefCell<Option<Vec<u8>>>);

    impl Swap for FakeSwap {
        fn swap(&self, new_exe: &Path) -> Result<(), UpdateError> {
            *self.0.borrow_mut() = Some(std::fs::read(new_exe)?);
            Ok(())
        }
    }

    fn release(body: &[u8], sums_for: &[u8]) -> (Version, FakeFetch) {
        let to = v("0.7.0");
        let name = format!("echo-{to}-windows-x64.exe");
        let url = download_url(to, &name);
        let hex = Sha256::digest(sums_for)
            .iter()
            .fold(String::new(), |mut hex, b| {
                use std::fmt::Write as _;
                let _ = write!(hex, "{b:02x}");
                hex
            });
        let fetch = FakeFetch {
            files: vec![
                (
                    format!("{url}.sha256"),
                    format!("{hex}  {name}\n").into_bytes(),
                ),
                (url, body.to_vec()),
            ],
        };
        (to, fetch)
    }

    #[test]
    fn install_swaps_only_a_verified_file() {
        let dir = tempfile::tempdir().unwrap();
        let (to, fetch) = release(b"neu", b"neu");
        let swap = FakeSwap::default();
        let mut events = Vec::new();
        let result = install(to, dir.path(), &fetch, &swap, &mut |e| events.push(e));
        if asset_name(to).is_none() {
            assert!(matches!(result, Err(UpdateError::NoBuild)));
            return;
        }
        result.unwrap();
        assert_eq!(swap.0.borrow().as_deref(), Some(&b"neu"[..]));
        assert_eq!(
            events,
            [UpdateEvent::Progress(100.0), UpdateEvent::Verifying]
        );

        let (to, tampered) = release(b"boese", b"neu");
        let swap = FakeSwap::default();
        let result = install(to, dir.path(), &tampered, &swap, &mut |_| {});
        assert!(matches!(result, Err(UpdateError::ChecksumMismatch)));
        assert!(swap.0.borrow().is_none());
    }

    #[test]
    fn errors_read_as_sentences() {
        for error in [
            UpdateError::NoBuild,
            UpdateError::Download("404".into()),
            UpdateError::ChecksumFile,
            UpdateError::ChecksumMismatch,
            UpdateError::Replace("x".into()),
            UpdateError::Io(std::io::Error::other("x")),
        ] {
            assert!(!error.to_string().starts_with("update."), "{error}");
        }
    }

    /// Spielt feste Meldungen ab, eine je Abfrage.
    #[derive(Default)]
    struct ScriptedUpdater {
        started: Vec<Version>,
        events: std::collections::VecDeque<UpdateEvent>,
    }

    impl Updater for ScriptedUpdater {
        fn start(&mut self, to: Version) {
            self.started.push(to);
            self.events
                .extend([UpdateEvent::Progress(50.0), UpdateEvent::Ready]);
        }

        fn poll(&mut self) -> Option<UpdateEvent> {
            self.events.pop_front()
        }

        fn restart(&self) -> Result<(), UpdateError> {
            Err(UpdateError::Replace("kein Neustart im Test".into()))
        }
    }

    #[test]
    fn model_starts_once_and_asks_for_one_restart() {
        let mut model = UpdateModel::new(Box::new(ScriptedUpdater::default()));
        let to = v("0.7.0");
        model.start(to);
        model.start(to);
        assert_eq!(
            model.state(),
            &UpdateState::Downloading { to, percent: 0.0 }
        );
        model.pump();
        assert_eq!(model.state(), &UpdateState::Ready { to });
        model.start(to);
        assert_eq!(model.state(), &UpdateState::Ready { to });
        assert!(model.take_restart_due());
        assert!(!model.take_restart_due());
        assert!(model.restart().is_err());
        assert!(format!("{model:?}").contains("Ready"));
    }

    #[test]
    fn no_updater_does_nothing() {
        let mut updater = NoUpdater;
        updater.start(v("1.0.0"));
        assert!(updater.poll().is_none());
        assert!(updater.restart().is_ok());
    }
}
