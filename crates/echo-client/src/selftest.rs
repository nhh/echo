//! `--selftest`: der Geraetetest aus echo-devices, als Text fuer die Konsole.

use echo_devices::selftest::{Probe, SelftestReport};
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
        Probe::Passed(detail) => t!("selftest.passed", detail = detail).into_owned(),
        Probe::Skipped(detail) => t!("selftest.skipped", detail = detail).into_owned(),
        Probe::Failed(detail) => t!("selftest.failed", detail = detail).into_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_line_per_part() {
        crate::locale::german_for_tests();
        let report = SelftestReport {
            input: Probe::Passed("Headset".into()),
            output: Probe::Skipped("kein Geraet".into()),
            screen: Probe::Failed("Zugriff verweigert".into()),
        };
        assert_eq!(
            describe(&report),
            "Mikrofon: ok (Headset)\n\
             Lautsprecher: übersprungen (kein Geraet)\n\
             Bildschirm: FEHLER (Zugriff verweigert)"
        );
    }
}
