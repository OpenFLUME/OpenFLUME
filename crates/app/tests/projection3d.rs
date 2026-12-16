//! Ports of `projection3d.test.ts` and `physicalLayout.test.ts`.

use openflume_app::state::canvas_geometry::{fluid_node_center, solid_node_center};
use openflume_app::state::physical_layout::*;
use openflume_app::state::projection3d::*;
use openflume_core::schema::{NodeKind, Param, PhysicalPosition};

fn close(a: f64, b: f64, tol: f64) {
    assert!((a - b).abs() < tol, "{a} vs {b} (tol {tol})");
}

fn pt(x: f64, y: f64, z: f64) -> Point3 {
    Point3 { x, y, z }
}

const FRONT: Camera3D = Camera3D {
    yaw: 0.0,
    pitch: 0.0,
};

fn all_presets() -> Vec<Camera3D> {
    VIEW_PRESET_ORDER.iter().map(|p| p.camera()).collect()
}

// ── projection3d ───────────────────────────────────────────────────────

#[test]
fn front_is_the_identity_screen_x_is_x_screen_y_is_minus_z_depth_is_y() {
    let p = project(pt(3.0, 7.0, 2.0), ViewPreset::Front.camera());
    close(p.x, 3.0, 1e-9);
    close(p.y, -2.0, 1e-9);
    close(p.depth, 7.0, 1e-9);
}

#[test]
fn elevation_renders_higher_on_screen_than_the_ground_at_every_preset() {
    for camera in all_presets() {
        if camera.pitch == 90.0 {
            continue; // looking straight down, z is depth not height
        }
        let high = project(pt(0.0, 0.0, 10.0), camera);
        let low = project(pt(0.0, 0.0, 0.0), camera);
        assert!(high.y < low.y, "{camera:?}");
    }
}

#[test]
fn a_yaw_of_90_swaps_the_horizontal_axes() {
    let p = project(
        pt(5.0, 9.0, 1.0),
        Camera3D {
            yaw: 90.0,
            pitch: 0.0,
        },
    );
    close(p.x, 9.0, 1e-9);
    close(p.y, -1.0, 1e-9);
    close(p.depth, -5.0, 1e-9);
}

#[test]
fn top_view_maps_the_horizontal_plane_to_the_screen_and_elevation_to_depth() {
    let p = project(pt(4.0, 6.0, 8.0), ViewPreset::Top.camera());
    close(p.x, 4.0, 1e-9);
    close(p.y, -6.0, 1e-9);
    // Straight down: greater elevation is nearer the camera, so smaller depth.
    close(p.depth, -8.0, 1e-9);
}

#[test]
fn depth_ordering_is_monotonic_along_the_view_direction() {
    let camera = ViewPreset::Iso.camera();
    let depths: Vec<f64> = [-20.0, -5.0, 0.0, 5.0, 20.0]
        .iter()
        .map(|y| project(pt(0.0, *y, 0.0), camera).depth)
        .collect();
    let mut sorted = depths.clone();
    sorted.sort_by(f64::total_cmp);
    assert_eq!(depths, sorted);
}

#[test]
fn preserves_distance_from_the_pivot_the_basis_is_orthonormal() {
    let point = pt(3.0, -4.0, 12.0);
    let norm = (9.0f64 + 16.0 + 144.0).sqrt();
    let mut cameras = all_presets();
    cameras.push(Camera3D {
        yaw: 17.0,
        pitch: -43.0,
    });
    for camera in cameras {
        let p = project(point, camera);
        close(
            (p.x * p.x + p.y * p.y + p.depth * p.depth).sqrt(),
            norm,
            1e-9,
        );
    }
}

#[test]
fn is_linear_so_a_projected_midpoint_is_the_midpoint_of_the_projections() {
    let camera = Camera3D {
        yaw: 28.0,
        pitch: 19.0,
    };
    let a = pt(1.0, 2.0, 3.0);
    let b = pt(-7.0, 5.0, 11.0);
    let mid = project(
        pt((a.x + b.x) / 2.0, (a.y + b.y) / 2.0, (a.z + b.z) / 2.0),
        camera,
    );
    let pa = project(a, camera);
    let pb = project(b, camera);
    close(mid.x, (pa.x + pb.x) / 2.0, 1e-9);
    close(mid.y, (pa.y + pb.y) / 2.0, 1e-9);
}

#[test]
fn clamps_pitch_to_straight_up_and_straight_down() {
    assert_eq!(clamp_pitch(140.0), 90.0);
    assert_eq!(clamp_pitch(-140.0), -90.0);
    assert_eq!(clamp_pitch(31.0), 31.0);
}

#[test]
fn wraps_yaw_into_minus_180_180() {
    assert_eq!(normalize_yaw(0.0), 0.0);
    assert_eq!(normalize_yaw(370.0), 10.0);
    assert_eq!(normalize_yaw(-370.0), -10.0);
    assert_eq!(normalize_yaw(3600.0), 0.0);
    assert_eq!(normalize_yaw(-180.0), 180.0);
    assert_eq!(normalize_yaw(180.0), 180.0);
}

#[test]
fn normalize_camera_applies_both_rules_and_identifies_the_front_camera() {
    assert_eq!(
        normalize_camera(Camera3D {
            yaw: 720.0,
            pitch: 200.0
        }),
        Camera3D {
            yaw: 0.0,
            pitch: 90.0
        }
    );
    assert!(is_front_camera(Camera3D {
        yaw: 720.0,
        pitch: 0.0
    }));
    assert!(is_front_camera(ViewPreset::Front.camera()));
    assert!(!is_front_camera(ViewPreset::Iso.camera()));
}

#[test]
fn depth_cues_fade_from_near_to_far_and_clamp_outside_the_unit_range() {
    assert_eq!(depth_opacity(0.0), NEAR_OPACITY);
    assert_eq!(depth_opacity(1.0), FAR_OPACITY);
    assert_eq!(depth_opacity(-3.0), NEAR_OPACITY);
    assert_eq!(depth_opacity(4.0), FAR_OPACITY);
    assert!(depth_opacity(0.5) > FAR_OPACITY);
    assert!(depth_opacity(0.5) < NEAR_OPACITY);
}

#[test]
fn nearer_elements_stack_above_farther_ones_and_stay_positive() {
    assert!(depth_z_index(0.0) > depth_z_index(1.0));
    assert!(depth_z_index(1.0) > 0);
}

#[test]
fn presets_have_the_documented_orientations_and_labels() {
    assert_eq!(ViewPreset::Iso.camera(), DEFAULT_CAMERA);
    assert_eq!(
        ViewPreset::Top.camera(),
        Camera3D {
            yaw: 0.0,
            pitch: 90.0
        }
    );
    // "Right" is the old "Side" (the +X side).
    assert_eq!(
        ViewPreset::Right.camera(),
        Camera3D {
            yaw: 90.0,
            pitch: 0.0
        }
    );
    let labels: Vec<_> = VIEW_PRESET_ORDER.iter().map(|p| p.label()).collect();
    assert_eq!(
        labels,
        ["Iso", "Front", "Top", "Right", "Back", "Bottom", "Left"]
    );
}

/// Each axis preset looks at its side of the model: the view direction is
/// the inward normal of that side (Front looks along +Y at the −Y side,
/// Bottom along +Z, up at the −Z side), and screen-up stays the world's +Z
/// except straight down / up, where it is ±Y.
#[test]
fn every_axis_preset_looks_at_its_side_of_the_model() {
    let cases = [
        (ViewPreset::Front, pt(0.0, 1.0, 0.0)),
        (ViewPreset::Back, pt(0.0, -1.0, 0.0)),
        (ViewPreset::Right, pt(-1.0, 0.0, 0.0)),
        (ViewPreset::Left, pt(1.0, 0.0, 0.0)),
        (ViewPreset::Top, pt(0.0, 0.0, -1.0)),
        (ViewPreset::Bottom, pt(0.0, 0.0, 1.0)),
    ];
    for (preset, want) in cases {
        let d = view_direction(preset.camera());
        for (got, want) in [(d.x, want.x), (d.y, want.y), (d.z, want.z)] {
            close(got, want, 1e-12);
        }
        assert_eq!(matching_preset(preset.camera()), Some(preset));
    }
    // A point on the −Z side is nearer than one on the +Z side from below.
    let bottom = ViewPreset::Bottom.camera();
    assert!(project(pt(0.0, 0.0, -1.0), bottom).depth < project(pt(0.0, 0.0, 1.0), bottom).depth);
    // Bottom keeps x to the right and mirrors y (looking up from under Top).
    let x = project(pt(1.0, 0.0, 0.0), bottom);
    let y = project(pt(0.0, 1.0, 0.0), bottom);
    close(x.x, 1.0, 1e-12);
    close(y.y, 1.0, 1e-12);
}

/// Orbiting below the horizon looks up: dragging up from the default view
/// past the horizon gives a view direction with a positive z, all the way to
/// straight up, and yaw keeps wrapping.
#[test]
fn orbiting_below_the_horizon_looks_up_at_the_minus_z_side() {
    let below = orbit(
        DEFAULT_CAMERA,
        0.0,
        -(DEFAULT_CAMERA.pitch + 40.0) / ORBIT_DEGREES_PER_PIXEL,
    );
    close(below.pitch, -40.0, 1e-9);
    assert!(view_direction(below).z > 0.0, "looking up from below");
    let straight_up = orbit(below, 0.0, -1000.0);
    assert_eq!(straight_up.pitch, -90.0);
    close(view_direction(straight_up).z, 1.0, 1e-12);
    // The basis stays orthonormal at the clamp (no gimbal singularity).
    let r = project(pt(1.0, 0.0, 0.0), straight_up);
    let u = project(pt(0.0, 1.0, 0.0), straight_up);
    close(r.x * r.x + r.y * r.y, 1.0, 1e-12);
    close(u.x * u.x + u.y * u.y, 1.0, 1e-12);
    close(r.x * u.x + r.y * u.y, 0.0, 1e-12);
    // Yaw wraps freely, in both directions, any number of turns.
    let spun = orbit(below, 10.0 * 360.0 / ORBIT_DEGREES_PER_PIXEL + 25.0, 0.0);
    close(spun.yaw, normalize_yaw(below.yaw + 10.0), 1e-6);
    let back = orbit(below, -7.0 * 360.0 / ORBIT_DEGREES_PER_PIXEL, 0.0);
    close(back.yaw, below.yaw, 1e-6);
}

/// The triad shows both ends of every axis, nearest last: from below the
/// "−Z" end faces the viewer and "Z" is behind; from above it is the other
/// way round; from the front, "−Y".
#[test]
fn the_triad_labels_the_end_facing_the_viewer() {
    let nearest = |c: Camera3D| triad_handles(c)[5].label();
    let farthest = |c: Camera3D| triad_handles(c)[0].label();
    assert_eq!(nearest(ViewPreset::Bottom.camera()), "−Z");
    assert_eq!(farthest(ViewPreset::Bottom.camera()), "Z");
    assert_eq!(nearest(ViewPreset::Top.camera()), "Z");
    assert_eq!(nearest(ViewPreset::Front.camera()), "−Y");
    assert_eq!(nearest(ViewPreset::Back.camera()), "Y");
    assert_eq!(nearest(ViewPreset::Right.camera()), "X");
    assert_eq!(nearest(ViewPreset::Left.camera()), "−X");
    // Orbiting under the horizon brings −Z to the front of the Z pair.
    let below = Camera3D {
        yaw: 35.0,
        pitch: -30.0,
    };
    let hs = triad_handles(below);
    let at = |label: &str| hs.iter().position(|h| h.label() == label).unwrap();
    assert!(at("−Z") > at("Z"), "−Z is drawn over Z from below");
    // The ends are sorted far to near, and opposite ends are opposite.
    for w in hs.windows(2) {
        assert!(w[0].at.depth >= w[1].at.depth);
    }
    for h in hs {
        let o = hs
            .iter()
            .find(|o| o.axis == h.axis && o.positive != h.positive)
            .unwrap();
        close(h.at.x, -o.at.x, 1e-12);
        close(h.at.depth, -o.at.depth, 1e-12);
    }
    // Screen-up is +Z on every side view, so Z points up the screen.
    for p in [
        ViewPreset::Front,
        ViewPreset::Back,
        ViewPreset::Right,
        ViewPreset::Left,
    ] {
        let z = hs_for(p).into_iter().find(|h| h.label() == "Z").unwrap();
        close(z.at.y, -1.0, 1e-12);
    }
}

fn hs_for(p: ViewPreset) -> [TriadHandle; 6] {
    triad_handles(p.camera())
}

#[test]
fn orbit_moves_0_4_degrees_per_pixel_and_stays_normalised() {
    let c = orbit(
        Camera3D {
            yaw: 10.0,
            pitch: 20.0,
        },
        50.0,
        -25.0,
    );
    close(c.yaw, 30.0, 1e-9);
    close(c.pitch, 10.0, 1e-9);
    // Pitch clamps, yaw wraps.
    let c = orbit(
        Camera3D {
            yaw: 170.0,
            pitch: 80.0,
        },
        100.0,
        100.0,
    );
    close(c.yaw, -150.0, 1e-9);
    assert_eq!(c.pitch, 90.0);
}

#[test]
fn matching_preset_names_the_camera_and_the_readout_rounds() {
    assert_eq!(
        matching_preset(ViewPreset::Top.camera()),
        Some(ViewPreset::Top)
    );
    assert_eq!(
        matching_preset(Camera3D {
            yaw: 360.0,
            pitch: 0.0
        }),
        Some(ViewPreset::Front)
    );
    assert_eq!(
        matching_preset(Camera3D {
            yaw: 12.0,
            pitch: 3.0
        }),
        None
    );
    assert_eq!(
        camera_readout(Camera3D {
            yaw: 34.6,
            pitch: 25.2
        }),
        "yaw 35° · pitch 25°"
    );
}

#[test]
fn the_triad_axes_follow_the_camera() {
    let [x, y, z] = axis_triad(FRONT);
    close(x.x, 1.0, 1e-12);
    close(y.depth, 1.0, 1e-12);
    close(z.y, -1.0, 1e-12);
}

// ── physicalLayout ─────────────────────────────────────────────────────

fn pos(x: Option<Param>, y: Option<Param>, z: Option<Param>) -> Option<PhysicalPosition> {
    Some(PhysicalPosition { x, y, z })
}

fn v(x: f64) -> Option<Param> {
    Some(Param::Value(x))
}

fn internal(id: &str, x: f64, y: f64, position: Option<PhysicalPosition>) -> FluidElement {
    FluidElement {
        element: PositionedElement {
            id: id.into(),
            x,
            y,
            position,
        },
        kind: NodeKind::Internal,
    }
}

fn solid(id: &str, x: f64, y: f64) -> PositionedElement {
    PositionedElement {
        id: id.into(),
        x,
        y,
        position: None,
    }
}

#[test]
fn prefers_authored_metres_and_infers_only_the_missing_axes() {
    let layout = physical_layout(&[internal("a", 0.0, 0.0, pos(v(42.0), None, v(7.0)))], &[]);
    let p = layout.placements["a"];
    assert_eq!(p.point.x, 42.0);
    assert_eq!(p.point.z, 7.0);
    assert_eq!(p.point.y, 0.0);
    assert_eq!(
        (p.inferred.x, p.inferred.y, p.inferred.z),
        (false, true, false)
    );
}

#[test]
fn infers_every_axis_when_no_physical_position_is_authored() {
    let layout = physical_layout(&[internal("a", 60.0, 30.0, None)], &[]);
    let p = layout.placements["a"];
    let centre = fluid_node_center(60.0, 30.0, NodeKind::Internal);
    close(p.point.x, centre.x * DEFAULT_METRES_PER_PIXEL, 1e-9);
    close(p.point.z, -centre.y * DEFAULT_METRES_PER_PIXEL, 1e-9);
    assert_eq!(p.point.y, 0.0);
    assert_eq!(
        (p.inferred.x, p.inferred.y, p.inferred.z),
        (true, true, true)
    );
}

#[test]
fn treats_formula_bound_axes_as_unset_and_falls_back() {
    let layout = physical_layout(
        &[internal(
            "a",
            80.0,
            40.0,
            pos(
                Some(Param::Expr {
                    expr: "tankHeight".into(),
                }),
                v(3.0),
                None,
            ),
        )],
        &[],
    );
    let p = layout.placements["a"];
    let centre = fluid_node_center(80.0, 40.0, NodeKind::Internal);
    close(p.point.x, centre.x * DEFAULT_METRES_PER_PIXEL, 1e-9);
    assert_eq!(p.point.y, 3.0);
    assert!(p.inferred.x);
    assert!(!p.inferred.y);
}

#[test]
fn ignores_non_finite_authored_values() {
    let layout = physical_layout(
        &[internal(
            "a",
            0.0,
            0.0,
            pos(v(f64::NAN), None, v(f64::INFINITY)),
        )],
        &[],
    );
    let p = layout.placements["a"];
    assert_eq!(
        (p.inferred.x, p.inferred.y, p.inferred.z),
        (true, true, true)
    );
}

#[test]
fn places_solid_nodes_from_their_own_rendered_centre() {
    let s = solid("s", 100.0, 50.0);
    let layout = physical_layout(&[], std::slice::from_ref(&s));
    let centre = solid_node_center(100.0, 50.0);
    let p = layout.placements["s"];
    close(p.point.x, centre.x * DEFAULT_METRES_PER_PIXEL, 1e-9);
    close(p.point.z, -centre.y * DEFAULT_METRES_PER_PIXEL, 1e-9);
    assert_eq!(layout.half_sizes["s"], 13.0);
}

fn el(id: &str, x: f64, y: f64, px: Option<f64>) -> PositionedElement {
    PositionedElement {
        id: id.into(),
        x,
        y,
        position: px.map(|p| PhysicalPosition {
            x: v(p),
            y: None,
            z: None,
        }),
    }
}

#[test]
fn reads_the_scale_off_the_model_when_physical_x_spans_are_authored() {
    let a = el("a", 0.0, 0.0, Some(0.0));
    let b = el("b", 200.0, 0.0, Some(10.0));
    close(derive_metres_per_pixel(&[&a, &b]), 10.0 / 200.0, 1e-12);
}

#[test]
fn falls_back_to_the_constant_without_enough_physical_extent() {
    let one = el("a", 0.0, 0.0, Some(5.0));
    assert_eq!(derive_metres_per_pixel(&[&one]), DEFAULT_METRES_PER_PIXEL);
    let none = el("a", 0.0, 0.0, None);
    assert_eq!(derive_metres_per_pixel(&[&none]), DEFAULT_METRES_PER_PIXEL);
    assert_eq!(derive_metres_per_pixel(&[]), DEFAULT_METRES_PER_PIXEL);
}

#[test]
fn ignores_a_zero_canvas_span_that_would_divide_by_zero() {
    let a = el("a", 50.0, 0.0, Some(0.0));
    let b = el("b", 50.0, 90.0, Some(10.0));
    assert_eq!(derive_metres_per_pixel(&[&a, &b]), DEFAULT_METRES_PER_PIXEL);
}

fn schematic() -> Vec<FluidElement> {
    vec![
        internal("a", 0.0, 0.0, None),
        internal("b", 170.0, 0.0, None),
        internal("c", 170.0, 120.0, None),
    ]
}

#[test]
fn reproduces_the_schematic_layout_exactly_at_the_front_camera() {
    let nodes = schematic();
    let layout = physical_layout(&nodes, &[]);
    let screen = project_layout(&layout, ViewPreset::Front.camera());
    for n in &nodes {
        let centre = fluid_node_center(n.element.x, n.element.y, n.kind);
        let placed = screen[&n.element.id];
        close(placed.projected.x, centre.x, 1e-6);
        close(placed.projected.y, centre.y, 1e-6);
    }
}

#[test]
fn gives_an_all_inferred_model_one_uniform_depth_at_the_front_camera() {
    let layout = physical_layout(&schematic(), &[]);
    assert!(
        project_layout(&layout, ViewPreset::Front.camera())
            .values()
            .all(|p| p.t == 0.0)
    );
}

#[test]
fn still_separates_an_all_inferred_model_in_depth_once_orbited() {
    // The inferred plane is flat in physical y, but it is a plane in space:
    // yawing it must spread depth, which is what makes the orbit read as 3D.
    let layout = physical_layout(&schematic(), &[]);
    let ts: Vec<f64> = project_layout(&layout, ViewPreset::Iso.camera())
        .values()
        .map(|p| p.t)
        .collect();
    assert_eq!(ts.iter().copied().fold(f64::NEG_INFINITY, f64::max), 1.0);
    assert_eq!(ts.iter().copied().fold(f64::INFINITY, f64::min), 0.0);
}

#[test]
fn separates_depth_once_a_physical_y_is_authored() {
    let layout = physical_layout(
        &[
            internal("near", 0.0, 0.0, pos(None, v(-5.0), None)),
            internal("far", 170.0, 0.0, pos(None, v(5.0), None)),
        ],
        &[],
    );
    let screen = project_layout(&layout, ViewPreset::Iso.camera());
    let (near, far) = (screen["near"], screen["far"]);
    assert!(near.projected.depth < far.projected.depth);
    assert_eq!(near.t, 0.0);
    assert_eq!(far.t, 1.0);
}

#[test]
fn normalizes_depth_into_the_unit_range_for_every_element() {
    let layout = physical_layout(
        &[
            internal("a", 0.0, 0.0, pos(None, v(-5.0), None)),
            internal("b", 60.0, 0.0, pos(None, v(0.0), None)),
            internal("c", 120.0, 0.0, pos(None, v(12.0), None)),
        ],
        &[],
    );
    for placed in project_layout(&layout, ViewPreset::Iso.camera()).values() {
        assert!((0.0..=1.0).contains(&placed.t));
    }
}

#[test]
fn orbits_about_the_model_centroid_so_the_centroid_stays_anchored() {
    let layout = physical_layout(&schematic(), &[]);
    let centroid = |camera| {
        let pts: Vec<_> = project_layout(&layout, camera).into_values().collect();
        let n = pts.len() as f64;
        (
            pts.iter().map(|p| p.projected.x).sum::<f64>() / n,
            pts.iter().map(|p| p.projected.y).sum::<f64>() / n,
        )
    };
    let front = centroid(ViewPreset::Front.camera());
    let iso = centroid(ViewPreset::Iso.camera());
    close(front.0, iso.0, 1e-6);
    close(front.1, iso.1, 1e-6);
}

#[test]
fn handles_an_empty_canvas_without_producing_nan() {
    let layout = physical_layout(&[], &[]);
    assert!(layout.placements.is_empty());
    assert!(layout.pivot.x.is_finite());
    assert!(project_layout(&layout, ViewPreset::Iso.camera()).is_empty());
}

// ── store: the session-only 3D view state ──────────────────────────────

mod store_view {
    use super::*;
    use openflume_app::state::store::{CanvasView, Store};

    #[test]
    fn toggling_the_view_and_orbiting_never_dirties_the_model() {
        let mut s = Store::in_memory();
        let (rev, depth) = (s.revision(), s.undo_depth());
        assert_eq!(s.view.canvas_view, CanvasView::Schematic);
        assert_eq!(s.view.camera3d, DEFAULT_CAMERA);
        s.set_canvas_view(CanvasView::Physical);
        s.orbit_camera(100.0, 50.0);
        s.set_camera3d(ViewPreset::Top.camera());
        assert_eq!(s.view.canvas_view, CanvasView::Physical);
        assert_eq!(s.view.camera3d, ViewPreset::Top.camera());
        assert!(!s.dirty());
        assert_eq!((s.revision(), s.undo_depth()), (rev, depth));
        s.check_invariants().unwrap();
    }

    #[test]
    fn the_camera_is_normalised_on_the_way_in() {
        let mut s = Store::in_memory();
        s.set_camera3d(Camera3D {
            yaw: 725.0,
            pitch: -200.0,
        });
        assert_eq!(
            s.view.camera3d,
            Camera3D {
                yaw: 5.0,
                pitch: -90.0
            }
        );
    }

    #[test]
    fn a_new_document_resets_the_camera_but_keeps_the_view_mode() {
        let mut s = Store::in_memory();
        s.set_canvas_view(CanvasView::Physical);
        s.set_camera3d(Camera3D {
            yaw: 120.0,
            pitch: 80.0,
        });
        s.new_network();
        assert_eq!(
            s.view.camera3d, DEFAULT_CAMERA,
            "a steep orbit must not carry into a new model"
        );
        assert_eq!(
            s.view.canvas_view,
            CanvasView::Physical,
            "toggling is session-only and survives"
        );
    }
}

// ── the ground grid (Rust addition) ────────────────────────────────────

mod ground {
    use super::*;
    use openflume_app::state::ground_grid::*;

    fn frame() -> GroundFrame {
        GroundFrame {
            z: 0.0,
            center: (0.0, 0.0),
            radius: 20.0,
            pivot: pt(0.0, 0.0, 5.0),
            origin: (400.0, 300.0),
            pixels_per_metre: 20.0,
        }
    }

    #[test]
    fn the_spacing_is_the_smallest_decade_at_least_eight_pixels_apart() {
        // 20 px per metre: 1 m is 20 px
        let (minor, major, fade) = grid_spacing(20.0);
        close(minor, 1.0, 1e-12);
        close(major, 10.0, 1e-12);
        assert!(fade > 0.0 && fade < 1.0, "{fade}");
        // zoomed out to 2 px per metre: 10 m minor, 100 m major
        let (minor, major, _) = grid_spacing(2.0);
        close(minor, 10.0, 1e-9);
        close(major, 100.0, 1e-9);
        // zoomed in: 0.1 m
        close(grid_spacing(100.0).0, 0.1, 1e-12);
        // degenerate scales never panic
        let _ = grid_spacing(0.0);
        let _ = grid_spacing(f64::NAN);
    }

    #[test]
    fn the_2d_grid_steps_by_powers_of_ten_of_the_snapping_grid() {
        // 100 %: the 15 px snapping grid at full strength, majors at 150 px
        let (minor, major, fade) = canvas_grid_spacing(1.0);
        close(minor, 15.0, 1e-12);
        close(major, 150.0, 1e-12);
        close(fade, 1.0, 1e-12);
        // max zoom keeps the snapping grid
        close(canvas_grid_spacing(4.0).0, 15.0, 1e-12);
        // min zoom (20 %): 15 px would be 3 px on screen, so 150 px minors
        let (minor, _, fade) = canvas_grid_spacing(0.2);
        close(minor, 150.0, 1e-9);
        assert!(fade > 0.0);
        // seamless switch at 6 px
        let z = MIN_MINOR_PX_2D / 15.0;
        let (m_above, _, f_above) = canvas_grid_spacing(z + 1e-9);
        let (m_below, _, f_below) = canvas_grid_spacing(z - 1e-9);
        close(m_above, 15.0, 1e-12);
        close(m_below, 150.0, 1e-9);
        assert!(f_above < 1e-6);
        close(f_below, 1.0, 1e-9);
        let _ = canvas_grid_spacing(0.0);
        let _ = canvas_grid_spacing(f64::NAN);
    }

    #[test]
    fn the_minor_lines_fade_in_continuously_across_a_decade_switch() {
        // just above the switch the minor lines are invisible; just below it
        // the previous major lines (10 × the threshold apart) are full minors
        let (m_above, _, f_above) = grid_spacing(MIN_MINOR_PX + 1e-6);
        let (m_below, _, f_below) = grid_spacing(MIN_MINOR_PX - 1e-6);
        close(m_above, 1.0, 1e-12);
        close(m_below, 10.0, 1e-12);
        assert!(f_above < 1e-6);
        close(f_below, 1.0, 1e-9);
    }

    #[test]
    fn lines_sit_on_world_multiples_and_turn_with_the_camera() {
        let mut out = Vec::new();
        let camera = ViewPreset::Top.camera();
        ground_grid(&frame(), camera, 1.0, &mut out);
        assert!(!out.is_empty());
        // from the top, a major line along y at x = 10 m is a vertical
        // screen line at origin.x + (10 - pivot.x) * 20 px
        assert!(
            out.iter().any(|p| p.kind == GridLineKind::Major
                && (p.a.0 - 600.0).abs() < 1e-6
                && (p.b.0 - 600.0).abs() < 1e-6),
            "a major line at x = 10 m"
        );
        assert!(out.iter().any(|p| p.kind == GridLineKind::AxisX));
        assert!(out.iter().any(|p| p.kind == GridLineKind::AxisY));
        let mut orbited = Vec::new();
        ground_grid(&frame(), orbit(camera, 30.0, 0.0), 1.0, &mut orbited);
        assert_ne!(out, orbited);
    }

    #[test]
    fn the_grid_fades_out_edge_on_and_towards_its_edge() {
        let mut out = Vec::new();
        ground_grid(&frame(), ViewPreset::Front.camera(), 1.0, &mut out);
        assert!(out.is_empty(), "edge-on: nothing");
        close(plane_visibility(ViewPreset::Top.camera()), 1.0, 1e-12);
        let grazing = Camera3D {
            yaw: 0.0,
            pitch: 8.0,
        };
        assert!(plane_visibility(grazing) < plane_visibility(ViewPreset::Iso.camera()));
        ground_grid(&frame(), ViewPreset::Top.camera(), 1.0, &mut out);
        // pieces near the disc's rim are dimmer than at its centre
        // the axis piece whose midpoint is nearest `r` metres from the centre
        let at = |r: f64| {
            out.iter()
                .filter(|p| p.kind == GridLineKind::AxisX)
                .map(|p| (((p.a.0 + p.b.0) / 2.0 - 400.0).abs() / 20.0, p.alpha))
                .min_by(|a, b| (a.0 - r).abs().total_cmp(&(b.0 - r).abs()))
                .unwrap()
                .1
        };
        assert!(at(18.0) < at(2.0));
    }

    #[test]
    fn the_buffer_is_reused_and_bounded() {
        let mut out = Vec::with_capacity(4096);
        // the deepest zoom: the per-family line cap keeps the count bounded
        ground_grid(&frame(), ViewPreset::Iso.camera(), 4.0, &mut out);
        let n = out.len();
        assert!(n > 0 && n <= 2 * 2 * (2 * 60 + 1) * 8 + 2 * 8, "{n}");
        let cap = out.capacity();
        ground_grid(&frame(), ViewPreset::Iso.camera(), 4.0, &mut out);
        assert_eq!(out.capacity(), cap, "no reallocation frame to frame");
    }

    #[test]
    fn the_ground_is_under_the_model() {
        let layout = physical_layout(
            &[
                FluidElement {
                    element: PositionedElement {
                        id: "a".into(),
                        x: 0.0,
                        y: 0.0,
                        position: None,
                    },
                    kind: NodeKind::Internal,
                },
                FluidElement {
                    element: PositionedElement {
                        id: "b".into(),
                        x: 200.0,
                        y: 400.0,
                        position: None,
                    },
                    kind: NodeKind::Internal,
                },
            ],
            &[],
        );
        let f = ground_frame(&layout);
        // inferred z is minus the schematic y: the lower node is the floor
        let lowest = layout
            .placements
            .values()
            .map(|p| p.point.z)
            .fold(f64::INFINITY, f64::min);
        close(f.z, lowest, 1e-9);
        assert!(f.radius > 0.0);
        // an empty model still has a floor
        let empty = ground_frame(&physical_layout(&[], &[]));
        close(empty.z, 0.0, 1e-12);
    }
}
