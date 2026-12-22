//! Tastennamen, Geraetefehler und der Geraetetest.

use echo_devices::audio::Direction;
use echo_devices::hotkey::Key;
use echo_devices::selftest::Finding;
use echo_devices::{DeviceError, OsContext};
use rust_i18n::t;

/// Der Name einer Taste fuer Push-to-Talk.
#[must_use]
pub fn key_name(key: Key) -> String {
    match key {
        Key::CapsLock => t!("keys.caps_lock"),
        Key::LeftCtrl => t!("keys.left_ctrl"),
        Key::RightCtrl => t!("keys.right_ctrl"),
        Key::LeftAlt => t!("keys.left_alt"),
        Key::RightAlt => t!("keys.right_alt"),
        Key::LeftShift => t!("keys.left_shift"),
        Key::RightShift => t!("keys.right_shift"),
        Key::Mouse4 => t!("keys.mouse_4"),
        Key::Mouse5 => t!("keys.mouse_5"),
        Key::Numpad0 => t!("keys.numpad_0"),
        Key::Insert => t!("keys.insert"),
        Key::Home => t!("keys.home"),
        Key::PageUp => t!("keys.page_up"),
        Key::PageDown => t!("keys.page_down"),
        Key::F10 => t!("keys.f10"),
        Key::F12 => t!("keys.f12"),
    }
    .into_owned()
}

/// Ein Geraetefehler, wie er im Toast steht.
#[must_use]
pub fn device_error(error: &DeviceError) -> String {
    match error {
        DeviceError::Unsupported => t!("devices.unsupported"),
        DeviceError::NoDevice(Direction::Capture) => t!("devices.no_capture"),
        DeviceError::NoDevice(Direction::Render) => t!("devices.no_playback"),
        DeviceError::UnsupportedFormat(format) => t!("devices.unknown_format", format = format),
        DeviceError::ProgramEnded => t!("devices.program_ended"),
        DeviceError::NoScreen => t!("devices.no_screen"),
        DeviceError::Timeout => t!("devices.timeout"),
        DeviceError::Declined => t!("devices.declined"),
        DeviceError::Thread(detail) => t!("devices.thread", detail = detail),
        DeviceError::Os { context, message } => {
            t!(
                "devices.os",
                context = os_context(*context),
                detail = message
            )
        }
    }
    .into_owned()
}

fn os_context(context: OsContext) -> String {
    match context {
        OsContext::Devices => t!("devices.ctx_devices"),
        OsContext::Capture => t!("devices.ctx_capture"),
        OsContext::Playback => t!("devices.ctx_playback"),
        OsContext::Com => t!("devices.ctx_com"),
        OsContext::Programs => t!("devices.ctx_programs"),
        OsContext::SystemSound => t!("devices.ctx_system_sound"),
        OsContext::ScreenCapture => t!("devices.ctx_screen_capture"),
        OsContext::Window => t!("devices.ctx_window"),
        OsContext::Codec => t!("devices.ctx_codec"),
        OsContext::Tunnel => t!("devices.ctx_tunnel"),
    }
    .into_owned()
}

/// Was ein Teil des Geraetetests beobachtet hat.
#[must_use]
pub fn finding(finding: &Finding) -> String {
    match finding {
        Finding::Audio {
            device,
            sample_rate,
            channels,
            bytes,
            millis,
        } => {
            let device = t!(
                "selftest.device",
                device = device,
                rate = sample_rate,
                channels = channels
            );
            if *bytes == 0 {
                t!("selftest.silent", device = device, ms = millis)
            } else {
                t!(
                    "selftest.audio",
                    device = device,
                    bytes = bytes,
                    ms = millis
                )
            }
        }
        Finding::Screen { width, height, lit } => {
            if *lit {
                t!("selftest.screen_lit", width = width, height = height)
            } else {
                t!("selftest.screen_dark", width = width, height = height)
            }
        }
        Finding::BadFrame {
            width,
            height,
            bytes,
        } => t!(
            "selftest.bad_frame",
            width = width,
            height = height,
            bytes = bytes
        ),
        Finding::NoFrame { millis } => t!("selftest.no_frame", ms = millis),
        Finding::Error(error) => device_error(error).into(),
    }
    .into_owned()
}

#[cfg(test)]
mod tests {
    use echo_devices::hotkey::CHOICES;

    use super::*;

    #[test]
    fn every_key_has_its_own_name() {
        crate::locale::german_for_tests();
        let names: std::collections::BTreeSet<_> =
            CHOICES.iter().map(|k| key_name(k.key)).collect();
        assert_eq!(names.len(), CHOICES.len());
        assert_eq!(key_name(Key::CapsLock), "Feststelltaste");
    }

    #[test]
    fn device_errors_name_their_context() {
        crate::locale::german_for_tests();
        assert_eq!(
            device_error(&DeviceError::NoDevice(Direction::Capture)),
            "Kein Aufnahmegerät gefunden."
        );
        assert_eq!(
            device_error(&DeviceError::os(OsContext::Playback, "weg")),
            "Wiedergabe: weg"
        );
        for error in [
            DeviceError::Unsupported,
            DeviceError::NoDevice(Direction::Render),
            DeviceError::UnsupportedFormat("x".into()),
            DeviceError::ProgramEnded,
            DeviceError::NoScreen,
            DeviceError::Timeout,
            DeviceError::Declined,
            DeviceError::Thread("x".into()),
        ] {
            assert!(!device_error(&error).starts_with("devices."), "{error:?}");
        }
        for context in [
            OsContext::Devices,
            OsContext::Capture,
            OsContext::Com,
            OsContext::Programs,
            OsContext::SystemSound,
            OsContext::ScreenCapture,
            OsContext::Window,
            OsContext::Codec,
            OsContext::Tunnel,
        ] {
            assert!(!device_error(&DeviceError::os(context, "x")).starts_with("devices."));
        }
    }

    #[test]
    fn findings_read_like_sentences() {
        crate::locale::german_for_tests();
        let audio = |bytes| Finding::Audio {
            device: "Headset".into(),
            sample_rate: 48_000,
            channels: 2,
            bytes,
            millis: 1000,
        };
        assert_eq!(
            finding(&audio(10)),
            "Headset (48000 Hz, 2 Kanäle): 10 Bytes in 1000 ms"
        );
        assert_eq!(
            finding(&audio(0)),
            "Headset (48000 Hz, 2 Kanäle): keine Daten in 1000 ms"
        );
        assert_eq!(
            finding(&Finding::Screen {
                width: 1920,
                height: 1080,
                lit: true
            }),
            "Hauptbildschirm 1920 x 1080, mit Inhalt"
        );
        assert!(
            finding(&Finding::Screen {
                width: 1,
                height: 1,
                lit: false
            })
            .ends_with("schwarz")
        );
        assert_eq!(
            finding(&Finding::BadFrame {
                width: 2,
                height: 2,
                bytes: 3
            }),
            "Bild 2 x 2 mit 3 Bytes"
        );
        assert_eq!(
            finding(&Finding::NoFrame { millis: 3000 }),
            "kein Bild in 3000 ms"
        );
        assert_eq!(
            finding(&Finding::Error(DeviceError::Timeout)),
            "Windows hat nicht rechtzeitig geantwortet."
        );
    }
}
