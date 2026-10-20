//! Aufnahme und Wiedergabe am Geraet: Shared Mode, ereignisgesteuert, je
//! Strom ein Thread mit MMCSS. Der Thread besitzt den Audio-Client vom
//! Oeffnen bis zum Ende; nach dem Start allokiert er nicht mehr.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
use std::thread::JoinHandle;
use std::time::Duration;

use echo_media::dsp::DeviceFormat;
use wasapi::{
    AudioCaptureClient, AudioClient, AudioRenderClient, DeviceEnumerator, Handle, StreamMode,
};

use super::com::{Com, spawn};
use super::endpoints::{direction, mix_format, open_device, wave_format};
use super::mmcss::Mmcss;
use crate::DeviceError;
use crate::audio::{
    CAPTURE_BUFFER, CaptureSink, Direction, OpenedDevice, RENDER_LATENCY, RenderSource, WAKE_UP,
    negotiate, scratch_bytes, to_hundred_ns,
};

/// So lange darf das Oeffnen dauern; sonst haengt der Treiber.
const OPEN_TIMEOUT: Duration = Duration::from_secs(5);

/// Ein Geraete-Thread mit Haltesignal. Beim Fallenlassen haelt er an und
/// wird eingesammelt.
#[derive(Debug)]
pub(super) struct Worker {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    pub(super) fn is_running(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            // Ein Thread, der in Panik endete, hat nichts mehr zu melden.
            let _ = thread.join();
        }
    }
}

/// Meldet dem Aufrufer von `launch` genau einmal, ob das Oeffnen ging.
pub(super) struct Ready<T>(SyncSender<Result<T, DeviceError>>);

impl<T> Ready<T> {
    pub(super) fn send(self, result: Result<T, DeviceError>) {
        // Der Aufrufer wartet nicht mehr (Zeit abgelaufen): dann eben nicht.
        let _ = self.0.send(result);
    }
}

/// Startet `body` auf einem eigenen Thread und wartet, bis er das Oeffnen
/// meldet. So kommen Geraetefehler beim Start als `Err` zurueck.
pub(super) fn launch<T: Send + 'static>(
    name: &str,
    body: impl FnOnce(&AtomicBool, Ready<T>) + Send + 'static,
) -> Result<(T, Worker), DeviceError> {
    let stop = Arc::new(AtomicBool::new(false));
    let (sender, receiver) = mpsc::sync_channel(1);
    let thread_stop = Arc::clone(&stop);
    let thread = spawn(name, move || body(&thread_stop, Ready(sender)))?;
    let mut worker = Worker {
        stop,
        thread: Some(thread),
    };
    match receiver.recv_timeout(OPEN_TIMEOUT) {
        Ok(Ok(value)) => Ok((value, worker)),
        Ok(Err(error)) => Err(error),
        Err(RecvTimeoutError::Timeout) => {
            // Haengt der Treiber, haengt auch das Einsammeln: der Thread
            // bekommt das Haltesignal und wird sich selbst ueberlassen.
            worker.stop.store(true, Ordering::Release);
            worker.thread = None;
            Err(DeviceError::Timeout)
        }
        Err(RecvTimeoutError::Disconnected) => {
            Err(DeviceError::Thread("ohne Meldung beendet".to_owned()))
        }
    }
}

/// Meldet Fehler eines laufenden Stroms, jeden Text nur einmal hintereinander:
/// sonst weckt ein wiederholter Geraetefehler die Oberflaeche je Block.
pub(super) struct Reporter<E> {
    on_error: E,
    last: Option<DeviceError>,
}

impl<E: FnMut(DeviceError)> Reporter<E> {
    pub(super) fn new(on_error: E) -> Self {
        Self {
            on_error,
            last: None,
        }
    }

    pub(super) fn report(&mut self, error: DeviceError) {
        if self.last.as_ref() != Some(&error) {
            (self.on_error)(error.clone());
            self.last = Some(error);
        }
    }
}

/// `WAKE_UP` in Millisekunden fuer `wait_for_event`.
pub(super) fn wake_up_ms() -> u32 {
    u32::try_from(WAKE_UP.as_millis()).unwrap_or(u32::MAX)
}

fn os(context: &'static str) -> impl Fn(wasapi::WasapiError) -> DeviceError {
    move |e| DeviceError::os(context, e)
}

/// Ein initialisierter Audio-Client mit seinem Ereignis.
struct Stream {
    client: AudioClient,
    event: Handle,
    device: OpenedDevice,
    block_align: usize,
    buffer_frames: u32,
}

impl Stream {
    /// Oeffnet das gewaehlte Geraet im Mixformat oder, wenn `echo-media` das
    /// nicht lesen kann, in Float 48 kHz stereo mit Umwandlung durch Windows.
    fn open(flow: Direction, wanted: Option<&str>, buffer: Duration) -> Result<Self, DeviceError> {
        let context = match flow {
            Direction::Capture => "Aufnahme",
            Direction::Render => "Wiedergabe",
        };
        let enumerator = DeviceEnumerator::new().map_err(os(context))?;
        let (device, entry) = open_device(&enumerator, flow, wanted)?;
        let mut client = device.get_iaudioclient().map_err(os(context))?;
        let mix = client.get_mixformat().map_err(os(context))?;
        let negotiated = negotiate(mix_format(&mix));
        let request = if negotiated.autoconvert {
            wave_format(negotiated.request)
        } else {
            mix
        };
        let mode = StreamMode::EventsShared {
            autoconvert: negotiated.autoconvert,
            buffer_duration_hns: to_hundred_ns(buffer),
        };
        client
            .initialize_client(&request, &direction(flow), &mode)
            .map_err(os(context))?;
        let event = client.set_get_eventhandle().map_err(os(context))?;
        let buffer_frames = client.get_buffer_size().map_err(os(context))?;
        Ok(Self {
            client,
            event,
            device: OpenedDevice {
                id: entry.id,
                name: entry.name,
                format: negotiated.format,
            },
            block_align: negotiated.format.block_align(),
            buffer_frames,
        })
    }
}

/// Die Aufnahme vom Mikrofon. Haelt an, wenn der Wert fallen gelassen wird.
#[derive(Debug)]
pub struct CaptureStream {
    device: OpenedDevice,
    worker: Worker,
}

impl CaptureStream {
    /// Oeffnet das Geraet `wanted` (sonst das Standardgeraet) und gibt jeden
    /// Block an die Senke, die `make_sink` fuer das Geraeteformat baut.
    /// `make_sink` laeuft auf dem Aufnahme-Thread vor dem Start; dort darf
    /// noch allokiert werden. Fehler im Lauf gehen an `on_error`; endet der
    /// Strom daran (Geraet abgezogen), meldet `is_running` false.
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
        let (device, worker) = launch("echo-capture", move |stop, ready| {
            capture_thread(wanted.as_deref(), make_sink, on_error, stop, ready);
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

fn capture_thread<S, F, E>(
    wanted: Option<&str>,
    make_sink: F,
    on_error: E,
    stop: &AtomicBool,
    ready: Ready<OpenedDevice>,
) where
    S: CaptureSink,
    F: FnOnce(DeviceFormat) -> Result<S, DeviceError>,
    E: FnMut(DeviceError),
{
    let _com = match Com::mta() {
        Ok(com) => com,
        Err(error) => return ready.send(Err(error)),
    };
    let _priority = Mmcss::join();
    let setup = Stream::open(Direction::Capture, wanted, CAPTURE_BUFFER).and_then(|stream| {
        let sink = make_sink(stream.device.format)?;
        let client = stream
            .client
            .get_audiocaptureclient()
            .map_err(os("Aufnahme"))?;
        stream.client.start_stream().map_err(os("Aufnahme"))?;
        Ok((stream, sink, client))
    });
    let (stream, mut sink, client) = match setup {
        Ok(parts) => parts,
        Err(error) => return ready.send(Err(error)),
    };
    let mut scratch = vec![0u8; scratch_bytes(stream.buffer_frames, stream.block_align)];
    ready.send(Ok(stream.device.clone()));

    let mut reporter = Reporter::new(on_error);
    while !stop.load(Ordering::Acquire) {
        // Ohne Ereignis (Zeit um) nur nach dem Haltesignal schauen.
        if stream.event.wait_for_event(wake_up_ms()).is_err() {
            continue;
        }
        let drained = drain_capture(
            &client,
            stream.block_align,
            &mut scratch,
            &mut sink,
            &mut reporter,
        );
        if let Err(error) = drained {
            reporter.report(error);
            break;
        }
    }
    let _ = stream.client.stop_stream();
}

/// Holt alle Pakete ab, die Windows bereithaelt. Ein Fehler hier heisst,
/// das Geraet ist weg; Fehler der Senke werden gemeldet, der Strom laeuft
/// weiter.
fn drain_capture<S: CaptureSink, E: FnMut(DeviceError)>(
    client: &AudioCaptureClient,
    block_align: usize,
    scratch: &mut [u8],
    sink: &mut S,
    reporter: &mut Reporter<E>,
) -> Result<(), DeviceError> {
    loop {
        let pending = client.get_next_packet_size().map_err(os("Aufnahme"))?;
        if pending.unwrap_or(0) == 0 {
            return Ok(());
        }
        let (frames, info) = client.read_from_device(scratch).map_err(os("Aufnahme"))?;
        let bytes = (usize::try_from(frames).unwrap_or(0) * block_align).min(scratch.len());
        let data = &mut scratch[..bytes];
        if info.flags.silent {
            data.fill(0);
        }
        if let Err(error) = sink.push(data) {
            reporter.report(error);
        }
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
    /// Oeffnet das Geraet `wanted` (sonst das Standardgeraet) und fuellt
    /// es aus der Quelle, die `make_source` fuer das Geraeteformat baut.
    /// Sonst wie `CaptureStream::start`.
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
        let (device, worker) = launch("echo-render", move |stop, ready| {
            render_thread(wanted.as_deref(), make_source, on_error, stop, ready);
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

fn render_thread<R, F, E>(
    wanted: Option<&str>,
    make_source: F,
    on_error: E,
    stop: &AtomicBool,
    ready: Ready<OpenedDevice>,
) where
    R: RenderSource,
    F: FnOnce(DeviceFormat) -> Result<R, DeviceError>,
    E: FnMut(DeviceError),
{
    let _com = match Com::mta() {
        Ok(com) => com,
        Err(error) => return ready.send(Err(error)),
    };
    let _priority = Mmcss::join();
    let setup = Stream::open(Direction::Render, wanted, RENDER_LATENCY).and_then(|stream| {
        let source = make_source(stream.device.format)?;
        let client = stream
            .client
            .get_audiorenderclient()
            .map_err(os("Wiedergabe"))?;
        Ok((stream, source, client))
    });
    let (stream, mut source, client) = match setup {
        Ok(parts) => parts,
        Err(error) => return ready.send(Err(error)),
    };
    let mut scratch = vec![0u8; scratch_bytes(stream.buffer_frames, stream.block_align)];
    // Vor dem Start einmal voll, sonst beginnt die Wiedergabe mit einem Knacks.
    let started = fill(&stream, &client, &mut scratch, &mut source)
        .and_then(|()| stream.client.start_stream().map_err(os("Wiedergabe")));
    if let Err(error) = started {
        return ready.send(Err(error));
    }
    ready.send(Ok(stream.device.clone()));

    let mut reporter = Reporter::new(on_error);
    while !stop.load(Ordering::Acquire) {
        if stream.event.wait_for_event(wake_up_ms()).is_err() {
            continue;
        }
        if let Err(error) = fill(&stream, &client, &mut scratch, &mut source) {
            reporter.report(error);
            break;
        }
    }
    let _ = stream.client.stop_stream();
}

/// Fuellt den freien Teil des Geraetepuffers; was die Quelle nicht liefert,
/// wird Stille.
fn fill<R: RenderSource>(
    stream: &Stream,
    client: &AudioRenderClient,
    scratch: &mut [u8],
    source: &mut R,
) -> Result<(), DeviceError> {
    let available = stream
        .client
        .get_available_space_in_frames()
        .map_err(os("Wiedergabe"))?;
    let frames = usize::try_from(available)
        .unwrap_or(0)
        .min(scratch.len() / stream.block_align.max(1));
    let data = &mut scratch[..frames * stream.block_align];
    let written = source.render(data).min(data.len());
    data[written..].fill(0);
    client
        .write_to_device(frames, data, None)
        .map_err(os("Wiedergabe"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_are_reported_once_in_a_row() {
        let mut seen = Vec::new();
        let mut reporter = Reporter::new(|e: DeviceError| seen.push(e));
        reporter.report(DeviceError::Timeout);
        reporter.report(DeviceError::Timeout);
        reporter.report(DeviceError::NoScreen);
        reporter.report(DeviceError::Timeout);
        drop(reporter);
        assert_eq!(
            seen,
            vec![
                DeviceError::Timeout,
                DeviceError::NoScreen,
                DeviceError::Timeout
            ]
        );
    }

    #[test]
    fn a_failed_open_comes_back_as_an_error() {
        let result: Result<((), Worker), _> = launch("echo-test", |_, ready| {
            ready.send(Err(DeviceError::NoDevice(Direction::Capture)));
        });
        assert_eq!(
            result.unwrap_err(),
            DeviceError::NoDevice(Direction::Capture)
        );

        let silent: Result<((), Worker), _> = launch("echo-test", |_, ready| drop(ready));
        assert!(matches!(silent.unwrap_err(), DeviceError::Thread(_)));
    }

    #[test]
    fn a_worker_stops_when_dropped() {
        let (value, worker) = launch("echo-test", |stop, ready| {
            ready.send(Ok(7));
            while !stop.load(Ordering::Acquire) {
                std::thread::yield_now();
            }
        })
        .unwrap();
        assert_eq!(value, 7);
        assert!(format!("{worker:?}").contains("Worker"));
        drop(worker);
    }
}
