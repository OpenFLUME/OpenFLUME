//! Tiny glyphs for outline rows and hover cards (the canvas's shape grammar at
//! icon size).

use egui::{Painter, Rect, Shape, Stroke, pos2, vec2};

use crate::state::entity_summary::GlyphSpec;
use crate::ui::theme;

pub fn paint(painter: &Painter, rect: Rect, glyph: &GlyphSpec) {
    let c = rect.center();
    let h = rect.width() * 0.36;
    match glyph {
        GlyphSpec::Node { boundary: false } => {
            painter.circle_filled(c, h, theme::NODE_FLUID);
        }
        GlyphSpec::Node { boundary: true } => {
            painter.rect_filled(
                Rect::from_center_size(c, vec2(h * 2.0, h * 2.0)),
                2.0,
                theme::NODE_BOUNDARY,
            );
        }
        GlyphSpec::SolidNode { ambient } => {
            let color = if *ambient {
                theme::NODE_AMBIENT
            } else {
                theme::NODE_SOLID
            };
            let pts = vec![
                pos2(c.x, c.y - h),
                pos2(c.x + h, c.y),
                pos2(c.x, c.y + h),
                pos2(c.x - h, c.y),
            ];
            if *ambient {
                painter.add(Shape::closed_line(pts, theme::stroke(1.4, color)));
            } else {
                painter.add(Shape::convex_polygon(pts, color, Stroke::NONE));
            }
        }
        GlyphSpec::Branch { .. } => {
            painter.line_segment(
                [pos2(rect.left(), c.y), pos2(rect.right(), c.y)],
                theme::stroke(2.0, theme::EDGE_BRANCH),
            );
            painter.circle_filled(c, 2.5, theme::BG_0);
            painter.circle_stroke(c, 2.5, theme::stroke(1.0, theme::EDGE_BRANCH));
        }
        GlyphSpec::Conductor { .. } => {
            painter.extend(Shape::dashed_line(
                &[pos2(rect.left(), c.y), pos2(rect.right(), c.y)],
                theme::stroke(1.6, theme::EDGE_CONDUCTOR),
                3.0,
                2.0,
            ));
        }
        GlyphSpec::Interface { kind } => {
            painter.extend(Shape::dashed_line(
                &[pos2(rect.left(), c.y), pos2(rect.right(), c.y)],
                theme::stroke(1.2, theme::EDGE_BRANCH),
                2.0,
                2.0,
            ));
            let w = if kind == "piston" { 2.4 } else { 1.4 };
            painter.line_segment(
                [pos2(c.x, c.y - h), pos2(c.x, c.y + h)],
                theme::stroke(w, theme::EDGE_BRANCH),
            );
        }
        GlyphSpec::Shaft => {
            crate::ui::canvas::glyphs::shaft_mark(
                painter,
                c,
                h * 0.8,
                theme::EDGE_SHAFT,
                theme::BG_0,
            );
        }
        GlyphSpec::Tank => {
            // A vessel with its liquid surface and the two zone dots.
            let r = Rect::from_center_size(c, vec2(h * 1.5, h * 2.4));
            painter.rect_stroke(
                r,
                h * 0.7,
                theme::stroke(1.3, theme::NODE_FLUID),
                egui::StrokeKind::Inside,
            );
            painter.line_segment(
                [pos2(r.left() + 1.5, c.y), pos2(r.right() - 1.5, c.y)],
                theme::stroke(1.0, theme::NODE_FLUID),
            );
            painter.circle_filled(pos2(c.x, c.y - h * 0.6), h * 0.28, theme::NODE_FLUID);
            painter.circle_filled(pos2(c.x, c.y + h * 0.6), h * 0.28, theme::NODE_FLUID);
        }
        GlyphSpec::Group => {
            painter.rect_stroke(
                rect.shrink(2.0),
                2.0,
                theme::stroke(1.2, theme::GROUP_LINE),
                egui::StrokeKind::Inside,
            );
        }
        GlyphSpec::Note => {
            painter.rect_filled(rect.shrink(2.0), 2.0, theme::NOTE_PAPER);
            painter.rect_stroke(
                rect.shrink(2.0),
                2.0,
                theme::stroke(1.0, theme::NOTE_EDGE),
                egui::StrokeKind::Inside,
            );
        }
    }
}
