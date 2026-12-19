//! Edge routing: edges that would draw on top of each other, or straight
//! through a node they do not connect, fan out into curves.
//!
//! Everything is decided in screen space at the current zoom, once a frame,
//! and written to [`SceneEdge::bow`]; painting, hit testing, labels and the
//! selection bar all read the curve from there.  The rules:
//!
//! * **Bundles.**  Edges between the same two bodies (either direction) form
//!   a bundle, ordered by kind (branch, conduction, convection, radiation)
//!   then id.  A bundle of k spreads over lanes
//!   [`EDGE_BOW_SPACING`](d::EDGE_BOW_SPACING) apart, symmetric about its
//!   centre: odd k keeps its middle edge on the centre, even k straddles it.
//! * **Overlap.**  Two edges of different bundles overlap when they are
//!   collinear (under [`EDGE_COLLINEAR_DEGREES`](d::EDGE_COLLINEAR_DEGREES)),
//!   closer than [`EDGE_OVERLAP_DISTANCE`](d::EDGE_OVERLAP_DISTANCE) and
//!   share at least [`EDGE_OVERLAP_MIN_RUN`](d::EDGE_OVERLAP_MIN_RUN) of
//!   their length; overlapping bundles form a cluster.
//! * **Obstacles.**  An edge whose straight run passes within a node glyph
//!   plus [`EDGE_GLYPH_CLEARANCE`](d::EDGE_GLYPH_CLEARANCE) of a node it
//!   does not connect must bend around it.
//! * **Placement.**  A bundle that is in no cluster and meets no obstacle is
//!   straight.  The others are placed cluster by cluster, the bundles that
//!   need no detour first, each taking the shallowest centre offset whose
//!   curves neither run along a curve already placed nor cross an unrelated
//!   glyph: 0, then lane by lane outwards (for a detour, from the depth that
//!   just clears its obstacles).  Offsets on the bundle's remembered side
//!   are preferred by [`EDGE_SIDE_HYSTERESIS`](d::EDGE_SIDE_HYSTERESIS), so
//!   a curve does not flip sides while a node is dragged; a bundle with no
//!   memory prefers the side with fewer nodes beside it.  No bow exceeds
//!   [`EDGE_BOW_MAX_FRACTION`](d::EDGE_BOW_MAX_FRACTION) of its edge.
//!
//! In the 3D view only bundles fan out.  There a straight edge is a run in
//! space, and overlaps and pass-throughs are accidents of the camera: they
//! come and go as it orbits (curves would pop in and out under the drag)
//! and a detour would draw geometry the model does not have.  Edges between
//! the same two nodes coincide from every angle, so those still fan.
//!
//! The side is kept in the bundle's own frame (from the endpoint with the
//! smaller [`id_key`](super::scene::id_key) to the larger), so it survives a
//! node moving round its neighbour.  The work is O(edges) through two
//! uniform grids (nodes, straight runs); the buffers are kept across frames.

use std::collections::HashMap;

use egui::{Pos2, Rect, Vec2, vec2};

use super::scene::{EdgeKind, NodeShape, Scene, quad};
use super::view::View;
use crate::state::ids::EdgeId;
use crate::ui::tokens::diagram as d;

/// The grid's smallest cell (screen px) and the most cells it may have:
/// cells about the size of a short edge keep the candidate lists short.
const MIN_CELL: f32 = 64.0;
const MAX_CELLS: f32 = 4096.0;
/// The lanes tried on each side before the router settles for the least bad.
const MAX_LANES: usize = 6;

/// A node glyph as an obstacle (screen).
#[derive(Debug, Clone, Copy)]
struct Disc {
    c: Pos2,
    r: f32,
    key: u64,
}

/// An edge's straight run (screen).
#[derive(Debug, Clone, Copy)]
struct Chord {
    a: Pos2,
    b: Pos2,
    len: f32,
    dir: Vec2,
    /// Endpoint keys, smaller first.
    lo: u64,
    hi: u64,
    /// `a` is the `hi` end: the edge's own normal is the bundle's flipped.
    flip: bool,
    /// Screen centre and radius of the bodies at `a` and `b`.
    ca: Pos2,
    cb: Pos2,
    ra: f32,
    rb: f32,
    rank: u8,
    obstacle: bool,
    bundle: u32,
}

impl Chord {
    fn normal(&self) -> Vec2 {
        vec2(-self.dir.y, self.dir.x)
    }
    /// The bundle frame's sign of this edge's own normal.
    fn sign(&self) -> f32 {
        if self.flip { -1.0 } else { 1.0 }
    }
}

#[derive(Debug, Clone, Copy)]
struct Bundle {
    /// Range into `order`.
    start: u32,
    len: u32,
    obstacle: bool,
}

/// A uniform grid of item indices (compressed rows: `start[cell]..start[cell + 1]`).
#[derive(Debug, Default)]
struct Grid {
    origin: Pos2,
    cell: f32,
    nx: usize,
    ny: usize,
    start: Vec<u32>,
    items: Vec<u32>,
    fill: Vec<u32>,
}

impl Grid {
    fn reset(&mut self, bounds: Rect) {
        let area = (bounds.width() * bounds.height()).max(1.0);
        self.cell = MIN_CELL.max((area / MAX_CELLS).sqrt());
        self.origin = bounds.min;
        self.nx = ((bounds.width() / self.cell).floor() as usize + 1).max(1);
        self.ny = ((bounds.height() / self.cell).floor() as usize + 1).max(1);
        self.start.clear();
        self.start.resize(self.nx * self.ny + 1, 0);
        self.items.clear();
    }

    fn col(&self, x: f32) -> usize {
        (((x - self.origin.x) / self.cell).floor().max(0.0) as usize).min(self.nx - 1)
    }
    fn row(&self, y: f32) -> usize {
        (((y - self.origin.y) / self.cell).floor().max(0.0) as usize).min(self.ny - 1)
    }

    /// Every cell a rect touches.
    fn rect_cells(&self, r: Rect, mut f: impl FnMut(usize)) {
        for cy in self.row(r.min.y)..=self.row(r.max.y) {
            for cx in self.col(r.min.x)..=self.col(r.max.x) {
                f(cy * self.nx + cx);
            }
        }
    }

    /// Every cell within `pad` of the segment `a`–`b`: per column, the rows
    /// the segment crosses there.
    fn segment_cells(&self, a: Pos2, b: Pos2, pad: f32, mut f: impl FnMut(usize)) {
        let (x0, x1) = (a.x.min(b.x) - pad, a.x.max(b.x) + pad);
        let dx = b.x - a.x;
        for cx in self.col(x0)..=self.col(x1) {
            let sx0 = (self.origin.x + cx as f32 * self.cell).max(x0);
            let sx1 = (self.origin.x + (cx + 1) as f32 * self.cell).min(x1);
            let (y0, y1) = if dx.abs() < 1e-3 {
                (a.y.min(b.y), a.y.max(b.y))
            } else {
                let y_at = |x: f32| a.y + (b.y - a.y) * ((x - a.x) / dx).clamp(0.0, 1.0);
                let (p, q) = (y_at(sx0), y_at(sx1));
                (p.min(q), p.max(q))
            };
            for cy in self.row(y0 - pad)..=self.row(y1 + pad) {
                f(cy * self.nx + cx);
            }
        }
    }

    /// Fill from `cells_of(item, emit)`, called twice (count, then place).
    fn build(&mut self, n: usize, cells_of: impl Fn(usize, &mut dyn FnMut(usize))) {
        for i in 0..n {
            cells_of(i, &mut |c| self.start[c + 1] += 1);
        }
        for c in 0..self.nx * self.ny {
            self.start[c + 1] += self.start[c];
        }
        self.items.resize(self.start[self.nx * self.ny] as usize, 0);
        self.fill.clear();
        self.fill
            .extend_from_slice(&self.start[..self.nx * self.ny]);
        for i in 0..n {
            cells_of(i, &mut |c| {
                self.items[self.fill[c] as usize] = i as u32;
                self.fill[c] += 1;
            });
        }
    }

    fn cell(&self, c: usize) -> &[u32] {
        &self.items[self.start[c] as usize..self.start[c + 1] as usize]
    }
}

/// A curve already placed in the current cluster: its samples.
#[derive(Debug, Clone, Copy)]
struct Placed {
    start: u32,
    end: u32,
    lo: u64,
    hi: u64,
    bounds: Rect,
    bowed: bool,
}

/// The router's buffers (kept across frames) and its side memory.
#[derive(Debug, Default)]
pub struct EdgeRouter {
    discs: Vec<Disc>,
    chords: Vec<Chord>,
    bundles: Vec<Bundle>,
    /// Edge indices grouped by bundle.
    order: Vec<u32>,
    parent: Vec<u32>,
    stamp: Vec<u32>,
    /// Bundles one run overlaps (scratch).
    joins: Vec<u32>,
    /// Active bundles, sorted for placement.
    active: Vec<u32>,
    nodes: Grid,
    runs: Grid,
    placed: Vec<Placed>,
    placed_pts: Vec<Pos2>,
    sample: Vec<Pos2>,
    /// The bounds of `sample` (corners: `Rect` has no `Default`).
    sample_box: [Pos2; 2],
    /// Per disc, the query generation that last looked at it.
    disc_seen: Vec<u32>,
    generation: u32,
    /// A digest of last frame's input (runs, glyphs, zoom) and whether it
    /// was routed: an unchanged frame reuses its bows.
    digest: Option<u64>,
    /// Bow per edge, screen px, in the bundle frame.
    bows: Vec<f32>,
    /// Per edge, the side of its own run its label takes (±1).
    label_sides: Vec<f32>,
    cands: Vec<(f32, f32, i8)>,
    /// The side each bowed bundle took, by its first edge, and the frame it
    /// was last seen bowed in.
    sides: HashMap<EdgeId, (i8, u64)>,
    frame: u64,
    /// The largest glyph radius plus the clearance: how far from a run an
    /// obstacle can matter.
    pad: f32,
    /// The 3D view: bundles only (see the module notes).
    physical: bool,
    /// Bundles placed with a curve last frame (layout tests, cost probes).
    pub bowed: usize,
}

/// The glyph radius a curve must clear (world px).
fn glyph_radius(shape: NodeShape) -> f32 {
    let half = shape.size() / 2.0;
    match shape {
        // A square's corners stand out past its half-width.
        NodeShape::Boundary => half * 1.25,
        _ => half,
    }
}

fn kind_rank(kind: &EdgeKind) -> u8 {
    match kind {
        EdgeKind::Branch(_) => 0,
        EdgeKind::Conductor(k) => match *k {
            "conduction" => 1,
            "convection" => 2,
            _ => 3,
        },
        EdgeKind::Interface(_) => 4,
    }
}

fn find(parent: &mut [u32], mut i: u32) -> u32 {
    while parent[i as usize] != i {
        let p = parent[parent[i as usize] as usize];
        parent[i as usize] = p;
        i = p;
    }
    i
}

/// Is `p` closer than `tol` to the polyline `pts`?
fn near_polyline(p: Pos2, pts: &[Pos2], tol: f32) -> bool {
    let tol2 = tol * tol;
    pts.windows(2).any(|w| {
        let (a, b) = (w[0], w[1]);
        if p.x < a.x.min(b.x) - tol
            || p.x > a.x.max(b.x) + tol
            || p.y < a.y.min(b.y) - tol
            || p.y > a.y.max(b.y) + tol
        {
            return false;
        }
        let ab = b - a;
        let len2 = ab.length_sq();
        let t = if len2 < 1e-6 {
            0.0
        } else {
            ((p - a).dot(ab) / len2).clamp(0.0, 1.0)
        };
        (a + ab * t - p).length_sq() < tol2
    })
}

impl EdgeRouter {
    /// Route every edge of `scene` for `view` (the canvas's top-left at
    /// `origin`), writing [`SceneEdge::bow`](super::scene::SceneEdge::bow).
    pub fn route(&mut self, scene: &mut Scene, view: View, origin: Pos2) {
        self.frame += 1;
        self.physical = scene.is_physical();
        let zoom = view.zoom;
        for e in &mut scene.edges {
            e.bow = 0.0;
        }
        if scene.edges.is_empty() || !(zoom.is_finite() && zoom > 0.0) {
            self.digest = None;
            self.bowed = 0;
            return;
        }
        let s = |p: Pos2| view.to_screen(origin, p);

        // ── obstacles and runs, in screen space ─────────────────────────
        self.discs.clear();
        for n in &scene.nodes {
            self.discs.push(Disc {
                c: s(n.center()),
                r: glyph_radius(n.shape) * zoom,
                key: super::scene::id_key(&n.id),
            });
        }
        for g in &scene.ghosts {
            let half = g.shape.size() / 2.0;
            self.discs.push(Disc {
                c: s(g.pos + vec2(half, half)),
                r: glyph_radius(g.shape) * zoom,
                key: super::scene::id_key(&g.id),
            });
        }
        self.chords.clear();
        let mut bounds = Rect::NOTHING;
        for e in &scene.edges {
            let (a, b) = e.run();
            let (a, b) = (s(a), s(b));
            let len = (b - a).length();
            let dir = if len > 1e-3 {
                (b - a) / len
            } else {
                Vec2::ZERO
            };
            let flip = e.a.owner > e.b.owner;
            self.chords.push(Chord {
                a,
                b,
                len,
                dir,
                lo: e.a.owner.min(e.b.owner),
                hi: e.a.owner.max(e.b.owner),
                flip,
                ca: s(e.a.center),
                cb: s(e.b.center),
                ra: e.a.half.min_elem() * zoom,
                rb: e.b.half.min_elem() * zoom,
                rank: kind_rank(&e.kind),
                obstacle: false,
                bundle: 0,
            });
            bounds = bounds.union(Rect::from_two_pos(a, b));
        }
        // An unchanged picture (an idle repaint, a hover) keeps its curves.
        let digest = self.digest_of(scene, zoom);
        if self.digest == Some(digest) && self.bows.len() == scene.edges.len() {
            self.write_bows(scene, zoom);
            return;
        }
        self.digest = Some(digest);
        self.bowed = 0;
        self.disc_seen.clear();
        self.disc_seen.resize(self.discs.len(), 0);
        self.generation = 0;
        let max_r = self.discs.iter().fold(0.0_f32, |m, d| m.max(d.r));
        for dsc in &self.discs {
            bounds = bounds.union(Rect::from_center_size(dsc.c, Vec2::splat(2.0 * dsc.r)));
        }
        let pad = max_r + d::EDGE_GLYPH_CLEARANCE;
        self.pad = pad;
        let bounds = bounds.expand(pad);
        self.nodes.reset(bounds);
        {
            let (discs, grid) = (&self.discs, &mut self.nodes);
            let probe = Grid {
                origin: grid.origin,
                cell: grid.cell,
                nx: grid.nx,
                ny: grid.ny,
                ..Grid::default()
            };
            grid.build(discs.len(), |i, emit| {
                let dsc = discs[i];
                probe.rect_cells(
                    Rect::from_center_size(dsc.c, Vec2::splat(2.0 * dsc.r)),
                    &mut *emit,
                );
            });
        }
        self.runs.reset(bounds);
        {
            let (chords, grid) = (&self.chords, &mut self.runs);
            let probe = Grid {
                origin: grid.origin,
                cell: grid.cell,
                nx: grid.nx,
                ny: grid.ny,
                ..Grid::default()
            };
            grid.build(chords.len(), |i, emit| {
                let c = chords[i];
                if c.len > d::EDGE_OVERLAP_MIN_RUN {
                    probe.segment_cells(c.a, c.b, d::EDGE_OVERLAP_DISTANCE, &mut *emit);
                }
            });
        }

        // ── bundles: the same two bodies ────────────────────────────────
        self.order.clear();
        self.order.extend(0..scene.edges.len() as u32);
        {
            let (chords, edges) = (&self.chords, &scene.edges);
            self.order.sort_unstable_by(|&i, &j| {
                let (a, b) = (&chords[i as usize], &chords[j as usize]);
                (a.lo, a.hi, a.rank)
                    .cmp(&(b.lo, b.hi, b.rank))
                    .then_with(|| edges[i as usize].id.cmp(&edges[j as usize].id))
            });
        }
        self.bundles.clear();
        let mut k = 0;
        while k < self.order.len() {
            let first = self.chords[self.order[k] as usize];
            let mut end = k + 1;
            while end < self.order.len() {
                let c = self.chords[self.order[end] as usize];
                if (c.lo, c.hi) != (first.lo, first.hi) {
                    break;
                }
                end += 1;
            }
            let b = self.bundles.len() as u32;
            for &i in &self.order[k..end] {
                self.chords[i as usize].bundle = b;
            }
            self.bundles.push(Bundle {
                start: k as u32,
                len: (end - k) as u32,
                obstacle: false,
            });
            k = end;
        }

        // ── obstacles: a run through a glyph it does not connect ────────
        let flat = !self.physical;
        for i in (0..self.chords.len()).filter(|_| flat) {
            let c = self.chords[i];
            if c.len < 1e-3 {
                continue;
            }
            let mut hit = false;
            self.nodes.segment_cells(c.a, c.b, pad, |cell| {
                if hit {
                    return;
                }
                for &j in self.nodes.cell(cell) {
                    if blocks(&c, &self.discs[j as usize]).is_some() {
                        hit = true;
                        break;
                    }
                }
            });
            if hit {
                self.chords[i].obstacle = true;
                self.bundles[c.bundle as usize].obstacle = true;
            }
        }

        // ── overlap: collinear runs sharing a stretch ───────────────────
        self.parent.clear();
        self.parent.extend(0..self.bundles.len() as u32);
        self.stamp.clear();
        self.stamp.resize(self.chords.len(), u32::MAX);
        let sin_max = d::EDGE_COLLINEAR_DEGREES.to_radians().sin();
        for i in (0..self.chords.len()).filter(|_| flat) {
            let ci = self.chords[i];
            if ci.len <= d::EDGE_OVERLAP_MIN_RUN {
                continue;
            }
            self.joins.clear();
            let (stamp, chords, joins) = (&mut self.stamp, &self.chords, &mut self.joins);
            self.runs
                .segment_cells(ci.a, ci.b, d::EDGE_OVERLAP_DISTANCE, |cell| {
                    for &j in self.runs.cell(cell) {
                        let j = j as usize;
                        if j <= i || stamp[j] == i as u32 {
                            continue;
                        }
                        stamp[j] = i as u32;
                        let cj = chords[j];
                        if cj.bundle == ci.bundle || !overlapping(&ci, &cj, sin_max) {
                            continue;
                        }
                        joins.push(cj.bundle);
                    }
                });
            for &bj in &self.joins {
                let (ra, rb) = (
                    find(&mut self.parent, ci.bundle),
                    find(&mut self.parent, bj),
                );
                if ra != rb {
                    self.parent[ra.max(rb) as usize] = ra.min(rb);
                }
            }
        }

        // ── which bundles need placing, in placement order ──────────────
        self.active.clear();
        let mut sizes = std::mem::take(&mut self.stamp);
        sizes.clear();
        sizes.resize(self.bundles.len(), 0);
        for b in 0..self.bundles.len() as u32 {
            // Point every bundle straight at its root: the sort below
            // groups clusters by `parent`.
            let r = find(&mut self.parent, b);
            self.parent[b as usize] = r;
            sizes[r as usize] += 1;
        }
        for (b, bundle) in self.bundles.iter().enumerate() {
            let r = self.parent[b] as usize;
            if bundle.len > 1 || bundle.obstacle || sizes[r] > 1 {
                self.active.push(b as u32);
            }
        }
        self.stamp = sizes;
        {
            let (parent, bundles, order, chords, edges) = (
                &self.parent,
                &self.bundles,
                &self.order,
                &self.chords,
                &scene.edges,
            );
            let first = |b: u32| order[bundles[b as usize].start as usize] as usize;
            self.active.sort_unstable_by(|&x, &y| {
                let (fx, fy) = (first(x), first(y));
                (
                    parent[x as usize],
                    bundles[x as usize].obstacle,
                    chords[fx].rank,
                )
                    .cmp(&(
                        parent[y as usize],
                        bundles[y as usize].obstacle,
                        chords[fy].rank,
                    ))
                    .then_with(|| edges[fx].id.cmp(&edges[fy].id))
            });
        }

        // ── placement ───────────────────────────────────────────────────
        self.bows.clear();
        self.bows.resize(self.chords.len(), 0.0);
        self.label_sides.clear();
        self.label_sides.resize(self.chords.len(), 1.0);
        let mut cluster = u32::MAX;
        let mut start = 0;
        for ai in 0..self.active.len() {
            let b = self.active[ai];
            let root = self.parent[b as usize];
            if root != cluster {
                self.label_sides_of(start..ai);
                start = ai;
                cluster = root;
                self.placed.clear();
                self.placed_pts.clear();
            }
            self.place(b, scene);
        }
        self.label_sides_of(start..self.active.len());

        // Forget the sides of bundles no longer bowed.
        let frame = self.frame;
        self.sides.retain(|_, (_, seen)| *seen == frame);
        self.write_bows(scene, zoom);
    }

    fn write_bows(&self, scene: &mut Scene, zoom: f32) {
        for (i, e) in scene.edges.iter_mut().enumerate() {
            let c = self.chords[i];
            // Bundle frame → the edge's own normal; screen → world.
            e.bow = self.bows[i] * c.sign() / zoom;
            e.label_side = self.label_sides[i];
        }
    }

    /// Label sides for the straight edges of the cluster `active[range]`
    /// (just placed): away from the curves passing beside their middle.
    fn label_sides_of(&mut self, range: std::ops::Range<usize>) {
        let reach = 3.0 * d::EDGE_BOW_SPACING;
        for &b in &self.active[range] {
            let bundle = self.bundles[b as usize];
            let ei = self.order[bundle.start as usize] as usize;
            if bundle.len != 1 || self.bows[ei] != 0.0 {
                continue;
            }
            let c = self.chords[ei];
            let (m, n) = (c.a + (c.b - c.a) * 0.5, c.normal());
            let mut votes = 0.0_f32;
            for p in self.placed.iter().filter(|p| p.bowed) {
                let near = self.placed_pts[p.start as usize..p.end as usize]
                    .iter()
                    .map(|q| (*q - m, (*q - m).length()))
                    .filter(|(_, l)| *l < reach)
                    .min_by(|x, y| x.1.total_cmp(&y.1));
                if let Some((v, _)) = near {
                    votes += v.dot(n).signum();
                }
            }
            self.label_sides[ei] = if votes > 0.0 { -1.0 } else { 1.0 };
        }
    }

    /// A digest of everything routing reads (FNV-1a over the bits).
    fn digest_of(&self, scene: &Scene, zoom: f32) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut mix = |x: u64| h = (h ^ x).wrapping_mul(0x0000_0100_0000_01b3);
        mix(u64::from(zoom.to_bits()) ^ (u64::from(self.physical) << 40));
        let pt = |p: Pos2| (u64::from(p.x.to_bits()) << 32) | u64::from(p.y.to_bits());
        for (c, e) in self.chords.iter().zip(&scene.edges) {
            mix(pt(c.a));
            mix(pt(c.b));
            mix(c.lo ^ c.hi.rotate_left(17) ^ u64::from(c.rank));
            mix(super::scene::id_key(&e.id));
        }
        for dsc in &self.discs {
            mix(pt(dsc.c));
            mix(u64::from(dsc.r.to_bits()) ^ dsc.key);
        }
        h
    }

    /// Place bundle `b`: pick its centre offset and write its edges' bows.
    fn place(&mut self, b: u32, scene: &Scene) {
        let bundle = self.bundles[b as usize];
        let first = self.order[bundle.start as usize] as usize;
        let lead = self.chords[first];
        if lead.len < 1e-3 {
            return;
        }
        let k = bundle.len as f32;
        let spread = (k - 1.0) / 2.0 * d::EDGE_BOW_SPACING;
        // The bundle frame: from the `lo` end to the `hi` end.
        let (a, b_end) = if lead.flip {
            (lead.b, lead.a)
        } else {
            (lead.a, lead.b)
        };
        let (ra, rb, ca, cb) = if lead.flip {
            (lead.rb, lead.ra, lead.cb, lead.ca)
        } else {
            (lead.ra, lead.rb, lead.ca, lead.cb)
        };
        let frame = Chord {
            a,
            b: b_end,
            dir: lead.dir * lead.sign(),
            flip: false,
            ra,
            rb,
            ca,
            cb,
            ..lead
        };
        let cap = d::EDGE_BOW_MAX_FRACTION * frame.len;
        let id = scene.edges[first].key();
        let memory = self.sides.get(&id).map(|(s, _)| *s);
        let preferred = memory.unwrap_or_else(|| self.quieter_side(&frame));

        // Candidates: (cost, centre, side).
        self.cands.clear();
        for side in [1i8, -1] {
            let sf = f32::from(side);
            let base = if bundle.obstacle {
                self.detour_depth(&frame, sf) + spread
            } else {
                0.0
            };
            for m in 0..MAX_LANES {
                let depth = base + m as f32 * d::EDGE_BOW_SPACING;
                if depth == 0.0 && side < 0 {
                    continue;
                }
                let penalty = if depth > 0.0 && side != preferred {
                    d::EDGE_SIDE_HYSTERESIS
                } else {
                    0.0
                };
                self.cands.push((depth + penalty, sf * depth, side));
            }
        }
        self.cands
            .sort_by(|x, y| x.0.total_cmp(&y.0).then(y.2.cmp(&x.2)));

        let mut best: Option<(usize, f32, i8)> = None;
        // Past the cap a lane is clamped: each side tries its capped curve
        // once.
        let mut capped = [false; 2];
        for ci in 0..self.cands.len() {
            let (_, centre, side) = self.cands[ci];
            if centre.abs() + spread >= cap {
                let s = usize::from(side < 0);
                if capped[s] {
                    continue;
                }
                capped[s] = true;
            }
            let limit = best.map_or(usize::MAX, |(v, _, _)| v);
            let bad = self.violations(&frame, bundle, centre, limit);
            if best.is_none_or(|(v, _, _)| bad < v) {
                best = Some((bad, centre, side));
            }
            if bad == 0 {
                break;
            }
        }
        let Some((_, centre, side)) = best else {
            return;
        };
        // Write the lanes and keep them as placed curves.
        for j in 0..bundle.len {
            let ei = self.order[(bundle.start + j) as usize] as usize;
            let lane = centre + (j as f32 - (k - 1.0) / 2.0) * d::EDGE_BOW_SPACING;
            let lane = lane.clamp(-cap, cap);
            self.bows[ei] = lane;
            self.sample_curve(&frame, lane);
            let start = self.placed_pts.len() as u32;
            self.placed_pts.extend_from_slice(&self.sample);
            let bounds = self.sample_bounds();
            self.placed.push(Placed {
                start,
                end: self.placed_pts.len() as u32,
                lo: frame.lo,
                hi: frame.hi,
                bounds,
                bowed: lane != 0.0,
            });
        }
        if centre != 0.0 || bundle.len > 1 {
            self.bowed += 1;
        }
        if centre != 0.0 {
            self.sides.insert(id, (side, self.frame));
        }
    }

    /// The side (bundle frame) with fewer unrelated nodes beside the run.
    fn quieter_side(&self, f: &Chord) -> i8 {
        let n = f.normal();
        let reach = f.len * 0.5;
        let (mut left, mut right) = (0u32, 0u32);
        let mid = f.a + (f.b - f.a) * 0.5;
        let probe = Rect::from_center_size(mid, Vec2::splat(f.len + 2.0 * reach));
        let mut seen = |j: u32| {
            let dsc = self.discs[j as usize];
            if dsc.key == f.lo || dsc.key == f.hi {
                return;
            }
            let v = dsc.c - f.a;
            let t = v.dot(f.dir) / f.len;
            let p = v.dot(n);
            if (0.0..=1.0).contains(&t) && p.abs() <= reach {
                if p > 0.0 {
                    left += 1;
                } else if p < 0.0 {
                    right += 1;
                }
            }
        };
        let mut last = u32::MAX;
        self.nodes.rect_cells(probe, |cell| {
            for &j in self.nodes.cell(cell) {
                // Cells list a disc once each; a disc spanning cells may
                // repeat, which only weighs it more: harmless for a vote.
                if j != last {
                    seen(j);
                    last = j;
                }
            }
        });
        if right < left { -1 } else { 1 }
    }

    /// The bow (bundle frame, toward `side`) that clears every glyph the
    /// straight run passes through.
    fn detour_depth(&self, f: &Chord, side: f32) -> f32 {
        let pad = self.pad;
        let mut need = 0.0_f32;
        self.nodes.segment_cells(f.a, f.b, pad, |cell| {
            for &j in self.nodes.cell(cell) {
                let dsc = self.discs[j as usize];
                if let Some((t, p)) = blocks(f, &dsc) {
                    let reach = side * p + dsc.r + d::EDGE_GLYPH_CLEARANCE;
                    let w = 4.0 * t * (1.0 - t);
                    if reach > 0.0 && w > 1e-3 {
                        need = need.max(reach / w);
                    }
                }
            }
        });
        need
    }

    fn sample_bounds(&self) -> Rect {
        Rect::from_min_max(self.sample_box[0], self.sample_box[1])
    }

    /// Sample the bundle-frame curve of bow `bow` into `self.sample`.
    fn sample_curve(&mut self, f: &Chord, bow: f32) {
        self.sample.clear();
        // About one sample per 6 px: finer than the overlap run needs.
        let n = ((f.len / 6.0).ceil() as usize).clamp(6, 32);
        let c = f.a + (f.b - f.a) * 0.5 + f.normal() * (2.0 * bow);
        for i in 0..=n {
            self.sample.push(quad(f.a, c, f.b, i as f32 / n as f32));
        }
        let r = Rect::from_points(&self.sample);
        self.sample_box = [r.min, r.max];
    }

    /// How many glyphs the bundle's curves cross, plus how many placed
    /// curves they run along, with the bundle centred at `centre`.
    /// Counting stops at `limit` (the best candidate's count so far).
    fn violations(&mut self, f: &Chord, bundle: Bundle, centre: f32, limit: usize) -> usize {
        let cap = d::EDGE_BOW_MAX_FRACTION * f.len;
        let k = bundle.len as f32;
        let mut bad = 0;
        for j in 0..bundle.len {
            if bad >= limit {
                break;
            }
            let lane = centre + (j as f32 - (k - 1.0) / 2.0) * d::EDGE_BOW_SPACING;
            self.sample_curve(f, lane.clamp(-cap, cap));
            if !self.physical {
                bad += self.glyph_hits(f);
            }
            for p in &self.placed {
                if bad >= limit {
                    break;
                }
                if run_along(
                    &self.sample,
                    self.sample_bounds(),
                    &self.placed_pts[p.start as usize..p.end as usize],
                    f,
                    p,
                ) {
                    bad += 1;
                }
            }
        }
        bad
    }

    /// Unrelated glyphs the current sample comes too close to.
    fn glyph_hits(&mut self, f: &Chord) -> usize {
        let bounds = self.sample_bounds().expand(self.pad);
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        let mut hits = 0;
        let (nodes, discs, seen, sample) =
            (&self.nodes, &self.discs, &mut self.disc_seen, &self.sample);
        nodes.rect_cells(bounds, |cell| {
            for &j in nodes.cell(cell) {
                let j = j as usize;
                if seen[j] == generation {
                    continue;
                }
                seen[j] = generation;
                let dsc = discs[j];
                if dsc.key == f.lo || dsc.key == f.hi {
                    continue;
                }
                // Half the clearance is enough to count as clear: the
                // detour depth aims for the whole of it.
                if near_polyline(dsc.c, sample, dsc.r + d::EDGE_GLYPH_CLEARANCE * 0.5) {
                    hits += 1;
                }
            }
        });
        hits
    }
}

/// Does the straight run `c` pass through `dsc` (an unrelated glyph)?
/// Returns where along the run (0–1) and how far off it (left normal).
fn blocks(c: &Chord, dsc: &Disc) -> Option<(f32, f32)> {
    if dsc.key == c.lo || dsc.key == c.hi || c.len < 1e-3 {
        return None;
    }
    let v = dsc.c - c.a;
    let t = v.dot(c.dir) / c.len;
    let p = v.dot(c.normal());
    (t > 0.0 && t < 1.0 && p.abs() < dsc.r + d::EDGE_GLYPH_CLEARANCE).then_some((t, p))
}

/// Are two straight runs collinear, close and sharing a stretch?
fn overlapping(a: &Chord, b: &Chord, sin_max: f32) -> bool {
    if a.len <= d::EDGE_OVERLAP_MIN_RUN || b.len <= d::EDGE_OVERLAP_MIN_RUN {
        return false;
    }
    if (a.dir.x * b.dir.y - a.dir.y * b.dir.x).abs() > sin_max {
        return false;
    }
    let n = a.normal();
    let (u0, u1) = ((b.a - a.a).dot(a.dir), (b.b - a.a).dot(a.dir));
    let (p0, p1) = ((b.a - a.a).dot(n), (b.b - a.a).dot(n));
    let (lo, hi) = (u0.min(u1).max(0.0), u0.max(u1).min(a.len));
    if hi - lo < d::EDGE_OVERLAP_MIN_RUN {
        return false;
    }
    // b's offset from a's line at both ends of the shared stretch.
    let at = |u: f32| {
        let s = if (u1 - u0).abs() < 1e-3 {
            0.0
        } else {
            (u - u0) / (u1 - u0)
        };
        p0 + (p1 - p0) * s
    };
    at(lo).abs() < d::EDGE_OVERLAP_DISTANCE && at(hi).abs() < d::EDGE_OVERLAP_DISTANCE
}

/// Does the sampled curve `p` run along the placed curve `q` for at least
/// the overlap run, away from the endpoints they share?
fn run_along(p: &[Pos2], p_bounds: Rect, q: &[Pos2], f: &Chord, placed: &Placed) -> bool {
    if !p_bounds
        .expand(d::EDGE_OVERLAP_DISTANCE)
        .intersects(placed.bounds)
    {
        return false;
    }
    let shared = |key: u64| key == placed.lo || key == placed.hi;
    let ends = [(f.lo, f.ca, f.ra), (f.hi, f.cb, f.rb)];
    let near_shared = |pt: Pos2| {
        ends.iter()
            .any(|&(key, c, r)| shared(key) && (pt - c).length() < r + d::EDGE_OVERLAP_MIN_RUN)
    };
    let mut run = 0.0;
    for w in p.windows(2) {
        let pt = w[1];
        if near_shared(pt) || !near_polyline(pt, q, d::EDGE_OVERLAP_DISTANCE) {
            run = 0.0;
            continue;
        }
        run += (w[1] - w[0]).length();
        if run >= d::EDGE_OVERLAP_MIN_RUN {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use egui::{Pos2, Vec2, pos2};
    use openflume_core::schema::NetworkConfig;
    use serde_json::{Value, json};

    use super::super::scene::{Scene, SceneEdge, id_key};
    use super::super::view::View;
    use super::EdgeRouter;
    use crate::state::persistence::CanvasVisibility;
    use crate::ui::tokens::diagram as d;

    fn decode(v: Value) -> NetworkConfig {
        let cfg = openflume_core::config::decode_network_config(&v).expect("fixture");
        crate::state::canvas_layout::normalize_canvas_layout(&cfg).into_owned()
    }

    fn view(zoom: f32) -> View {
        View {
            pan: Vec2::ZERO,
            zoom,
        }
    }

    fn routed_with(cfg: &NetworkConfig, r: &mut EdgeRouter, zoom: f32) -> Scene {
        let mut scene = Scene::build(
            cfg,
            None,
            &CanvasVisibility::default(),
            &HashMap::new(),
            None,
        );
        r.route(&mut scene, view(zoom), Pos2::ZERO);
        scene
    }

    fn routed(cfg: &NetworkConfig) -> Scene {
        routed_with(cfg, &mut EdgeRouter::default(), 1.0)
    }

    fn edge<'a>(s: &'a Scene, id: &str) -> &'a SceneEdge {
        s.edges.iter().find(|e| e.id == id).expect("edge")
    }

    /// Two internal nodes 300 px apart with `n` pipes between them, the
    /// odd-numbered ones drawn backwards.
    fn parallel(n: usize) -> NetworkConfig {
        let branches: Vec<Value> = (1..=n)
            .map(|i| {
                let (from, to) = if i % 2 == 0 { ("B", "A") } else { ("A", "B") };
                json!({ "id": format!("p{i}"), "from": from, "to": to,
                    "component": { "type": "pipe", "length": 1, "diameter": 0.02, "roughness": 1e-5 } })
            })
            .collect();
        decode(json!({
            "meta": { "name": "Parallel", "version": 2 },
            "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 100 },
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": [
                { "id": "A", "type": "internal", "x": 100, "y": 100, "volume": 0.01 },
                { "id": "B", "type": "internal", "x": 400, "y": 100, "volume": 0.01 }
            ],
            "branches": branches
        }))
    }

    /// A branch and a conductor with one id, each passing over a node in its
    /// way, so both bow: their side memory must not be shared (branch and
    /// conductor ids are separate namespaces).
    #[test]
    fn a_branch_and_a_conductor_sharing_an_id_keep_separate_sides() {
        let solid = |id: &str, x: f64| json!({ "id": id, "type": "solid", "x": x, "y": 400, "temperature": 300, "mass": 1, "cp": 500 });
        let cfg = decode(json!({
            "meta": { "name": "Shared", "version": 2 },
            "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 100 },
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": [
                { "id": "A", "type": "internal", "x": 100, "y": 100, "volume": 0.01 },
                { "id": "M", "type": "internal", "x": 250, "y": 100, "volume": 0.01 },
                { "id": "B", "type": "internal", "x": 400, "y": 100, "volume": 0.01 }
            ],
            "branches": [ { "id": "x", "from": "A", "to": "B",
                "component": { "type": "pipe", "length": 1, "diameter": 0.02, "roughness": 1e-5 } } ],
            "solidNodes": [ solid("S1", 100.0), solid("SM", 250.0), solid("S2", 400.0) ],
            "conductors": [ { "id": "x", "from": "S1", "to": "S2",
                "type": { "kind": "conduction", "k": 400, "area": 1e-4, "length": 0.01 } } ]
        }));
        let mut r = EdgeRouter::default();
        let scene = routed_with(&cfg, &mut r, 1.0);
        assert!(scene.edges.iter().all(|e| e.bow != 0.0), "both detour");
        assert_eq!(r.sides.len(), 2, "{:?}", r.sides);
    }

    /// The owner's report (as `tests/common::edge_overlap`).
    fn overlap() -> NetworkConfig {
        let conv = |id: &str, from: &str, to: &str| json!({ "id": id, "from": from, "to": to, "type": { "kind": "convection", "h": 100, "area": 0.01 } });
        let cond = |id: &str, from: &str, to: &str| json!({ "id": id, "from": from, "to": to, "type": { "kind": "conduction", "k": 400, "area": 1e-4, "length": 0.01 } });
        let solid = |id: &str, y: f64| json!({ "id": id, "type": "solid", "x": 300, "y": y, "temperature": 300, "mass": 1, "cp": 500 });
        decode(json!({
            "meta": { "name": "Overlap", "version": 2 },
            "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 100 },
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": [
                { "id": "top", "type": "internal", "x": 300, "y": 100, "volume": 0.01 },
                { "id": "bot", "type": "internal", "x": 300, "y": 500, "volume": 0.01 }
            ],
            "branches": [ { "id": "orf", "from": "top", "to": "bot",
                "component": { "type": "orifice", "area": 1e-4, "cd": 0.6 } } ],
            "solidNodes": [ solid("s1", 190.0), solid("s2", 290.0), solid("s3", 390.0) ],
            "conductors": [
                conv("h1", "top", "s1"), conv("h2", "top", "s2"), conv("h3", "top", "s3"),
                cond("k12", "s1", "s2"), cond("k23", "s2", "s3"), conv("h4", "s3", "bot")
            ]
        }))
    }

    fn polyline(e: &SceneEdge, zoom: f32) -> Vec<Pos2> {
        let mut out = Vec::new();
        e.flatten(zoom, |p| out.push(p));
        out
    }

    fn dist(p: Pos2, pts: &[Pos2]) -> f32 {
        pts.windows(2)
            .map(|w| {
                let (a, b) = (w[0], w[1]);
                let ab = b - a;
                let t = ((p - a).dot(ab) / ab.length_sq().max(1e-6)).clamp(0.0, 1.0);
                (a + ab * t - p).length()
            })
            .fold(f32::INFINITY, f32::min)
    }

    /// Points every `step` px along a polyline.
    fn resample(pts: &[Pos2], step: f32) -> Vec<Pos2> {
        let mut out = vec![pts[0]];
        for w in pts.windows(2) {
            let n = ((w[1] - w[0]).length() / step).ceil().max(1.0) as usize;
            for i in 1..=n {
                out.push(w[0] + (w[1] - w[0]) * (i as f32 / n as f32));
            }
        }
        out
    }

    /// The longest stretch (px) along which `p` runs within `tol` of `q`,
    /// away from the bodies they share.
    fn shared_run(p: &SceneEdge, q: &SceneEdge, tol: f32) -> f32 {
        let (pp, qq) = (resample(&polyline(p, 1.0), 1.0), polyline(q, 1.0));
        let shared: Vec<(Pos2, f32)> = [p.a, p.b]
            .into_iter()
            .filter(|a| a.owner == q.a.owner || a.owner == q.b.owner)
            .map(|a| (a.center, a.half.x + 10.0))
            .collect();
        let (mut run, mut best) = (0.0_f32, 0.0_f32);
        for w in pp.windows(2) {
            let near_shared = shared.iter().any(|(c, r)| (w[1] - *c).length() < *r);
            if !near_shared && dist(w[1], &qq) < tol {
                run += (w[1] - w[0]).length();
                best = best.max(run);
            } else {
                run = 0.0;
            }
        }
        best
    }

    /// No two edges run together and no edge crosses a node it does not
    /// connect.
    fn assert_legible(s: &Scene) {
        for (i, p) in s.edges.iter().enumerate() {
            for q in &s.edges[i + 1..] {
                let run = shared_run(p, q, 3.0).max(shared_run(q, p, 3.0));
                assert!(run < 10.0, "{} runs along {} for {run:.1} px", p.id, q.id);
            }
            let pts = polyline(p, 1.0);
            for n in &s.nodes {
                let key = id_key(&n.id);
                if key == p.a.owner || key == p.b.owner {
                    continue;
                }
                let clear = dist(n.center(), &pts) - n.size() / 2.0;
                assert!(
                    clear > 0.0,
                    "{} crosses node {} ({clear:.1} px)",
                    p.id,
                    n.id
                );
            }
        }
    }

    #[test]
    fn a_single_edge_is_straight() {
        let s = routed(&parallel(1));
        assert_eq!(edge(&s, "p1").bow, 0.0);
        assert_eq!(
            polyline(edge(&s, "p1"), 1.0).len(),
            2,
            "drawn as one segment"
        );
    }

    #[test]
    fn two_parallel_edges_bow_symmetrically() {
        let s = routed(&parallel(2));
        let (p1, p2) = (edge(&s, "p1"), edge(&s, "p2"));
        // p2 runs B → A: its own normal is p1's flipped, so equal bows in
        // its own frame put it on the other side.
        assert_eq!(p1.bow.abs(), d::EDGE_BOW_SPACING / 2.0);
        assert_eq!(p2.bow, p1.bow);
        let (m1, m2) = (p1.mid_point(), p2.mid_point());
        let chord_y = p1.run().0.y;
        assert!(
            ((m1.y - chord_y) + (m2.y - chord_y)).abs() < 1e-3 && m1.y != m2.y,
            "mirror images: {m1:?} {m2:?} about y = {chord_y}"
        );
        assert_legible(&s);
    }

    #[test]
    fn three_parallel_edges_keep_the_middle_one_straight() {
        let s = routed(&parallel(3));
        assert_eq!(edge(&s, "p2").bow, 0.0, "the middle by id stays straight");
        let side = |e: &SceneEdge| (e.mid_point().y - e.run().0.y).signum();
        let (p1, p3) = (edge(&s, "p1"), edge(&s, "p3"));
        assert_eq!(p1.bow.abs(), d::EDGE_BOW_SPACING);
        assert_eq!(p3.bow.abs(), d::EDGE_BOW_SPACING);
        assert_ne!(side(p1), side(p3), "one on each side");
        assert_legible(&s);
    }

    #[test]
    fn the_owners_column_fans_out_legibly() {
        for zoom in [0.6, 1.0, 1.25, 2.5] {
            let s = routed_with(&overlap(), &mut EdgeRouter::default(), zoom);
            // Adjacent links have nothing in the way and stay straight.
            for id in ["h1", "k12", "k23", "h4"] {
                assert_eq!(edge(&s, id).bow, 0.0, "{id} at zoom {zoom}");
            }
            for id in ["h2", "h3", "orf"] {
                assert_ne!(edge(&s, id).bow, 0.0, "{id} at zoom {zoom}");
            }
            assert_legible(&s);
        }
    }

    #[test]
    fn an_unrelated_edit_keeps_every_curve() {
        let before = routed(&overlap());
        let mut cfg = overlap();
        // A new node and pipe elsewhere, and a label change on the line.
        let mut far = cfg.nodes[0].clone();
        far.id = "far".into();
        far.x += 600.0;
        cfg.nodes.push(far);
        let mut pipe = cfg.branches[0].clone();
        pipe.id = "a-new-pipe".into();
        pipe.to = "far".into();
        cfg.branches.push(pipe);
        cfg.branches[0].label = Some("Renamed".into());
        let after = routed(&cfg);
        for e in &before.edges {
            assert_eq!(edge(&after, &e.id).bow, e.bow, "{} kept its curve", e.id);
        }
    }

    #[test]
    fn a_dragged_node_does_not_flip_curves_back_and_forth() {
        let mut r = EdgeRouter::default();
        let mut flips: HashMap<String, (f32, usize)> = HashMap::new();
        // Sweep s2 sideways across the line and back, a pixel at a time.
        let sweep: Vec<f64> = (-12..=12).chain((-12..12).rev()).map(f64::from).collect();
        for dx in sweep {
            let mut cfg = overlap();
            let s2 = cfg
                .solid_nodes
                .iter_mut()
                .flatten()
                .find(|n| n.id == "s2")
                .unwrap();
            s2.x += dx;
            let s = routed_with(&cfg, &mut r, 1.0);
            for e in &s.edges {
                let side = e.bow.signum();
                let entry = flips.entry(e.id.clone()).or_insert((side, 0));
                if side != 0.0 && entry.0 != 0.0 && side != entry.0 {
                    entry.1 += 1;
                }
                if side != 0.0 {
                    entry.0 = side;
                }
            }
        }
        for (id, (_, n)) in flips {
            assert!(n <= 1, "{id} changed sides {n} times");
        }
    }

    #[test]
    fn the_curve_middle_is_on_the_drawn_curve() {
        let s = routed(&overlap());
        let e = edge(&s, "h3");
        let pts = polyline(e, 1.0);
        assert!(pts.len() > 2, "a bowed edge is a curve");
        assert!(dist(e.mid_point(), &pts) < d::EDGE_FLATTEN_TOLERANCE + 1e-3);
        // The arc-length middle, where the symbol goes.
        let len: f32 = pts.windows(2).map(|w| (w[1] - w[0]).length()).sum();
        let mut acc = 0.0;
        let mut half = pts[0];
        for w in pts.windows(2) {
            let l = (w[1] - w[0]).length();
            if acc + l >= len / 2.0 {
                half = w[0] + (w[1] - w[0]) * ((len / 2.0 - acc) / l);
                break;
            }
            acc += l;
        }
        assert!(
            (half - e.mid_point()).length() < 0.5,
            "{half:?} vs {:?}",
            e.mid_point()
        );
        // A click on the curve hits it; one on the chord's middle does not.
        let (a, b) = e.run();
        assert!(e.near(e.mid_point(), 3.0, 1.0));
        assert!(!e.near(a + (b - a) * 0.5, 3.0, 1.0));
    }

    #[test]
    fn the_3d_view_fans_bundles_only() {
        let cfg = overlap();
        let mut depth = HashMap::new();
        for id in ["top", "bot", "s1", "s2", "s3"] {
            depth.insert(id.to_string(), 0.5_f32);
        }
        let mut scene = Scene::build(
            &cfg,
            None,
            &CanvasVisibility::default(),
            &HashMap::new(),
            Some(&depth),
        );
        EdgeRouter::default().route(&mut scene, view(1.0), Pos2::ZERO);
        assert!(
            scene.edges.iter().all(|e| e.bow == 0.0),
            "pass-throughs stay straight"
        );
        let cfg = parallel(2);
        let mut depth = HashMap::new();
        depth.insert("A".to_string(), 0.5_f32);
        depth.insert("B".to_string(), 0.5_f32);
        let mut scene = Scene::build(
            &cfg,
            None,
            &CanvasVisibility::default(),
            &HashMap::new(),
            Some(&depth),
        );
        EdgeRouter::default().route(&mut scene, view(1.0), Pos2::ZERO);
        assert!(
            scene.edges.iter().all(|e| e.bow != 0.0),
            "a bundle still fans"
        );
    }

    /// The routing pass on the largest shipped model, re-run every frame
    /// (a pan defeats the unchanged-frame reuse), stays well inside a
    /// frame: measured about 0.3 ms on an M-series Mac in the test profile.
    #[test]
    fn routing_the_lox_thruster_fits_the_frame_budget() {
        let ex = crate::state::examples::example_by_slug("lox-rp-1-thruster-transient-startup")
            .unwrap()
            .load()
            .unwrap();
        let cfg = crate::state::canvas_layout::normalize_canvas_layout(&ex).into_owned();
        let edges = cfg.branches.len() + cfg.conductors.as_ref().map_or(0, Vec::len);
        assert!(edges > 300, "{edges} edges");
        let base = Scene::build(
            &cfg,
            None,
            &CanvasVisibility::default(),
            &HashMap::new(),
            None,
        );
        let mut r = EdgeRouter::default();
        let frames = 60;
        let mut scene = base;
        let t = std::time::Instant::now();
        for i in 0..frames {
            let v = View {
                pan: Vec2::new(i as f32 * 0.5, 0.0),
                zoom: 0.5,
            };
            r.route(&mut scene, v, pos2(0.0, 0.0));
        }
        let per_frame = t.elapsed().as_secs_f64() * 1e3 / frames as f64;
        assert!(r.bowed > 100, "the jacket columns fan out ({})", r.bowed);
        // A 60 Hz frame is 16.7 ms. The bound sits well above shared CI
        // runners' timing noise and catches only real regressions.
        assert!(per_frame < 10.0, "routing took {per_frame:.3} ms per frame");
        // Unchanged frames reuse the previous routing.
        let t = std::time::Instant::now();
        for _ in 0..frames {
            r.route(&mut scene, view(0.5), pos2(0.0, 0.0));
        }
        let reused = t.elapsed().as_secs_f64() * 1e3 / frames as f64;
        assert!(reused < 0.5, "an unchanged frame took {reused:.3} ms");
        eprintln!("route: {per_frame:.3} ms per moving frame, {reused:.4} ms unchanged");
    }
}
