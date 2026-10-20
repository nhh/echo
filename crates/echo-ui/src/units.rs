//! Umrechnungen zwischen den Zahlentypen der Grafik. kurbo rechnet in
//! `f64`, Schrift und vello in `f32`, Pixmaps in `u16`. Die Wandlungen
//! stehen hier an einer Stelle, statt dass jede Zeichenfunktion eigene
//! `as`-Casts mit eigenen Lint-Ausnahmen traegt.

/// `f64` nach `f32`. Koordinaten der Oberflaeche liegen weit unter dem
/// Bereich, in dem `f32` Genauigkeit verliert, die Kuerzung ist gewollt.
#[allow(clippy::cast_possible_truncation)]
pub(crate) fn f32_of(v: f64) -> f32 {
    v as f32
}

/// Ein Index oder eine Anzahl als `f64` (Zeilen, Spalten). Listen der
/// Oberflaeche haben weit weniger als 2^52 Eintraege.
#[allow(clippy::cast_precision_loss)]
pub(crate) fn f64_of(v: usize) -> f64 {
    v as f64
}

/// Wie [`f64_of`] fuer `f32`.
#[allow(clippy::cast_precision_loss)]
pub(crate) fn f32_of_count(v: usize) -> f32 {
    v as f32
}

/// Eine nicht negative Gleitkommazahl abgerundet als Index; negative Werte
/// und NaN werden 0, zu grosse `usize::MAX`.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub(crate) fn index_of(v: f64) -> usize {
    // `as` saettigt seit Rust 1.45 und bildet NaN auf 0 ab.
    v.max(0.0).floor() as usize
}

/// Pixelmass fuer eine Pixmap: gerundet und auf 1..=65535 begrenzt.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub(crate) fn px_of(v: f64) -> u16 {
    v.round().clamp(1.0, f64::from(u16::MAX)) as u16
}

/// Ein Byte-Index als `u32` (Glyphen-Cluster). Texte der Oberflaeche sind
/// kuerzer als 4 GiB; laengere werden am Ende gekappt.
pub(crate) fn u32_of(v: usize) -> u32 {
    u32::try_from(v).unwrap_or(u32::MAX)
}

/// Ein `u32` als Index.
pub(crate) fn usize_of(v: u32) -> usize {
    usize::try_from(v).unwrap_or(usize::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversions_saturate_instead_of_wrapping() {
        assert_eq!(index_of(-3.0), 0);
        assert_eq!(index_of(f64::NAN), 0);
        assert_eq!(index_of(2.9), 2);
        assert_eq!(px_of(0.2), 1);
        assert_eq!(px_of(1e9), u16::MAX);
        assert_eq!(px_of(99.6), 100);
        assert_eq!(u32_of(7), 7);
        assert_eq!(usize_of(7), 7);
        assert!((f32_of(0.5) - 0.5).abs() < f32::EPSILON);
        assert!((f64_of(3) - 3.0).abs() < f64::EPSILON);
        assert!((f32_of_count(3) - 3.0).abs() < f32::EPSILON);
    }
}
