//! Schriftsammlung: eingebettetes Selawik plus nachgeladene Schriften
//! (Rueckfall fuer Zeichen, die Selawik nicht hat).
//!
//! Selawik ist Microsofts metrisch zu Segoe UI kompatible Schrift unter der
//! SIL Open Font License 1.1 (`assets/Selawik-LICENSE.txt`); der C#-Client
//! und picasso.net betten dieselben Dateien ein. Die OFL erlaubt das
//! Einbetten in Software unter jeder Lizenz, solange die Schrift nicht
//! allein verkauft wird.

use std::sync::Arc;

use peniko::{Blob, FontData};
use skrifa::raw::FileRef;
use skrifa::{FontRef, MetadataProvider, string::StringId};

use crate::units::{u32_of, usize_of};

/// Selawik Regular.
const SELAWIK_REGULAR: &[u8] = include_bytes!("../../assets/selawk.ttf");
/// Selawik Semibold.
const SELAWIK_SEMIBOLD: &[u8] = include_bytes!("../../assets/selawksb.ttf");

/// Schriften fuer Zeichen ausserhalb von Selawik (CJK, Symbole), falls das
/// System sie hat. Gelesen, nicht mitgeliefert: die Exe bleibt eine Datei.
const FALLBACK_CANDIDATES: &[&str] = &[
    "C:\\Windows\\Fonts\\segoeui.ttf",
    "C:\\Windows\\Fonts\\seguisym.ttf",
    "C:\\Windows\\Fonts\\seguiemj.ttf",
    "C:\\Windows\\Fonts\\msyh.ttc",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/TTF/DejaVuSans.ttf",
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
];

/// Ersatz fuer fehlende Metriken: Versalhoehe und x-Hoehe als Anteil der
/// Oberlaenge, wie es fuer lateinische Schriften ueblich ist.
const CAP_HEIGHT_OF_ASCENT: f32 = 0.7;
const X_HEIGHT_OF_ASCENT: f32 = 0.5;

/// Kennung einer Schrift in der [`FontCollection`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct FontId(pub u32);

impl FontId {
    /// Selawik Regular, immer vorhanden.
    pub const REGULAR: FontId = FontId(0);
    /// Selawik Semibold, immer vorhanden.
    pub const SEMIBOLD: FontId = FontId(1);
}

/// Fehler beim Laden einer Schrift.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FontError {
    /// Die Bytes sind keine lesbare OpenType/TrueType-Datei.
    #[error("Schrift nicht lesbar: {0}")]
    Invalid(String),
}

/// Metriken einer Schrift in em (mit der Schriftgroesse zu multiplizieren).
/// `descent` ist positiv (unter der Grundlinie).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct FontMetrics {
    pub ascent: f32,
    pub descent: f32,
    pub line_gap: f32,
    pub cap_height: f32,
    pub x_height: f32,
}

impl FontMetrics {
    /// Auf eine Schriftgroesse skaliert.
    #[must_use]
    pub fn scaled(&self, size: f32) -> FontMetrics {
        FontMetrics {
            ascent: self.ascent * size,
            descent: self.descent * size,
            line_gap: self.line_gap * size,
            cap_height: self.cap_height * size,
            x_height: self.x_height * size,
        }
    }
}

pub(crate) struct Face {
    pub(crate) data: FontData,
    pub(crate) upem: f32,
    pub(crate) shaper: harfrust::ShaperData,
    pub(crate) metrics: FontMetrics,
    family: String,
}

impl Face {
    fn skrifa(&self) -> Option<FontRef<'_>> {
        FontRef::from_index(self.data.data.data(), self.data.index).ok()
    }

    pub(crate) fn harfrust(&self) -> Option<harfrust::FontRef<'_>> {
        harfrust::FontRef::from_index(self.data.data.data(), self.data.index).ok()
    }

    pub(crate) fn has_char(&self, ch: char) -> bool {
        self.skrifa()
            .and_then(|f| f.charmap().map(ch))
            .is_some_and(|g| g.to_u32() != 0)
    }
}

/// Die geladenen Schriften. Die ersten beiden Kennungen sind fest
/// ([`FontId::REGULAR`], [`FontId::SEMIBOLD`]).
pub struct FontCollection {
    faces: Vec<Face>,
    fallbacks: Vec<FontId>,
}

impl std::fmt::Debug for FontCollection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FontCollection")
            .field("faces", &self.faces.len())
            .field("fallbacks", &self.fallbacks)
            .finish()
    }
}

impl Default for FontCollection {
    fn default() -> Self {
        Self::new()
    }
}

impl FontCollection {
    /// Sammlung mit Selawik; Rueckfallschriften laedt erst
    /// [`Self::load_system_fallbacks`].
    #[must_use]
    pub fn new() -> Self {
        let mut c = Self {
            faces: Vec::new(),
            fallbacks: Vec::new(),
        };
        // Die eingebetteten Dateien prueft der Test `embeds_selawik_with_fixed_ids`;
        // schlaegt das Laden doch fehl, fehlt Text statt dass das Programm stirbt.
        for bytes in [SELAWIK_REGULAR, SELAWIK_SEMIBOLD] {
            let _ = c.add_blob(&Blob::new(Arc::new(bytes)));
        }
        c
    }

    /// Laedt Schriften aus Bytes (TTF, OTF oder Sammlung TTC) und liefert ihre Kennungen.
    pub fn register(&mut self, bytes: Vec<u8>) -> Result<Vec<FontId>, FontError> {
        self.add_blob(&Blob::new(Arc::new(bytes)))
    }

    fn add_blob(&mut self, blob: &Blob<u8>) -> Result<Vec<FontId>, FontError> {
        let file = FileRef::new(blob.data()).map_err(invalid)?;
        let count = match file {
            FileRef::Font(_) => 1,
            FileRef::Collection(c) => c.len(),
        };
        let mut ids = Vec::new();
        for index in 0..count {
            let face = load_face(blob, index)?;
            ids.push(FontId(u32_of(self.faces.len())));
            self.faces.push(face);
        }
        Ok(ids)
    }

    /// Sucht Systemschriften fuer Zeichen ausserhalb von Selawik und haengt
    /// sie als Rueckfall an. Liefert, wie viele gefunden wurden.
    pub fn load_system_fallbacks(&mut self) -> usize {
        let mut n = 0;
        for path in FALLBACK_CANDIDATES {
            if let Ok(bytes) = std::fs::read(path)
                && let Ok(ids) = self.register(bytes)
            {
                self.fallbacks.extend(ids.first());
                n += 1;
            }
        }
        n
    }

    /// Setzt die Rueckfall-Reihenfolge fuer fehlende Zeichen.
    pub fn set_fallbacks(&mut self, fallbacks: Vec<FontId>) {
        self.fallbacks = fallbacks;
    }

    #[must_use]
    pub fn fallbacks(&self) -> &[FontId] {
        &self.fallbacks
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.faces.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.faces.is_empty()
    }

    /// Die Schrift zur Kennung; eine unbekannte faellt auf Regular zurueck.
    pub(crate) fn face(&self, id: FontId) -> Option<&Face> {
        self.faces
            .get(usize_of(id.0))
            .or_else(|| self.faces.first())
    }

    /// Familienname der Schrift (aus der Namenstabelle).
    #[must_use]
    pub fn family(&self, id: FontId) -> &str {
        self.face(id).map_or("", |f| f.family.as_str())
    }

    /// Metriken in em.
    #[must_use]
    pub fn metrics(&self, id: FontId) -> FontMetrics {
        self.face(id).map(|f| f.metrics).unwrap_or_default()
    }

    /// Kann die Schrift das Zeichen darstellen?
    #[must_use]
    pub fn has_char(&self, id: FontId, ch: char) -> bool {
        self.face(id).is_some_and(|f| f.has_char(ch))
    }

    /// Schrift fuer ein Zeichen: die gewuenschte, sonst der erste Rueckfall,
    /// der es kann, sonst die gewuenschte (zeigt dann ein leeres Kaestchen).
    pub(crate) fn resolve(&self, primary: FontId, ch: char) -> FontId {
        if self.has_char(primary, ch) {
            return primary;
        }
        self.fallbacks
            .iter()
            .copied()
            .find(|f| self.has_char(*f, ch))
            .unwrap_or(primary)
    }
}

fn load_face(blob: &Blob<u8>, index: u32) -> Result<Face, FontError> {
    let font = FontRef::from_index(blob.data(), index).map_err(invalid)?;
    let hb = harfrust::FontRef::from_index(blob.data(), index).map_err(invalid)?;
    let m = font.metrics(
        skrifa::instance::Size::unscaled(),
        skrifa::instance::LocationRef::default(),
    );
    let upem = f32::from(m.units_per_em.max(1));
    let metrics = FontMetrics {
        ascent: m.ascent / upem,
        descent: -m.descent / upem,
        line_gap: m.leading / upem,
        cap_height: m.cap_height.unwrap_or(m.ascent * CAP_HEIGHT_OF_ASCENT) / upem,
        x_height: m.x_height.unwrap_or(m.ascent * X_HEIGHT_OF_ASCENT) / upem,
    };
    Ok(Face {
        data: FontData::new(blob.clone(), index),
        upem,
        shaper: harfrust::ShaperData::new(&hb),
        metrics,
        family: family_name(&font),
    })
}

fn invalid(e: impl std::fmt::Display) -> FontError {
    FontError::Invalid(e.to_string())
}

fn family_name(font: &FontRef<'_>) -> String {
    [StringId::TYPOGRAPHIC_FAMILY_NAME, StringId::FAMILY_NAME]
        .into_iter()
        .find_map(|id| font.localized_strings(id).english_or_first())
        .map(|s| s.chars().collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embeds_selawik_with_fixed_ids() {
        let c = FontCollection::new();
        assert_eq!(c.len(), 2);
        assert!(!c.is_empty());
        assert_eq!(c.family(FontId::REGULAR), "Selawik");
        assert_eq!(c.family(FontId::SEMIBOLD), "Selawik");
        let m = c.metrics(FontId::REGULAR);
        assert!(m.ascent > 0.5 && m.descent > 0.1, "{m:?}");
        assert!((m.scaled(10.0).ascent - m.ascent * 10.0).abs() < 1e-5);
        for ch in ['ä', 'ö', 'ü', 'Ä', 'Ö', 'Ü', 'ß', '…', '€'] {
            assert!(c.has_char(FontId::REGULAR, ch), "{ch}");
        }
        assert!(!c.has_char(FontId::REGULAR, '漢'));
        // Unbekannte Kennung faellt auf Regular zurueck.
        assert_eq!(c.family(FontId(99)), "Selawik");
        assert!(format!("{c:?}").contains("faces"));
    }

    #[test]
    fn registers_rejects_and_resolves() {
        let mut c = FontCollection::new();
        let ids = c.register(SELAWIK_SEMIBOLD.to_vec()).unwrap();
        assert_eq!(ids, vec![FontId(2)]);
        let err = c.register(b"kein font".to_vec()).unwrap_err();
        assert!(err.to_string().contains("Schrift"));
        c.set_fallbacks(vec![FontId(2)]);
        assert_eq!(c.fallbacks(), &[FontId(2)]);
        assert_eq!(c.resolve(FontId::REGULAR, 'a'), FontId::REGULAR);
        assert_eq!(c.resolve(FontId::REGULAR, '漢'), FontId::REGULAR);
        let before = c.len();
        let found = c.load_system_fallbacks();
        assert!(c.len() >= before + found);
    }
}
