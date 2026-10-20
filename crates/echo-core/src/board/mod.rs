//! Die Tafel beim Client (echo-183): Formen und ihr JSON, Geometrie und
//! Treffer, das Dokument mit Rueckgaengig und dem Echo des Servers, und die
//! offene Tafel, die Ereignisse der Session aufnimmt. Reine Typen und
//! Funktionen; gezeichnet wird in der Oberflaeche.

mod document;
mod geometry;
mod live;
mod shape;

pub use document::{BoardChange, BoardDocument};
pub use geometry::{BoardRect, Vec2, arrow_ends, bounds, distance_to_segment, hit, stroke_width};
pub use live::{FLUSH_INTERVAL, LASER_LIFE, LiveBoard, POINTER_INTERVAL, POINTER_TIMEOUT, Pointer};
pub use shape::{
    ArrowEnd, BoardColor, BoardDash, BoardFill, BoardShape, BoardSize, MAX_SHAPE_JSON, ShapeKind,
};

/// Eine Tafel in der Liste eines Kanals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardInfo {
    pub id: String,
    pub name: String,
}

impl From<echo_protocol::BoardDto> for BoardInfo {
    fn from(board: echo_protocol::BoardDto) -> Self {
        Self {
            id: board.id,
            name: board.name,
        }
    }
}
