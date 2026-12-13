//! Geometry-aware edge anchoring (port of `src/ui/connectionGeometry.ts`).
//!
//! The connection sides are picked from the relative geometry of the two
//! endpoints.  Axis choice is dominant-axis with a modest tie band: the
//! vertical axis must dominate by [`VERTICAL_DOMINANCE`] before a connection
//! turns vertical, and near-ties resolve horizontal (most network diagrams read
//! left → right).  The band acts as hysteresis so dragging a node across the
//! diagonal does not make the edge chatter between sides.  Pure and
//! deterministic.

use super::canvas_geometry::CanvasPoint;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Top,
    Right,
    Bottom,
    Left,
}

impl Side {
    pub fn as_str(self) -> &'static str {
        match self {
            Side::Top => "top",
            Side::Right => "right",
            Side::Bottom => "bottom",
            Side::Left => "left",
        }
    }

    /// Outward unit direction in screen coordinates (+y down).
    pub fn outward(self) -> (f64, f64) {
        match self {
            Side::Top => (0.0, -1.0),
            Side::Right => (1.0, 0.0),
            Side::Bottom => (0.0, 1.0),
            Side::Left => (-1.0, 0.0),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConnectionOrientation {
    pub source_side: Side,
    pub target_side: Side,
}

impl ConnectionOrientation {
    pub fn source_handle(self) -> String {
        format!("s-{}", self.source_side.as_str())
    }
    pub fn target_handle(self) -> String {
        format!("t-{}", self.target_side.as_str())
    }
}

/// Vertical must dominate horizontal by this factor to choose Top / Bottom.
pub const VERTICAL_DOMINANCE: f64 = 1.25;

/// Fallback when geometry is unavailable: the common left → right reading.
pub const DEFAULT_ORIENTATION: ConnectionOrientation = ConnectionOrientation {
    source_side: Side::Right,
    target_side: Side::Left,
};

/// Sides a source → target connection should leave / enter, given the two node
/// CENTRES in canvas coordinates (+y points DOWN).
pub fn connection_orientation(source: CanvasPoint, target: CanvasPoint) -> ConnectionOrientation {
    let dx = target.x - source.x;
    let dy = target.y - source.y;
    let (source_side, target_side) = if dy.abs() > dx.abs() * VERTICAL_DOMINANCE {
        if dy > 0.0 {
            (Side::Bottom, Side::Top)
        } else {
            (Side::Top, Side::Bottom)
        }
    } else if dx >= 0.0 {
        (Side::Right, Side::Left)
    } else {
        (Side::Left, Side::Right)
    };
    ConnectionOrientation {
        source_side,
        target_side,
    }
}
