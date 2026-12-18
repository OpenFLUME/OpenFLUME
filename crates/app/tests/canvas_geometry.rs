//! Canvas geometry and layout, connection rules and edge anchoring.

mod common;

use common::decode;
use openflume_app::state::canvas_geometry::*;
use openflume_app::state::canvas_layout::normalize_canvas_layout;
use openflume_app::state::connection_geometry::*;
use openflume_app::state::connection_rules::*;
use openflume_core::schema::NodeKind;
use openflume_core::topology::{
    conductor_endpoint_error as core_conductor_error, create_topology_model,
    fluid_branch_endpoint_error as core_fluid_error,
};
use serde_json::json;

// ── canvasGeometry ─────────────────────────────────────────────────────

#[test]
fn locks_the_rendered_sizes_every_consumer_must_agree_on() {
    assert_eq!(
        (FLUID_BOUNDARY_SIZE, FLUID_INTERNAL_SIZE, SOLID_NODE_SIZE),
        (26.0, 22.0, 26.0)
    );
    assert_eq!((GROUP_WIDTH, GROUP_HEIGHT), (140.0, 80.0));
    assert_eq!((NODE_LABEL_GAP, GHOST_LABEL_GAP), (3.0, 2.0));
    assert_eq!(
        (FLUID_NODE_LABEL_OFFSET_Y, SOLID_NODE_LABEL_OFFSET_Y),
        (30.0, 30.0)
    );
    assert_eq!(
        (
            EDGE_GLYPH_SIZE,
            EDGE_GLYPH_MIN_RUN,
            EDGE_GLYPH_FULL_RUN,
            EDGE_CHIP_OFFSET
        ),
        (22.0, 34.0, 72.0, 32.0)
    );
    const { assert!(EDGE_INTERACTION_WIDTH >= 20.0) };
    assert_eq!(
        (
            CANVAS_GRID_SIZE,
            NOTE_WIDTH,
            NOTE_MIN_WIDTH,
            NOTE_MIN_HEIGHT
        ),
        (15.0, 180.0, 90.0, 60.0)
    );
    assert_eq!(note_size(None, None), (180.0, 60.0));
    assert_eq!(note_size(Some(240.0), Some(120.0)), (240.0, 120.0));
}

#[test]
fn node_centres_sit_at_half_the_rendered_size() {
    assert_eq!(fluid_node_size(NodeKind::Boundary), FLUID_BOUNDARY_SIZE);
    const { assert!(FLUID_BOUNDARY_SIZE > FLUID_INTERNAL_SIZE) };
    assert_eq!(
        fluid_node_center(100.0, 200.0, NodeKind::Boundary),
        CanvasPoint::new(113.0, 213.0)
    );
    assert_eq!(
        fluid_node_center(100.0, 200.0, NodeKind::Internal),
        CanvasPoint::new(111.0, 211.0)
    );
    assert_eq!(
        solid_node_center(-30.0, 15.0),
        CanvasPoint::new(-17.0, 28.0)
    );
    assert_eq!(group_center(10.0, 20.0), CanvasPoint::new(80.0, 60.0));
}

#[test]
fn group_origin_inverts_group_center_without_rounding() {
    let origin = group_origin_for_center(325.0, -117.5);
    assert_eq!(origin, CanvasPoint::new(255.0, -157.5));
    assert_eq!(
        group_center(origin.x, origin.y),
        CanvasPoint::new(325.0, -117.5)
    );
    assert_eq!(
        group_origin_for_center(0.5, 0.25),
        CanvasPoint::new(0.5 - 70.0, 0.25 - 40.0)
    );
}

#[test]
fn centered_grid_snapping_uses_the_visual_centre() {
    for size in [FLUID_BOUNDARY_SIZE, FLUID_INTERNAL_SIZE, SOLID_NODE_SIZE] {
        let o = snap_origin_to_grid(CanvasPoint::new(101.0, 197.0), size, size);
        assert_eq!((o.x + size / 2.0) % CANVAS_GRID_SIZE, 0.0);
        assert_eq!((o.y + size / 2.0) % CANVAS_GRID_SIZE, 0.0);
    }
    let o = grid_origin_for_center(
        CanvasPoint::new(103.0, 202.0),
        FLUID_BOUNDARY_SIZE,
        FLUID_BOUNDARY_SIZE,
    );
    assert_eq!(o, CanvasPoint::new(92.0, 182.0));
    assert_eq!(
        fluid_node_center(o.x, o.y, NodeKind::Boundary),
        CanvasPoint::new(105.0, 195.0)
    );
    let g = snap_origin_to_grid(CanvasPoint::new(101.0, 197.0), GROUP_WIDTH, GROUP_HEIGHT);
    let c = group_center(g.x, g.y);
    assert_eq!((c.x % CANVAS_GRID_SIZE, c.y % CANVAS_GRID_SIZE), (0.0, 0.0));
}

#[test]
fn snapping_rounds_half_up_like_javascript() {
    // Math.round(-0.5) === -0 and Math.round(0.5) === 1 (ties go toward +inf).
    assert_eq!(
        snap_point_to_grid(CanvasPoint::new(7.5, 22.5)),
        CanvasPoint::new(15.0, 30.0)
    );
    assert_eq!(snap_point_to_grid(CanvasPoint::new(-7.5, -22.5)).x, 0.0);
}

#[test]
fn label_anchors_sit_just_below_the_glyph() {
    for s in [FLUID_BOUNDARY_SIZE, FLUID_INTERNAL_SIZE, SOLID_NODE_SIZE] {
        assert_eq!(node_label_top(s), s + NODE_LABEL_GAP);
        assert!(FLUID_NODE_LABEL_OFFSET_Y >= node_label_top(s));
    }
    assert_eq!(
        ghost_label_top(FLUID_BOUNDARY_SIZE),
        FLUID_BOUNDARY_SIZE + GHOST_LABEL_GAP
    );
    assert_eq!(
        node_label_top(48.0) - ghost_label_top(48.0),
        NODE_LABEL_GAP - GHOST_LABEL_GAP
    );
    assert_eq!(
        fluid_node_label_offset_y(NodeKind::Boundary),
        node_label_top(FLUID_BOUNDARY_SIZE) + 1.0
    );
    assert_eq!(
        fluid_node_label_offset_y(NodeKind::Internal),
        node_label_top(FLUID_INTERNAL_SIZE) + 1.0
    );
}

#[test]
fn edge_run_measures_length_angle_midpoint_and_chip_normal() {
    let h = edge_run(10.0, 50.0, 110.0, 50.0);
    assert_eq!(
        (h.length, h.angle_deg, h.mid_x, h.mid_y),
        (100.0, 0.0, 60.0, 50.0)
    );
    assert!(h.normal_x.abs() < 1e-12 && (h.normal_y - 1.0).abs() < 1e-12);
    let v = edge_run(50.0, 10.0, 50.0, 110.0);
    assert!(
        (v.angle_deg - 90.0).abs() < 1e-9
            && (v.normal_x + 1.0).abs() < 1e-12
            && v.normal_y.abs() < 1e-12
    );
    let r = edge_run(110.0, 50.0, 10.0, 50.0);
    assert!((r.angle_deg - 180.0).abs() < 1e-9 && (r.normal_y + 1.0).abs() < 1e-12);
    let z = edge_run(40.0, 40.0, 40.0, 40.0);
    assert_eq!(
        (z.length, z.angle_deg, z.mid_x, z.normal_x, z.normal_y),
        (0.0, 0.0, 40.0, 0.0, 1.0)
    );
}

#[test]
fn edge_glyph_scale_hides_shrinks_and_saturates() {
    assert_eq!(edge_glyph_scale(0.0), 0.0);
    assert_eq!(edge_glyph_scale(EDGE_GLYPH_MIN_RUN - 1.0), 0.0);
    let mid = edge_glyph_scale((EDGE_GLYPH_MIN_RUN + EDGE_GLYPH_FULL_RUN) / 2.0);
    assert!(mid > 0.0 && mid < 1.0);
    assert_eq!(edge_glyph_scale(EDGE_GLYPH_FULL_RUN), 1.0);
    assert_eq!(edge_glyph_scale(500.0), 1.0);
}

// ── canvasLayout ───────────────────────────────────────────────────────

fn on_grid(c: CanvasPoint) -> bool {
    (c.x % CANVAS_GRID_SIZE).abs() < 1e-9 && (c.y % CANVAS_GRID_SIZE).abs() < 1e-9
}

fn expect_centres_on_grid(cfg: &openflume_core::schema::NetworkConfig) {
    for n in &cfg.nodes {
        assert!(
            on_grid(fluid_node_center(n.x, n.y, n.node_type)),
            "{}",
            n.id
        );
    }
    for n in cfg.solid_nodes.iter().flatten() {
        assert!(on_grid(solid_node_center(n.x, n.y)), "{}", n.id);
    }
    for g in cfg.groups.iter().flatten() {
        assert!(on_grid(group_center(g.x, g.y)), "{}", g.id);
    }
}

/// A physically-scaled model: stations in metres written into canvas x (the
/// legacy layout the normaliser exists for).
fn physical_chain() -> openflume_core::schema::NetworkConfig {
    let nodes: Vec<_> = (0..6)
        .map(|i| json!({ "id": format!("n{i}"), "type": "internal", "x": i as f64 * 12.192, "y": 0, "volume": 1e-3,
                         "position": { "x": i as f64 * 12.192 } }))
        .collect();
    let branches: Vec<_> = (0..5)
        .map(|i| json!({ "id": format!("p{i}"), "from": format!("n{i}"), "to": format!("n{}", i + 1),
                         "component": { "type": "pipe", "length": 12.192, "diameter": 0.05, "roughness": 1e-5 } }))
        .collect();
    decode(json!({
        "meta": { "name": "phys", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 100 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": nodes, "branches": branches,
    }))
}

#[test]
fn lays_a_physically_scaled_model_out_at_readable_canvas_pitch() {
    let cfg = physical_chain();
    let out = normalize_canvas_layout(&cfg).into_owned();
    let xs: Vec<f64> = out.nodes.iter().map(|n| n.x).collect();
    let span =
        xs.iter().cloned().fold(f64::MIN, f64::max) - xs.iter().cloned().fold(f64::MAX, f64::min);
    assert!(span >= 240.0, "{span}");
    assert!(xs.windows(2).all(|w| w[1] > w[0]));
    // Physical stations are untouched: only the canvas pixels moved.
    assert_eq!(out.nodes[0].position, cfg.nodes[0].position);
    assert_eq!(out.nodes[5].position, cfg.nodes[5].position);
    expect_centres_on_grid(&out);
}

#[test]
fn does_not_touch_physics_fields_ids_labels_or_topology() {
    let cfg = physical_chain();
    let out = normalize_canvas_layout(&cfg).into_owned();
    let phys = |c: &openflume_core::schema::NetworkConfig| {
        c.nodes
            .iter()
            .map(|n| {
                (
                    n.id.clone(),
                    n.pressure.clone(),
                    n.temperature.clone(),
                    n.volume.clone(),
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(phys(&out), phys(&cfg));
    assert_eq!(out.branches, cfg.branches);
    assert_eq!(out.settings, cfg.settings);
    assert_eq!(out.fluid, cfg.fluid);
}

#[test]
fn normalisation_is_idempotent_and_borrowed_when_nothing_moves() {
    let once = normalize_canvas_layout(&physical_chain()).into_owned();
    let twice = normalize_canvas_layout(&once);
    assert!(matches!(twice, std::borrow::Cow::Borrowed(_)));
    assert_eq!(&*twice, &once);
}

#[test]
fn lands_a_resized_note_on_the_grid_and_leaves_it_there() {
    let mut v = serde_json::to_value(physical_chain()).unwrap();
    // An odd-multiple height: centre-snapping such a card would leave a half-grid
    // residue and creep it downward on every later edit.
    v["notes"] =
        json!([{ "id": "NOTE1", "text": "sized", "x": 22, "y": 128, "width": 270, "height": 225 }]);
    let out = normalize_canvas_layout(&decode(v)).into_owned();
    let n = &out.notes.as_ref().unwrap()[0];
    assert_eq!((n.x % 15.0, n.y % 15.0), (0.0, 0.0));
    assert_eq!(
        (n.width, n.height, n.text.as_str()),
        (Some(270.0), Some(225.0), "sized")
    );
    assert_eq!(&normalize_canvas_layout(&out).notes, &out.notes);
}

#[test]
fn handles_degenerate_configs() {
    let empty = decode(json!({
        "meta": { "name": "x", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 10 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [], "branches": []
    }));
    assert!(matches!(
        normalize_canvas_layout(&empty),
        std::borrow::Cow::Borrowed(_)
    ));
    let one_col = decode(json!({
        "meta": { "name": "x", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 10 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "a", "type": "boundary", "x": 0, "y": 0, "pressure": 1e5, "temperature": 300 },
            { "id": "b", "type": "boundary", "x": 0, "y": 100, "pressure": 1e5, "temperature": 300 }
        ], "branches": []
    }));
    expect_centres_on_grid(&normalize_canvas_layout(&one_col));
}

// ── connectionRules ────────────────────────────────────────────────────

fn rules_config() -> openflume_core::schema::NetworkConfig {
    decode(json!({
        "meta": { "name": "connections", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 20 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "f1", "type": "boundary", "x": 0, "y": 0, "pressure": 2e5, "temperature": 300 },
            { "id": "f2", "type": "boundary", "x": 100, "y": 0, "pressure": 1e5, "temperature": 300 }
        ],
        "solidNodes": [
            { "id": "s1", "type": "solid", "x": 0, "y": 100, "temperature": 300 },
            { "id": "a1", "type": "ambient", "x": 100, "y": 100, "temperature": 290 }
        ],
        "branches": []
    }))
}

#[test]
fn allows_fluid_branches_only_between_distinct_fluid_nodes() {
    let c = rules_config();
    assert_eq!(fluid_branch_endpoint_error(&c, "f1", "f2"), None);
    assert!(
        fluid_branch_endpoint_error(&c, "f1", "s1")
            .unwrap()
            .contains("only fluid nodes")
    );
    assert!(
        fluid_branch_endpoint_error(&c, "s1", "a1")
            .unwrap()
            .contains("only fluid nodes")
    );
    assert!(
        fluid_branch_endpoint_error(&c, "f1", "f1")
            .unwrap()
            .contains("different")
    );
    assert!(can_start_fluid_branch(&c, "f1"));
    assert!(!can_start_fluid_branch(&c, "s1"));
}

#[test]
fn allows_conduction_and_radiation_only_between_thermal_nodes() {
    let c = rules_config();
    assert_eq!(
        conductor_endpoint_error(&c, ConductorKind::Conduction, "s1", "a1"),
        None
    );
    assert_eq!(
        conductor_endpoint_error(&c, ConductorKind::Radiation, "s1", "a1"),
        None
    );
    assert!(
        conductor_endpoint_error(&c, ConductorKind::Conduction, "s1", "f1")
            .unwrap()
            .contains("two solid or ambient")
    );
    assert!(can_start_conductor(&c, ConductorKind::Conduction, "s1"));
    assert!(!can_start_conductor(&c, ConductorKind::Conduction, "f1"));
}

#[test]
fn allows_convection_only_between_one_fluid_and_one_thermal_node() {
    let c = rules_config();
    assert_eq!(
        conductor_endpoint_error(&c, ConductorKind::Convection, "f1", "s1"),
        None
    );
    assert_eq!(
        conductor_endpoint_error(&c, ConductorKind::Convection, "a1", "f2"),
        None
    );
    assert!(
        conductor_endpoint_error(&c, ConductorKind::Convection, "f1", "f2")
            .unwrap()
            .contains("exactly one fluid")
    );
    assert!(
        conductor_endpoint_error(&c, ConductorKind::Convection, "s1", "a1")
            .unwrap()
            .contains("exactly one fluid")
    );
}

#[test]
fn filters_retarget_and_kind_choices_to_compatible_values() {
    let c = rules_config();
    let mut ids = compatible_conductor_node_ids(&c, ConductorKind::Convection, "f1");
    ids.sort();
    assert_eq!(ids, ["a1", "s1"]);
    assert_eq!(
        compatible_conductor_node_ids(&c, ConductorKind::Conduction, "s1"),
        ["a1"]
    );
    assert_eq!(
        compatible_conductor_kinds(&c, "f1", "s1"),
        [ConductorKind::Convection]
    );
    assert_eq!(
        compatible_conductor_kinds(&c, "s1", "a1"),
        [
            ConductorKind::Conduction,
            ConductorKind::Radiation,
            ConductorKind::HeatPipe,
            ConductorKind::Thermoelectric
        ]
    );
}

#[test]
fn is_a_pure_re_export_of_the_core_topology_rules() {
    let c = rules_config();
    let model = create_topology_model(["f1", "f2"], ["s1", "a1"]);
    let ids = ["f1", "f2", "s1", "a1", "ghost"];
    for from in ids {
        for to in ids {
            assert_eq!(
                fluid_branch_endpoint_error(&c, from, to),
                core_fluid_error(&model, from, to)
            );
            for kind in CONDUCTOR_KINDS {
                assert_eq!(
                    conductor_endpoint_error(&c, kind, from, to),
                    core_conductor_error(&model, kind, from, to)
                );
            }
        }
    }
}

// ── connectionGeometry ─────────────────────────────────────────────────

fn orient(dx: f64, dy: f64) -> ConnectionOrientation {
    connection_orientation(CanvasPoint::new(0.0, 0.0), CanvasPoint::new(dx, dy))
}

#[test]
fn connects_on_the_dominant_axis() {
    assert_eq!(
        orient(200.0, 10.0),
        ConnectionOrientation {
            source_side: Side::Right,
            target_side: Side::Left
        }
    );
    assert_eq!(
        orient(-200.0, 10.0),
        ConnectionOrientation {
            source_side: Side::Left,
            target_side: Side::Right
        }
    );
    assert_eq!(
        orient(0.0, 200.0),
        ConnectionOrientation {
            source_side: Side::Bottom,
            target_side: Side::Top
        }
    );
    assert_eq!(
        orient(0.0, -200.0),
        ConnectionOrientation {
            source_side: Side::Top,
            target_side: Side::Bottom
        }
    );
    assert_eq!(orient(100.0, 60.0).source_side, Side::Right);
    assert_eq!(orient(60.0, 100.0).source_side, Side::Bottom);
    assert_eq!(
        orient(-60.0, -100.0),
        ConnectionOrientation {
            source_side: Side::Top,
            target_side: Side::Bottom
        }
    );
}

#[test]
fn ties_and_jitter_resolve_horizontal() {
    assert_eq!(orient(0.0, 0.0).source_side, Side::Right);
    assert_eq!(orient(3.0, 3.0).source_side, Side::Right);
    // dy dominates dx but not by VERTICAL_DOMINANCE: stays horizontal.
    assert_eq!(orient(100.0, 110.0).source_side, Side::Right);
}

#[test]
fn flips_to_vertical_exactly_past_the_dominance_threshold() {
    assert_eq!(
        orient(100.0, 100.0 * VERTICAL_DOMINANCE).source_side,
        Side::Right,
        "strict >: the boundary is horizontal"
    );
    let past = orient(100.0, 100.0 * VERTICAL_DOMINANCE + 1.0);
    assert_eq!(
        (past.source_side, past.target_side),
        (Side::Bottom, Side::Top)
    );
}

#[test]
fn a_shared_x_column_is_vertical() {
    let up = connection_orientation(CanvasPoint::new(10.0, 0.0), CanvasPoint::new(10.0, 50.0));
    let down = connection_orientation(CanvasPoint::new(10.0, 50.0), CanvasPoint::new(10.0, 0.0));
    assert_eq!(
        (up.source_side, down.source_side),
        (Side::Bottom, Side::Top)
    );
}

#[test]
fn handle_ids_match_the_sides_and_opposite_sides_face_each_other() {
    for (dx, dy) in [
        (300.0, 0.0),
        (-300.0, 0.0),
        (0.0, 300.0),
        (0.0, -300.0),
        (0.0, 0.0),
    ] {
        let o = orient(dx, dy);
        assert_eq!(o.source_handle(), format!("s-{}", o.source_side.as_str()));
        assert_eq!(o.target_handle(), format!("t-{}", o.target_side.as_str()));
        assert_ne!(o.source_side, o.target_side);
    }
    assert_eq!(DEFAULT_ORIENTATION.source_handle(), "s-right");
    assert_eq!(DEFAULT_ORIENTATION.target_handle(), "t-left");
}
