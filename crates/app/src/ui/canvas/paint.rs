//! Painting of a [`Scene`] onto the canvas.

use egui::{Align2, Color32, FontId, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, vec2};

use super::glyphs::{draw_branch, draw_conductor, draw_node};
use super::scene::{EdgeKind, Scene, SceneEdge};
use super::view::View;
use crate::state::canvas_geometry::{CANVAS_GRID_SIZE, edge_glyph_scale};
use crate::state::canvas_readouts::Readouts;
use crate::state::channels::ChannelEntity;
use crate::state::color_data::{ColorData, color_for_value};
use crate::state::selection::{EntityKind, Selection};
use crate::state::zoom_tiers::{ZoomTier, shows_node_name, zoom_tier};
use crate::ui::theme;

/// What the pointer is over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hit {
    Node(String),
    Ghost(String),
    Group(String),
    Note(String),
    Branch(String),
    Conductor(String),
}

impl Hit {
    pub fn id(&self) -> &str {
        match self {
            Hit::Node(i)
            | Hit::Ghost(i)
            | Hit::Group(i)
            | Hit::Note(i)
            | Hit::Branch(i)
            | Hit::Conductor(i) => i,
        }
    }
}

pub struct PaintCtx<'a> {
    pub painter: &'a Painter,
    pub rect: Rect,
    pub view: View,
    pub selection: &'a Selection,
    pub canvas_selection: &'a [String],
    pub hover: Option<&'a Hit>,
    pub show_labels: bool,
    /// Ids eligible as the next endpoint of an armed connection tool.
    pub eligible: Option<&'a std::collections::HashSet<String>>,
    pub pending_source: Option<&'a str>,
    pub editing_note: Option<&'a str>,
    /// Colour-by-result: the quantity painted across the network.
    pub colors: Option<&'a ColorData>,
    /// Result readouts shown under element names (`None` while editing).
    pub readouts: Option<&'a Readouts>,
}

impl PaintCtx<'_> {
    /// The ramp colour of an element, or `None` when colouring is off.
    fn tint(&self, entity: ChannelEntity, id: &str) -> Option<Color32> {
        let c = self.colors?;
        let rgb = color_for_value(c.value_of(entity, id), c.domain, c.signed);
        Some(Color32::from_rgb(rgb.0, rgb.1, rgb.2))
    }
    fn readout(&self, entity: ChannelEntity, id: &str) -> Option<&str> {
        self.readouts?.get(entity, id)
    }
}

impl PaintCtx<'_> {
    fn s(&self, p: Pos2) -> Pos2 {
        self.view.to_screen(self.rect.min, p)
    }
    fn selected(&self, kind: EntityKind, id: &str) -> bool {
        self.selection.contains(kind, id)
            || (matches!(kind, EntityKind::Node | EntityKind::SolidNode)
                && self.canvas_selection.iter().any(|c| c == id))
    }
}

pub fn draw_grid(painter: &Painter, rect: Rect, view: View) {
    painter.rect_filled(rect, 0.0, theme::BG_0);
    let step = CANVAS_GRID_SIZE as f32 * view.zoom;
    if step < 6.0 {
        return;
    }
    let major = step * 5.0;
    let draw = |step: f32, color: Color32| {
        let start_x = rect.min.x + view.pan.x.rem_euclid(step);
        let start_y = rect.min.y + view.pan.y.rem_euclid(step);
        let mut x = start_x;
        while x < rect.max.x {
            painter.line_segment(
                [Pos2::new(x, rect.min.y), Pos2::new(x, rect.max.y)],
                theme::stroke(1.0, color),
            );
            x += step;
        }
        let mut y = start_y;
        while y < rect.max.y {
            painter.line_segment(
                [Pos2::new(rect.min.x, y), Pos2::new(rect.max.x, y)],
                theme::stroke(1.0, color),
            );
            y += step;
        }
    };
    draw(step, theme::GRID_MINOR);
    draw(major, theme::GRID_MAJOR);
}

fn label(painter: &Painter, at: Pos2, text: &str, color: Color32) {
    painter.text(
        at,
        Align2::CENTER_TOP,
        text,
        FontId::proportional(11.0),
        color,
    );
}

/// The painter at `opacity` (the 3D view's depth fade).
fn faded_painter(painter: &egui::Painter, opacity: f32) -> egui::Painter {
    let mut p = painter.clone();
    if opacity < 1.0 {
        p.multiply_opacity(opacity);
    }
    p
}

pub fn draw_scene(c: &PaintCtx, scene: &Scene) {
    let zoom = c.view.zoom;
    let dense = scene.element_count() >= crate::state::zoom_tiers::DENSE_ELEMENT_COUNT;
    let tier = zoom_tier(zoom as f64, dense);
    let painter = c.painter;

    // Subnetwork containers sit under everything.
    for g in &scene.groups {
        let r = Rect::from_min_max(c.s(g.rect().min), c.s(g.rect().max));
        let sel = c.selected(EntityKind::Group, &g.id);
        let hov = c.hover == Some(&Hit::Group(g.id.clone()));
        painter.rect_filled(r, 8.0 * zoom, theme::GROUP_FILL);
        painter.rect_stroke(
            r,
            8.0 * zoom,
            theme::stroke(
                if sel { 2.0 } else { 1.2 },
                if sel {
                    theme::SELECT
                } else if hov {
                    theme::LINE_FOCUS
                } else {
                    theme::GROUP_LINE
                },
            ),
            StrokeKind::Inside,
        );
        if tier >= ZoomTier::Sparse || sel {
            painter.text(
                r.center() - vec2(0.0, 7.0),
                Align2::CENTER_CENTER,
                &g.label,
                FontId::proportional(13.0),
                theme::TEXT_1,
            );
            painter.text(
                r.center() + vec2(0.0, 9.0),
                Align2::CENTER_CENTER,
                format!(
                    "{} member{} · double-click to open",
                    g.members,
                    if g.members == 1 { "" } else { "s" }
                ),
                FontId::proportional(10.0),
                theme::TEXT_3,
            );
        }
    }

    // Conductors under branches, branches under nodes.
    let mut ordered: Vec<&SceneEdge> = scene.edges.iter().collect();
    ordered.sort_by_key(|e| matches!(e.kind, EdgeKind::Branch(_)));
    for e in ordered {
        let (a, b) = e.run();
        let (sa, sb) = (c.s(a), c.s(b));
        let faded = faded_painter(painter, scene.edge_opacity(e));
        let painter = &faded;
        let hovered = matches!((&e.kind, c.hover), (EdgeKind::Branch(_), Some(Hit::Branch(h))) | (EdgeKind::Conductor(_), Some(Hit::Conductor(h))) if h == &e.id);
        match &e.kind {
            EdgeKind::Branch(component) => {
                let selected = c.selected(EntityKind::Branch, &e.id);
                let run = (b - a).length() as f64;
                let scale = edge_glyph_scale(run) as f32;
                let tint = c.tint(ChannelEntity::Branch, &e.id);
                draw_branch(
                    painter, sa, sb, component, scale, zoom, selected, hovered, tint,
                );
                if c.show_labels && (tier >= ZoomTier::Names || selected) {
                    let mid = sa + (sb - sa) * 0.5;
                    let d = (sb - sa).normalized();
                    let n = vec2(-d.y, d.x);
                    let off = 22.0 + if scale > 0.0 { 6.0 } else { 0.0 };
                    painter.text(
                        mid + n * off,
                        Align2::CENTER_CENTER,
                        &e.label,
                        FontId::proportional(10.5),
                        if selected {
                            theme::SELECT
                        } else {
                            theme::TEXT_2
                        },
                    );
                    if let Some(text) = c.readout(ChannelEntity::Branch, &e.id) {
                        painter.text(
                            mid + n * (off + 12.0),
                            Align2::CENTER_CENTER,
                            text,
                            FontId::proportional(10.0),
                            theme::TEXT_3,
                        );
                    }
                }
            }
            EdgeKind::Conductor(kind) => {
                let selected = c.selected(EntityKind::Conductor, &e.id);
                let tint = c.tint(ChannelEntity::Conductor, &e.id);
                draw_conductor(painter, sa, sb, kind, zoom, selected, hovered, tint);
                if c.show_labels && (tier >= ZoomTier::Full || selected) {
                    let mid = sa + (sb - sa) * 0.5;
                    let d = (sb - sa).normalized();
                    let n = vec2(-d.y, d.x);
                    painter.text(
                        mid + n * 18.0,
                        Align2::CENTER_CENTER,
                        &e.label,
                        FontId::proportional(10.0),
                        theme::TEXT_3,
                    );
                    if let Some(text) = c.readout(ChannelEntity::Conductor, &e.id) {
                        painter.text(
                            mid + n * 30.0,
                            Align2::CENTER_CENTER,
                            text,
                            FontId::proportional(10.0),
                            theme::TEXT_3,
                        );
                    }
                }
            }
        }
    }

    // Painter's algorithm in the 3D view: `scene.nodes` is nearest first.
    let nodes: Vec<&super::scene::SceneNode> = if scene.is_physical() {
        scene.nodes.iter().rev().collect()
    } else {
        scene.nodes.iter().collect()
    };
    for n in nodes {
        let faded = faded_painter(painter, scene.node_opacity(&n.id));
        let painter = &faded;
        let ctr = c.s(n.center());
        let kind = if n.shape.is_thermal() {
            EntityKind::SolidNode
        } else {
            EntityKind::Node
        };
        let selected = c.selected(kind, &n.id);
        let hovered = c.hover == Some(&Hit::Node(n.id.clone()));
        let entity = if n.shape.is_thermal() {
            ChannelEntity::SolidNode
        } else {
            ChannelEntity::Node
        };
        draw_node(
            painter,
            n.shape,
            ctr,
            zoom,
            selected,
            hovered,
            false,
            c.tint(entity, &n.id),
        );
        if let Some(eligible) = c.eligible
            && eligible.contains(&n.id)
        {
            painter.circle_stroke(
                ctr,
                n.size() * zoom / 2.0 + 6.0,
                theme::stroke(1.5, theme::SELECT),
            );
        }
        if c.pending_source == Some(n.id.as_str()) {
            painter.circle_stroke(
                ctr,
                n.size() * zoom / 2.0 + 8.0,
                theme::stroke(2.5, theme::SELECT),
            );
        }
        let pinned = matches!(
            n.shape,
            super::scene::NodeShape::Boundary | super::scene::NodeShape::Ambient
        );
        if shows_node_name(tier, c.show_labels, selected, hovered, pinned, false) {
            label(
                painter,
                ctr + vec2(0.0, n.size() * zoom / 2.0 + 3.0),
                &n.label,
                if selected {
                    theme::SELECT
                } else {
                    theme::TEXT_1
                },
            );
            if let Some(text) = c.readout(entity, &n.id) {
                label(
                    painter,
                    ctr + vec2(0.0, n.size() * zoom / 2.0 + 16.0),
                    text,
                    theme::TEXT_3,
                );
            }
        }
    }

    for g in &scene.ghosts {
        let size = g.shape.size();
        let ctr = c.s(g.pos + vec2(size / 2.0, size / 2.0));
        draw_node(
            painter,
            g.shape,
            ctr,
            zoom,
            false,
            c.hover == Some(&Hit::Ghost(g.id.clone())),
            true,
            None,
        );
        label(
            painter,
            ctr + vec2(0.0, size * zoom / 2.0 + 3.0),
            &format!("↗ {}", g.label),
            theme::NODE_GHOST,
        );
    }

    for n in &scene.notes {
        if c.editing_note == Some(n.id.as_str()) {
            continue;
        }
        let r = Rect::from_min_max(c.s(n.rect().min), c.s(n.rect().max));
        let sel = c.selected(EntityKind::Note, &n.id);
        painter.rect_filled(r, 3.0, theme::NOTE_PAPER);
        painter.rect_stroke(
            r,
            3.0,
            theme::stroke(
                if sel { 2.0 } else { 1.0 },
                if sel { theme::SELECT } else { theme::NOTE_LINE },
            ),
            StrokeKind::Inside,
        );
        painter.line_segment(
            [r.left_top() + vec2(0.0, 0.0), r.left_bottom()],
            theme::stroke(3.0, theme::NOTE_EDGE),
        );
        let text = if n.text.is_empty() {
            "Write a note…"
        } else {
            n.text.as_str()
        };
        let color = if n.text.is_empty() {
            theme::TEXT_3
        } else {
            theme::TEXT_1
        };
        let galley = painter.layout(
            text.to_string(),
            FontId::proportional((11.0 * zoom).clamp(8.0, 16.0)),
            color,
            (r.width() - 14.0).max(10.0),
        );
        painter
            .with_clip_rect(r.shrink(2.0))
            .galley(r.min + vec2(8.0, 6.0), galley, color);
        if sel {
            // Resize handle.
            painter.add(Shape::convex_polygon(
                vec![
                    r.right_bottom(),
                    r.right_bottom() - vec2(10.0, 0.0),
                    r.right_bottom() - vec2(0.0, 10.0),
                ],
                theme::NOTE_EDGE,
                Stroke::NONE,
            ));
        }
    }
}

/// The four connect handles of a node, in screen space, as `(side, point)`.
pub fn handle_points(
    center: Pos2,
    half_screen: f32,
) -> [(crate::state::connection_geometry::Side, Pos2); 4] {
    use crate::state::connection_geometry::Side;
    let r = half_screen + 9.0;
    [
        (Side::Top, center + vec2(0.0, -r)),
        (Side::Right, center + vec2(r, 0.0)),
        (Side::Bottom, center + vec2(0.0, r)),
        (Side::Left, center + vec2(-r, 0.0)),
    ]
}

pub fn draw_handles(painter: &Painter, center: Pos2, half_screen: f32, active: bool) {
    for (_, p) in handle_points(center, half_screen) {
        painter.circle_filled(p, if active { 5.0 } else { 3.5 }, theme::BG_2);
        painter.circle_stroke(
            p,
            if active { 5.0 } else { 3.5 },
            theme::stroke(
                1.5,
                if active {
                    theme::SELECT
                } else {
                    theme::LINE_FOCUS
                },
            ),
        );
    }
}
