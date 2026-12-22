//! P&ID glyphs: node shapes and the on-line component symbols.
//!
//! Runs are straight, or curved where the edge router fans overlapping
//! edges out (see `route.rs`), with no arrowheads.  The symbol vocabulary follows the
//! conventional process-schematic shapes: valve = bow-tie, check valve =
//! triangle + bar, pump = circle with a delta, orifice = two plates, and so on.
//! Unknown / advanced components fall back to a compact labelled box.

use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2, pos2, vec2};

use super::scene::NodeShape;
use crate::ui::theme;

/// Colour of an element's body.
pub fn node_color(shape: NodeShape) -> Color32 {
    match shape {
        NodeShape::Internal => theme::NODE_FLUID,
        NodeShape::Boundary => theme::NODE_BOUNDARY,
        NodeShape::Solid => theme::NODE_SOLID,
        NodeShape::Ambient => theme::NODE_AMBIENT,
    }
}

/// Draw a node glyph centred at `c` at the given screen `scale`.
pub fn draw_node(
    painter: &Painter,
    shape: NodeShape,
    c: Pos2,
    scale: f32,
    selected: bool,
    hovered: bool,
    ghost: bool,
    tint: Option<Color32>,
) {
    let size = shape.size() * scale;
    let h = size / 2.0;
    let fill = if ghost {
        theme::NODE_GHOST
    } else {
        tint.unwrap_or_else(|| node_color(shape))
    };
    let outline = theme::stroke(1.5, theme::NODE_OUTLINE);
    match shape {
        NodeShape::Internal => {
            painter.circle_filled(c, h, fill);
            painter.circle_stroke(c, h, outline);
        }
        NodeShape::Boundary => {
            let r = egui::Rect::from_center_size(c, vec2(size, size));
            painter.rect_filled(r, 4.0 * scale, fill);
            painter.rect_stroke(r, 4.0 * scale, outline, StrokeKind::Inside);
        }
        NodeShape::Solid | NodeShape::Ambient => {
            let pts = vec![
                pos2(c.x, c.y - h),
                pos2(c.x + h, c.y),
                pos2(c.x, c.y + h),
                pos2(c.x - h, c.y),
            ];
            if shape == NodeShape::Ambient {
                painter.add(Shape::convex_polygon(
                    pts.clone(),
                    theme::with_alpha(fill, 60),
                    Stroke::NONE,
                ));
                let mut closed = pts.clone();
                closed.push(pts[0]);
                painter.extend(Shape::dashed_line(
                    &closed,
                    theme::stroke(1.6, fill),
                    4.0,
                    3.0,
                ));
            } else {
                painter.add(Shape::convex_polygon(pts, fill, outline));
            }
        }
    }
    if ghost {
        painter.circle_stroke(c, h + 2.0, theme::stroke(1.0, theme::NODE_GHOST));
    }
    if selected {
        painter.circle_stroke(c, h + 4.0, theme::stroke(2.0, theme::SELECT));
    } else if hovered {
        painter.circle_stroke(c, h + 3.0, theme::stroke(1.0, theme::LINE_FOCUS));
    }
}

/// A drawn edge in screen space: its polyline (two points when straight),
/// the curve's middle and the tangent there.
#[derive(Debug, Clone, Copy)]
pub struct EdgePath<'a> {
    pub pts: &'a [Pos2],
    pub mid: Pos2,
    pub dir: Vec2,
}

impl<'a> EdgePath<'a> {
    /// A straight run from `a` to `b` (`buf` holds its two points).
    pub fn straight(a: Pos2, b: Pos2, buf: &'a mut [Pos2; 2]) -> Self {
        *buf = [a, b];
        EdgePath {
            pts: buf,
            mid: a + (b - a) * 0.5,
            dir: (b - a).normalized(),
        }
    }
}

/// The part of the polyline `pts` between arc lengths `from` and `to`.
fn sub_path(pts: &[Pos2], from: f32, to: f32) -> Vec<Pos2> {
    let mut out = Vec::with_capacity(pts.len());
    let mut s = 0.0;
    for w in pts.windows(2) {
        let (a, b) = (w[0], w[1]);
        let len = (b - a).length();
        let (s0, s1) = (s, s + len);
        s = s1;
        if s1 < from || s0 > to || len <= 0.0 {
            continue;
        }
        let at = |x: f32| a + (b - a) * ((x - s0) / len).clamp(0.0, 1.0);
        if out.is_empty() {
            out.push(at(from.max(s0)));
        }
        out.push(at(to.min(s1)));
    }
    out
}

fn path_length(pts: &[Pos2]) -> f32 {
    pts.windows(2).map(|w| (w[1] - w[0]).length()).sum()
}

/// Draw the run of a fluid branch along `path` with its component symbol
/// at the curve's middle, turned to its tangent (`glyph_scale` of 0 omits
/// the symbol on runs too short to carry it).
pub fn draw_branch(
    painter: &Painter,
    path: EdgePath,
    component: &str,
    glyph_scale: f32,
    zoom: f32,
    selected: bool,
    hovered: bool,
    tint: Option<Color32>,
) {
    let color = if selected {
        theme::SELECT
    } else if hovered {
        theme::LINE_FOCUS
    } else {
        tint.unwrap_or(theme::EDGE_BRANCH)
    };
    let w = if selected { 2.5 } else { 2.0 };
    let (dir, mid) = (path.dir, path.mid);
    let sym = 11.0 * zoom * glyph_scale;
    let line = |pts: Vec<Pos2>| match pts[..] {
        [] | [_] => {}
        [a, b] => {
            painter.line_segment([a, b], theme::stroke(w, color));
        }
        _ => {
            painter.add(Shape::line(pts, theme::stroke(w, color)));
        }
    };
    if glyph_scale > 0.0 && symbol_interrupts_run(component) {
        let len = path_length(path.pts);
        line(sub_path(path.pts, 0.0, len / 2.0 - sym));
        line(sub_path(path.pts, len / 2.0 + sym, len));
    } else {
        line(path.pts.to_vec());
    }
    if glyph_scale > 0.0 {
        draw_symbol(painter, component, mid, dir, sym, color, w);
    }
}

/// Draw a conductor's dashed run along `path` with its kind's mark at the
/// curve's middle, turned to its tangent.
/// A moving-boundary interface: a dotted tie between the two chambers with
/// the boundary across its middle (a bar for a piston or diaphragm, a
/// zig-zag for a bellows).
pub fn draw_interface(
    painter: &Painter,
    path: EdgePath,
    kind: &str,
    zoom: f32,
    selected: bool,
    hovered: bool,
    tint: Option<Color32>,
) {
    let color = if selected {
        theme::SELECT
    } else if hovered {
        theme::LINE_FOCUS
    } else {
        tint.unwrap_or(theme::EDGE_BRANCH)
    };
    painter.extend(Shape::dashed_line(
        path.pts,
        theme::stroke(if selected { 2.2 } else { 1.4 }, color),
        2.0,
        3.0,
    ));
    let (mid, dir) = (path.mid, path.dir);
    let n = vec2(-dir.y, dir.x);
    let s = 7.0 * zoom;
    match kind {
        "bellows" => {
            let pts: Vec<Pos2> = (0..=6)
                .map(|i| {
                    let t = i as f32 / 6.0 - 0.5;
                    let side = if i % 2 == 0 { -0.35 } else { 0.35 };
                    mid + n * (t * s * 2.0) + dir * (side * s)
                })
                .collect();
            painter.add(Shape::line(pts, theme::stroke(1.8, color)));
        }
        _ => {
            let w = if kind == "piston" { 2.6 } else { 1.6 };
            painter.line_segment([mid - n * s, mid + n * s], theme::stroke(w, color));
        }
    }
}

/// The shaft mark: a rotor seen end-on (a ring round the shaft) with the
/// axis through it.  `r` is the ring radius (screen px).
pub fn shaft_mark(painter: &Painter, center: Pos2, r: f32, color: Color32, fill: Color32) {
    painter.circle_filled(center, r, fill);
    painter.circle_stroke(center, r, theme::stroke(1.6, color));
    painter.circle_filled(center, r * 0.32, color);
    painter.line_segment(
        [center - vec2(r * 1.45, 0.0), center - vec2(r * 0.55, 0.0)],
        theme::stroke(1.6, color),
    );
    painter.line_segment(
        [center + vec2(r * 0.55, 0.0), center + vec2(r * 1.45, 0.0)],
        theme::stroke(1.6, color),
    );
}

/// A shaft on the canvas: a dashed spoke from its badge to each member's
/// symbol and the badge itself.  Selected or hovered, the members are ringed.
pub fn draw_shaft(
    painter: &Painter,
    badge: Pos2,
    members: &[Pos2],
    zoom: f32,
    selected: bool,
    hovered: bool,
) {
    let color = if selected {
        theme::SELECT
    } else if hovered {
        theme::LINE_FOCUS
    } else {
        theme::EDGE_SHAFT
    };
    let r = (SHAFT_BADGE_RADIUS * zoom).max(5.0);
    for m in members {
        let d = *m - badge;
        let len = d.length();
        if len > r {
            let from = badge + d * (r / len);
            painter.extend(Shape::dashed_line(
                &[from, *m],
                theme::stroke(if selected { 2.0 } else { 1.3 }, color),
                5.0,
                3.0,
            ));
        }
        if selected || hovered {
            painter.circle_stroke(*m, 15.0 * zoom.max(0.5), theme::stroke(1.6, color));
        }
    }
    shaft_mark(painter, badge, r, color, theme::BG_0);
}

/// A two-zone tank on the canvas: a vessel round its two zones (`r`, in
/// screen px).  After a run the liquid fills it to `fill`, its liquid
/// volume fraction, with the surface drawn as a line.  The glyph is a
/// schematic, not to scale: the surface sits at the volume fraction of the
/// glyph's height, whatever the tank's shape.
pub fn draw_tank(
    painter: &Painter,
    r: Rect,
    zoom: f32,
    fill: Option<f64>,
    selected: bool,
    hovered: bool,
) {
    let color = if selected {
        theme::SELECT
    } else if hovered {
        theme::LINE_FOCUS
    } else {
        theme::NODE_FLUID
    };
    let rounding = (r.width().min(r.height()) / 2.0).min(18.0 * zoom.max(0.3));
    painter.rect_filled(r, rounding, theme::with_alpha(theme::NODE_FLUID, 14));
    if let Some(f) = fill.filter(|f| f.is_finite()) {
        let f = f.clamp(0.0, 1.0) as f32;
        let inner = r.shrink(2.0);
        let y = inner.bottom() - f * inner.height();
        let liquid = Rect::from_min_max(egui::pos2(inner.left(), y), inner.max);
        painter.with_clip_rect(liquid).rect_filled(
            inner,
            (rounding - 2.0).max(0.0),
            theme::with_alpha(theme::NODE_FLUID, 46),
        );
        painter.line_segment(
            [egui::pos2(inner.left(), y), egui::pos2(inner.right(), y)],
            theme::stroke(1.2, theme::NODE_FLUID),
        );
    }
    painter.rect_stroke(
        r,
        rounding,
        theme::stroke(if selected { 2.2 } else { 1.4 }, color),
        egui::StrokeKind::Inside,
    );
}

/// Radius of a shaft's badge (world px).
pub const SHAFT_BADGE_RADIUS: f32 = 9.0;

/// The heat-exchanger mark: a circle crossed by a zigzag coil (the branch
/// symbol in small).  `r` is the circle radius (screen px).
pub fn hx_mark(painter: &Painter, center: Pos2, r: f32, color: Color32, fill: Color32) {
    painter.circle_filled(center, r, fill);
    painter.circle_stroke(center, r, theme::stroke(1.3, color));
    let pt = |x: f32, y: f32| center + vec2(x * r, y * r);
    painter.add(Shape::line(
        vec![
            pt(-1.0, 0.0),
            pt(-0.5, 0.0),
            pt(-0.25, -0.55),
            pt(0.0, 0.55),
            pt(0.25, -0.55),
            pt(0.5, 0.0),
            pt(1.0, 0.0),
        ],
        theme::stroke(1.3, color),
    ));
}

/// Where a heat exchanger's other pass carries its badge: above and right of
/// the pass's symbol (world px from the symbol centre).
pub const HX_BADGE_OFFSET: Vec2 = vec2(14.0, -14.0);
/// Radius of that badge (world px).
pub const HX_BADGE_RADIUS: f32 = 6.0;
/// The two passes' symbols are this far (world px) from the link's ends.
pub const HX_SYMBOL_CLEARANCE: f32 = 15.0;

/// A heat exchanger's two passes: a dashed thermal link (the conductor
/// style) between the exchanger's symbol `a` and the other pass's symbol `b`,
/// and the exchanger badge on the other pass.  Selected or hovered (either
/// pass), both symbols are ringed.
pub fn draw_hx_link(
    painter: &Painter,
    a: Pos2,
    b: Pos2,
    zoom: f32,
    selected: bool,
    hovered: bool,
    tint: Option<Color32>,
) {
    let color = if selected {
        theme::SELECT
    } else if hovered {
        theme::LINE_FOCUS
    } else {
        tint.unwrap_or(theme::EDGE_CONDUCTOR)
    };
    let clear = HX_SYMBOL_CLEARANCE * zoom.max(0.5);
    let d = b - a;
    let len = d.length();
    if len > 2.0 * clear {
        let u = d / len;
        painter.extend(Shape::dashed_line(
            &[a + u * clear, b - u * clear],
            theme::stroke(if selected { 2.4 } else { 1.8 }, color),
            7.0,
            4.0,
        ));
    }
    if selected || hovered {
        for p in [a, b] {
            painter.circle_stroke(p, clear, theme::stroke(1.6, color));
        }
    }
    hx_mark(
        painter,
        b + HX_BADGE_OFFSET * zoom,
        (HX_BADGE_RADIUS * zoom).max(4.0),
        color,
        theme::BG_0,
    );
}

pub fn draw_conductor(
    painter: &Painter,
    path: EdgePath,
    kind: &str,
    zoom: f32,
    selected: bool,
    hovered: bool,
    tint: Option<Color32>,
) {
    let base = tint.unwrap_or(if kind == "radiation" {
        theme::EDGE_RADIATION
    } else {
        theme::EDGE_CONDUCTOR
    });
    let color = if selected {
        theme::SELECT
    } else if hovered {
        theme::LINE_FOCUS
    } else {
        base
    };
    let stroke = theme::stroke(if selected { 2.4 } else { 1.8 }, color);
    let (dash, gap) = match kind {
        "conduction" => (7.0, 4.0),
        "convection" => (3.0, 3.0),
        "heatPipe" => (12.0, 2.0),
        "thermoelectric" => (5.0, 2.0),
        _ => (9.0, 3.0),
    };
    painter.extend(Shape::dashed_line(path.pts, stroke, dash, gap));
    let (mid, dir) = (path.mid, path.dir);
    let n = vec2(-dir.y, dir.x);
    let s = 6.0 * zoom;
    match kind {
        // Convection: a wave, radiation: two arrows' zig-zag, conduction: a
        // bar, heat pipe: a capsule, thermoelectric: a box with an arrow
        // toward the hot side.
        "heatPipe" => {
            let a = mid - dir * s;
            let b = mid + dir * s;
            for off in [-0.45, 0.45] {
                painter.line_segment(
                    [a + n * (off * s), b + n * (off * s)],
                    theme::stroke(1.6, color),
                );
            }
            painter.circle_stroke(a, 0.45 * s, theme::stroke(1.6, color));
            painter.circle_stroke(b, 0.45 * s, theme::stroke(1.6, color));
        }
        "thermoelectric" => {
            let corners = [
                mid - dir * s - n * s * 0.6,
                mid + dir * s - n * s * 0.6,
                mid + dir * s + n * s * 0.6,
                mid - dir * s + n * s * 0.6,
            ];
            painter.add(Shape::closed_line(
                corners.to_vec(),
                theme::stroke(1.6, color),
            ));
            painter.line_segment(
                [mid - dir * s * 0.5, mid + dir * s * 0.5],
                theme::stroke(1.4, color),
            );
            painter.line_segment(
                [mid + dir * s * 0.5, mid + dir * s * 0.1 + n * s * 0.35],
                theme::stroke(1.4, color),
            );
            painter.line_segment(
                [mid + dir * s * 0.5, mid + dir * s * 0.1 - n * s * 0.35],
                theme::stroke(1.4, color),
            );
        }
        "convection" => {
            let pts: Vec<Pos2> = (0..=8)
                .map(|i| {
                    let t = i as f32 / 8.0 - 0.5;
                    mid + dir * (t * s * 3.0) + n * ((t * 12.0).sin() * s * 0.45)
                })
                .collect();
            painter.add(Shape::line(pts, theme::stroke(1.6, color)));
        }
        "radiation" => {
            for off in [-0.5, 0.5] {
                painter.line_segment(
                    [mid + n * (off * s) - dir * s, mid + n * (off * s) + dir * s],
                    theme::stroke(1.4, color),
                );
            }
            painter.line_segment(
                [mid + dir * s, mid + dir * s * 0.4 + n * s * 0.5],
                theme::stroke(1.4, color),
            );
            painter.line_segment(
                [mid + dir * s, mid + dir * s * 0.4 - n * s * 0.5],
                theme::stroke(1.4, color),
            );
        }
        _ => {
            painter.line_segment([mid - n * s, mid + n * s], theme::stroke(2.0, color));
        }
    }
}

fn symbol_interrupts_run(component: &str) -> bool {
    !matches!(
        component,
        "pipe" | "heatedPipe" | "rectChannel" | "capillaryChannel"
    )
}

/// A component symbol centred at `c`, oriented along `dir`, half-size `s`.
fn draw_symbol(
    painter: &Painter,
    component: &str,
    c: Pos2,
    dir: Vec2,
    s: f32,
    color: Color32,
    w: f32,
) {
    let n = vec2(-dir.y, dir.x);
    let stroke = theme::stroke(w * 0.85, color);
    let fill = theme::BG_0;
    let pt = |x: f32, y: f32| c + dir * (x * s) + n * (y * s);
    let poly = |pts: Vec<Pos2>, f: Color32| {
        painter.add(Shape::convex_polygon(pts, f, stroke));
    };
    match component {
        "pipe" | "heatedPipe" => {
            if component == "heatedPipe" {
                // Flame ticks over a plain run.
                for x in [-0.5, 0.0, 0.5] {
                    painter.line_segment([pt(x, 0.5), pt(x, 1.1)], theme::stroke(1.2, color));
                }
            }
        }
        "valve" | "regulator" | "dynamicCheckValve" => {
            poly(vec![pt(-1.0, -0.8), pt(0.0, 0.0), pt(-1.0, 0.8)], fill);
            poly(vec![pt(1.0, -0.8), pt(0.0, 0.0), pt(1.0, 0.8)], fill);
            if component == "regulator" {
                painter.line_segment([pt(0.0, 0.0), pt(0.0, -1.3)], stroke);
                painter.line_segment([pt(-0.4, -1.3), pt(0.4, -1.3)], stroke);
            }
            if component == "dynamicCheckValve" {
                painter.line_segment([pt(1.0, -0.8), pt(1.0, 0.8)], theme::stroke(w * 1.4, color));
            }
        }
        "checkValve" => {
            poly(vec![pt(-0.9, -0.8), pt(0.9, 0.0), pt(-0.9, 0.8)], fill);
            painter.line_segment([pt(0.9, -0.8), pt(0.9, 0.8)], theme::stroke(w * 1.4, color));
        }
        "reliefValve" => {
            poly(vec![pt(-0.9, 0.0), pt(0.0, -0.9), pt(0.9, 0.0)], fill);
            painter.line_segment([pt(0.0, -0.9), pt(0.0, -1.5)], stroke);
            painter.line_segment([pt(-0.5, -1.5), pt(0.5, -1.5)], stroke);
        }
        "pump" => {
            painter.circle_filled(c, s * 1.05, fill);
            painter.circle_stroke(c, s * 1.05, stroke);
            poly(vec![pt(-0.5, -0.6), pt(0.6, 0.0), pt(-0.5, 0.6)], color);
        }
        "orifice" | "cavitatingVenturi" => {
            for x in [-0.35, 0.35] {
                painter.line_segment([pt(x, -0.9), pt(x, -0.25)], theme::stroke(w * 1.4, color));
                painter.line_segment([pt(x, 0.25), pt(x, 0.9)], theme::stroke(w * 1.4, color));
            }
            if component == "cavitatingVenturi" {
                painter.line_segment([pt(-1.0, -0.9), pt(-0.35, -0.5)], stroke);
                painter.line_segment([pt(-1.0, 0.9), pt(-0.35, 0.5)], stroke);
                painter.line_segment([pt(0.35, -0.5), pt(1.0, -0.9)], stroke);
                painter.line_segment([pt(0.35, 0.5), pt(1.0, 0.9)], stroke);
            }
        }
        "injector" => {
            for x in [-0.6, -0.1] {
                painter.line_segment([pt(x, -0.9), pt(x, -0.2)], theme::stroke(w * 1.4, color));
                painter.line_segment([pt(x, 0.2), pt(x, 0.9)], theme::stroke(w * 1.4, color));
            }
            for (x, y) in [(0.4, 0.0), (0.75, -0.35), (0.75, 0.35), (1.0, 0.0)] {
                painter.circle_filled(pt(x, y), s * 0.1, color);
            }
        }
        "nozzle" => {
            poly(
                vec![
                    pt(-1.0, -0.8),
                    pt(-0.2, -0.25),
                    pt(-0.2, 0.25),
                    pt(-1.0, 0.8),
                ],
                fill,
            );
            poly(
                vec![pt(-0.2, -0.25), pt(1.0, -1.0), pt(1.0, 1.0), pt(-0.2, 0.25)],
                fill,
            );
        }
        // The schematic trapezoids of a cycle diagram: a compressor narrows in
        // the flow direction, a turbine widens; the stub is the shaft.
        "compressor" | "turbine" => {
            let (a, b) = if component == "compressor" {
                (1.0, 0.45)
            } else {
                (0.45, 1.0)
            };
            let shape = vec![pt(-0.8, -a), pt(0.8, -b), pt(0.8, b), pt(-0.8, a)];
            poly(shape.clone(), fill);
            painter.add(Shape::closed_line(shape, stroke));
            painter.line_segment([pt(0.0, 0.0), pt(0.0, 1.25)], stroke);
        }
        "flowSource" => {
            painter.circle_filled(c, s * 1.05, fill);
            painter.circle_stroke(c, s * 1.05, stroke);
            painter.line_segment([pt(-0.6, 0.0), pt(0.5, 0.0)], stroke);
            poly(vec![pt(0.2, -0.35), pt(0.7, 0.0), pt(0.2, 0.35)], color);
        }
        "resistance" | "customResistance" | "dpTable" => {
            let pts: Vec<Pos2> = vec![
                pt(-1.0, 0.0),
                pt(-0.7, -0.6),
                pt(-0.3, 0.6),
                pt(0.1, -0.6),
                pt(0.5, 0.6),
                pt(0.8, -0.3),
                pt(1.0, 0.0),
            ];
            painter.add(Shape::line(pts, stroke));
        }
        "bend" => {
            painter.line_segment([pt(-1.0, 0.0), pt(0.0, 0.0)], stroke);
            painter.line_segment([pt(0.0, 0.0), pt(0.6, -0.8)], stroke);
        }
        "areaChange" => {
            poly(
                vec![pt(-1.0, -0.9), pt(1.0, -0.4), pt(1.0, 0.4), pt(-1.0, 0.9)],
                fill,
            );
        }
        "heatExchanger" => {
            // Exchanger symbol: a circle crossed by a zigzag coil.
            painter.circle_filled(c, s * 1.1, fill);
            painter.circle_stroke(c, s * 1.1, stroke);
            let pts: Vec<Pos2> = vec![
                pt(-1.1, 0.0),
                pt(-0.55, 0.0),
                pt(-0.3, -0.6),
                pt(0.0, 0.6),
                pt(0.3, -0.6),
                pt(0.55, 0.0),
                pt(1.1, 0.0),
            ];
            painter.add(Shape::line(pts, stroke));
        }
        _ => {
            // rectChannel, capillaryChannel, userComponent, unknown: a labelled box.
            let r = egui::Rect::from_center_size(c, vec2(s * 2.0, s * 1.4));
            painter.rect_filled(r, 2.0, fill);
            painter.rect_stroke(r, 2.0, stroke, StrokeKind::Middle);
        }
    }
}

/// Is the point within `tol` of the segment `a`–`b`?
pub fn near_segment(p: Pos2, a: Pos2, b: Pos2, tol: f32) -> bool {
    let ab = b - a;
    let len2 = ab.length_sq();
    let t = if len2 < 1e-6 {
        0.0
    } else {
        ((p - a).dot(ab) / len2).clamp(0.0, 1.0)
    };
    (a + ab * t - p).length() <= tol
}
