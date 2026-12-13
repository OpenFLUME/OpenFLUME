//! Zoom-density policy for canvas text (port of `src/ui/zoomTiers.ts`).
//!
//! Labels keep a constant SCREEN size; as the user zooms out text then
//! disappears by density tier — the font never shrinks, it only declutters.
//! Dense graphs (many elements) escalate the thresholds so the overview zoom is
//! not a wall of overlapping chips.

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ZoomTier {
    Hidden,
    Sparse,
    Names,
    Full,
}

/// zoom >= FULL: names + live result chips + secondary metrics.  Small models
/// keep full detail further out than dense ones.
pub const ZOOM_TIER_FULL: f64 = 0.6;
const ZOOM_TIER_FULL_DENSE: f64 = 0.75;
/// zoom >= NAMES: component / node names only.
const ZOOM_TIER_NAMES: f64 = 0.45;
const ZOOM_TIER_NAMES_DENSE: f64 = 0.6;
/// zoom >= SPARSE: only selected / hovered names, boundary and subnetwork labels.
const ZOOM_TIER_SPARSE: f64 = 0.3;
/// Element count (nodes + edges) above which a graph is "dense".
pub const DENSE_ELEMENT_COUNT: usize = 50;

pub fn zoom_tier(zoom: f64, dense: bool) -> ZoomTier {
    let full = if dense {
        ZOOM_TIER_FULL_DENSE
    } else {
        ZOOM_TIER_FULL
    };
    if zoom >= full {
        return ZoomTier::Full;
    }
    let names = if dense {
        ZOOM_TIER_NAMES_DENSE
    } else {
        ZOOM_TIER_NAMES
    };
    if zoom >= names {
        return ZoomTier::Names;
    }
    if zoom >= ZOOM_TIER_SPARSE {
        ZoomTier::Sparse
    } else {
        ZoomTier::Hidden
    }
}

/// Whether a node's name is drawn: the canvas labels toggle is absolute (it
/// outranks selection); below it is the density ladder.  `pinned` boundary /
/// ambient nodes keep their name one tier longer; `culled` is the screen-space
/// declutter verdict.
pub fn shows_node_name(
    tier: ZoomTier,
    show_labels: bool,
    selected: bool,
    hovered: bool,
    pinned: bool,
    culled: bool,
) -> bool {
    if !show_labels {
        return false;
    }
    match tier {
        ZoomTier::Full => true,
        ZoomTier::Names => selected || !culled,
        ZoomTier::Sparse => selected || hovered || pinned,
        ZoomTier::Hidden => selected,
    }
}

/// Whether a readout chip is drawn: full detail only, taken along by the labels
/// toggle.
pub fn shows_node_chip(tier: ZoomTier, show_labels: bool, has_content: bool) -> bool {
    show_labels && tier == ZoomTier::Full && has_content
}
