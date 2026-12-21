//! Windows Graphics Capture ueber `windows-capture`; Monitore mit
//! Arbeitsbereich und Skalierung ueber user32 und shcore.

use std::ffi::c_void;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::thread;

use windows::Win32::System::Com::CoIncrementMTAUsage;

use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, HMONITOR, MONITORINFO, MONITORINFOEXW};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_capture::capture::{CaptureControl, Context, GraphicsCaptureApiHandler};
use windows_capture::frame::Frame;
use windows_capture::graphics_capture_api::{GraphicsCaptureApi, InternalCaptureControl};
use windows_capture::monitor::Monitor;
use windows_capture::settings::{
    ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings,
    GraphicsCaptureItemType, MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings,
};
use windows_capture::window::Window;

use super::{
    BgraFrame, CaptureOptions, FramePacer, FrameSink, MonitorInfo, Rect, ScreenSource, WindowInfo,
    capturable_windows, pack_rows, ticks_to_duration,
};
use crate::DeviceError;

/// So viele dpi sind Skalierung 1.0.
const DEFAULT_DPI: f32 = 96.0;

/// MONITORINFOF_PRIMARY.
const PRIMARY_FLAG: u32 = 1;

fn os(error: impl std::fmt::Display) -> DeviceError {
    DeviceError::os(crate::OsContext::ScreenCapture, error)
}

/// Die Bildschirme in der Reihenfolge von Windows. Leer, wenn es keinen
/// Zugriff auf die Anzeige gibt (Dienst, Remotedesktop ohne Sitzung).
pub fn list_monitors() -> Result<Vec<MonitorInfo>, DeviceError> {
    let monitors = Monitor::enumerate().map_err(os)?;
    Ok(monitors.iter().filter_map(monitor_info).collect())
}

/// Geraetename, Flaeche, Arbeitsbereich und Skalierung eines Monitors.
#[allow(unsafe_code)]
fn monitor_info(monitor: &Monitor) -> Option<MonitorInfo> {
    let handle = HMONITOR(monitor.as_raw_hmonitor());
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = u32::try_from(size_of::<MONITORINFOEXW>()).ok()?;
    // SAFETY: `info` ist ein MONITORINFOEXW mit gesetztem cbSize; Windows
    // schreibt nur hinein. Der Handle kommt frisch aus EnumDisplayMonitors.
    let found = unsafe { GetMonitorInfoW(handle, (&raw mut info).cast::<MONITORINFO>()) };
    if !found.as_bool() {
        return None;
    }
    let (mut dpi_x, mut dpi_y) = (0u32, 0u32);
    // SAFETY: Beide Zeiger zeigen auf lokale u32, die den Aufruf ueberleben.
    let dpi =
        unsafe { GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &raw mut dpi_x, &raw mut dpi_y) };
    #[allow(clippy::cast_precision_loss)]
    let scale = if dpi.is_ok() && dpi_x > 0 {
        dpi_x as f32 / DEFAULT_DPI
    } else {
        1.0
    };
    let device = &info.szDevice;
    let length = device.iter().position(|&c| c == 0).unwrap_or(device.len());
    let rect = |r: windows::Win32::Foundation::RECT| Rect {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    };
    Some(MonitorInfo {
        id: String::from_utf16_lossy(&device[..length]),
        bounds: rect(info.monitorInfo.rcMonitor),
        work: rect(info.monitorInfo.rcWork),
        primary: info.monitorInfo.dwFlags & PRIMARY_FLAG != 0,
        scale,
    })
}

/// Die Fenster, die sich teilen lassen, ohne die von echo.
pub fn list_windows() -> Result<Vec<WindowInfo>, DeviceError> {
    let windows = Window::enumerate().map_err(os)?;
    let candidates = windows
        .iter()
        .filter_map(|w| {
            Some(WindowInfo {
                handle: w.as_raw_hwnd() as isize,
                title: w.title().ok()?,
                process_id: w.process_id().ok()?,
            })
        })
        .collect();
    Ok(capturable_windows(candidates, std::process::id()))
}

/// Der Empfaenger der Bilder. Geteilt, damit er einen gescheiterten Start
/// ueberlebt und der zweite Versuch ihn bekommt; benutzt wird er immer nur
/// vom einen laufenden Aufnahme-Thread, der Mutex wartet also nie.
type SharedSink = Arc<Mutex<Box<dyn FrameSink>>>;

/// Was der Aufnahme-Thread beim Anlegen bekommt.
struct Flags {
    sink: SharedSink,
    pacer: FramePacer,
}

/// Bekommt die Bilder von Windows auf dessen Aufnahme-Thread.
struct Handler {
    sink: SharedSink,
    pacer: FramePacer,
    packed: Vec<u8>,
}

impl GraphicsCaptureApiHandler for Handler {
    type Flags = Flags;
    type Error = DeviceError;

    fn new(context: Context<Self::Flags>) -> Result<Self, Self::Error> {
        Ok(Self {
            sink: context.flags.sink,
            pacer: context.flags.pacer,
            packed: Vec::new(),
        })
    }

    fn on_frame_arrived(
        &mut self,
        frame: &mut Frame,
        _control: InternalCaptureControl,
    ) -> Result<(), Self::Error> {
        let timestamp = frame
            .timestamp()
            .map_or_default(|t| ticks_to_duration(t.Duration));
        if !self.pacer.accept(timestamp) {
            return Ok(());
        }
        let mut buffer = frame.buffer().map_err(os)?;
        let (width, height) = (buffer.width(), buffer.height());
        let row_pitch = usize::try_from(buffer.row_pitch()).unwrap_or(0);
        let raw = buffer.as_raw_buffer();
        let data = pack_rows(raw, row_pitch, width, height, &mut self.packed);
        let mut sink = self.sink.lock().unwrap_or_else(PoisonError::into_inner);
        sink.frame(&BgraFrame {
            width,
            height,
            data,
            timestamp,
        });
        Ok(())
    }

    fn on_closed(&mut self) -> Result<(), Self::Error> {
        let mut sink = self.sink.lock().unwrap_or_else(PoisonError::into_inner);
        sink.closed();
        Ok(())
    }
}

/// Eine laufende Aufnahme. Haelt an, wenn sie fallen gelassen wird.
pub struct ScreenCapture {
    control: Option<CaptureControl<Handler, DeviceError>>,
}

impl std::fmt::Debug for ScreenCapture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScreenCapture")
            .field("running", &self.is_running())
            .finish()
    }
}

impl ScreenCapture {
    /// Beginnt die Aufnahme; die Bilder kommen an `sink` auf einem Thread von
    /// `windows-capture`.
    pub fn start(
        source: &ScreenSource,
        options: CaptureOptions,
        sink: impl FrameSink,
    ) -> Result<Self, DeviceError> {
        keep_mta_alive();
        let sink: SharedSink = Arc::new(Mutex::new(Box::new(sink)));
        let control = match source {
            ScreenSource::Primary => start_with(Monitor::primary().map_err(os)?, options, &sink),
            ScreenSource::Monitor(id) => start_with(find(id)?, options, &sink),
            ScreenSource::Window(handle) => {
                let window = Window::from_raw_hwnd(*handle as *mut c_void);
                if !window.is_valid() {
                    return Err(DeviceError::NoScreen);
                }
                start_with(window, options, &sink)
            }
        }?;
        Ok(Self {
            control: Some(control),
        })
    }

    /// Laeuft die Aufnahme noch? Endet von selbst, wenn das Fenster zugeht.
    #[must_use]
    pub fn is_running(&self) -> bool {
        self.control.as_ref().is_some_and(|c| !c.is_finished())
    }

    /// Haelt an und meldet, ob die Aufnahme mit einem Fehler endete.
    pub fn stop(mut self) -> Result<(), DeviceError> {
        match self.control.take() {
            Some(control) => control.stop().map_err(os),
            None => Ok(()),
        }
    }
}

impl Drop for ScreenCapture {
    fn drop(&mut self) {
        if let Some(control) = self.control.take() {
            // Beim Aufraeumen ist ein Fehler der Aufnahme egal.
            let _ = control.stop();
        }
    }
}

/// Der Monitor zum Geraetenamen.
fn find(id: &str) -> Result<Monitor, DeviceError> {
    Monitor::enumerate()
        .map_err(os)?
        .into_iter()
        .find(|m| m.device_name().is_ok_and(|name| name == id))
        .ok_or(DeviceError::NoScreen)
}

/// Haelt das MTA des Prozesses am Leben, bis der Prozess endet.
///
/// windows-core legt WinRT-Fabriken prozessweit in einen Cache. Endet das
/// MTA, weil der letzte Thread darin (etwa der Aufnahme-Thread von
/// `windows-capture`) sich abmeldet, zeigt der Cache ins Leere, und der
/// naechste Aufruf stuerzt ab (Zugriffsverletzung in
/// `ApiInformation::IsPropertyPresent`, gefunden in echo-246 mit
/// parallelen Tests). Ein nie zurueckgegebener MTA-Zaehler verhindert das.
#[allow(unsafe_code)]
fn keep_mta_alive() {
    static KEPT: OnceLock<bool> = OnceLock::new();
    KEPT.get_or_init(|| {
        // SAFETY: CoIncrementMTAUsage hat keine Zeiger-Argumente; das
        // Cookie wird absichtlich nie an CoDecrementMTAUsage gegeben.
        unsafe { CoIncrementMTAUsage() }.is_ok()
    });
}

/// Laesst Windows den gelben Rahmen um das Geteilte abschalten (Windows 11)?
/// Einmal gefragt; auf einem eigenen Thread, damit das Apartment des
/// Aufrufers (der UI-Thread ist STA) keine Rolle spielt.
fn border_switchable() -> bool {
    static SWITCHABLE: OnceLock<bool> = OnceLock::new();
    *SWITCHABLE.get_or_init(|| {
        keep_mta_alive();
        thread::scope(|scope| {
            scope
                .spawn(|| GraphicsCaptureApi::is_border_settings_supported().unwrap_or(false))
                .join()
                .unwrap_or(false)
        })
    })
}

/// Die Sitzungseinstellungen, ohne die eine Aufnahme auch laeuft.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SessionSettings {
    cursor: CursorCaptureSettings,
    border: DrawBorderSettings,
    update: MinimumUpdateIntervalSettings,
}

impl SessionSettings {
    /// Alles, wie Windows es vorgibt: es wird keine Einstellung gesetzt.
    /// Der Rahmen bleibt sichtbar, die Bildrate haelt der `FramePacer`.
    const SYSTEM_DEFAULT: Self = Self {
        cursor: CursorCaptureSettings::Default,
        border: DrawBorderSettings::Default,
        update: MinimumUpdateIntervalSettings::Default,
    };

    fn preferred(options: CaptureOptions) -> Self {
        let interval = FramePacer::new(options.max_fps).interval();
        Self {
            cursor: if options.cursor {
                CursorCaptureSettings::WithCursor
            } else {
                CursorCaptureSettings::WithoutCursor
            },
            // Den gelben Rahmen um das Geteilte zeichnet Windows nur dort
            // nicht, wo es das abschalten laesst (Windows 11).
            border: if border_switchable() {
                DrawBorderSettings::WithoutBorder
            } else {
                DrawBorderSettings::Default
            },
            update: if interval.is_zero() {
                MinimumUpdateIntervalSettings::Default
            } else {
                MinimumUpdateIntervalSettings::Custom(interval)
            },
        }
    }
}

/// Startet mit den gewuenschten Einstellungen und, wenn das scheitert,
/// einmal ohne sie: Windows kann eine Einstellung als vorhanden melden und
/// beim Setzen trotzdem ablehnen (echo-354).
fn start_with<T>(
    item: T,
    options: CaptureOptions,
    sink: &SharedSink,
) -> Result<CaptureControl<Handler, DeviceError>, DeviceError>
where
    T: TryInto<GraphicsCaptureItemType> + Copy + Send + 'static,
{
    let start = |session| start_session(item, session, options.max_fps, sink);
    start(SessionSettings::preferred(options)).or_else(|_| start(SessionSettings::SYSTEM_DEFAULT))
}

fn start_session<T>(
    item: T,
    session: SessionSettings,
    max_fps: u32,
    sink: &SharedSink,
) -> Result<CaptureControl<Handler, DeviceError>, DeviceError>
where
    T: TryInto<GraphicsCaptureItemType> + Send + 'static,
{
    let settings = Settings::new(
        item,
        session.cursor,
        session.border,
        SecondaryWindowSettings::Default,
        session.update,
        DirtyRegionSettings::Default,
        ColorFormat::Bgra8,
        Flags {
            sink: Arc::clone(sink),
            pacer: FramePacer::new(max_fps),
        },
    );
    Handler::start_free_threaded(settings).map_err(os)
}

/// Tests mit dem echten Bildschirm. Ohne Anzeige (CI ohne Sitzung) wird
/// uebersprungen.
#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;

    /// So lange darf das erste Bild dauern.
    const FIRST_FRAME: Duration = Duration::from_secs(3);

    #[test]
    fn monitors_have_one_primary_and_a_size() {
        let monitors = list_monitors().unwrap();
        if monitors.is_empty() {
            eprintln!("keine Anzeige, uebersprungen");
            return;
        }
        assert_eq!(monitors.iter().filter(|m| m.primary).count(), 1);
        for monitor in &monitors {
            assert!(monitor.id.starts_with("\\\\.\\"), "{}", monitor.id);
            assert!(monitor.bounds.width() > 0 && monitor.work.height() > 0);
            assert!(monitor.scale >= 1.0);
        }
    }

    #[test]
    fn windows_are_listed_without_echo() {
        let windows = list_windows().unwrap();
        assert!(windows.iter().all(|w| w.process_id != std::process::id()));
        assert!(windows.iter().all(|w| !w.title.trim().is_empty()));
    }

    #[test]
    fn unknown_sources_are_no_screen() {
        let none = |_: &BgraFrame<'_>| {};
        let missing = ScreenCapture::start(
            &ScreenSource::Monitor("\\\\.\\WEG".into()),
            CaptureOptions::default(),
            none,
        );
        assert_eq!(missing.unwrap_err(), DeviceError::NoScreen);
        let closed =
            ScreenCapture::start(&ScreenSource::Window(0), CaptureOptions::default(), none);
        assert_eq!(closed.unwrap_err(), DeviceError::NoScreen);
    }

    #[test]
    fn a_monitor_by_id_delivers_frames_of_its_size() {
        let Some(monitor) = list_monitors().ok().and_then(|m| m.into_iter().next()) else {
            eprintln!("keine Anzeige, uebersprungen");
            return;
        };
        let (sender, frames) = mpsc::sync_channel(1);
        let options = CaptureOptions {
            cursor: false,
            max_fps: 0,
        };
        let started = ScreenCapture::start(
            &ScreenSource::Monitor(monitor.id.clone()),
            options,
            move |f: &BgraFrame<'_>| {
                let _ = sender.try_send((f.width, f.height, f.data.len()));
            },
        );
        let capture = match started {
            Ok(capture) => capture,
            Err(error) if std::env::var_os("CI").is_some() => {
                return eprintln!("in CI ohne Sitzung uebersprungen: {error}");
            }
            Err(error) => panic!("{error}"),
        };
        assert!(capture.is_running());
        assert!(format!("{capture:?}").contains("ScreenCapture"));
        let (width, height, bytes) = frames.recv_timeout(FIRST_FRAME).unwrap();
        assert_eq!(bytes, width as usize * height as usize * 4);
        // Die Liste nennt Koordinaten; bei Skalierung ohne DPI-Bewusstsein
        // ist das Bild groesser als die Flaeche, nie kleiner.
        assert!(width >= monitor.bounds.width() && height >= monitor.bounds.height());
        capture.stop().unwrap();
    }

    /// Der zweite Versuch nach einer abgelehnten Einstellung (echo-354).
    #[test]
    fn system_default_settings_deliver_frames() {
        let Ok(monitor) = Monitor::primary() else {
            eprintln!("keine Anzeige, uebersprungen");
            return;
        };
        let (sender, frames) = mpsc::sync_channel(1);
        let sink: SharedSink = Arc::new(Mutex::new(Box::new(move |f: &BgraFrame<'_>| {
            let _ = sender.try_send(f.width > 0 && f.height > 0);
        })));
        keep_mta_alive();
        let control = match start_session(monitor, SessionSettings::SYSTEM_DEFAULT, 60, &sink) {
            Ok(control) => control,
            Err(error) if std::env::var_os("CI").is_some() => {
                return eprintln!("in CI ohne Sitzung uebersprungen: {error}");
            }
            Err(error) => panic!("{error}"),
        };
        assert_eq!(frames.recv_timeout(FIRST_FRAME), Ok(true));
        control.stop().unwrap();
    }

    /// So viele Fenster probiert der Fenstertest; minimierte liefern nichts.
    const WINDOW_TRIES: usize = 8;

    /// So lange wartet er je Fenster.
    const WINDOW_FRAME: Duration = Duration::from_millis(800);

    #[test]
    fn a_single_window_delivers_frames() {
        let windows = list_windows().unwrap();
        if windows.is_empty() || std::env::var_os("CI").is_some() {
            eprintln!("kein Fenster oder CI, uebersprungen");
            return;
        }
        let delivered = windows.iter().take(WINDOW_TRIES).any(|window| {
            let (sender, frames) = mpsc::sync_channel(1);
            let started = ScreenCapture::start(
                &ScreenSource::Window(window.handle),
                CaptureOptions::default(),
                move |f: &BgraFrame<'_>| {
                    let _ = sender.try_send(f.width > 0 && f.height > 0);
                },
            );
            started.is_ok_and(|capture| {
                let got = frames.recv_timeout(WINDOW_FRAME) == Ok(true);
                capture.stop().is_ok() && got
            })
        });
        assert!(delivered, "kein Fenster lieferte ein Bild");
    }
}
