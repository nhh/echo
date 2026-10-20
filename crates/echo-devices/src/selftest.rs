//! Der Geraetetest fuer `echo-client --selftest`: Standardmikrofon und
//! Standardlautsprecher je etwa eine Sekunde oeffnen, ein Bild vom
//! Hauptbildschirm holen. Blockiert ein paar Sekunden; nie im Frame rufen.
//! Fehlt ein Geraet, ist das kein Fehler, sondern "uebersprungen".

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use crate::DeviceError;
use crate::audio::{CaptureSink, CaptureStream, OpenedDevice, RenderSource, RenderStream};
use crate::video::{BgraFrame, CaptureOptions, ScreenCapture, ScreenSource};

/// So lange laeuft jeder Tonstrom.
pub const AUDIO_PROBE: Duration = Duration::from_secs(1);

/// So lange darf das erste Bild dauern.
pub const SCREEN_PROBE: Duration = Duration::from_secs(3);

/// Wie ein Teil des Tests ausging.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Probe {
    Passed(String),
    /// Kein Geraet da (CI, Server ohne Ton); kein Fehler.
    Skipped(String),
    Failed(String),
}

impl Probe {
    /// Ein Fehler beim Oeffnen: fehlt das Geraet, ist der Teil
    /// uebersprungen, sonst gescheitert.
    #[must_use]
    pub fn from_error(error: &DeviceError) -> Self {
        match error {
            DeviceError::Unsupported | DeviceError::NoDevice(_) | DeviceError::NoScreen => {
                Self::Skipped(error.to_string())
            }
            _ => Self::Failed(error.to_string()),
        }
    }

    #[must_use]
    pub fn failed(&self) -> bool {
        matches!(self, Self::Failed(_))
    }
}

/// Das Ergebnis des Geraetetests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelftestReport {
    pub input: Probe,
    pub output: Probe,
    pub screen: Probe,
}

impl SelftestReport {
    /// Nichts ist gescheitert; Uebersprungenes zaehlt nicht.
    #[must_use]
    pub fn ok(&self) -> bool {
        ![&self.input, &self.output, &self.screen]
            .iter()
            .any(|p| p.failed())
    }
}

/// Fuehrt den Test aus.
#[must_use]
pub fn selftest() -> SelftestReport {
    SelftestReport {
        input: probe_input(),
        output: probe_output(),
        screen: probe_screen(),
    }
}

/// Zaehlt die Bytes vom Mikrofon.
struct Counter(Arc<AtomicUsize>);

impl CaptureSink for Counter {
    fn push(&mut self, bytes: &[u8]) -> Result<(), DeviceError> {
        self.0.fetch_add(bytes.len(), Ordering::Relaxed);
        Ok(())
    }
}

impl RenderSource for Counter {
    fn render(&mut self, output: &mut [u8]) -> usize {
        self.0.fetch_add(output.len(), Ordering::Relaxed);
        0
    }
}

/// Das Ergebnis eines Tonstroms nach `AUDIO_PROBE`.
fn audio_result(
    device: &OpenedDevice,
    bytes: usize,
    errors: &mpsc::Receiver<DeviceError>,
) -> Probe {
    if let Ok(error) = errors.try_recv() {
        return Probe::Failed(error.to_string());
    }
    let what = format!(
        "{} ({} Hz, {} Kanäle)",
        device.name, device.format.sample_rate, device.format.channels
    );
    if bytes == 0 {
        Probe::Failed(format!(
            "{what}: keine Daten in {} ms",
            AUDIO_PROBE.as_millis()
        ))
    } else {
        Probe::Passed(format!(
            "{what}: {bytes} Bytes in {} ms",
            AUDIO_PROBE.as_millis()
        ))
    }
}

/// Oeffnet das Standardmikrofon fuer `AUDIO_PROBE`.
#[must_use]
pub fn probe_input() -> Probe {
    let bytes = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&bytes);
    let (report, errors) = mpsc::channel();
    let stream = CaptureStream::start(
        None,
        move |_| Ok(Counter(counter)),
        move |e| {
            let _ = report.send(e);
        },
    );
    match stream {
        Ok(stream) => {
            thread::sleep(AUDIO_PROBE);
            let device = stream.device().clone();
            drop(stream);
            audio_result(&device, bytes.load(Ordering::Relaxed), &errors)
        }
        Err(error) => Probe::from_error(&error),
    }
}

/// Oeffnet den Standardlautsprecher fuer `AUDIO_PROBE` und spielt Stille.
#[must_use]
pub fn probe_output() -> Probe {
    let bytes = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&bytes);
    let (report, errors) = mpsc::channel();
    let stream = RenderStream::start(
        None,
        move |_| Ok(Counter(counter)),
        move |e| {
            let _ = report.send(e);
        },
    );
    match stream {
        Ok(stream) => {
            thread::sleep(AUDIO_PROBE);
            let device = stream.device().clone();
            drop(stream);
            audio_result(&device, bytes.load(Ordering::Relaxed), &errors)
        }
        Err(error) => Probe::from_error(&error),
    }
}

/// Holt ein Bild vom Hauptbildschirm.
#[must_use]
pub fn probe_screen() -> Probe {
    let (sender, frames) = mpsc::sync_channel(1);
    let sink = move |frame: &BgraFrame<'_>| {
        let lit = frame.data.iter().any(|&b| b != 0);
        // Voll heisst: das erste Bild ist schon da.
        let _ = sender.try_send((frame.width, frame.height, frame.data.len(), lit));
    };
    let capture =
        match ScreenCapture::start(&ScreenSource::Primary, CaptureOptions::default(), sink) {
            Ok(capture) => capture,
            Err(error) => return Probe::from_error(&error),
        };
    let first = frames.recv_timeout(SCREEN_PROBE);
    let stopped = capture.stop();
    match (first, stopped) {
        (Ok((width, height, bytes, lit)), _) if bytes == width as usize * height as usize * 4 => {
            let content = if lit { "mit Inhalt" } else { "schwarz" };
            Probe::Passed(format!("Hauptbildschirm {width} x {height}, {content}"))
        }
        (Ok((width, height, bytes, _)), _) => {
            Probe::Failed(format!("Bild {width} x {height} mit {bytes} Bytes"))
        }
        (Err(_), Err(error)) => Probe::Failed(error.to_string()),
        (Err(_), Ok(())) => Probe::Failed(format!("kein Bild in {} ms", SCREEN_PROBE.as_millis())),
    }
}

#[cfg(test)]
mod tests {
    use echo_media::dsp::{DeviceFormat, SampleFormat};

    use super::*;
    use crate::audio::Direction;

    #[test]
    fn missing_devices_are_skipped_not_failed() {
        assert!(matches!(
            Probe::from_error(&DeviceError::NoDevice(Direction::Render)),
            Probe::Skipped(_)
        ));
        assert!(matches!(
            Probe::from_error(&DeviceError::Unsupported),
            Probe::Skipped(_)
        ));
        assert!(Probe::from_error(&DeviceError::Timeout).failed());

        let report = SelftestReport {
            input: Probe::Skipped(String::new()),
            output: Probe::Passed(String::new()),
            screen: Probe::Skipped(String::new()),
        };
        assert!(report.ok());
        let broken = SelftestReport {
            screen: Probe::Failed(String::new()),
            ..report
        };
        assert!(!broken.ok());
    }

    #[test]
    fn audio_results_need_data_and_no_errors() {
        let device = OpenedDevice {
            id: "x".into(),
            name: "Mikrofon".into(),
            format: DeviceFormat {
                sample_rate: 48_000,
                channels: 2,
                sample: SampleFormat::F32,
            },
        };
        let (sender, errors) = mpsc::channel();
        assert!(
            matches!(audio_result(&device, 100, &errors), Probe::Passed(t) if t.contains("Mikrofon"))
        );
        assert!(audio_result(&device, 0, &errors).failed());
        sender.send(DeviceError::Timeout).unwrap();
        assert!(audio_result(&device, 100, &errors).failed());
    }

    #[test]
    fn counters_count() {
        let bytes = Arc::new(AtomicUsize::new(0));
        let mut counter = Counter(Arc::clone(&bytes));
        counter.push(&[0; 8]).unwrap();
        assert_eq!(counter.render(&mut [0; 4]), 0);
        assert_eq!(bytes.load(Ordering::Relaxed), 12);
    }

    /// Gibt es ein Standardgeraet? Nur dann muss sein Test gelingen.
    fn has_default(direction: Direction) -> bool {
        crate::audio::list_devices(direction).is_ok_and(|list| list.iter().any(|d| d.is_default))
    }

    /// Laeuft mit echten Geraeten, wo es sie gibt. Ton muss gehen, wenn ein
    /// Standardgeraet da ist. Den Bildschirm prueft der Test streng nur
    /// ausserhalb von CI: die Windows-Runner haben eine Anzeige, aber keine
    /// Sitzung, in der Graphics Capture laeuft.
    #[test]
    fn the_selftest_passes_on_this_machine() {
        let report = selftest();
        eprintln!("Geraetetest: {report:#?}");
        if has_default(Direction::Capture) {
            assert!(matches!(report.input, Probe::Passed(_)), "{report:#?}");
        }
        if has_default(Direction::Render) {
            assert!(matches!(report.output, Probe::Passed(_)), "{report:#?}");
        }
        if cfg!(windows) && std::env::var_os("CI").is_none() {
            assert!(matches!(report.screen, Probe::Passed(_)), "{report:#?}");
        }
    }
}
