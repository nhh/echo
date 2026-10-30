//! Umrechnungen zwischen den Zahlentypen der Oberflaeche an einer Stelle,
//! statt dass jede Zeichenfunktion eigene `as`-Casts mit Lint-Ausnahmen
//! traegt (wie `units.rs` in echo-ui, das sie nicht nach aussen gibt).

/// Ein Index oder eine Anzahl als `f64` (Zeilen). Listen der Oberflaeche
/// haben weit weniger als 2^52 Eintraege.
#[allow(clippy::cast_precision_loss)]
pub(crate) fn f64_of(v: usize) -> f64 {
    v as f64
}

/// Pixelmass fuer eine Pixmap: gerundet und auf 1..=65535 begrenzt.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub(crate) fn px_of(v: f64) -> u16 {
    v.round().clamp(1.0, f64::from(u16::MAX)) as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversions_clamp() {
        assert!((f64_of(3) - 3.0).abs() < f64::EPSILON);
        assert_eq!(px_of(0.2), 1);
        assert_eq!(px_of(99.6), 100);
        assert_eq!(px_of(1e9), u16::MAX);
    }
}
