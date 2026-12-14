//! Resolves every canvas element to a physical point in the z-up lab frame so
//! the 3D view has something to project (port of `src/ui/physicalLayout.ts`).
//!
//! The model carries two independent coordinate systems: canvas `x` / `y` are
//! schematic PIXELS (grid-snapped, never solver input) while `position {x,y,z}`
//! is optional physical METRES.  Most authored models set only `position.x`, and
//! many set nothing at all, so a literal physical renderer would collapse them
//! to a line or drop them entirely.
//!
//! This module therefore falls back PER AXIS:
//!
//! ```text
//! physical x  ←  position.x   else  canvasX * metresPerPixel
//! physical z  ←  position.z   else −canvasY * metresPerPixel   (z is up,
//!                                   screen y grows down)
//! physical y  ←  position.y   else  0                          (depth)
//! ```
//!
//! Two consequences make the 2D/3D toggle legible.  Inferred coordinates land on
//! the same scale as real ones, so the two mix without a visible seam; and at the
//! Front camera an all-inferred model projects back to exactly its schematic
//! layout, so entering 3D reads as tilting the familiar diagram rather than
//! jumping to an unrecognisable scene.
//!
//! Formula-bound axes (`{ expr }`) count as unset here: resolving them needs the
//! parameter-binding pass, which is not a view concern.  They fall back and are
//! reported as inferred.

use std::collections::HashMap;

use openflume_core::js_compat::{js_max_all, js_min_all};
use openflume_core::schema::{NodeKind, Param, PhysicalPosition};

use super::canvas_geometry::{
    SOLID_NODE_SIZE, fluid_node_center, fluid_node_size, solid_node_center,
};
use super::projection3d::{Camera3D, Point3, ProjectedPoint, project};

/// Metres per schematic pixel used when the model gives no way to derive a
/// scale.  At the 170 px column pitch written by the current builders this is an
/// ~8.5 m spacing between adjacent nodes: plant scale, so inferred depth and
/// real depth stay comparable.
pub const DEFAULT_METRES_PER_PIXEL: f64 = 0.05;

#[derive(Debug, Clone, PartialEq)]
pub struct PositionedElement {
    pub id: String,
    /// Schematic pixels (top-left origin).
    pub x: f64,
    pub y: f64,
    pub position: Option<PhysicalPosition>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FluidElement {
    pub element: PositionedElement,
    pub kind: NodeKind,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Inferred {
    pub x: bool,
    pub y: bool,
    pub z: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhysicalPlacement {
    pub point: Point3,
    /// Which axes were filled from the schematic rather than authored.
    pub inferred: Inferred,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PhysicalLayout {
    /// Physical centre of every element, keyed by element id.
    pub placements: HashMap<String, PhysicalPlacement>,
    /// Half-size (px) of each element's glyph, for centre↔origin conversion.
    pub half_sizes: HashMap<String, f64>,
    pub metres_per_pixel: f64,
    /// Rotation centre, so orbiting spins the model in place.
    pub pivot: Point3,
    /// Schematic centroid (px) the projection is anchored to.
    pub origin: (f64, f64),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScreenPlacement {
    pub projected: ProjectedPoint,
    /// Normalised depth across the model: 0 nearest, 1 farthest.
    pub t: f64,
}

/// A finite literal axis (a formula or a non-finite number counts as unset).
fn finite(param: Option<&Param>) -> Option<f64> {
    match param {
        Some(Param::Value(v)) if v.is_finite() => Some(*v),
        _ => None,
    }
}

fn span(values: &[f64]) -> f64 {
    if values.len() < 2 {
        return 0.0;
    }
    js_max_all(values.iter().copied()) - js_min_all(values.iter().copied())
}

/// Metres per pixel implied by the model itself: if enough elements carry a real
/// `position.x`, the ratio of the physical x-span to the schematic x-span puts
/// inferred coordinates on the authored scale.  Falls back to the constant when
/// the model has no physical extent to measure.
pub fn derive_metres_per_pixel(elements: &[&PositionedElement]) -> f64 {
    let (physical, canvas): (Vec<f64>, Vec<f64>) = elements
        .iter()
        .filter_map(|el| finite(el.position.as_ref().and_then(|p| p.x.as_ref())).map(|p| (p, el.x)))
        .unzip();
    let physical_span = span(&physical);
    let canvas_span = span(&canvas);
    if physical_span > 0.0 && canvas_span > 0.0 {
        return physical_span / canvas_span;
    }
    DEFAULT_METRES_PER_PIXEL
}

/// Resolve one element's physical centre.  `centre` is the element's rendered
/// centre in schematic pixels, which is what the projection needs: using the
/// stored top-left origin instead would rotate the model about a half-glyph
/// offset.
fn placement_for(
    position: Option<&PhysicalPosition>,
    centre: (f64, f64),
    metres_per_pixel: f64,
) -> PhysicalPlacement {
    let px = finite(position.and_then(|p| p.x.as_ref()));
    let py = finite(position.and_then(|p| p.y.as_ref()));
    let pz = finite(position.and_then(|p| p.z.as_ref()));
    PhysicalPlacement {
        point: Point3 {
            x: px.unwrap_or(centre.0 * metres_per_pixel),
            y: py.unwrap_or(0.0),
            z: pz.unwrap_or(-centre.1 * metres_per_pixel),
        },
        inferred: Inferred {
            x: px.is_none(),
            y: py.is_none(),
            z: pz.is_none(),
        },
    }
}

/// Build the physical layout for the elements currently on a canvas.  Takes the
/// visible sets rather than a whole config so a group/subnetwork tab pivots
/// about its own members instead of the whole plant.
pub fn physical_layout(
    nodes: &[FluidElement],
    solid_nodes: &[PositionedElement],
) -> PhysicalLayout {
    let all: Vec<&PositionedElement> = nodes
        .iter()
        .map(|n| &n.element)
        .chain(solid_nodes.iter())
        .collect();
    let metres_per_pixel = derive_metres_per_pixel(&all);

    let mut placements = HashMap::new();
    let mut half_sizes = HashMap::new();
    let (mut sx, mut sy, mut sz, mut scx, mut scy) = (0.0, 0.0, 0.0, 0.0, 0.0);
    let mut add = |id: &str, centre: (f64, f64), position: Option<&PhysicalPosition>, half: f64| {
        let placement = placement_for(position, centre, metres_per_pixel);
        sx += placement.point.x;
        sy += placement.point.y;
        sz += placement.point.z;
        scx += centre.0;
        scy += centre.1;
        placements.insert(id.to_string(), placement);
        half_sizes.insert(id.to_string(), half);
    };
    for n in nodes {
        let c = fluid_node_center(n.element.x, n.element.y, n.kind);
        add(
            &n.element.id,
            (c.x, c.y),
            n.element.position.as_ref(),
            fluid_node_size(n.kind) / 2.0,
        );
    }
    for s in solid_nodes {
        let c = solid_node_center(s.x, s.y);
        add(
            &s.id,
            (c.x, c.y),
            s.position.as_ref(),
            SOLID_NODE_SIZE / 2.0,
        );
    }

    let count = if placements.is_empty() {
        1.0
    } else {
        placements.len() as f64
    };
    PhysicalLayout {
        placements,
        half_sizes,
        metres_per_pixel,
        pivot: Point3 {
            x: sx / count,
            y: sy / count,
            z: sz / count,
        },
        origin: (scx / count, scy / count),
    }
}

/// Project a layout to schematic-pixel centres for a given camera.
///
/// Scaling by the inverse of `metres_per_pixel` is what makes the Front camera an
/// exact identity on inferred coordinates, and it keeps projected spacing in the
/// same pixel range as the 2D canvas so the existing zoom, fit and glyph sizes
/// stay calibrated.
pub fn project_layout(
    layout: &PhysicalLayout,
    camera: Camera3D,
) -> HashMap<String, ScreenPlacement> {
    let pixels_per_metre = if layout.metres_per_pixel > 0.0 {
        1.0 / layout.metres_per_pixel
    } else {
        1.0 / DEFAULT_METRES_PER_PIXEL
    };
    let mut projected: Vec<(&String, ProjectedPoint)> = Vec::with_capacity(layout.placements.len());
    let (mut min_depth, mut max_depth) = (f64::INFINITY, f64::NEG_INFINITY);
    for (id, placement) in &layout.placements {
        let p = project(
            Point3 {
                x: placement.point.x - layout.pivot.x,
                y: placement.point.y - layout.pivot.y,
                z: placement.point.z - layout.pivot.z,
            },
            camera,
        );
        min_depth = min_depth.min(p.depth);
        max_depth = max_depth.max(p.depth);
        projected.push((id, p));
    }
    let depth_range = max_depth - min_depth;
    projected
        .into_iter()
        .map(|(id, p)| {
            (
                id.clone(),
                ScreenPlacement {
                    projected: ProjectedPoint {
                        x: layout.origin.0 + p.x * pixels_per_metre,
                        y: layout.origin.1 + p.y * pixels_per_metre,
                        depth: p.depth,
                    },
                    t: if depth_range > 1e-9 {
                        (p.depth - min_depth) / depth_range
                    } else {
                        0.0
                    },
                },
            )
        })
        .collect()
}
