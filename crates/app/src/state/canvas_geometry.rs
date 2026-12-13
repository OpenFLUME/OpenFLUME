//! Rendered dimensions of canvas elements and the centres / anchors derived
//! from them (port of `src/ui/canvasGeometry.ts`).
//!
//! Edge geometry picks connection sides from node centres, so the sizes here
//! MUST match the glyphs the canvas draws: this module is the contract between
//! edge geometry and the node painters.  Helpers take structural inputs so the
//! module stays free of schema dependencies and trivially testable.

use openflume_core::js_compat::js_round;
use openflume_core::schema::NodeKind;

/// Boundary fluid node glyph (rounded square), canvas px.
pub const FLUID_BOUNDARY_SIZE: f64 = 26.0;
/// Internal fluid node glyph (circle / junction dot).
pub const FLUID_INTERNAL_SIZE: f64 = 22.0;
/// Solid / ambient node glyph (diamond).
pub const SOLID_NODE_SIZE: f64 = 26.0;
/// Group container box.
pub const GROUP_WIDTH: f64 = 140.0;
pub const GROUP_HEIGHT: f64 = 80.0;
/// Default note card width; minimums are what the resize handle clamps to.
pub const NOTE_WIDTH: f64 = 180.0;
pub const NOTE_MIN_HEIGHT: f64 = 60.0;
pub const NOTE_MIN_WIDTH: f64 = 90.0;
/// Background and placement grid spacing.
pub const CANVAS_GRID_SIZE: f64 = 15.0;

/// Gap between the bottom of a node glyph and its label stack.
pub const NODE_LABEL_GAP: f64 = 3.0;
/// Ghost nodes (external endpoints in a group tab) sit one px closer.
pub const GHOST_LABEL_GAP: f64 = 2.0;
/// Per-kind maxima of the label anchor, for declutter estimates.
pub const FLUID_NODE_LABEL_OFFSET_Y: f64 = FLUID_BOUNDARY_SIZE + NODE_LABEL_GAP + 1.0;
pub const SOLID_NODE_LABEL_OFFSET_Y: f64 = SOLID_NODE_SIZE + NODE_LABEL_GAP + 1.0;

/// Size of the P&ID symbol drawn on the midpoint of a branch run.
pub const EDGE_GLYPH_SIZE: f64 = 22.0;
/// Run length below which the on-line glyph is omitted.
pub const EDGE_GLYPH_MIN_RUN: f64 = 34.0;
/// Run length at or above which the glyph renders full size.
pub const EDGE_GLYPH_FULL_RUN: f64 = 72.0;
/// Screen-space distance from the run midpoint to the result chip.
pub const EDGE_CHIP_OFFSET: f64 = 32.0;
/// Invisible interaction width around an edge path.
pub const EDGE_INTERACTION_WIDTH: f64 = 24.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CanvasPoint {
    pub x: f64,
    pub y: f64,
}

impl CanvasPoint {
    pub const fn new(x: f64, y: f64) -> Self {
        CanvasPoint { x, y }
    }
}

/// Rendered note box, falling back to the default / auto size.
pub fn note_size(width: Option<f64>, height: Option<f64>) -> (f64, f64) {
    (
        width.unwrap_or(NOTE_WIDTH),
        height.unwrap_or(NOTE_MIN_HEIGHT),
    )
}

pub fn fluid_node_size(kind: NodeKind) -> f64 {
    match kind {
        NodeKind::Boundary => FLUID_BOUNDARY_SIZE,
        NodeKind::Internal => FLUID_INTERNAL_SIZE,
    }
}

pub fn fluid_node_center(x: f64, y: f64, kind: NodeKind) -> CanvasPoint {
    let s = fluid_node_size(kind);
    CanvasPoint::new(x + s / 2.0, y + s / 2.0)
}

pub fn solid_node_center(x: f64, y: f64) -> CanvasPoint {
    CanvasPoint::new(x + SOLID_NODE_SIZE / 2.0, y + SOLID_NODE_SIZE / 2.0)
}

pub fn group_center(x: f64, y: f64) -> CanvasPoint {
    CanvasPoint::new(x + GROUP_WIDTH / 2.0, y + GROUP_HEIGHT / 2.0)
}

/// Inverse of [`group_center`].
pub fn group_origin_for_center(cx: f64, cy: f64) -> CanvasPoint {
    CanvasPoint::new(cx - GROUP_WIDTH / 2.0, cy - GROUP_HEIGHT / 2.0)
}

/// Top-left origin that puts an element's centre on the nearest grid point.
pub fn snap_origin_to_grid(origin: CanvasPoint, width: f64, height: f64) -> CanvasPoint {
    let g = CANVAS_GRID_SIZE;
    CanvasPoint::new(
        js_round((origin.x + width / 2.0) / g) * g - width / 2.0,
        js_round((origin.y + height / 2.0) / g) * g - height / 2.0,
    )
}

/// Snap a top-left origin straight onto the grid.  For an element whose stored
/// position IS its corner and whose size the user can change (a note card):
/// snapping the CENTRE would leave a half-grid residue on odd sizes and walk
/// the element downhill on every touch.
pub fn snap_point_to_grid(point: CanvasPoint) -> CanvasPoint {
    let g = CANVAS_GRID_SIZE;
    CanvasPoint::new(js_round(point.x / g) * g, js_round(point.y / g) * g)
}

/// Top-left origin for an element dropped with its centre at a pointer point.
pub fn grid_origin_for_center(center: CanvasPoint, width: f64, height: f64) -> CanvasPoint {
    let g = CANVAS_GRID_SIZE;
    CanvasPoint::new(
        js_round(center.x / g) * g - width / 2.0,
        js_round(center.y / g) * g - height / 2.0,
    )
}

pub fn node_label_top(node_size: f64) -> f64 {
    node_size + NODE_LABEL_GAP
}

pub fn ghost_label_top(node_size: f64) -> f64 {
    node_size + GHOST_LABEL_GAP
}

/// Exact y offset of a fluid node's label anchor, per node kind.
pub fn fluid_node_label_offset_y(kind: NodeKind) -> f64 {
    node_label_top(fluid_node_size(kind)) + 1.0
}

/// Straight-run geometry between two edge anchor points.  The same numbers
/// drive the on-line symbol transform and the chip placement.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeRun {
    pub length: f64,
    /// Direction source → target in degrees, screen coordinates (+y down).
    pub angle_deg: f64,
    pub mid_x: f64,
    pub mid_y: f64,
    /// Unit normal to the chip side; zero-length runs fall back to straight down.
    pub normal_x: f64,
    pub normal_y: f64,
}

pub fn edge_run(sx: f64, sy: f64, tx: f64, ty: f64) -> EdgeRun {
    let dx = tx - sx;
    let dy = ty - sy;
    let length = dx.hypot(dy);
    let live = length > 1e-9;
    EdgeRun {
        length,
        angle_deg: if live {
            dy.atan2(dx) * 180.0 / std::f64::consts::PI
        } else {
            0.0
        },
        mid_x: (sx + tx) / 2.0,
        mid_y: (sy + ty) / 2.0,
        normal_x: if live { -dy / length } else { 0.0 },
        normal_y: if live { dx / length } else { 1.0 },
    }
}

/// On-line glyph scale: 0 hides it (run too short), then linear up to full size.
pub fn edge_glyph_scale(run_length: f64) -> f64 {
    if run_length < EDGE_GLYPH_MIN_RUN {
        return 0.0;
    }
    (run_length / EDGE_GLYPH_FULL_RUN).min(1.0)
}
