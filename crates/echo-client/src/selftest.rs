//! `--selftest`: der Geraetetest aus echo-devices, als Text fuer die Konsole.

use echo_devices::selftest::{Probe, SelftestReport};

use crate::texts::finding;
use rust_i18n::t;

/// Eine Zeile je Teil, etwa "Mikrofon: ok (Headset, 48000 Hz)".
#[must_use]
pub fn describe(report: &SelftestReport) -> String {
    [
        (t!("selftest.microphone"), &report.input),
        (t!("selftest.speaker"), &report.output),
        (t!("selftest.screen"), &report.screen),
    ]
    .iter()
    .map(|(name, probe)| t!("selftest.line", name = name, result = probe_text(probe)).into_owned())
    .collect::<Vec<_>>()
    .join("\n")
}

fn probe_text(probe: &Probe) -> String {
    match probe {
        Probe::Passed(found) => t!("selftest.passed", detail = finding(found)),
        Probe::Skipped(found) => t!("selftest.skipped", detail = finding(found)),
        Probe::Failed(found) => t!("selftest.failed", detail = finding(found)),
    }
    .into_owned()
}

#[cfg(test)]
mod tests {
    use echo_devices::DeviceError;
    use echo_devices::audio::Direction;
    use echo_devices::selftest::Finding;

    use super::*;

    #[test]
    fn one_line_per_part() {
        crate::locale::german_for_tests();
        let report = SelftestReport {
            input: Probe::Passed(Finding::NoFrame { millis: 5 }),
            output: Probe::Skipped(Finding::Error(DeviceError::NoDevice(Direction::Render))),
            screen: Probe::Failed(Finding::Error(DeviceError::Timeout)),
        };
        assert_eq!(
            describe(&report),
            "Mikrofon: ok (kein Bild in 5 ms)\n\
             Lautsprecher: übersprungen (Kein Wiedergabegerät gefunden.)\n\
             Bildschirm: FEHLER (Windows hat nicht rechtzeitig geantwortet.)"
        );
    }
}
