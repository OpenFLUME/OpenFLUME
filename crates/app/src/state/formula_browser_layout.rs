//! Placement math for the "Build a formula" popover (port of
//! `src/ui/formulaBrowserLayout.ts`).
//!
//! The regression that motivated it: opened from an f(x) button low in the
//! property panel, the panel kept its full height and ran off the bottom of the
//! window, so its lower half was unreachable.  Placement caps the height to the
//! room available, and the header drag keeps the panel on screen.
//!
//! Every number is in viewport pixels.  There are two placements: ANCHORED
//! (default: right-aligned under the f(x) button, flipping above it when the
//! room below is too short to be usable) and DRAGGED (the user moved the panel
//! by its header, so only the clamp applies and the anchor is no longer
//! consulted).

/// The part of the anchor's rectangle the placement needs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnchorRect {
    pub top: f64,
    pub bottom: f64,
    pub right: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    pub width: f64,
    pub height: f64,
}

/// Top-left corner of the panel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BrowserPosition {
    pub left: f64,
    pub top: f64,
}

/// Resolved geometry.  Exactly one of `top` / `bottom` is present: an
/// upward-flipped panel grows from the anchor so it stays put when its content
/// changes height.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BrowserPlacement {
    pub left: f64,
    pub width: f64,
    pub max_height: f64,
    pub top: Option<f64>,
    pub bottom: Option<f64>,
}

/// Gap kept between the panel and the viewport edges.
const MARGIN: f64 = 8.0;
/// Gap between the panel and its anchor.
const GAP: f64 = 6.0;
/// Widest the panel gets before the viewport constrains it.
const MAX_WIDTH: f64 = 420.0;
/// Tallest the panel gets before the available room constrains it.
const MAX_HEIGHT: f64 = 520.0;
/// Height the panel always keeps, even when that overflows a very short
/// viewport: a panel squeezed below this is unusable, and it is also the amount
/// a dragged panel must keep on screen.
const MIN_HEIGHT: f64 = 200.0;
/// Below this much room under the anchor, prefer opening upward.
const FLIP_BELOW: f64 = 300.0;

fn clamp(value: f64, min: f64, max: f64) -> f64 {
    value.max(min).min(max)
}

pub fn formula_browser_width(viewport: Viewport) -> f64 {
    MAX_WIDTH.min(viewport.width - 2.0 * MARGIN)
}

/// Left edge that keeps the panel on screen, preferring anchor right-alignment.
fn aligned_left(anchor_right: f64, width: f64, viewport: Viewport) -> f64 {
    clamp(
        anchor_right - width,
        MARGIN,
        MARGIN.max(viewport.width - width - MARGIN),
    )
}

fn usable_height(room: f64) -> f64 {
    clamp(room, MIN_HEIGHT, MAX_HEIGHT)
}

/// Placement pinned to the f(x) button that opened the browser.
pub fn anchored_placement(anchor: AnchorRect, viewport: Viewport) -> BrowserPlacement {
    let width = formula_browser_width(viewport);
    let left = aligned_left(anchor.right, width, viewport);
    let room_below = viewport.height - anchor.bottom - GAP - MARGIN;
    let room_above = anchor.top - GAP - MARGIN;
    if room_below < FLIP_BELOW && room_above > room_below {
        return BrowserPlacement {
            left,
            width,
            bottom: Some(viewport.height - anchor.top + GAP),
            top: None,
            max_height: usable_height(room_above),
        };
    }
    BrowserPlacement {
        left,
        width,
        top: Some(anchor.bottom + GAP),
        bottom: None,
        max_height: usable_height(room_below),
    }
}

/// Keep a dragged panel fully on screen, header first.
pub fn clamp_browser_position(position: BrowserPosition, viewport: Viewport) -> BrowserPosition {
    let width = formula_browser_width(viewport);
    BrowserPosition {
        left: clamp(
            position.left,
            MARGIN,
            MARGIN.max(viewport.width - width - MARGIN),
        ),
        top: clamp(
            position.top,
            MARGIN,
            MARGIN.max(viewport.height - MIN_HEIGHT - MARGIN),
        ),
    }
}

/// Placement for a panel the user has dragged somewhere.
pub fn dragged_placement(position: BrowserPosition, viewport: Viewport) -> BrowserPlacement {
    let BrowserPosition { left, top } = clamp_browser_position(position, viewport);
    BrowserPlacement {
        left,
        top: Some(top),
        bottom: None,
        width: formula_browser_width(viewport),
        max_height: usable_height(viewport.height - top - MARGIN),
    }
}

/// The accessor section titles of the browser's "Model values" tab.
pub fn accessor_label(
    accessor: openflume_core::usercode::formula_tokens::FormulaAccessor,
) -> &'static str {
    use openflume_core::usercode::formula_tokens::FormulaAccessor as A;
    match accessor {
        A::Pipe => "Pipes",
        A::HeatedPipe => "Heated pipes",
        A::Bend => "Bends",
        A::Branch => "Other branches",
        A::Node => "Fluid nodes",
        A::Conductor => "Conductors",
        A::Solid => "Solid nodes",
        A::Reg => "Registers",
    }
}
