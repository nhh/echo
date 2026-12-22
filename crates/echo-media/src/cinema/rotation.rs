//! Gedrehte Videos: ein Handy nimmt im Querformat auf und schreibt dazu, wie
//! es gehalten wurde. Ohne das laege jedes Hochformat auf der Seite.

use crate::video::I420;

/// So viele Pixel am Stueck: bei einer Vierteldrehung liest jede Zielzeile
/// eine Quellspalte, in Kacheln bleibt das im Cache.
const TILE: usize = 32;

/// Um wie viel das dekodierte Bild im Uhrzeigersinn gedreht gezeigt wird.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Rotation {
    #[default]
    None,
    Quarter,
    Half,
    ThreeQuarter,
}

impl Rotation {
    /// Die Seiten nach der Drehung; dieselbe Rechnung fuehrt auch zurueck.
    #[must_use]
    pub fn turned(self, (width, height): (u32, u32)) -> (u32, u32) {
        match self {
            Self::None | Self::Half => (width, height),
            Self::Quarter | Self::ThreeQuarter => (height, width),
        }
    }

    #[must_use]
    pub fn apply(self, picture: I420) -> I420 {
        if self == Self::None {
            return picture;
        }
        let size = (picture.width, picture.height);
        let chroma = (size.0 / 2, size.1 / 2);
        let (width, height) = match self {
            Self::None | Self::Half => size,
            Self::Quarter | Self::ThreeQuarter => (size.1, size.0),
        };
        I420 {
            width,
            height,
            y: self.plane(&picture.y, size),
            u: self.plane(&picture.u, chroma),
            v: self.plane(&picture.v, chroma),
        }
    }

    fn plane(self, source: &[u8], (width, height): (usize, usize)) -> Vec<u8> {
        let mut out = vec![0u8; width * height];
        for top in (0..height).step_by(TILE) {
            for left in (0..width).step_by(TILE) {
                for y in top..(top + TILE).min(height) {
                    for x in left..(left + TILE).min(width) {
                        let to = match self {
                            Self::None => y * width + x,
                            Self::Quarter => x * height + (height - 1 - y),
                            Self::Half => (height - 1 - y) * width + (width - 1 - x),
                            Self::ThreeQuarter => (width - 1 - x) * height + y,
                        };
                        out[to] = source[y * width + x];
                    }
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turns_clockwise() {
        // 1 2 3
        // 4 5 6
        let source = [1, 2, 3, 4, 5, 6];
        let turned = |r: Rotation| r.plane(&source, (3, 2));
        assert_eq!(turned(Rotation::None), source);
        assert_eq!(turned(Rotation::Quarter), [4, 1, 5, 2, 6, 3]);
        assert_eq!(turned(Rotation::Half), [6, 5, 4, 3, 2, 1]);
        assert_eq!(turned(Rotation::ThreeQuarter), [3, 6, 2, 5, 1, 4]);
    }

    #[test]
    fn portrait_pictures_swap_their_sides() {
        let mut picture = I420::black(64, 48);
        picture.y[0] = 200;
        let turned = Rotation::Quarter.apply(picture.clone());
        assert_eq!((turned.width, turned.height), (48, 64));
        assert_eq!(turned.y[47], 200);
        assert_eq!(turned.u.len(), 24 * 32);
        let back = Rotation::ThreeQuarter.apply(turned);
        assert_eq!(back.y, picture.y);
        assert_eq!(Rotation::Quarter.turned((1920, 1080)), (1080, 1920));
        assert_eq!(Rotation::Half.turned((1920, 1080)), (1920, 1080));
    }
}
