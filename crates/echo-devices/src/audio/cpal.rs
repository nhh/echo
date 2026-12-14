//! Mikrofon und Lautsprecher ueber cpal auf allen Plattformen (WASAPI,
//! CoreAudio, ALSA; echo-262). Jeder Strom gehoert einem eigenen Thread,
//! weil `cpal::Stream` nicht auf jeder Plattform `Send` ist; die Rueckrufe
//! von cpal reichen die Bytes unveraendert an Senke und Quelle weiter und
//! allokieren nicht.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cpal::traits::{DeviceTrait as _, HostTrait as _, StreamTrait as _};
use cpal::{BufferSize, Device, SampleFormat as CpalFormat, StreamConfig};
use echo_media::dsp::{DeviceFormat, SampleFormat};

use super::worker::{Ready, Reporter, Worker, launch};
use super::{
    AudioDevice, CaptureSink, DeviceEvent, Direction, OpenedDevice, RenderSource, WAKE_UP,
    choose_device,
};
use crate::{DeviceError, OsContext};

/// So oft schaut der Waechter nach den Geraeten. cpal meldet Wechsel nicht
/// auf allen Plattformen; Nachsehen geht ueberall.
const WATCH_INTERVAL: Duration = Duration::from_secs(2);

fn os(context: OsContext) -> impl Fn(cpal::Error) -> DeviceError {
    move |e| DeviceError::os(context, e)
}

fn context(flow: Direction) -> OsContext {
    match flow {
        Direction::Capture => OsContext::Capture,
        Direction::Render => OsContext::Playback,
    }
}

/// Ob ein Fehler des laufenden Stroms den Nutzer angeht. Ein Aussetzer
/// (Xrun, vor allem beim Anlaufen) oder fehlende Echtzeitprioritaet sind
/// hoerbar oder nicht, aber kein Grund fuer einen Toast.
fn fatal(kind: cpal::ErrorKind) -> bool {
    !matches!(
        kind,
        cpal::ErrorKind::Xrun | cpal::ErrorKind::RealtimeDenied
    )
}

/// Die Geraete einer Richtung mit dem Standardgeraet markiert. Dauert einige
/// Millisekunden; nicht im Frame aufrufen.
pub fn list_devices(flow: Direction) -> Result<Vec<AudioDevice>, DeviceError> {
    Ok(enumerate(flow)?.into_iter().map(|(_, d)| d).collect())
}

/// Die Geraete samt ihrem Eintrag. Ein Geraet ohne ID (gerade abgezogen)
/// fehlt eben.
fn enumerate(flow: Direction) -> Result<Vec<(Device, AudioDevice)>, DeviceError> {
    let host = cpal::default_host();
    let (default, devices) = match flow {
        Direction::Capture => (
            host.default_input_device(),
            host.input_devices().map(Iterator::collect::<Vec<_>>),
        ),
        Direction::Render => (
            host.default_output_device(),
            host.output_devices().map(Iterator::collect::<Vec<_>>),
        ),
    };
    let devices = devices.map_err(os(OsContext::Devices))?;
    let default_id = default.and_then(|d| d.id().ok()).map(|id| id.to_string());
    Ok(devices
        .into_iter()
        .filter_map(|device| {
            let id = device.id().ok()?.to_string();
            let entry = AudioDevice {
                name: device.to_string(),
                is_default: default_id.as_deref() == Some(id.as_str()),
                id,
            };
            Some((device, entry))
        })
        .collect())
}

/// Das Geraet zur ID, sonst das Standardgeraet.
fn open_device(
    flow: Direction,
    wanted: Option<&str>,
) -> Result<(Device, AudioDevice), DeviceError> {
    let mut list = enumerate(flow)?;
    let entries: Vec<AudioDevice> = list.iter().map(|(_, d)| d.clone()).collect();
    let chosen = choose_device(&entries, wanted).ok_or(DeviceError::NoDevice(flow))?;
    let at = list
        .iter()
        .position(|(_, d)| d.id == chosen.id)
        .ok_or(DeviceError::NoDevice(flow))?;
    Ok(list.swap_remove(at))
}

/// Was ein Geraet anbietet, auf das Noetige gekuerzt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Offer {
    channels: u16,
    min_rate: u32,
    max_rate: u32,
    sample: CpalFormat,
}

/// Was bestellt wird: Kanaele, Rate und das Sampleformat fuer cpal und
/// fuer `echo-media`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Choice {
    channels: u16,
    rate: u32,
    sample: CpalFormat,
    format: SampleFormat,
}

/// Wie `echo-media` ein Sampleformat von cpal liest. 24 Bit legt cpal je
/// nach Plattform in 3 oder 4 Bytes ab; das wird darum nicht genommen.
fn readable(sample: CpalFormat) -> Option<SampleFormat> {
    match sample {
        CpalFormat::F32 => Some(SampleFormat::F32),
        CpalFormat::I32 => Some(SampleFormat::I32),
        CpalFormat::I16 => Some(SampleFormat::I16),
        CpalFormat::U8 => Some(SampleFormat::U8),
        _ => None,
    }
}

/// Das Standardformat des Geraets, wenn `echo-media` es lesen kann; sonst
/// ein lesbares Angebot in derselben Rate, Float zuerst, gleiche Kanaele
/// vor anderen.
fn pick(default: Offer, offers: &[Offer]) -> Option<Choice> {
    let rate = default.max_rate;
    let choose = |o: &Offer| {
        readable(o.sample).map(|format| Choice {
            channels: o.channels,
            rate,
            sample: o.sample,
            format,
        })
    };
    if let Some(choice) = choose(&default) {
        return Some(choice);
    }
    let fits =
        |o: &&Offer| (o.min_rate..=o.max_rate).contains(&rate) && readable(o.sample).is_some();
    let rank = |o: &&Offer| (o.channels != default.channels, o.sample != CpalFormat::F32);
    offers.iter().filter(fits).min_by_key(rank).and_then(choose)
}

/// Das Format, in dem der Strom laeuft.
fn choose_config(device: &Device, flow: Direction) -> Result<Choice, DeviceError> {
    let (default, ranges) = match flow {
        Direction::Capture => (
            device.default_input_config(),
            device
                .supported_input_configs()
                .map(Iterator::collect::<Vec<_>>),
        ),
        Direction::Render => (
            device.default_output_config(),
            device
                .supported_output_configs()
                .map(Iterator::collect::<Vec<_>>),
        ),
    };
    let default = default.map_err(os(context(flow)))?;
    let offers: Vec<Offer> = ranges
        .unwrap_or_default()
        .iter()
        .map(|r| Offer {
            channels: r.channels(),
            min_rate: r.min_sample_rate(),
            max_rate: r.max_sample_rate(),
            sample: r.sample_format(),
        })
        .collect();
    let wanted = Offer {
        channels: default.channels(),
        min_rate: default.sample_rate(),
        max_rate: default.sample_rate(),
        sample: default.sample_format(),
    };
    pick(wanted, &offers)
        .ok_or_else(|| DeviceError::UnsupportedFormat(format!("{:?}", default.sample_format())))
}

/// Ein offener Strom auf seinem Thread: das Geraet, das Format, cpal.
struct Opened {
    device: Device,
    entry: AudioDevice,
    choice: Choice,
}

impl Opened {
    fn open(flow: Direction, wanted: Option<&str>) -> Result<Self, DeviceError> {
        let (device, entry) = open_device(flow, wanted)?;
        let choice = choose_config(&device, flow)?;
        Ok(Self {
            device,
            entry,
            choice,
        })
    }

    fn format(&self) -> DeviceFormat {
        DeviceFormat {
            sample_rate: self.choice.rate,
            channels: usize::from(self.choice.channels),
            sample: self.choice.format,
        }
    }

    fn opened(&self) -> OpenedDevice {
        OpenedDevice {
            id: self.entry.id.clone(),
            name: self.entry.name.clone(),
            format: self.format(),
        }
    }

    fn config(&self) -> StreamConfig {
        StreamConfig {
            channels: self.choice.channels,
            sample_rate: self.choice.rate,
            buffer_size: BufferSize::Default,
        }
    }
}

/// Haelt den Strom am Leben, bis das Haltesignal kommt.
fn hold(stream: &cpal::Stream, stop: &AtomicBool) {
    while !stop.load(Ordering::Acquire) {
        std::thread::park_timeout(WAKE_UP);
    }
    // Beim Anhalten ist ein Fehler egal: der Strom faellt gleich.
    let _ = stream.pause();
}

/// Die Aufnahme vom Mikrofon. Haelt an, wenn der Wert fallen gelassen wird.
#[derive(Debug)]
pub struct CaptureStream {
    device: OpenedDevice,
    worker: Worker,
}

impl CaptureStream {
    /// Oeffnet das Geraet `wanted` (sonst das Standardgeraet) und gibt die
    /// Bytes an die Senke, die `make_sink` fuer das Geraeteformat baut.
    /// Fehler beim Oeffnen kommen als `Err`, spaetere ueber `on_error`.
    pub fn start<S, F, E>(
        wanted: Option<&str>,
        make_sink: F,
        on_error: E,
    ) -> Result<Self, DeviceError>
    where
        S: CaptureSink + 'static,
        F: FnOnce(DeviceFormat) -> Result<S, DeviceError> + Send + 'static,
        E: FnMut(DeviceError) + Send + 'static,
    {
        let wanted = wanted.map(str::to_owned);
        let (device, worker) = launch("echo-capture", move |stop, ready: Ready<OpenedDevice>| {
            let built = Opened::open(Direction::Capture, wanted.as_deref()).and_then(|opened| {
                let mut sink = make_sink(opened.format())?;
                let reporter = Arc::new(Mutex::new(Reporter::new(on_error)));
                let from_sink = Arc::clone(&reporter);
                let stream = opened
                    .device
                    .build_input_stream_raw(
                        opened.config(),
                        opened.choice.sample,
                        move |data, _| {
                            if let Err(error) = sink.push(data.bytes()) {
                                // Nur Fehler gehen hier durch den Lock; der
                                // Normalfall bleibt ohne.
                                if let Ok(mut r) = from_sink.try_lock() {
                                    r.report(error);
                                }
                            }
                        },
                        move |error: cpal::Error| {
                            if fatal(error.kind())
                                && let Ok(mut r) = reporter.lock()
                            {
                                r.report(DeviceError::os(OsContext::Capture, error));
                            }
                        },
                        None,
                    )
                    .map_err(os(OsContext::Capture))?;
                stream.play().map_err(os(OsContext::Capture))?;
                Ok((opened.opened(), stream))
            });
            match built {
                Ok((device, stream)) => {
                    ready.send(Ok(device));
                    hold(&stream, stop);
                }
                Err(error) => ready.send(Err(error)),
            }
        })?;
        Ok(Self { device, worker })
    }

    #[must_use]
    pub fn device(&self) -> &OpenedDevice {
        &self.device
    }

    #[must_use]
    pub fn is_running(&self) -> bool {
        self.worker.is_running()
    }
}

/// Die Wiedergabe am Lautsprecher. Haelt an, wenn der Wert fallen gelassen
/// wird.
#[derive(Debug)]
pub struct RenderStream {
    device: OpenedDevice,
    worker: Worker,
}

impl RenderStream {
    /// Oeffnet das Geraet `wanted` (sonst das Standardgeraet) und fuellt es
    /// aus der Quelle, die `make_source` fuer das Geraeteformat baut. Was
    /// die Quelle nicht schreibt, spielt als Stille (cpal fuellt vor).
    pub fn start<R, F, E>(
        wanted: Option<&str>,
        make_source: F,
        on_error: E,
    ) -> Result<Self, DeviceError>
    where
        R: RenderSource + 'static,
        F: FnOnce(DeviceFormat) -> Result<R, DeviceError> + Send + 'static,
        E: FnMut(DeviceError) + Send + 'static,
    {
        let wanted = wanted.map(str::to_owned);
        let (device, worker) = launch("echo-render", move |stop, ready: Ready<OpenedDevice>| {
            let built = Opened::open(Direction::Render, wanted.as_deref()).and_then(|opened| {
                let mut source = make_source(opened.format())?;
                let mut reporter = Reporter::new(on_error);
                let stream = opened
                    .device
                    .build_output_stream_raw(
                        opened.config(),
                        opened.choice.sample,
                        move |data, _| {
                            source.render(data.bytes_mut());
                        },
                        move |error: cpal::Error| {
                            if fatal(error.kind()) {
                                reporter.report(DeviceError::os(OsContext::Playback, error));
                            }
                        },
                        None,
                    )
                    .map_err(os(OsContext::Playback))?;
                stream.play().map_err(os(OsContext::Playback))?;
                Ok((opened.opened(), stream))
            });
            match built {
                Ok((device, stream)) => {
                    ready.send(Ok(device));
                    hold(&stream, stop);
                }
                Err(error) => ready.send(Err(error)),
            }
        })?;
        Ok(Self { device, worker })
    }

    #[must_use]
    pub fn device(&self) -> &OpenedDevice {
        &self.device
    }

    #[must_use]
    pub fn is_running(&self) -> bool {
        self.worker.is_running()
    }
}

/// Meldet Wechsel der Geraete, bis er fallen gelassen wird. Danach fragt
/// der Client `should_reopen`.
#[derive(Debug)]
pub struct DeviceWatcher {
    /// Haelt den Thread; faellt er, haelt der Waechter an.
    _worker: Worker,
}

impl DeviceWatcher {
    /// `on_event` laeuft auf dem Thread des Waechters; es soll nur einen
    /// Kanal fuellen und sofort zurueckkehren.
    pub fn start(
        on_event: impl Fn(DeviceEvent) + Send + Sync + 'static,
    ) -> Result<Self, DeviceError> {
        let ((), worker) = launch("echo-device-watch", move |stop, ready: Ready<()>| {
            let mut last = [snapshot(Direction::Capture), snapshot(Direction::Render)];
            ready.send(Ok(()));
            while !stop.load(Ordering::Acquire) {
                std::thread::park_timeout(WATCH_INTERVAL);
                for (slot, flow) in last.iter_mut().zip([Direction::Capture, Direction::Render]) {
                    let now = snapshot(flow);
                    if let Some(event) = change(slot, &now, flow) {
                        on_event(event);
                    }
                    *slot = now;
                }
            }
        })?;
        Ok(Self { _worker: worker })
    }
}

fn snapshot(flow: Direction) -> Vec<AudioDevice> {
    list_devices(flow).unwrap_or_default()
}

/// Was sich zwischen zwei Blicken auf die Geraete geaendert hat. Ein neues
/// Standardgeraet zaehlt vor allem anderen.
fn change(before: &[AudioDevice], after: &[AudioDevice], flow: Direction) -> Option<DeviceEvent> {
    let default = |list: &[AudioDevice]| list.iter().find(|d| d.is_default).map(|d| d.id.clone());
    if default(before) != default(after) {
        return Some(DeviceEvent::DefaultChanged(flow));
    }
    (ids(before) != ids(after)).then_some(DeviceEvent::DevicesChanged)
}

/// Die IDs sortiert, damit die Reihenfolge der Liste nicht zaehlt.
fn ids(list: &[AudioDevice]) -> Vec<&str> {
    let mut ids: Vec<&str> = list.iter().map(|d| d.id.as_str()).collect();
    ids.sort_unstable();
    ids
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offer(channels: u16, rates: (u32, u32), sample: CpalFormat) -> Offer {
        Offer {
            channels,
            min_rate: rates.0,
            max_rate: rates.1,
            sample,
        }
    }

    fn device(id: &str, is_default: bool) -> AudioDevice {
        AudioDevice {
            id: id.into(),
            name: id.into(),
            is_default,
        }
    }

    struct Ignore;

    impl CaptureSink for Ignore {
        fn push(&mut self, _bytes: &[u8]) -> Result<(), DeviceError> {
            Ok(())
        }
    }

    /// Fehlt ein Geraet (CI), ist der Test uebersprungen statt rot.
    fn skip(what: &str, error: &DeviceError) -> bool {
        let missing = matches!(
            error,
            DeviceError::NoDevice(_) | DeviceError::Unsupported | DeviceError::Os { .. }
        );
        if missing {
            eprintln!("{what} uebersprungen: {error}");
        }
        missing
    }

    #[test]
    fn a_readable_default_is_taken_as_it_is() {
        let default = offer(2, (44_100, 44_100), CpalFormat::I16);
        let choice = pick(default, &[]).unwrap();
        assert_eq!(choice.rate, 44_100);
        assert_eq!(choice.format, SampleFormat::I16);
    }

    #[test]
    fn an_unreadable_default_falls_back_to_float_in_the_same_rate() {
        let default = offer(2, (48_000, 48_000), CpalFormat::I24);
        let offers = [
            offer(2, (48_000, 48_000), CpalFormat::I24),
            offer(1, (8_000, 96_000), CpalFormat::F32),
            offer(2, (8_000, 96_000), CpalFormat::I16),
            offer(2, (8_000, 96_000), CpalFormat::F32),
            offer(2, (8_000, 44_100), CpalFormat::F32),
        ];
        let choice = pick(default, &offers).unwrap();
        assert_eq!((choice.channels, choice.rate), (2, 48_000));
        assert_eq!(choice.format, SampleFormat::F32);
    }

    #[test]
    fn nothing_readable_means_no_choice() {
        let default = offer(2, (48_000, 48_000), CpalFormat::F64);
        assert!(pick(default, &[offer(2, (48_000, 48_000), CpalFormat::U24)]).is_none());
        assert_eq!(readable(CpalFormat::U8), Some(SampleFormat::U8));
        assert_eq!(readable(CpalFormat::I32), Some(SampleFormat::I32));
    }

    #[test]
    fn glitches_are_no_errors_for_the_user() {
        assert!(!fatal(cpal::ErrorKind::Xrun));
        assert!(!fatal(cpal::ErrorKind::RealtimeDenied));
        assert!(fatal(cpal::ErrorKind::DeviceNotAvailable));
    }

    #[test]
    fn a_new_default_is_reported_before_other_changes() {
        let before = [device("a", true), device("b", false)];
        let after = [device("a", false), device("b", true), device("c", false)];
        assert_eq!(
            change(&before, &after, Direction::Render),
            Some(DeviceEvent::DefaultChanged(Direction::Render))
        );
    }

    #[test]
    fn plugging_in_reports_a_change_and_order_does_not() {
        let before = [device("a", true), device("b", false)];
        let plugged = [device("a", true), device("b", false), device("c", false)];
        let shuffled = [device("b", false), device("a", true)];
        assert_eq!(
            change(&before, &plugged, Direction::Capture),
            Some(DeviceEvent::DevicesChanged)
        );
        assert_eq!(change(&before, &shuffled, Direction::Capture), None);
    }

    #[test]
    fn devices_are_listed_with_at_most_one_default() {
        for flow in [Direction::Capture, Direction::Render] {
            match list_devices(flow) {
                Ok(list) => {
                    assert!(list.iter().filter(|d| d.is_default).count() <= 1);
                    assert!(list.iter().all(|d| !d.id.is_empty()));
                }
                Err(error) => assert!(skip("Geraeteliste", &error), "{error}"),
            }
        }
    }

    #[test]
    fn a_chosen_device_is_opened_by_its_id() {
        let Some(device) = list_devices(Direction::Capture)
            .ok()
            .and_then(|l| l.into_iter().next())
        else {
            eprintln!("kein Mikrofon, uebersprungen");
            return;
        };
        match CaptureStream::start(Some(&device.id), |_| Ok(Ignore), |_| {}) {
            Ok(stream) => {
                assert_eq!(stream.device().id, device.id);
                assert!(stream.is_running());
            }
            Err(error) => assert!(skip("Mikrofon", &error), "{error}"),
        }
    }

    #[test]
    fn a_failing_sink_factory_fails_the_start() {
        let started =
            CaptureStream::start(None, |_| Err::<Ignore, _>(DeviceError::Timeout), |_| {});
        match started {
            Err(DeviceError::Timeout) => {}
            Err(error) => assert!(skip("Mikrofon", &error), "{error}"),
            Ok(_) => unreachable!("die Fabrik scheitert immer"),
        }
    }

    #[test]
    fn the_watcher_starts_and_stops() {
        let watcher = DeviceWatcher::start(|_| {}).unwrap();
        assert!(format!("{watcher:?}").contains("DeviceWatcher"));
        drop(watcher);
    }
}
