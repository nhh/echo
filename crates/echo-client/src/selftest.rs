//! `--selftest`: der Geraetetest aus echo-devices, als Text fuer die Konsole.

use echo_devices::selftest::{Probe, SelftestReport};

/// Eine Zeile je Teil, etwa "Mikrofon: ok (Headset, 48000 Hz)".
#[must_use]
pub fn describe(report: &SelftestReport) -> String {
    [
        ("Mikrofon", &report.input),
        ("Lautsprecher", &report.output),
        ("Bildschirm", &report.screen),
    ]
    .iter()
    .map(|(name, probe)| format!("{name}: {}", probe_text(probe)))
    .collect::<Vec<_>>()
    .join("\n")
}

fn probe_text(probe: &Probe) -> String {
    match probe {
        Probe::Passed(detail) => format!("ok ({detail})"),
        Probe::Skipped(detail) => format!("uebersprungen ({detail})"),
        Probe::Failed(detail) => format!("FEHLER ({detail})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_line_per_part() {
        let report = SelftestReport {
            input: Probe::Passed("Headset".into()),
            output: Probe::Skipped("kein Geraet".into()),
            screen: Probe::Failed("Zugriff verweigert".into()),
        };
        assert_eq!(
            describe(&report),
            "Mikrofon: ok (Headset)\n\
             Lautsprecher: uebersprungen (kein Geraet)\n\
             Bildschirm: FEHLER (Zugriff verweigert)"
        );
    }
}
