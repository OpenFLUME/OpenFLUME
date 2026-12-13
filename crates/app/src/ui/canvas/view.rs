//! Pan / zoom transform between world (canvas px) and screen coordinates.

use egui::{Pos2, Rect, Vec2, pos2, vec2};

pub const MIN_ZOOM: f32 = 0.2;
pub const MAX_ZOOM: f32 = 4.0;
/// `fitView` padding and zoom cap of the React Flow canvas.
pub const FIT_PADDING: f32 = 0.15;
pub const FIT_MAX_ZOOM: f32 = 1.25;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    /// Screen offset of the world origin, relative to the canvas rect's top-left.
    pub pan: Vec2,
    pub zoom: f32,
}

impl Default for View {
    fn default() -> Self {
        View { pan: Vec2::ZERO, zoom: 1.0 }
    }
}

impl View {
    pub fn to_screen(&self, origin: Pos2, world: Pos2) -> Pos2 {
        origin + self.pan + world.to_vec2() * self.zoom
    }

    pub fn to_world(&self, origin: Pos2, screen: Pos2) -> Pos2 {
        ((screen - origin - self.pan) / self.zoom).to_pos2()
    }

    /// Zoom by `factor` keeping the world point under `cursor` fixed.
    pub fn zoom_about(&mut self, origin: Pos2, cursor: Pos2, factor: f32) {
        let before = self.to_world(origin, cursor);
        self.zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        let after = self.to_screen(origin, before);
        self.pan += cursor - after;
    }

    /// Fit `bounds` (world) into a viewport of `size`, with the canvas padding
    /// and zoom cap.
    pub fn fit(bounds: Rect, size: Vec2) -> View {
        if !bounds.is_finite() || size.x < 1.0 || size.y < 1.0 {
            return View::default();
        }
        let w = bounds.width().max(1.0);
        let h = bounds.height().max(1.0);
        let zoom = ((size.x / (w * (1.0 + 2.0 * FIT_PADDING))).min(size.y / (h * (1.0 + 2.0 * FIT_PADDING)))).clamp(MIN_ZOOM, FIT_MAX_ZOOM);
        let center = bounds.center();
        View { pan: vec2(size.x / 2.0 - center.x * zoom, size.y / 2.0 - center.y * zoom), zoom }
    }

    /// Pan so `world` sits at the centre of a viewport of `size`.
    pub fn center_on(&mut self, world: Pos2, size: Vec2) {
        self.pan = vec2(size.x / 2.0 - world.x * self.zoom, size.y / 2.0 - world.y * self.zoom);
    }

    pub fn visible_world(&self, origin: Pos2, rect: Rect) -> Rect {
        Rect::from_two_pos(self.to_world(origin, rect.min), self.to_world(origin, rect.max))
    }
}

pub fn rect_of(points: impl IntoIterator<Item = Pos2>) -> Option<Rect> {
    let mut it = points.into_iter();
    let first = it.next()?;
    let mut r = Rect::from_min_max(first, first);
    for p in it {
        r.extend_with(p);
    }
    Some(r)
}

pub fn expand_to_include(r: &mut Option<Rect>, other: Rect) {
    match r {
        Some(r) => *r = r.union(other),
        None => *r = Some(other),
    }
}

pub fn centered(center: Pos2, half: f32) -> Rect {
    Rect::from_center_size(center, vec2(half * 2.0, half * 2.0))
}

pub fn p(x: f64, y: f64) -> Pos2 {
    pos2(x as f32, y as f32)
}
