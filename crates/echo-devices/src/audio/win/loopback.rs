//! Process Loopback (echo-218, echo-221): der Ton eines Programms oder des
//! ganzen Systems ohne echo, ohne virtuelles Geraet und ohne Treiber.
//! Windows wandelt nach Float 48 kHz stereo (AUTOCONVERTPCM), heraus kommen
//! 20-ms-Frames, wie `echo-media` sie als Musik kodiert. Kodiert und
//! gesendet wird beim Aufrufer.
//!
//! Spielt nichts, liefert Windows keine Pakete; dann kommen auch keine
//! Frames.

use std::sync::atomic::{AtomicBool, Ordering};

use echo_media::dsp::{SAMPLE_RATE, SampleFormat, decode_to_float};
use echo_media::voice::{MUSIC_CHANNELS, MUSIC_FRAME_VALUES};
use wasapi::{AudioCaptureClient, AudioClient, Handle, SampleType, StreamMode, WaveFormat};

use super::com::Com;
use super::mmcss::Mmcss;
use super::process::ProcessWatch;
use crate::DeviceError;
use crate::audio::WAKE_UP;
use crate::audio::worker::{Worker, launch};
use crate::audio::{
    FrameCollector, LOOPBACK_BUFFER, LoopbackTarget, frames_in, loopback_params, to_hundred_ns,
};

/// Bytes je Float-Sample.
const FLOAT_BYTES: usize = 4;

/// Der Zwischenpuffer fasst so viel Ton; Windows liefert je Paket hoechstens
/// den ganzen Puffer, und der ist `LOOPBACK_BUFFER` lang.
const SCRATCH_BUFFERS: usize = 2;

fn os(e: impl std::fmt::Display) -> DeviceError {
    DeviceError::os(crate::OsContext::SystemSound, e)
}

/// Nimmt den Ton auf, bis der Wert fallen gelassen wird, das Programm endet
/// oder das Geraet wegfaellt.
#[derive(Debug)]
pub struct LoopbackCapture {
    worker: Worker,
}

impl LoopbackCapture {
    /// `on_frame` bekommt jedes Frame (960 Abtastzeitpunkte stereo,
    /// interleaved) auf dem Aufnahme-Thread, im selben Puffer: wer es
    /// behalten will, kopiert es. `on_end` meldet das Ende, mit Grund, wenn
    /// es nicht gewollt war. Braucht Windows 10 Version 2004 oder neuer.
    pub fn start<F, E>(target: LoopbackTarget, on_frame: F, on_end: E) -> Result<Self, DeviceError>
    where
        F: FnMut(&[f32]) + Send + 'static,
        E: FnOnce(Option<DeviceError>) + Send + 'static,
    {
        let ((), worker) = launch("echo-loopback", move |stop, ready| {
            let setup = Com::mta().and_then(|com| Ok((com, Running::open(target)?)));
            match setup {
                Ok((_com, running)) => {
                    let _priority = Mmcss::join();
                    ready.send(Ok(()));
                    on_end(running.run(on_frame, stop));
                }
                Err(error) => ready.send(Err(error)),
            }
        })?;
        Ok(Self { worker })
    }

    #[must_use]
    pub fn is_running(&self) -> bool {
        self.worker.is_running()
    }
}

/// Ein gestarteter Loopback-Strom mit seinen Puffern.
struct Running {
    client: AudioClient,
    capture: AudioCaptureClient,
    event: Handle,
    watch: Option<ProcessWatch>,
    bytes: Vec<u8>,
    floats: Vec<f32>,
    collector: FrameCollector,
}

impl Running {
    /// Aktiviert, startet und legt die Puffer an; danach allokiert der
    /// Strom nicht mehr.
    fn open(target: LoopbackTarget) -> Result<Self, DeviceError> {
        let (client, capture) = open(target)?;
        let event = client.set_get_eventhandle().map_err(os)?;
        let watch = match target {
            LoopbackTarget::Program(process) => ProcessWatch::open(process),
            LoopbackTarget::SystemWithoutEcho => None,
        };
        client.start_stream().map_err(os)?;
        let frames = frames_in(LOOPBACK_BUFFER, SAMPLE_RATE) * SCRATCH_BUFFERS;
        Ok(Self {
            client,
            capture,
            event,
            watch,
            bytes: vec![0u8; frames * MUSIC_CHANNELS * FLOAT_BYTES],
            floats: vec![0f32; frames * MUSIC_CHANNELS],
            collector: FrameCollector::new(MUSIC_FRAME_VALUES),
        })
    }

    /// Liefert Frames bis zum Haltesignal; den Grund, wenn es anders endet.
    fn run(mut self, mut on_frame: impl FnMut(&[f32]), stop: &AtomicBool) -> Option<DeviceError> {
        let mut reason = None;
        while !stop.load(Ordering::Acquire) {
            if self.watch.as_ref().is_some_and(ProcessWatch::has_exited) {
                reason = Some(DeviceError::ProgramEnded);
                break;
            }
            if self.event.wait_for_event(wake_up_ms()).is_err() {
                continue;
            }
            if let Err(error) = self.drain(&mut on_frame) {
                reason = Some(error);
                break;
            }
        }
        let _ = self.client.stop_stream();
        reason
    }

    /// Holt alle Pakete ab und gibt volle Frames weiter.
    fn drain(&mut self, on_frame: &mut dyn FnMut(&[f32])) -> Result<(), DeviceError> {
        loop {
            if self
                .capture
                .get_next_packet_size()
                .map_err(os)?
                .unwrap_or(0)
                == 0
            {
                return Ok(());
            }
            let (frames, info) = self.capture.read_from_device(&mut self.bytes).map_err(os)?;
            let values =
                (usize::try_from(frames).unwrap_or(0) * MUSIC_CHANNELS).min(self.floats.len());
            if info.flags.silent {
                self.collector.push_silence(values, on_frame);
            } else {
                let bytes = &self.bytes[..values * FLOAT_BYTES];
                let decoded = decode_to_float(bytes, SampleFormat::F32, &mut self.floats);
                self.collector.push(&self.floats[..decoded], on_frame);
            }
        }
    }
}

/// Aktiviert das virtuelle Loopback-Geraet fuer das Ziel.
fn open(target: LoopbackTarget) -> Result<(AudioClient, AudioCaptureClient), DeviceError> {
    let (process, include_tree) = loopback_params(target, std::process::id());
    let mut client =
        AudioClient::new_application_loopback_client(process, include_tree).map_err(os)?;
    let channels = MUSIC_CHANNELS;
    let format = WaveFormat::new(
        FLOAT_BYTES * 8,
        FLOAT_BYTES * 8,
        SampleType::Float,
        usize::try_from(SAMPLE_RATE).unwrap_or(usize::MAX),
        channels,
        None,
    );
    let mode = StreamMode::EventsShared {
        autoconvert: true,
        buffer_duration_hns: to_hundred_ns(LOOPBACK_BUFFER),
    };
    client
        .initialize_client(&format, wasapi::Direction::Capture, mode, None)
        .map_err(os)?;
    let capture = client.get_audiocaptureclient().map_err(os)?;
    Ok((client, capture))
}

/// `WAKE_UP` in Millisekunden fuer `wait_for_event`.
fn wake_up_ms() -> u32 {
    u32::try_from(WAKE_UP.as_millis()).unwrap_or(u32::MAX)
}
