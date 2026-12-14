//! Ports of `formulaBrowserLayout.test.ts` and the pure parts of
//! `formulaExpressionEditor.test.tsx` (`isFormulaChipValid`), plus the atomic
//! chip-removal rule of the editor's key handler.

use openflume_app::state::formula_browser_layout::*;
use openflume_app::state::formula_chip_edit::*;
use openflume_app::state::formula_completion::build_formula_catalog;
use openflume_core::config::decode_network_config;
use openflume_core::usercode::formula_tokens::{FormulaChip, FormulaSegment, segment_formula};
use serde_json::json;

// ── formulaBrowserLayout ───────────────────────────────────────────────

const VIEWPORT: Viewport = Viewport {
    width: 1280.0,
    height: 900.0,
};

/// f(x) button rect with its bottom edge `bottom` px from the viewport top.
fn anchor(bottom: f64, height: f64, right: f64) -> AnchorRect {
    AnchorRect {
        top: bottom - height,
        bottom,
        right,
    }
}

#[test]
fn width_caps_at_420_and_shrinks_to_fit_a_narrow_viewport() {
    assert_eq!(formula_browser_width(VIEWPORT), 420.0);
    assert_eq!(
        formula_browser_width(Viewport {
            width: 360.0,
            height: 900.0
        }),
        344.0
    );
}

#[test]
fn opens_below_the_anchor_right_aligned_to_it() {
    let p = anchored_placement(anchor(120.0, 22.0, 1240.0), VIEWPORT);
    assert_eq!(p.top, Some(126.0));
    assert_eq!(p.bottom, None);
    assert_eq!(p.left, 1240.0 - 420.0);
}

#[test]
fn flips_above_the_anchor_when_the_room_below_is_unusable() {
    let p = anchored_placement(anchor(820.0, 22.0, 1240.0), VIEWPORT);
    assert_eq!(p.top, None);
    // Grows upward from the anchor top (798), i.e. 900 - 798 + 6 from the bottom.
    assert_eq!(p.bottom, Some(108.0));
}

#[test]
fn never_extends_past_the_bottom_of_the_viewport_when_it_opens_below() {
    for bottom in [120.0, 400.0, 560.0, 600.0] {
        let p = anchored_placement(anchor(bottom, 22.0, 1240.0), VIEWPORT);
        let Some(top) = p.top else { continue };
        assert!(top + p.max_height <= VIEWPORT.height, "{bottom}");
    }
}

#[test]
fn never_extends_past_the_top_of_the_viewport_when_it_flips_above() {
    let p = anchored_placement(anchor(880.0, 22.0, 400.0), VIEWPORT);
    let bottom = p.bottom.expect("flipped");
    assert!(p.max_height <= VIEWPORT.height - bottom);
}

#[test]
fn keeps_a_usable_height_on_a_viewport_too_short_for_any_placement() {
    let short = Viewport {
        width: 1280.0,
        height: 240.0,
    };
    assert_eq!(
        anchored_placement(anchor(200.0, 22.0, 1240.0), short).max_height,
        200.0
    );
}

#[test]
fn keeps_the_panel_on_screen_when_the_anchor_sits_at_the_left_edge() {
    assert_eq!(
        anchored_placement(anchor(120.0, 22.0, 40.0), VIEWPORT).left,
        8.0
    );
}

#[test]
fn passes_through_a_position_that_is_already_on_screen() {
    let p = BrowserPosition {
        left: 300.0,
        top: 200.0,
    };
    assert_eq!(clamp_browser_position(p, VIEWPORT), p);
}

#[test]
fn clamps_a_drag_past_the_right_and_bottom_edges() {
    assert_eq!(
        clamp_browser_position(
            BrowserPosition {
                left: 5000.0,
                top: 5000.0
            },
            VIEWPORT
        ),
        BrowserPosition {
            left: 1280.0 - 420.0 - 8.0,
            top: 900.0 - 200.0 - 8.0
        }
    );
}

#[test]
fn clamps_a_drag_past_the_top_and_left_edges() {
    assert_eq!(
        clamp_browser_position(
            BrowserPosition {
                left: -400.0,
                top: -400.0
            },
            VIEWPORT
        ),
        BrowserPosition {
            left: 8.0,
            top: 8.0
        }
    );
}

#[test]
fn a_dragged_placement_ignores_the_anchor_and_uses_the_dragged_corner() {
    let p = dragged_placement(
        BrowserPosition {
            left: 120.0,
            top: 60.0,
        },
        VIEWPORT,
    );
    assert_eq!(
        p,
        BrowserPlacement {
            left: 120.0,
            top: Some(60.0),
            bottom: None,
            width: 420.0,
            max_height: 520.0
        }
    );
}

#[test]
fn a_panel_dragged_low_shrinks_so_it_still_fits_on_screen() {
    let p = dragged_placement(
        BrowserPosition {
            left: 120.0,
            top: 500.0,
        },
        VIEWPORT,
    );
    assert_eq!(p.top, Some(500.0));
    assert_eq!(p.max_height, 392.0);
    assert!(500.0 + p.max_height <= VIEWPORT.height);
}

// ── isFormulaChipValid ─────────────────────────────────────────────────

fn config() -> openflume_core::schema::NetworkConfig {
    decode_network_config(&json!({
        "meta": { "name": "Chips", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-8, "maxIterations": 100 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "a", "type": "boundary", "x": 0, "y": 0, "pressure": 2e5, "temperature": 300 },
            { "id": "n1", "type": "internal", "x": 1, "y": 0, "pressure": 1.5e5, "temperature": 300, "volume": 1e-3 },
            { "id": "b", "type": "boundary", "x": 2, "y": 0, "pressure": 1e5, "temperature": 300 }
        ],
        "branches": [
            { "id": "seg1", "from": "a", "to": "n1",
              "component": { "type": "pipe", "length": 2, "diameter": 0.05, "roughness": 1e-5 } }
        ],
        "registers": { "gain": 2.5 }
    }))
    .expect("fixture decodes")
}

fn chip_of(src: &str) -> FormulaChip {
    segment_formula(src)
        .into_iter()
        .find_map(|s| match s {
            FormulaSegment::Chip { chip, .. } => Some(chip),
            FormulaSegment::Text { .. } => None,
        })
        .unwrap_or_else(|| panic!("no chip in {src}"))
}

#[test]
fn accepts_in_scope_references_and_rejects_unknown_ids_and_properties() {
    let catalog = build_formula_catalog(&config());
    let valid = |src: &str| is_formula_chip_valid(&catalog, &chip_of(src));
    assert!(valid("pipe('seg1').volume"));
    assert!(valid("node('n1').volume"));
    assert!(valid("reg('gain')"));
    assert!(!valid("pipe('ghost').volume"));
    assert!(!valid("pipe('seg1').pressure"));
    assert!(!valid("node('a').volume"), "a boundary node has no volume");
    assert!(!valid("reg('missing')"));
}

// ── atomic chip removal ────────────────────────────────────────────────

const SRC: &str = "2 * pipe('seg1').length + 1";
// `pipe('seg1').length` spans bytes 4..23.
const START: usize = 4;
const END: usize = 23;

#[test]
fn backspace_at_the_end_of_a_chip_removes_the_whole_reference() {
    let r = atomic_chip_delete(SRC, END, DeleteKey::Backspace).expect("chip before the caret");
    assert_eq!(r.removed.source, "2 *  + 1");
    assert_eq!(r.removed.caret, START);
    assert!(r.label.contains("seg1"), "{}", r.label);
}

#[test]
fn delete_at_the_start_of_a_chip_removes_the_whole_reference() {
    let r = atomic_chip_delete(SRC, START, DeleteKey::Delete).expect("chip after the caret");
    assert_eq!(r.removed.source, "2 *  + 1");
    assert_eq!(r.removed.caret, START);
}

#[test]
fn the_opposite_key_next_to_a_chip_does_its_ordinary_job() {
    // Delete at the END, Backspace at the START: the neighbouring character is
    // not part of a chip.
    assert_eq!(atomic_chip_delete(SRC, END, DeleteKey::Delete), None);
    assert_eq!(atomic_chip_delete(SRC, START, DeleteKey::Backspace), None);
}

#[test]
fn a_caret_strictly_inside_a_chip_removes_it_with_either_key() {
    for key in [DeleteKey::Backspace, DeleteKey::Delete] {
        let r = atomic_chip_delete(SRC, START + 6, key).expect("inside the chip");
        assert_eq!(r.removed.source, "2 *  + 1");
    }
}

#[test]
fn plain_text_and_formulas_without_chips_are_left_alone() {
    assert_eq!(
        atomic_chip_delete("2 * x + 1", 3, DeleteKey::Backspace),
        None
    );
    assert_eq!(atomic_chip_delete("", 0, DeleteKey::Delete), None);
    assert_eq!(atomic_chip_delete(SRC, 0, DeleteKey::Backspace), None);
}

#[test]
fn removal_is_exact_for_adjacent_chips_and_unicode_text() {
    let src = "µ*pipe('a').length+pipe('b').length";
    let a_end = src.find("+pipe").unwrap();
    let r = atomic_chip_delete(src, a_end, DeleteKey::Backspace).unwrap();
    assert_eq!(r.removed.source, "µ*+pipe('b').length");
    assert_eq!(r.removed.caret, "µ*".len());
}

#[test]
fn accessor_labels_match_the_browser_sections() {
    use openflume_core::usercode::formula_tokens::FormulaAccessor as A;
    assert_eq!(accessor_label(A::Node), "Fluid nodes");
    assert_eq!(accessor_label(A::Branch), "Other branches");
    assert_eq!(accessor_label(A::Reg), "Registers");
}
