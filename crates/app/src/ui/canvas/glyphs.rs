//! P&ID glyphs: node shapes and the on-line component symbols.
//!
//! Runs are straight with no arrowheads.  The symbol vocabulary follows the
//! conventional process-schematic shapes: valve = bow-tie, check valve =
//! triangle + bar, pump = circle with a delta, orifice = two plates, and so on.
//! Unknown / advanced components fall back to a compact labelled box.

use egui::{Color32, Painter, Pos2, Shape, Stroke, StrokeKind, Vec2, pos2, vec2};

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

/// Draw the straight run of a fluid branch with its component symbol at the
/// midpoint (`glyph_scale` of 0 omits the symbol on runs too short to carry it).
pub fn draw_branch(
    painter: &Painter,
    a: Pos2,
    b: Pos2,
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
    let dir = (b - a).normalized();
    let mid = a + (b - a) * 0.5;
    let sym = 11.0 * zoom * glyph_scale;
    if glyph_scale > 0.0 && symbol_interrupts_run(component) {
        painter.line_segment([a, mid - dir * sym], theme::stroke(w, color));
        painter.line_segment([mid + dir * sym, b], theme::stroke(w, color));
    } else {
        painter.line_segment([a, b], theme::stroke(w, color));
    }
    if glyph_scale > 0.0 {
        draw_symbol(painter, component, mid, dir, sym, color, w);
    }
}

pub fn draw_conductor(
    painter: &Painter,
    a: Pos2,
    b: Pos2,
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
        _ => (9.0, 3.0),
    };
    painter.extend(Shape::dashed_line(&[a, b], stroke, dash, gap));
    let mid = a + (b - a) * 0.5;
    let dir = (b - a).normalized();
    let n = vec2(-dir.y, dir.x);
    let s = 6.0 * zoom;
    match kind {
        // Convection: a wave, radiation: two arrows' zig-zag, conduction: a bar.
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
