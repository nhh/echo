//! Begrenzter Cache geformter Laeufe mit zwei Generationen: Treffer aus der
//! alten Generation wandern in die neue; ist die neue voll, wird die alte
//! verworfen. So bleibt, was jeden Frame gezeichnet wird, und der Speicher
//! ist auf zwei Generationen begrenzt, ohne Buchfuehrung je Zugriff.

use std::collections::HashMap;
use std::sync::Arc;

use super::{FontId, ShapedText};

/// Zaehler fuer Messungen und Tests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CacheStats {
    pub hits: u64,
    pub misses: u64,
    pub entries: usize,
}

type Key = (FontId, String);

#[derive(Debug)]
pub(crate) struct ShapeCache {
    current: HashMap<Key, Arc<ShapedText>>,
    old: HashMap<Key, Arc<ShapedText>>,
    capacity: usize,
    hits: u64,
    misses: u64,
}

impl ShapeCache {
    pub(crate) fn new(capacity: usize) -> Self {
        Self {
            current: HashMap::new(),
            old: HashMap::new(),
            capacity: capacity.max(1),
            hits: 0,
            misses: 0,
        }
    }

    pub(crate) fn get(&mut self, font: FontId, text: &str) -> Option<Arc<ShapedText>> {
        let key = (font, text.to_owned());
        if let Some(s) = self.current.get(&key) {
            self.hits += 1;
            return Some(s.clone());
        }
        if let Some(s) = self.old.remove(&key) {
            self.hits += 1;
            self.insert(font, text, s.clone());
            return Some(s);
        }
        self.misses += 1;
        None
    }

    pub(crate) fn insert(&mut self, font: FontId, text: &str, value: Arc<ShapedText>) {
        if self.current.len() >= self.capacity {
            self.old = std::mem::take(&mut self.current);
        }
        self.current.insert((font, text.to_owned()), value);
    }

    pub(crate) fn clear(&mut self) {
        self.current.clear();
        self.old.clear();
    }

    pub(crate) fn stats(&self) -> CacheStats {
        CacheStats {
            hits: self.hits,
            misses: self.misses,
            entries: self.current.len() + self.old.len(),
        }
    }
}
