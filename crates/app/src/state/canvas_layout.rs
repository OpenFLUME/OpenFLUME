//! PRESENTATION-ONLY canvas coordinate normalisation (port of
//! `src/ui/canvasLayout.ts`).
//!
//! Older shipped models stored physical axial stations (metres) in canvas
//! `node.x`, which rendered every node within a few dozen pixels.  The solver
//! never reads canvas `x`/`y`; when a loaded file still has a sub-readable
//! x-span this stretches the columns to a readable pitch and centre-snaps every
//! element to the grid.  Idempotent.

use std::borrow::Cow;

use openflume_core::schema::NetworkConfig;

use super::canvas_geometry::*;

/// Below this x-span (px) a loaded model is considered physically scaled.
const MIN_READABLE_SPAN: f64 = 240.0;
/// Target horizontal pitch between adjacent coordinate columns.
const COLUMN_PITCH: f64 = 170.0;

/// Returns `Cow::Borrowed` when nothing moved (the TypeScript returned the same
/// reference).
pub fn normalize_canvas_layout(cfg: &NetworkConfig) -> Cow<'_, NetworkConfig> {
    let solids = cfg.solid_nodes.as_deref().unwrap_or(&[]);
    let mut xs: Vec<f64> = cfg
        .nodes
        .iter()
        .map(|n| n.x)
        .chain(solids.iter().map(|n| n.x))
        .collect();
    xs.sort_by(f64::total_cmp);
    xs.dedup();
    let span = if xs.len() >= 2 {
        xs[xs.len() - 1] - xs[0]
    } else {
        0.0
    };
    let k = if span.is_finite() && span > 0.0 && span < MIN_READABLE_SPAN {
        COLUMN_PITCH / (span / (xs.len() - 1) as f64)
    } else {
        1.0
    };
    let stretch = k > 1.5;
    let x0 = xs.first().copied().unwrap_or(0.0);
    let map_x = |x: f64| if stretch { x0 + (x - x0) * k } else { x };

    let mut out = cfg.clone();
    let mut changed = false;
    for node in &mut out.nodes {
        let size = fluid_node_size(node.node_type);
        let p = snap_origin_to_grid(CanvasPoint::new(map_x(node.x), node.y), size, size);
        if p.x != node.x || p.y != node.y {
            node.x = p.x;
            node.y = p.y;
            changed = true;
        }
    }
    for node in out.solid_nodes.iter_mut().flatten() {
        let p = snap_origin_to_grid(
            CanvasPoint::new(map_x(node.x), node.y),
            SOLID_NODE_SIZE,
            SOLID_NODE_SIZE,
        );
        if p.x != node.x || p.y != node.y {
            node.x = p.x;
            node.y = p.y;
            changed = true;
        }
    }
    for group in out.groups.iter_mut().flatten() {
        let p = snap_origin_to_grid(
            CanvasPoint::new(group.x, group.y),
            GROUP_WIDTH,
            GROUP_HEIGHT,
        );
        if p.x != group.x || p.y != group.y {
            group.x = p.x;
            group.y = p.y;
            changed = true;
        }
    }
    // Notes ride the same x stretch as the nodes: an annotation that stays put
    // while the network spreads out would end up pointing at the wrong element.
    for note in out.notes.iter_mut().flatten() {
        let p = snap_point_to_grid(CanvasPoint::new(map_x(note.x), note.y));
        if p.x != note.x || p.y != note.y {
            note.x = p.x;
            note.y = p.y;
            changed = true;
        }
    }
    if changed {
        Cow::Owned(out)
    } else {
        Cow::Borrowed(cfg)
    }
}
