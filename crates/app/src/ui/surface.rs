//! Surfaces and their edge light: the one place elevation is drawn.
//!
//! Every surface is a [`frame`] of its [`Level`]: the level's fill, its
//! rim (a 1 px white inner stroke at a low alpha) and its shadow.  egui's
//! own popups, menus, combo lists, tooltips and windows get the same from
//! `theme::style` (`window_fill`, `window_stroke`, `popup_shadow`, …).
//!
//! The brighter line along the top edge, light from above, and the inner
//! shadow of a sunken field are painted by [`light_edges`], once per frame
//! after the UI: it finds every surface by what it was painted with (a
//! level's fill with its rim, a docked fill with square corners, a field's
//! fill with control corners) in the frame's shape lists and appends the
//! line to the same layer, clipped like the surface.  So a surface drawn
//! anywhere, by our code or by egui, is lit the same way, and nothing has to
//! remember to call it.  Cost: one pass over the shapes (no tessellation,
//! a few line segments added, the buffers reused).

use std::cell::RefCell;

use egui::epaint::{RectShape, Shape};
use egui::{Context, CornerRadius, LayerId, Order, Pos2, Rect, Stroke};

pub use super::tokens::elevation::Level;
use super::tokens::{color, elevation, radius, size, stroke};

/// The frame of a surface at `level`: fill, rim, radius, shadow (no
/// margins: callers keep theirs).  Docked levels are square, edge to edge.
pub fn frame(level: Level) -> egui::Frame {
    let rim = level.rim();
    egui::Frame::new()
        .fill(level.fill())
        .stroke(if rim == color::TRANSPARENT {
            Stroke::NONE
        } else {
            stroke::border(rim)
        })
        .corner_radius(corner(level))
        .shadow(level.shadow())
}

/// [`frame`] with egui's popup margins: what `Frame::popup` gives a
/// floating control, at the floating level instead of the popover level.
pub fn floating(style: &egui::Style) -> egui::Frame {
    frame(Level::Floating).inner_margin(style.spacing.menu_margin)
}

/// A modal dialog's or floating window's frame with `margin` inside.
pub fn modal(margin: i8) -> egui::Frame {
    frame(Level::Modal).inner_margin(egui::Margin::same(margin))
}

fn corner(level: Level) -> CornerRadius {
    match level {
        Level::Base | Level::Docked => radius::NONE,
        _ => radius::SURFACE,
    }
}

/// The elevation level a `Ui` draws on, for the roles whose step depends
/// on it ([`Level::error_text`], [`Level::field`]): a registered layer's
/// level ([`register`], the modal dialogs), else by layer order: the
/// background is docked, a window is modal, other areas are popovers (the
/// strictest step, which holds on every lower level too) and tooltips are
/// tooltips.
pub fn level_of(ui: &egui::Ui) -> Level {
    let layer = ui.layer_id();
    if let Some(level) = ui.ctx().data(|d| d.get_temp::<Level>(level_key(layer))) {
        return level;
    }
    match layer.order {
        Order::Background => Level::Docked,
        Order::Middle => Level::Modal,
        Order::Tooltip => Level::Tooltip,
        Order::Foreground | Order::Debug => Level::Popover,
    }
}

/// Record that `layer` is a surface of `level` (see [`level_of`]).
pub fn register(ctx: &Context, layer: LayerId, level: Level) {
    ctx.data_mut(|d| d.insert_temp(level_key(layer), level));
}

fn level_key(layer: LayerId) -> egui::Id {
    egui::Id::new("surface-level").with(layer)
}

/// A modal dialog with id `id`: the modal level's frame with `margin`
/// inside, the scrim, and its layer registered as the modal level.
pub fn modal_dialog(ctx: &Context, id: egui::Id, margin: i8) -> egui::Modal {
    register(ctx, LayerId::new(Order::Foreground, id), Level::Modal);
    egui::Modal::new(id)
        .frame(modal(margin))
        .backdrop_color(color::OVERLAY)
}

/// The light along the top edge of a raised surface of `rect` with
/// corners `corner`.
pub fn top_light(rect: Rect, corner: CornerRadius, level: Level) -> Option<Shape> {
    let c = level.top_light();
    if c == color::TRANSPARENT {
        return None;
    }
    let r = f32::from(corner.nw);
    let y = rect.top() + stroke::BORDER / 2.0;
    Some(Shape::line_segment(
        [
            Pos2::new(rect.left() + r, y),
            Pos2::new(rect.right() - r, y),
        ],
        stroke::border(c),
    ))
}

/// The inner shadow along the top of a sunken surface of `rect`.
pub fn inset_shadow(rect: Rect, corner: CornerRadius) -> [Shape; 2] {
    let r = f32::from(corner.nw);
    let line = |dy: f32, c| {
        let y = rect.top() + dy + stroke::BORDER / 2.0;
        Shape::line_segment(
            [
                Pos2::new(rect.left() + r, y),
                Pos2::new(rect.right() - r, y),
            ],
            stroke::border(c),
        )
    };
    [
        line(0.0, elevation::INSET),
        line(stroke::BORDER, elevation::INSET_SOFT),
    ]
}

/// Which surface a painted rectangle is, if any.
fn classify(r: &RectShape) -> Option<Lit> {
    if r.blur_width > 0.0 || r.rect.width() < 1.0 || r.rect.height() < 1.0 {
        return None;
    }
    for level in [Level::Floating, Level::Popover] {
        if r.fill == level.fill() && r.stroke.color == level.rim() {
            return Some(Lit::Raised(level));
        }
    }
    // Docked regions, and cards on a page (the same level, rounded).
    if r.fill == color::LAYER_01
        && (r.corner_radius == radius::NONE || r.corner_radius == radius::SURFACE)
    {
        return Some(Lit::Raised(Level::Docked));
    }
    // Fields and checkbox boxes; not the 8 px scroll handles.
    if [
        color::FIELD,
        color::FIELD_HOVER,
        color::FIELD_RAISED,
        color::FIELD_RAISED_HOVER,
        color::LAYER_02,
    ]
    .contains(&r.fill)
        && r.corner_radius == radius::CONTROL
        && r.rect.width() > size::INDICATOR - stroke::BORDER
    {
        return Some(Lit::Sunken);
    }
    None
}

#[derive(Clone, Copy)]
enum Lit {
    Raised(Level),
    Sunken,
}

thread_local! {
    static LAYERS: RefCell<Vec<LayerId>> = const { RefCell::new(Vec::new()) };
    static FOUND: RefCell<Vec<(Rect, Rect, CornerRadius, Lit)>> = const { RefCell::new(Vec::new()) };
}

/// Light every surface painted this frame (see the module docs).  Call
/// once, after all UI of the frame.
pub fn light_edges(ctx: &Context) {
    LAYERS.with_borrow_mut(|layers| {
        layers.clear();
        ctx.memory(|m| layers.extend(m.layer_ids()));
        if !layers.contains(&LayerId::background()) {
            layers.push(LayerId::background());
        }
        FOUND.with_borrow_mut(|found| {
            ctx.graphics_mut(|g| {
                for &layer in layers.iter() {
                    if layer.order == Order::Debug {
                        continue;
                    }
                    let Some(list) = g.get_mut(layer) else {
                        continue;
                    };
                    found.clear();
                    for clipped in list.all_entries() {
                        visit(&clipped.shape, &mut |r| {
                            if let Some(lit) = classify(r) {
                                found.push((clipped.clip_rect, r.rect, r.corner_radius, lit));
                            }
                        });
                    }
                    for &(clip, rect, corner, lit) in found.iter() {
                        match lit {
                            Lit::Raised(level) => {
                                if let Some(s) = top_light(rect, corner, level) {
                                    list.add(clip, s);
                                }
                            }
                            Lit::Sunken => {
                                for s in inset_shadow(rect, corner) {
                                    list.add(clip, s);
                                }
                            }
                        }
                    }
                }
            });
        });
    });
}

fn visit(shape: &Shape, f: &mut impl FnMut(&RectShape)) {
    match shape {
        Shape::Rect(r) => f(r),
        Shape::Vec(v) => v.iter().for_each(|s| visit(s, f)),
        _ => {}
    }
}
