//! Painting of a [`Scene`] onto the canvas.

use egui::{Align2, Color32, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2, vec2};

use super::glyphs::{
    EdgePath, SHAFT_BADGE_RADIUS, draw_branch, draw_conductor, draw_hx_link, draw_interface,
    draw_node, draw_shaft, draw_tank,
};
use super::scene::{EdgeKind, Scene, SceneEdge};
use super::view::View;
use crate::state::canvas_geometry::edge_glyph_scale;
use crate::state::canvas_readouts::Readouts;
use crate::state::channels::{ChannelEntity, ChannelField};
use crate::state::color_data::{ColorData, color_for_value};
use crate::state::ground_grid::{GridLineKind, GridPiece, canvas_grid_spacing};
use crate::state::selection::{EntityKind, Selection};
use crate::state::zoom_tiers::{ZoomTier, shows_node_name, zoom_tier};
use crate::ui::theme;
use crate::ui::tokens::{color, diagram, font, space};

/// What the pointer is over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hit {
    Node(String),
    Ghost(String),
    Group(String),
    Note(String),
    Branch(String),
    Conductor(String),
    Interface(String),
    Shaft(String),
    Tank(String),
}

impl Hit {
    pub fn id(&self) -> &str {
        match self {
            Hit::Node(i)
            | Hit::Ghost(i)
            | Hit::Group(i)
            | Hit::Note(i)
            | Hit::Branch(i)
            | Hit::Conductor(i)
            | Hit::Interface(i)
            | Hit::Shaft(i)
            | Hit::Tank(i) => i,
        }
    }
}

pub struct PaintCtx<'a> {
    pub painter: &'a Painter,
    pub rect: Rect,
    pub view: View,
    pub selection: &'a Selection,
    pub canvas_selection: &'a [openflume_core::schema::NodeId],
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
    /// Nodes drawing their connect ports this frame.
    pub ports: &'a [String],
}

impl PaintCtx<'_> {
    /// The ramp colour of an element, or `None` when colouring is off.
    fn tint(&self, entity: ChannelEntity, id: &str) -> Option<Color32> {
        let c = self.colors?;
        let rgb = color_for_value(c.value_of(entity, id), c.domain, c.ramp());
        Some(crate::ui::tokens::colormap::rgb(rgb))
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

/// Whose label a canvas label is: an index into the scene's lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelOwner {
    Node(usize),
    Edge(usize),
    Ghost(usize),
}

/// A label the declutter pass drew this frame (screen rect of its text).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlacedLabel {
    pub rect: Rect,
    pub owner: LabelOwner,
    /// A result readout under the name, not the name itself.
    pub value: bool,
    /// The name took its second spot (above the node); its readout stacks
    /// on that side too.
    flipped: bool,
    /// Drawn for the selection or the pointer, whatever it covers.
    forced: bool,
}

/// A label asking to be drawn.  `rank` orders the declutter pass: lower
/// first (see [`LabelScratch`]).
#[derive(Debug, Clone, Copy)]
struct LabelCand {
    rank: (u8, u32),
    owner: LabelOwner,
    value: bool,
    forced: bool,
    pos: Pos2,
    align: Align2,
    /// A second spot for a boundary's, ambient's or storage node's name
    /// whose first one a forced label took: above the node.
    alt: Option<(Pos2, Align2)>,
    color: Color32,
    opacity: f32,
}

/// Label decluttering, kept across frames so its buffers are reused.
///
/// Every label of the scene is a candidate; one pass in priority order draws
/// a label only when its rect overlaps no label drawn before it.  Priority:
/// the selected and hovered elements (always drawn, name and readout), then
/// boundary, ambient and storage-node names, other node names, branch names,
/// then the readouts in the same order; conductor names and readouts come
/// last (a wall's temperature says more than the name of its convection
/// link).  A boundary, ambient or storage-node name pushed out by a
/// selected or hovered label tries the spot above its node; a readout is
/// drawn only stacked on its own drawn name.  Ties keep scene (outline) order, so the same view always
/// shows the same labels.
#[derive(Debug, Default)]
pub struct LabelScratch {
    cands: Vec<LabelCand>,
    /// Node glyphs: a label never covers another element's node.
    glyphs: Vec<Rect>,
    pub placed: Vec<PlacedLabel>,
}

/// The edges drawn last frame as screen polylines (one buffer, reused):
/// what the layout tests check for overlaps, and the painter's scratch.
#[derive(Debug, Default)]
pub struct DrawnEdges {
    pts: Vec<Pos2>,
    /// Per edge, in scene order: its id and its range in `pts`.
    spans: Vec<(String, usize, usize)>,
    /// The heat-exchanger links drawn last frame.
    pub hx: Vec<DrawnHxLink>,
}

/// A heat-exchanger link as drawn (tests).
#[derive(Debug, Clone, PartialEq)]
pub struct DrawnHxLink {
    /// The exchanger branch.
    pub id: String,
    /// The two symbol centres (screen).
    pub a: Pos2,
    pub b: Pos2,
    /// Hovered or selected (either pass).
    pub highlighted: bool,
    /// Colored by the result.
    pub tinted: bool,
    pub readout: Option<String>,
}

impl DrawnEdges {
    /// Every drawn edge: its id and its polyline (screen).
    pub fn iter(&self) -> impl Iterator<Item = (&str, &[Pos2])> {
        self.spans
            .iter()
            .map(|(id, a, b)| (id.as_str(), &self.pts[*a..*b]))
    }

    fn clear(&mut self) {
        self.pts.clear();
    }

    /// The polyline of scene edge `i`, if it was drawn this frame.
    fn path(&self, i: usize) -> Option<&[Pos2]> {
        let (_, a, b) = self.spans.get(i)?;
        self.pts.get(*a..*b)
    }

    /// Record edge `i` of the scene; returns its range in `pts`.
    fn record(&mut self, i: usize, e: &SceneEdge, c: &PaintCtx) -> (usize, usize) {
        let start = self.pts.len();
        let zoom = c.view.zoom;
        e.flatten(zoom, |p| self.pts.push(c.s(p)));
        let end = self.pts.len();
        if self.spans.len() <= i {
            self.spans.resize(i + 1, (String::new(), 0, 0));
        }
        let span = &mut self.spans[i];
        span.0.clone_from(&e.id);
        span.1 = start;
        span.2 = end;
        (start, end)
    }
}

/// How far below a node's outline its name sits while the node shows its
/// ports: clear of the bottom port (drawn 9 px out, up to 5 px in radius).
const PORT_CLEARANCE: f32 = 15.0;

/// Horizontal breathing room between two labels (screen px).
const LABEL_GAP: f32 = 4.0;

/// The canvas background, and the 2D grid on it when `show` is set.  The
/// levels come from [`canvas_grid_spacing`] (powers of ten of the snapping
/// grid, the minor lines cross-fading); only lines inside `rect` are drawn,
/// straight into the painter.  Returns how many lines were drawn.
pub fn draw_grid(painter: &Painter, rect: Rect, view: View, show: bool) -> usize {
    painter.rect_filled(rect, 0.0, theme::BG_0);
    if !show || !(view.zoom.is_finite() && view.zoom > 0.0) {
        return 0;
    }
    let (minor, major, fade) = canvas_grid_spacing(f64::from(view.zoom));
    let zoom = f64::from(view.zoom);
    let mut drawn = 0;
    // The world interval visible along one axis, as whole multiples of `step`.
    let range = |lo_px: f32, hi_px: f32, pan: f32, step: f64| {
        let w0 = f64::from(lo_px - pan) / zoom;
        let w1 = f64::from(hi_px - pan) / zoom;
        ((w0 / step).ceil() as i64, (w1 / step).floor() as i64)
    };
    let mut draw = |step: f64, color: Color32, skip_majors: bool| {
        let stroke = theme::stroke(1.0, color);
        let (x0, x1) = range(0.0, rect.width(), view.pan.x, step);
        for i in x0..=x1 {
            if skip_majors && i % 10 == 0 {
                continue;
            }
            let x = rect.min.x + view.pan.x + (i as f64 * step * zoom) as f32;
            painter.line_segment([Pos2::new(x, rect.min.y), Pos2::new(x, rect.max.y)], stroke);
            drawn += 1;
        }
        let (y0, y1) = range(0.0, rect.height(), view.pan.y, step);
        for i in y0..=y1 {
            if skip_majors && i % 10 == 0 {
                continue;
            }
            let y = rect.min.y + view.pan.y + (i as f64 * step * zoom) as f32;
            painter.line_segment([Pos2::new(rect.min.x, y), Pos2::new(rect.max.x, y)], stroke);
            drawn += 1;
        }
    };
    if fade > 0.004 {
        draw(minor, theme::GRID_MINOR.gamma_multiply(fade as f32), true);
    }
    draw(major, theme::GRID_MAJOR, false);
    drawn
}

/// The 3D view's ground grid (see [`crate::state::ground_grid`]): `pieces`
/// are in world pixels, like the projected nodes.
pub fn draw_ground_grid(painter: &Painter, rect: Rect, view: View, pieces: &[GridPiece]) {
    for p in pieces {
        let color = match p.kind {
            GridLineKind::Minor => theme::GRID_MAJOR,
            GridLineKind::Major => theme::GRID_MAJOR_3D,
            GridLineKind::AxisX => super::physical::AXIS_X,
            GridLineKind::AxisY => super::physical::AXIS_Y,
        };
        let a = view.to_screen(rect.min, Pos2::new(p.a.0 as f32, p.a.1 as f32));
        let b = view.to_screen(rect.min, Pos2::new(p.b.0 as f32, p.b.1 as f32));
        let alpha = if matches!(p.kind, GridLineKind::AxisX | GridLineKind::AxisY) {
            p.alpha * 0.7
        } else {
            p.alpha
        };
        painter.line_segment([a, b], Stroke::new(1.0_f32, color.gamma_multiply(alpha)));
    }
}

/// The text of a label candidate.
fn label_text<'a>(
    scene: &'a Scene,
    readouts: Option<&'a Readouts>,
    owner: LabelOwner,
    value: bool,
) -> Option<std::borrow::Cow<'a, str>> {
    use std::borrow::Cow;
    match owner {
        LabelOwner::Node(i) => {
            let n = scene.nodes.get(i)?;
            if value {
                let entity = if n.shape.is_thermal() {
                    ChannelEntity::SolidNode
                } else {
                    ChannelEntity::Node
                };
                readouts?.get(entity, &n.id).map(Cow::Borrowed)
            } else {
                Some(Cow::Borrowed(n.label.as_str()))
            }
        }
        LabelOwner::Edge(i) => {
            let e = scene.edges.get(i)?;
            if value {
                let entity = match e.kind {
                    EdgeKind::Branch(_) => ChannelEntity::Branch,
                    EdgeKind::Conductor(_) => ChannelEntity::Conductor,
                    EdgeKind::Interface(_) => ChannelEntity::Interface,
                };
                readouts?.get(entity, &e.id).map(Cow::Borrowed)
            } else {
                Some(Cow::Borrowed(e.label.as_str()))
            }
        }
        LabelOwner::Ghost(i) => {
            let g = scene.ghosts.get(i)?;
            (!value).then(|| Cow::Owned(format!("↗ {}", g.label)))
        }
    }
}

/// Draw the candidates in priority order, skipping any that would overlap a
/// label already drawn (forced ones are always drawn).
fn place_labels(c: &PaintCtx, scene: &Scene, labels: &mut LabelScratch, drawn: &DrawnEdges) {
    let LabelScratch {
        cands,
        glyphs,
        placed,
    } = labels;
    placed.clear();
    glyphs.clear();
    glyphs.extend(
        scene
            .nodes
            .iter()
            .map(|n| Rect::from_center_size(c.s(n.center()), Vec2::splat(n.size() * c.view.zoom))),
    );
    cands.sort_unstable_by_key(|l| l.rank);
    for l in cands.iter() {
        // A readout stacks under (or, for a label above its line, over) its
        // own name, so it is drawn only where its name was.
        let name = placed
            .iter()
            .find(|p| p.owner == l.owner && !p.value)
            .map(|p| (p.rect, p.flipped));
        if l.value && name.is_none() {
            continue;
        }
        let Some(text) = label_text(scene, c.readouts, l.owner, l.value) else {
            continue;
        };
        if text.is_empty() {
            continue;
        }
        let galley = c
            .painter
            .layout_no_wrap(text.into_owned(), font::LABEL.font_id(), l.color);
        let size = galley.size();
        let blockers = |rect: Rect| {
            let probe = rect.expand2(vec2(LABEL_GAP / 2.0, 0.0));
            placed
                .iter()
                .filter(move |p| overlaps(p.rect.expand2(vec2(LABEL_GAP / 2.0, 0.0)), probe))
        };
        let fits = |rect: Rect| {
            c.rect.intersects(rect)
                && blockers(rect).next().is_none()
                && !glyphs.iter().any(|g| overlaps(*g, rect))
        };
        let (rect, flipped) = match name {
            Some((n, flipped)) if l.value => {
                let x = if l.align.x() == egui::Align::Min {
                    n.left()
                } else if l.align.x() == egui::Align::Max {
                    n.right() - size.x
                } else {
                    n.center().x - size.x / 2.0
                };
                let below = if flipped {
                    l.pos.y + 0.5 < n.center().y
                } else {
                    l.pos.y + 0.5 >= n.center().y
                };
                let y = if below { n.bottom() } else { n.top() - size.y };
                let rect = Rect::from_min_size(Pos2::new(x, y), size);
                if !l.forced && !fits(rect) {
                    continue;
                }
                (rect, flipped)
            }
            _ => {
                let first = l.align.anchor_size(l.pos, size);
                // The second spot is only for a name that a selected or
                // hovered label pushed out: a dense view stays one row per
                // kind rather than interleaving names above and below.
                let pushed_out = || {
                    !glyphs.iter().any(|g| overlaps(*g, first)) && blockers(first).all(|p| p.forced)
                };
                // A node's name crossed by one of its own edges (one leaving
                // straight down, a fan curving out under it) tries above,
                // right and left, in that order; the default stays put
                // whenever no edge of its own crosses it.
                // A spot clear of every edge is preferred to one clear of
                // the node's own only; a crossed name with neither spot is
                // left out like any other that does not fit, unless it is
                // forced or pinned.
                let crossed = |rect: Rect, any: bool| match l.owner {
                    LabelOwner::Node(i) if !l.value => scene
                        .nodes
                        .get(i)
                        .is_some_and(|n| edge_crosses(scene, drawn, c, n, rect, any)),
                    _ => false,
                };
                let crossed_first = crossed(first, false);
                let moved = if crossed_first {
                    let spots = node_name_spots(c, scene, l, size);
                    [true, false].into_iter().find_map(|any| {
                        spots
                            .into_iter()
                            .flatten()
                            .find(|(r, _)| fits(*r) && !crossed(*r, any))
                    })
                } else {
                    None
                };
                if let Some(spot) = moved {
                    spot
                } else if crossed_first && !l.forced && l.alt.is_none() {
                    continue;
                } else if l.forced || fits(first) {
                    (first, false)
                } else if let Some((at, align)) = l.alt
                    && pushed_out()
                    && fits(align.anchor_size(at, size))
                {
                    (align.anchor_size(at, size), true)
                } else {
                    continue;
                }
            }
        };
        let painter = faded_painter(c.painter, l.opacity);
        painter.galley(rect.min, galley, l.color);
        placed.push(PlacedLabel {
            rect,
            owner: l.owner,
            value: l.value,
            flipped,
            forced: l.forced,
        });
    }
}

/// A node name's other spots, after the default below the node: above,
/// right, left (screen rect, and whether its readout stacks above it).
fn node_name_spots(
    c: &PaintCtx,
    scene: &Scene,
    l: &LabelCand,
    size: Vec2,
) -> [Option<(Rect, bool)>; 3] {
    let LabelOwner::Node(i) = l.owner else {
        return [None; 3];
    };
    let Some(n) = scene.nodes.get(i) else {
        return [None; 3];
    };
    let ctr = c.s(n.center());
    let ports = c.ports.contains(&n.id);
    let gap = if ports { PORT_CLEARANCE } else { 3.0 };
    let half = n.size() * c.view.zoom / 2.0 + gap;
    let side = half + space::S01;
    [
        Some((
            Align2::CENTER_BOTTOM.anchor_size(ctr - vec2(0.0, half), size),
            true,
        )),
        Some((
            Align2::LEFT_CENTER.anchor_size(ctr + vec2(side, 0.0), size),
            false,
        )),
        Some((
            Align2::RIGHT_CENTER.anchor_size(ctr - vec2(side, 0.0), size),
            false,
        )),
    ]
}

/// Does an edge of node `n` (or with `any`, any edge) cross `rect`
/// (screen) within [`NODE_LABEL_EDGE_REACH`](diagram::NODE_LABEL_EDGE_REACH)
/// of the node's glyph?
fn edge_crosses(
    scene: &Scene,
    drawn: &DrawnEdges,
    c: &PaintCtx,
    n: &super::scene::SceneNode,
    rect: Rect,
    any: bool,
) -> bool {
    let key = super::scene::id_key(&n.id);
    let ctr = c.s(n.center());
    let reach = n.size() * c.view.zoom / 2.0 + diagram::NODE_LABEL_EDGE_REACH;
    scene.edges.iter().enumerate().any(|(i, e)| {
        if !any && e.a.owner != key && e.b.owner != key {
            return false;
        }
        let Some(pts) = drawn.path(i) else {
            return false;
        };
        pts.windows(2).any(|w| {
            // Another node's edge counts wherever it crosses; the node's
            // own only near the node (they all end there).
            (any || (w[0] - ctr).length() < reach || (w[1] - ctr).length() < reach)
                && segment_hits_rect(w[0], w[1], rect)
        })
    })
}

/// Does the segment `a`–`b` touch `r` (Liang–Barsky clipping)?
fn segment_hits_rect(a: Pos2, b: Pos2, r: Rect) -> bool {
    let d = b - a;
    let (mut t0, mut t1) = (0.0_f32, 1.0_f32);
    for (p, q) in [
        (-d.x, a.x - r.min.x),
        (d.x, r.max.x - a.x),
        (-d.y, a.y - r.min.y),
        (d.y, r.max.y - a.y),
    ] {
        if p == 0.0 {
            if q < 0.0 {
                return false;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                t0 = t0.max(t);
            } else {
                t1 = t1.min(t);
            }
            if t0 > t1 {
                return false;
            }
        }
    }
    true
}

/// Where a connection's label sits: `off` px along the run's normal `n`,
/// centred; beside a (near) vertical run it starts `beside` px off the line
/// instead (clear of the symbol), so the text never straddles it.
fn edge_label_anchor(mid: Pos2, n: Vec2, off: f32, beside: f32) -> (Pos2, Align2) {
    if n.x.abs() > 2.0 * n.y.abs() {
        let side = if n.x > 0.0 { 1.0 } else { -1.0 };
        let align = if n.x > 0.0 {
            Align2::LEFT_CENTER
        } else {
            Align2::RIGHT_CENTER
        };
        (mid + vec2(side * beside, 0.0), align)
    } else {
        (mid + n * off, Align2::CENTER_CENTER)
    }
}

/// True when two rects share area (touching edges do not count).
fn overlaps(a: Rect, b: Rect) -> bool {
    a.min.x < b.max.x && b.min.x < a.max.x && a.min.y < b.max.y && b.min.y < a.max.y
}

/// The painter at `opacity` (the 3D view's depth fade).
fn faded_painter(painter: &egui::Painter, opacity: f32) -> egui::Painter {
    let mut p = painter.clone();
    if opacity < 1.0 {
        p.multiply_opacity(opacity);
    }
    p
}

pub fn draw_scene(c: &PaintCtx, scene: &Scene, labels: &mut LabelScratch, drawn: &mut DrawnEdges) {
    let zoom = c.view.zoom;
    let dense = scene.element_count() >= crate::state::zoom_tiers::DENSE_ELEMENT_COUNT;
    let tier = zoom_tier(zoom as f64, dense);
    let painter = c.painter;
    labels.cands.clear();
    // `class` orders the declutter pass (0 is reserved for forced labels);
    // within a class the owner keeps scene order.
    let mut push = |owner: LabelOwner,
                    value: bool,
                    forced: bool,
                    class: u8,
                    pos: Pos2,
                    align: Align2,
                    alt: Option<(Pos2, Align2)>,
                    color: Color32,
                    opacity: f32| {
        let (kind, i) = match owner {
            LabelOwner::Node(i) => (0u32, i),
            LabelOwner::Ghost(i) => (1, i),
            LabelOwner::Edge(i) => (2, i),
        };
        let order = ((i as u32).min(u32::MAX / 8) << 3) | (kind << 1) | u32::from(value);
        labels.cands.push(LabelCand {
            rank: (if forced { 0 } else { class }, order),
            owner,
            value,
            forced,
            pos,
            align,
            alt,
            color,
            opacity,
        });
    };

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
                font::BODY.font_id(),
                color::TEXT_PRIMARY,
            );
            painter.text(
                r.center() + vec2(0.0, 9.0),
                Align2::CENTER_CENTER,
                format!(
                    "{} member{} · double-click to open",
                    g.members,
                    if g.members == 1 { "" } else { "s" }
                ),
                font::LABEL.font_id(),
                color::TEXT_HELPER,
            );
        }
    }

    // Tanks round their two zones, over the containers, under the edges.
    for t in &scene.tanks {
        let Some(r) = scene.tank_rect(t) else {
            continue;
        };
        let r = Rect::from_min_max(c.s(r.min), c.s(r.max));
        let selected = c.selected(EntityKind::Tank, &t.id);
        let hovered = c.hover == Some(&Hit::Tank(t.id.clone()));
        let readout = c.readouts.and_then(|ro| ro.tank(&t.id));
        draw_tank(
            painter,
            r,
            zoom,
            readout.map(|(_, fill)| fill),
            selected,
            hovered,
        );
        if c.show_labels && (tier >= ZoomTier::Names || selected || hovered) {
            let color = if selected {
                theme::SELECT
            } else {
                theme::TEXT_3
            };
            painter.text(
                r.center_top() - vec2(0.0, 3.0),
                Align2::CENTER_BOTTOM,
                &t.label,
                font::LABEL.font_id(),
                color,
            );
            if let Some((text, _)) = readout {
                painter.text(
                    r.center_bottom() + vec2(0.0, 3.0),
                    Align2::CENTER_TOP,
                    text,
                    font::LABEL.font_id(),
                    theme::TEXT_3,
                );
            }
        }
    }

    // Conductors under branches, branches under nodes.
    drawn.clear();
    drawn.spans.truncate(scene.edges.len());
    let mut ordered: Vec<(usize, &SceneEdge)> = scene.edges.iter().enumerate().collect();
    ordered.sort_by_key(|(_, e)| matches!(e.kind, EdgeKind::Branch(_)));
    for (ei, e) in ordered {
        let (a, b) = e.run();
        let (start, end) = drawn.record(ei, e, c);
        let (dir, normal) = e.frame();
        let path = EdgePath {
            pts: &drawn.pts[start..end],
            mid: c.s(e.mid_point()),
            dir,
        };
        // Labels sit on the outside of a bowed curve, and beside a straight
        // run on the side away from the curves fanned out around it.
        let n = if e.bow < 0.0 || (e.bow == 0.0 && e.label_side < 0.0) {
            -normal
        } else {
            normal
        };
        let mid = path.mid;
        let opacity = scene.edge_opacity(e);
        let faded = faded_painter(painter, opacity);
        let painter = &faded;
        let hovered = matches!((&e.kind, c.hover), (EdgeKind::Branch(_), Some(Hit::Branch(h))) | (EdgeKind::Conductor(_), Some(Hit::Conductor(h))) | (EdgeKind::Interface(_), Some(Hit::Interface(h))) if h == &e.id);
        match &e.kind {
            EdgeKind::Branch(component) => {
                let selected = c.selected(EntityKind::Branch, &e.id);
                let run = (b - a).length() as f64;
                let scale = edge_glyph_scale(run) as f32;
                let tint = c.tint(ChannelEntity::Branch, &e.id);
                draw_branch(
                    painter, path, component, scale, zoom, selected, hovered, tint,
                );
                let forced = selected || hovered;
                if c.show_labels && (tier >= ZoomTier::Names || forced) {
                    let off = 22.0 + if scale > 0.0 { 6.0 } else { 0.0 };
                    let color = if selected {
                        theme::SELECT
                    } else {
                        theme::TEXT_2
                    };
                    // The symbol's half-width plus a gap.
                    let beside = (11.0 * zoom * scale + 4.0).max(8.0);
                    let (at, align) = edge_label_anchor(mid, n, off, beside);
                    push(
                        LabelOwner::Edge(ei),
                        false,
                        forced,
                        3,
                        at,
                        align,
                        None,
                        color,
                        opacity,
                    );
                    let (at, align) = edge_label_anchor(mid, n, off + 12.0, beside);
                    push(
                        LabelOwner::Edge(ei),
                        true,
                        forced,
                        6,
                        at,
                        align,
                        None,
                        theme::TEXT_3,
                        opacity,
                    );
                }
            }
            EdgeKind::Conductor(kind) => {
                let selected = c.selected(EntityKind::Conductor, &e.id);
                let tint = c.tint(ChannelEntity::Conductor, &e.id);
                draw_conductor(painter, path, kind, zoom, selected, hovered, tint);
                let forced = selected || hovered;
                if c.show_labels && (tier >= ZoomTier::Full || forced) {
                    // Clear of the kind's mark (6 px per unit zoom across).
                    let beside = (6.0 * zoom + 4.0).max(8.0);
                    let (at, align) = edge_label_anchor(mid, n, 18.0, beside);
                    push(
                        LabelOwner::Edge(ei),
                        false,
                        forced,
                        7,
                        at,
                        align,
                        None,
                        theme::TEXT_3,
                        opacity,
                    );
                    let (at, align) = edge_label_anchor(mid, n, 30.0, beside);
                    push(
                        LabelOwner::Edge(ei),
                        true,
                        forced,
                        8,
                        at,
                        align,
                        None,
                        theme::TEXT_3,
                        opacity,
                    );
                }
            }
            EdgeKind::Interface(kind) => {
                let selected = c.selected(EntityKind::Interface, &e.id);
                let tint = c.tint(ChannelEntity::Interface, &e.id);
                draw_interface(painter, path, kind, zoom, selected, hovered, tint);
                let forced = selected || hovered;
                if c.show_labels && (tier >= ZoomTier::Full || forced) {
                    let beside = (7.0 * zoom + 4.0).max(8.0);
                    let (at, align) = edge_label_anchor(mid, n, 18.0, beside);
                    push(
                        LabelOwner::Edge(ei),
                        false,
                        forced,
                        7,
                        at,
                        align,
                        None,
                        if selected {
                            theme::SELECT
                        } else {
                            theme::TEXT_3
                        },
                        opacity,
                    );
                    let (at, align) = edge_label_anchor(mid, n, 30.0, beside);
                    push(
                        LabelOwner::Edge(ei),
                        true,
                        forced,
                        8,
                        at,
                        align,
                        None,
                        theme::TEXT_3,
                        opacity,
                    );
                }
            }
        }
    }

    // Heat exchangers: a thermal link from the exchanger to its other pass.
    drawn.hx.clear();
    for l in &scene.hx_links {
        let Some((a, b)) = scene.hx_link_geometry(l) else {
            continue;
        };
        let (a, b) = (c.s(a), c.s(b));
        let selected =
            c.selected(EntityKind::Branch, &l.hx) || c.selected(EntityKind::Branch, &l.other);
        let hovered = matches!(c.hover, Some(Hit::Branch(id)) if *id == l.hx || *id == l.other);
        // Colored by duty when the diagram is colored by an exchanger quantity.
        let tint = c
            .colors
            .filter(|cd| {
                matches!(
                    cd.field.as_ref().map(|q| q.field),
                    Some(
                        ChannelField::HxDuty
                            | ChannelField::HxEffectiveness
                            | ChannelField::HxNtu
                            | ChannelField::HxApproach
                    )
                )
            })
            .and_then(|_| c.tint(ChannelEntity::Branch, &l.hx));
        draw_hx_link(painter, a, b, zoom, selected, hovered, tint);
        let readout = c.readouts.and_then(|r| r.exchanger(&l.hx));
        drawn.hx.push(DrawnHxLink {
            id: l.hx.clone(),
            a,
            b,
            highlighted: selected || hovered,
            tinted: tint.is_some(),
            readout: readout.map(str::to_string),
        });
        if c.show_labels
            && let Some(v) = readout
        {
            // Beside the link's middle (above a level link, right of a
            // steep one): the passes' names sit on their far sides.
            let mid = a + (b - a) * 0.5;
            let level = (b - a).x.abs() >= (b - a).y.abs();
            let (at, align) = if level {
                (mid - vec2(0.0, 5.0), Align2::CENTER_BOTTOM)
            } else {
                (mid + vec2(6.0, 0.0), Align2::LEFT_CENTER)
            };
            painter.text(
                at,
                align,
                v,
                font::LABEL.font_id(),
                if selected {
                    theme::SELECT
                } else {
                    theme::TEXT_3
                },
            );
        }
    }

    // Shafts over the branches they drive, under the nodes.
    for s in &scene.shafts {
        let (badge, mids) = scene.shaft_geometry(s);
        let badge = c.s(badge);
        let mids: Vec<Pos2> = mids.into_iter().map(|m| c.s(m)).collect();
        let selected = c.selected(EntityKind::Shaft, &s.id);
        let hovered = c.hover == Some(&Hit::Shaft(s.id.clone()));
        draw_shaft(painter, badge, &mids, zoom, selected, hovered);
        if c.show_labels && (tier >= ZoomTier::Names || selected || hovered) {
            let at = badge + vec2((SHAFT_BADGE_RADIUS * zoom).max(5.0) * 1.6 + 4.0, 0.0);
            painter.text(
                at,
                Align2::LEFT_CENTER,
                &s.label,
                font::LABEL.font_id(),
                if selected {
                    theme::SELECT
                } else {
                    theme::TEXT_3
                },
            );
            if let Some(v) = c.readout(ChannelEntity::Shaft, &s.id) {
                painter.text(
                    at + vec2(0.0, 12.0),
                    Align2::LEFT_CENTER,
                    v,
                    font::LABEL.font_id(),
                    theme::TEXT_3,
                );
            }
        }
    }

    // Painter's algorithm in the 3D view: `scene.nodes` is nearest first.
    let nodes: Vec<(usize, &super::scene::SceneNode)> = if scene.is_physical() {
        scene.nodes.iter().enumerate().rev().collect()
    } else {
        scene.nodes.iter().enumerate().collect()
    };
    for (ni, n) in nodes {
        let opacity = scene.node_opacity(&n.id);
        let faded = faded_painter(painter, opacity);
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
        let forced = c.show_labels && (selected || hovered);
        if forced || shows_node_name(tier, c.show_labels, selected, hovered, pinned, false) {
            // A node showing its connect ports drops its name below the
            // bottom port.
            let ports = c.ports.contains(&n.id);
            let below = ctr
                + vec2(
                    0.0,
                    n.size() * zoom / 2.0 + if ports { PORT_CLEARANCE } else { 3.0 },
                );
            let above = ctr
                - vec2(
                    0.0,
                    n.size() * zoom / 2.0 + if ports { PORT_CLEARANCE } else { 3.0 },
                );
            let (name_class, value_class) = if n.pinned { (1, 4) } else { (2, 5) };
            push(
                LabelOwner::Node(ni),
                false,
                forced,
                name_class,
                below,
                Align2::CENTER_TOP,
                n.pinned.then_some((above, Align2::CENTER_BOTTOM)),
                if selected {
                    theme::SELECT
                } else {
                    theme::TEXT_1
                },
                opacity,
            );
            if c.readout(entity, &n.id).is_some() {
                push(
                    LabelOwner::Node(ni),
                    true,
                    forced,
                    value_class,
                    below + vec2(0.0, 13.0),
                    Align2::CENTER_TOP,
                    None,
                    theme::TEXT_3,
                    opacity,
                );
            }
        }
    }

    for (gi, g) in scene.ghosts.iter().enumerate() {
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
        let hovered = c.hover == Some(&Hit::Ghost(g.id.clone()));
        push(
            LabelOwner::Ghost(gi),
            false,
            hovered,
            1,
            ctr + vec2(0.0, size * zoom / 2.0 + 3.0),
            Align2::CENTER_TOP,
            Some((
                ctr - vec2(0.0, size * zoom / 2.0 + 3.0),
                Align2::CENTER_BOTTOM,
            )),
            theme::NODE_GHOST,
            1.0,
        );
    }

    // Names and readouts go over every glyph, under the notes.
    place_labels(c, scene, labels, drawn);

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
            font::diagram(zoom),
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
