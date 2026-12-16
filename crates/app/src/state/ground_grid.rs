//! The 3D view's ground grid: a grid on a horizontal plane in physical metres,
//! projected with the same camera as the model, so it moves, orbits and zooms
//! with the coordinates instead of sitting still behind them.
//!
//! The frame is z-up (see [`projection3d`](super::projection3d)), so "down" is
//! −z and the ground is a plane of constant z: `z = 0`, or the model's lowest
//! elevation when something sits below it (an all-inferred model hangs below
//! z = 0, because inferred z is minus the schematic y).  Lines sit on whole
//! multiples of the spacing in world x and y, so they are anchored to the
//! coordinates, not to the model's centroid.
//!
//! Spacing is a decade (… 0.1, 1, 10 m …) chosen per zoom: the minor spacing is
//! the smallest decade at least [`MIN_MINOR_PX`] apart on screen, the major
//! one ten times that.  The minor lines fade in between [`MIN_MINOR_PX`] and
//! [`FULL_MINOR_PX`], so when zooming out pushes them below the threshold the
//! old major lines (which are then exactly 10 × the threshold apart) take over
//! as fully drawn minor lines with no visible jump.
//!
//! Against aliasing: each family of parallel lines fades by its own on-screen
//! spacing (lines seen edge-on crowd together), the whole plane fades as it
//! turns edge-on (grazing view), and every line fades radially towards the
//! edge of a disc around the model and with depth.  Lines are emitted as short
//! pieces carrying their own alpha so the fades are smooth; the output goes
//! into a caller-owned buffer that is reused frame to frame.

use super::canvas_geometry::CANVAS_GRID_SIZE;
use super::physical_layout::{DEFAULT_METRES_PER_PIXEL, PhysicalLayout};
use super::projection3d::{Camera3D, Point3, project};

/// Minor lines closer than this on screen (px) are not drawn.
pub const MIN_MINOR_PX: f64 = 8.0;
/// Minor lines this far apart on screen (px) or more are fully drawn.
pub const FULL_MINOR_PX: f64 = 32.0;
/// At most this many lines of one family on each side of the centre; beyond it
/// a family's disc shrinks (deep zoom only).
pub const MAX_LINES_PER_SIDE: f64 = 60.0;
/// Pieces per line, for the radial and depth fades.
const PIECES: usize = 8;

/// Where the ground grid lies, in physical metres, plus the transform the
/// model's projection uses (so grid and model share one camera).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GroundFrame {
    /// Elevation of the ground plane (m).
    pub z: f64,
    /// Centre of the grid's disc on the plane (m).
    pub center: (f64, f64),
    /// Radius of the grid's disc (m).
    pub radius: f64,
    /// The layout's rotation centre (m) and schematic anchor (px).
    pub pivot: Point3,
    pub origin: (f64, f64),
    pub pixels_per_metre: f64,
}

/// The ground frame of a layout: the plane under the model, a disc that
/// comfortably holds the model's footprint and height.
pub fn ground_frame(layout: &PhysicalLayout) -> GroundFrame {
    let (mut lo, mut hi) = (
        Point3 {
            x: f64::INFINITY,
            y: f64::INFINITY,
            z: f64::INFINITY,
        },
        Point3 {
            x: f64::NEG_INFINITY,
            y: f64::NEG_INFINITY,
            z: f64::NEG_INFINITY,
        },
    );
    for p in layout.placements.values() {
        let p = p.point;
        lo = Point3 {
            x: lo.x.min(p.x),
            y: lo.y.min(p.y),
            z: lo.z.min(p.z),
        };
        hi = Point3 {
            x: hi.x.max(p.x),
            y: hi.y.max(p.y),
            z: hi.z.max(p.z),
        };
    }
    let pixels_per_metre = if layout.metres_per_pixel > 0.0 {
        1.0 / layout.metres_per_pixel
    } else {
        1.0 / DEFAULT_METRES_PER_PIXEL
    };
    if !lo.x.is_finite() {
        return GroundFrame {
            z: 0.0,
            center: (layout.pivot.x, layout.pivot.y),
            radius: 10.0,
            pivot: layout.pivot,
            origin: layout.origin,
            pixels_per_metre,
        };
    }
    let span = (hi.x - lo.x).max(hi.y - lo.y).max(hi.z - lo.z);
    GroundFrame {
        z: lo.z.min(0.0),
        center: ((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0),
        // A lone node still gets a floor of a few metres.
        radius: (span * 0.85).max(5.0),
        pivot: layout.pivot,
        origin: layout.origin,
        pixels_per_metre,
    }
}

/// What a grid piece is, for its colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GridLineKind {
    Minor,
    Major,
    /// The world x axis (the line y = 0 on the plane).
    AxisX,
    /// The world y axis (the line x = 0 on the plane).
    AxisY,
}

/// One piece of a grid line, in the layout's pixel space (the space of
/// [`project_layout`](super::physical_layout::project_layout): the canvas
/// view's world coordinates).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GridPiece {
    pub a: (f64, f64),
    pub b: (f64, f64),
    /// 0..1, every fade applied.
    pub alpha: f32,
    pub kind: GridLineKind,
}

/// `(minor, major)` spacing in metres for a screen scale of `px_per_metre`,
/// and the minor lines' zoom fade (0..1).
pub fn grid_spacing(px_per_metre: f64) -> (f64, f64, f64) {
    if !(px_per_metre.is_finite() && px_per_metre > 0.0) {
        return (1.0, 10.0, 0.0);
    }
    let minor = 10f64.powf((MIN_MINOR_PX / px_per_metre).log10().ceil());
    let fade = smoothstep(MIN_MINOR_PX, FULL_MINOR_PX, minor * px_per_metre);
    (minor, minor * 10.0, fade)
}

/// The 2D canvas grid's levels at canvas zoom `zoom` (screen px per world
/// px): `(minor, major, minor_fade)` in world px.  The minor spacing is the
/// snapping grid ([`CANVAS_GRID_SIZE`]) times the smallest power of ten that
/// is at least [`MIN_MINOR_PX_2D`] apart on screen, the major one ten times
/// that, and the minor lines fade in up to [`FULL_MINOR_PX_2D`].  As for the
/// 3D grid, a level switch is seamless: the outgoing minor lines have faded to
/// nothing and the incoming ones are the old majors, already at full
/// strength.  At every zoom some lines are drawn.
pub fn canvas_grid_spacing(zoom: f64) -> (f64, f64, f64) {
    if !(zoom.is_finite() && zoom > 0.0) {
        return (CANVAS_GRID_SIZE, CANVAS_GRID_SIZE * 10.0, 1.0);
    }
    let base_px = CANVAS_GRID_SIZE * zoom;
    let k = (MIN_MINOR_PX_2D / base_px).log10().ceil().max(0.0);
    let minor = CANVAS_GRID_SIZE * 10f64.powf(k);
    let fade = smoothstep(MIN_MINOR_PX_2D, FULL_MINOR_PX_2D, minor * zoom);
    (minor, minor * 10.0, fade)
}

/// 2D minor lines closer than this on screen (px) are not drawn (the old
/// fixed grid's cut-off).
pub const MIN_MINOR_PX_2D: f64 = 6.0;
/// 2D minor lines this far apart or more are fully drawn: the snapping grid
/// (15 px) is at full strength from 100 % zoom down to about 93 %.
pub const FULL_MINOR_PX_2D: f64 = 14.0;

fn smoothstep(e0: f64, e1: f64, x: f64) -> f64 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// How visible the plane is from this camera: 0 edge-on, 1 from above or
/// below.  The plane's normal is the up axis, so this follows |sin(pitch)|.
pub fn plane_visibility(camera: Camera3D) -> f64 {
    let up = project(
        Point3 {
            x: 0.0,
            y: 0.0,
            z: 1.0,
        },
        camera,
    );
    smoothstep(0.04, 0.35, up.depth.abs())
}

/// Write the grid pieces for `camera` at the canvas `zoom` into `out`
/// (cleared first).  Nothing is written when the plane is edge-on.
pub fn ground_grid(frame: &GroundFrame, camera: Camera3D, zoom: f64, out: &mut Vec<GridPiece>) {
    out.clear();
    let plane = plane_visibility(camera);
    if plane <= 0.0 || !(zoom.is_finite() && zoom > 0.0) || !frame.radius.is_finite() {
        return;
    }
    let screen_ppm = frame.pixels_per_metre * zoom;
    let (minor, major, minor_fade) = grid_spacing(screen_ppm);
    let to_px = |x: f64, y: f64| {
        let p = project(
            Point3 {
                x: x - frame.pivot.x,
                y: y - frame.pivot.y,
                z: frame.z - frame.pivot.z,
            },
            camera,
        );
        (
            (
                frame.origin.0 + p.x * frame.pixels_per_metre,
                frame.origin.1 + p.y * frame.pixels_per_metre,
            ),
            p.depth,
        )
    };
    // Screen directions of the world x and y unit steps (layout px per metre).
    let ex = project(
        Point3 {
            x: 1.0,
            y: 0.0,
            z: 0.0,
        },
        camera,
    );
    let ey = project(
        Point3 {
            x: 0.0,
            y: 1.0,
            z: 0.0,
        },
        camera,
    );
    // On-screen gap (per metre of offset) between parallel lines of
    // direction `d` stepped along `e`: e's component across d.
    let gap = |d: (f64, f64), e: (f64, f64)| {
        let len = d.0.hypot(d.1);
        if len < 1e-9 {
            return e.0.hypot(e.1);
        }
        ((e.0 * d.1 - e.1 * d.0) / len).abs()
    };
    let (dx, dy) = ((ex.x, ex.y), (ey.x, ey.y));
    // Lines along x are stepped in y, and the other way round.
    let along_x_gap = gap(dx, dy) * screen_ppm;
    let along_y_gap = gap(dy, dx) * screen_ppm;
    // The disc's depth range, for the depth fade.
    let fwd = (ex.depth, ey.depth);
    let reach = frame.radius * fwd.0.hypot(fwd.1);
    let (_, center_depth) = to_px(frame.center.0, frame.center.1);
    let depth_t = |d: f64| {
        if reach < 1e-9 {
            0.0
        } else {
            ((d - (center_depth - reach)) / (2.0 * reach)).clamp(0.0, 1.0)
        }
    };
    // `along_x`: the line runs along world x at y = `offset`.
    let mut line = |along_x: bool, offset: f64, radius: f64, alpha: f64, kind: GridLineKind| {
        let (c_along, c_across) = if along_x {
            frame.center
        } else {
            (frame.center.1, frame.center.0)
        };
        let off = offset - c_across;
        if off.abs() >= radius {
            return;
        }
        let half = (radius * radius - off * off).sqrt();
        let point = |s: f64| {
            if along_x {
                to_px(c_along + s, offset)
            } else {
                to_px(offset, c_along + s)
            }
        };
        let mut prev = point(-half);
        for i in 1..=PIECES {
            let s = -half + 2.0 * half * i as f64 / PIECES as f64;
            let next = point(s);
            let mid_s = s - half / PIECES as f64;
            let r = (mid_s * mid_s + off * off).sqrt() / radius;
            let radial = 1.0 - smoothstep(0.55, 1.0, r);
            let depth = 1.0 - 0.5 * depth_t((prev.1 + next.1) / 2.0);
            let a = alpha * plane * radial * depth;
            if a > 0.004 {
                out.push(GridPiece {
                    a: prev.0,
                    b: next.0,
                    alpha: a as f32,
                    kind,
                });
            }
            prev = next;
        }
    };
    for (along_x, family_gap) in [(true, along_x_gap), (false, along_y_gap)] {
        let c_across = if along_x {
            frame.center.1
        } else {
            frame.center.0
        };
        for (step, base_alpha, kind, min_px, full_px) in [
            (minor, minor_fade, GridLineKind::Minor, 4.0, 16.0),
            (major, 1.0, GridLineKind::Major, 3.0, 10.0),
        ] {
            let alpha = base_alpha * smoothstep(min_px, full_px, step * family_gap);
            if alpha <= 0.0 {
                continue;
            }
            let radius = frame.radius.min(step * MAX_LINES_PER_SIDE);
            let first = ((c_across - radius) / step).ceil() as i64;
            let last = ((c_across + radius) / step).floor() as i64;
            for k in first..=last {
                // A minor line under a major one, or a major one under an axis,
                // is drawn once, by the stronger family.
                if kind == GridLineKind::Minor && k % 10 == 0 {
                    continue;
                }
                if k == 0 {
                    continue;
                }
                line(along_x, k as f64 * step, radius, alpha, kind);
            }
        }
        // The axis through the origin: it is a major line too, so it shows
        // whenever the majors of its family do.
        let axis_alpha = smoothstep(3.0, 10.0, major * family_gap);
        if axis_alpha > 0.0 {
            let kind = if along_x {
                GridLineKind::AxisX
            } else {
                GridLineKind::AxisY
            };
            line(along_x, 0.0, frame.radius, axis_alpha, kind);
        }
    }
}
