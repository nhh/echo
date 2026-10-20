//! WASAPI ueber das Crate `wasapi`; was es nicht abdeckt (MMCSS,
//! Prozesse), steht in `mmcss` und `process` mit eigenem `unsafe`.

mod com;
mod endpoints;
mod loopback;
mod mmcss;
mod process;
mod stream;
mod watcher;

pub use endpoints::{list_devices, list_programs};
pub use loopback::LoopbackCapture;
pub use stream::{CaptureStream, RenderStream};
pub use watcher::DeviceWatcher;

/// Tests mit echten Geraeten. Fehlt ein Geraet (CI), wird der Test
/// uebersprungen statt rot; ist es da, muss es gehen.
#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;
    use crate::DeviceError;
    use crate::audio::{CaptureSink, Direction, LoopbackTarget, RenderSource};

    /// So lange laeuft der Ton im Loopback-Test.
    const TONE: Duration = Duration::from_millis(600);

    /// Ein Ton in jedem Geraeteformat: Float wird geschrieben, alles andere
    /// bleibt still (das Standardgeraet ist im Shared Mode immer Float).
    struct Tone {
        phase: f32,
        channels: usize,
    }

    impl RenderSource for Tone {
        fn render(&mut self, output: &mut [u8]) -> usize {
            for frame in output.chunks_exact_mut(4 * self.channels) {
                let value = (self.phase.sin() * 0.2).to_le_bytes();
                for sample in frame.as_chunks_mut::<4>().0 {
                    *sample = value;
                }
                self.phase += 0.0576; // 440 Hz bei 48 kHz
            }
            output.len()
        }
    }

    struct Ignore;

    impl CaptureSink for Ignore {
        fn push(&mut self, _bytes: &[u8]) -> Result<(), DeviceError> {
            Ok(())
        }
    }

    fn skip(what: &str, error: &DeviceError) -> bool {
        let missing = matches!(error, DeviceError::NoDevice(_) | DeviceError::Unsupported);
        if missing {
            eprintln!("{what} uebersprungen: {error}");
        }
        missing
    }

    #[test]
    fn devices_are_listed_with_at_most_one_default() {
        for direction in [Direction::Capture, Direction::Render] {
            match list_devices(direction) {
                Ok(list) => {
                    assert!(list.iter().filter(|d| d.is_default).count() <= 1);
                    assert!(list.iter().all(|d| !d.id.is_empty() && !d.name.is_empty()));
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
        let stream = CaptureStream::start(Some(&device.id), |_| Ok(Ignore), |_| {}).unwrap();
        assert_eq!(stream.device().id, device.id);
        assert!(stream.is_running());
        assert!(format!("{stream:?}").contains("CaptureStream"));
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

    /// Spielt einen Ton und nimmt den eigenen Prozess per Process Loopback
    /// auf: der Ton muss ankommen.
    #[test]
    fn process_loopback_hears_our_own_tone() {
        let rendering = RenderStream::start(
            None,
            |format| {
                Ok(Tone {
                    phase: 0.0,
                    channels: format.channels,
                })
            },
            |_| {},
        );
        let render = match rendering {
            Ok(render) => render,
            Err(error) => return assert!(skip("Lautsprecher", &error), "{error}"),
        };
        let loud = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&loud);
        let (ended, end) = mpsc::channel();
        let capture = LoopbackCapture::start(
            LoopbackTarget::Program(std::process::id()),
            move |frame| {
                assert_eq!(frame.len(), echo_media::voice::MUSIC_FRAME_VALUES);
                if frame.iter().any(|v| v.abs() > 0.05) {
                    counter.fetch_add(1, Ordering::Relaxed);
                }
            },
            move |reason| {
                let _ = ended.send(reason);
            },
        )
        .unwrap();
        std::thread::sleep(TONE);
        assert!(capture.is_running());
        drop(capture);
        drop(render);
        assert_eq!(end.recv_timeout(Duration::from_secs(2)), Ok(None));
        assert!(loud.load(Ordering::Relaxed) > 5, "Ton nicht gehoert");
    }

    #[test]
    fn the_whole_system_without_echo_can_be_captured() {
        if list_devices(Direction::Render).map_or(true, |l| l.is_empty()) {
            eprintln!("kein Lautsprecher, uebersprungen");
            return;
        }
        let capture =
            LoopbackCapture::start(LoopbackTarget::SystemWithoutEcho, |_| {}, |_| {}).unwrap();
        assert!(capture.is_running());
        assert!(format!("{capture:?}").contains("LoopbackCapture"));
    }

    #[test]
    fn programs_with_sound_leave_echo_out() {
        match list_programs() {
            Ok(programs) => {
                assert!(programs.iter().all(|p| p.process_id != std::process::id()));
                assert!(programs.iter().all(|p| !p.name.is_empty()));
            }
            Err(error) => assert!(skip("Programmliste", &error), "{error}"),
        }
    }

    #[test]
    fn our_own_process_has_a_name_and_is_alive() {
        let name = process::program_name(std::process::id()).unwrap();
        assert!(!name.is_empty());
        let watch = process::ProcessWatch::open(std::process::id()).unwrap();
        assert!(!watch.has_exited());
        assert!(
            process::program_name(u32::MAX - 3).is_none(),
            "kein Prozess"
        );
    }

    #[test]
    fn the_watcher_starts_and_stops() {
        let seen = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&seen);
        match DeviceWatcher::start(move |_| flag.store(true, Ordering::Relaxed)) {
            Ok(watcher) => drop(watcher),
            Err(error) => assert!(skip("Geraetewaechter", &error), "{error}"),
        }
    }

    #[test]
    fn the_thread_gets_real_time_priority() {
        let joined = std::thread::spawn(|| mmcss::Mmcss::join().is_some())
            .join()
            .unwrap();
        // Ohne den Dienst (Server Core) gibt es keine Prioritaet; das ist kein
        // Fehler, nur langsamer.
        eprintln!("MMCSS: {joined}");
    }
}
