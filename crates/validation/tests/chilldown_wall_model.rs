//! Port of `src/ui/tests/chilldownWallModel.test.ts`: wall discretisation and
//! flow model of the NBS 9264 chilldown line (`build_chilldown_two_phase` options
//! `end_node_layout` / `end_wall_lumping`, used by every validation solve through
//! `NBS_LINE_WALL_MODEL`).  Structural, no solve.
//!
//!   - GFSSP's layout (AIAA 2015-3850 §4.3): N pipe segments between N + 1
//!     INTERNAL fluid nodes at x = 0 … L, a wall node on each, the boundary
//!     nodes on short end branches;
//!   - total wall mass, wetted area and fluid volume equal the line's;
//!   - the legacy layout (end walls borrowing a neighbour) and the defaults
//!     still build the legacy configuration.

use openflume_core::math::DetMath;

mod support;

use openflume_validation::chilldown_two_phase::{ChilldownOptions, build_chilldown_two_phase};
use openflume_validation::nbs_chilldown::*;
use serde_json::Value;
use support::to_json;

const D: f64 = 0.015875;
const OD: f64 = 0.01905;

fn length() -> f64 {
    NBS_CHILLDOWN_RIG.length_m
}
fn line_mass() -> f64 {
    8960.0 * (std::f64::consts::PI / 4.0) * (OD * OD - D * D) * length()
}
fn line_area() -> f64 {
    std::f64::consts::PI * D * length()
}

#[derive(Clone, Copy)]
enum Wall {
    Nbs,
    Legacy,
    Default,
}

fn build(n: usize, w: Wall) -> Value {
    let mut o = ChilldownOptions {
        segments: Some(n),
        length: Some(length()),
        ..Default::default()
    };
    match w {
        Wall::Nbs => {
            o.end_node_layout = Some(NBS_LINE_WALL_MODEL.end_node_layout);
            o.end_wall_lumping = Some(NBS_LINE_WALL_MODEL.end_wall_lumping);
            o.wall_material = Some(NBS_LINE_WALL_MODEL.wall_material);
        }
        Wall::Legacy => {
            let l = NBS_LINE_WALL_MODEL_LEGACY;
            o.end_node_layout = Some(l.end_node_layout);
            o.inlet_wall_coupling = Some(l.inlet_wall_coupling);
            o.outlet_wall_coupling = Some(l.outlet_wall_coupling);
            o.end_wall_lumping = Some(l.end_wall_lumping);
            o.wall_material = Some(l.wall_material);
        }
        Wall::Default => {}
    }
    to_json(&build_chilldown_two_phase(&o).unwrap())
}

fn arr<'a>(c: &'a Value, k: &str) -> &'a Vec<Value> {
    c[k].as_array().unwrap_or_else(|| panic!("{k}"))
}
fn convections(c: &Value) -> Vec<&Value> {
    arr(c, "conductors")
        .iter()
        .filter(|x| x["type"]["kind"] == "convection")
        .collect()
}
fn px(n: &Value) -> f64 {
    n["position"]["x"].as_f64().unwrap_or(f64::NAN)
}
fn find<'a>(c: &'a Value, k: &str, id: &str) -> &'a Value {
    arr(c, k)
        .iter()
        .find(|x| x["id"] == id)
        .unwrap_or_else(|| panic!("{k}/{id}"))
}
fn close(a: f64, e: f64, digits: i32) {
    assert!((a - e).abs() < 10f64.dpowi(-digits) / 2.0, "{a} vs {e}");
}
fn comp_len(c: &Value, id: &str) -> f64 {
    find(c, "branches", id)["component"]["length"]
        .as_f64()
        .unwrap()
}

mod nbs_line_wall_model_gfssp_layout {
    use super::*;

    #[test]
    fn n_n_plus_1_internal_fluid_nodes_each_wall_node_on_the_fluid_node_at_its_own_position() {
        for n in [3usize, 6, 12, 30] {
            let c = build(n, Wall::Nbs);
            let conv = convections(&c);
            assert_eq!(conv.len(), n + 1, "N = {n}");
            let nodes = arr(&c, "nodes");
            assert_eq!(
                nodes.iter().filter(|x| x["type"] == "internal").count(),
                n + 1
            );
            assert_eq!(nodes.iter().filter(|x| x["type"] == "boundary").count(), 2);
            assert_eq!(arr(&c, "branches").len(), n + 2);
            for cv in conv {
                let f = find(&c, "nodes", cv["from"].as_str().unwrap());
                assert_eq!(f["type"], "internal");
                close(
                    px(f),
                    px(find(&c, "solidNodes", cv["to"].as_str().unwrap())),
                    9,
                );
            }
            close(px(find(&c, "solidNodes", "s0")), 0.0, 12);
            close(px(find(&c, "solidNodes", &format!("s{n}"))), length(), 9);
        }
    }

    #[test]
    fn n_total_wall_mass_wetted_area_and_fluid_volume_equal_the_lines() {
        for n in [3usize, 6, 12, 30] {
            let c = build(n, Wall::Nbs);
            let mass: f64 = arr(&c, "solidNodes")
                .iter()
                .map(|s| s["mass"].as_f64().unwrap_or(0.0))
                .sum();
            let area: f64 = convections(&c)
                .iter()
                .map(|x| x["type"]["area"].as_f64().unwrap())
                .sum();
            let vol: f64 = arr(&c, "nodes")
                .iter()
                .map(|x| {
                    if x["type"] == "internal" {
                        x["volume"].as_f64().unwrap()
                    } else {
                        0.0
                    }
                })
                .sum();
            close(mass / line_mass(), 1.0, 12);
            close(area / line_area(), 1.0, 12);
            close(
                vol / (std::f64::consts::PI / 4.0 * D * D * length()),
                1.0,
                12,
            );
            let s = arr(&c, "solidNodes");
            let ratio = s[0]["mass"].as_f64().unwrap() / s[1 % s.len()]["mass"].as_f64().unwrap();
            close(ratio, if n > 1 { 0.5 } else { 1.0 }, 12);
        }
    }

    #[test]
    fn the_end_branches_are_short_and_the_pipe_segments_are_l_over_n() {
        let n = 6;
        let c = build(n, Wall::Nbs);
        assert!(comp_len(&c, "pipe0") < 0.01 * length());
        assert!(comp_len(&c, &format!("pipe{}", n + 1)) < 0.01 * length());
        for j in 1..=n {
            close(comp_len(&c, &format!("pipe{j}")), length() / n as f64, 12);
        }
    }
}

mod legacy_line_wall_model_end_walls_borrow_a_neighbour {
    use super::*;

    #[test]
    fn n_every_wall_node_convects_to_an_internal_fluid_node() {
        for n in [3usize, 6, 12] {
            let c = build(n, Wall::Legacy);
            let conv = convections(&c);
            assert_eq!(conv.len(), n + 1);
            for cv in &conv {
                assert_eq!(
                    find(&c, "nodes", cv["from"].as_str().unwrap())["type"],
                    "internal"
                );
            }
            let from_of = |to: &str| conv.iter().find(|x| x["to"] == to).unwrap()["from"].clone();
            assert_eq!(from_of("s0"), "f1");
            assert_eq!(from_of(&format!("s{n}")), format!("f{}", n - 1));
        }
    }

    #[test]
    fn defaults_keep_the_legacy_layout_inlet_wall_on_the_boundary_full_end_nodes() {
        let n = 3;
        let c = build(n, Wall::Default);
        let conv = convections(&c);
        let from_of = |to: &str| conv.iter().find(|x| x["to"] == to).unwrap()["from"].clone();
        assert_eq!(from_of("s0"), "f0");
        assert_eq!(from_of(&format!("s{n}")), format!("f{n}"));
        let mass: f64 = arr(&c, "solidNodes")
            .iter()
            .map(|s| s["mass"].as_f64().unwrap_or(0.0))
            .sum();
        close(mass / line_mass(), (n as f64 + 1.0) / n as f64, 12);
    }

    #[test]
    fn rejects_downwind_inlet_coupling_without_an_internal_node() {
        let err = build_chilldown_two_phase(&ChilldownOptions {
            segments: Some(1),
            inlet_wall_coupling: Some("downwind"),
            ..Default::default()
        })
        .unwrap_err();
        assert!(err.to_string().contains("at least 2 segments"), "{err}");
    }
}

mod nbs_line_flow_model_inertia_inlet_restriction {
    use super::*;

    fn nbs(n: usize) -> Value {
        let w = NBS_LINE_WALL_MODEL;
        let f = NBS_LINE_FLOW_MODEL;
        to_json(
            &build_chilldown_two_phase(&ChilldownOptions {
                segments: Some(n),
                length: Some(length()),
                end_node_layout: Some(w.end_node_layout),
                end_wall_lumping: Some(w.end_wall_lumping),
                wall_material: Some(w.wall_material),
                longitudinal_inertia: Some(f.longitudinal_inertia),
                inlet_restriction_k: Some(f.inlet_restriction_k),
                ..Default::default()
            })
            .unwrap(),
        )
    }

    #[allow(clippy::assertions_on_constants)] // the constants are the subject under test
    #[test]
    fn is_gfssps_formulation_inertia_on_a_k_factor_inlet_restriction_of_k_2() {
        assert!(NBS_LINE_FLOW_MODEL.longitudinal_inertia);
        assert_eq!(
            NBS_LINE_FLOW_MODEL.inlet_restriction_k,
            NBS_INLET_RESTRICTION_K
        );
        assert_eq!(NBS_INLET_RESTRICTION_K, 2.0);
        // The sensitivity brackets the nominal value.
        assert!(NBS_INLET_RESTRICTION_K_SENSITIVITY[0] < NBS_INLET_RESTRICTION_K);
        assert!(NBS_INLET_RESTRICTION_K_SENSITIVITY[1] > NBS_INLET_RESTRICTION_K);
    }

    #[test]
    fn longitudinal_inertia_turns_on_the_momentum_flux_and_kinetic_energy_terms() {
        let c = nbs(3);
        assert_eq!(c["settings"]["momentumFlux"], true);
        assert_eq!(c["settings"]["kineticEnergy"], true);
    }

    #[test]
    fn the_inlet_branch_becomes_a_resistance_not_an_orifice_on_the_lines_flow_area() {
        let a = std::f64::consts::PI / 4.0 * D * D;
        for n in [3usize, 30] {
            let c = nbs(n);
            let b = find(&c, "branches", "pipe0");
            assert_eq!(b["from"], "f0");
            assert_eq!(b["to"], "f1");
            assert_eq!(b["component"]["type"], "resistance");
            assert_eq!(
                b["component"]["k"].as_f64().unwrap(),
                NBS_INLET_RESTRICTION_K
            );
            assert_eq!(b["component"]["area"].as_f64().unwrap(), a);
            // The outlet branch and the line segments are unchanged pipes.
            assert_eq!(
                find(&c, "branches", &format!("pipe{}", n + 1))["component"]["type"],
                "pipe"
            );
            for j in 1..=n {
                assert_eq!(
                    find(&c, "branches", &format!("pipe{j}"))["component"]["type"],
                    "pipe"
                );
            }
        }
    }

    #[test]
    fn defaults_are_unchanged_no_inertia_terms_and_the_0_05_m_inlet_pipe() {
        let w = NBS_LINE_WALL_MODEL;
        for c in [
            to_json(&build_chilldown_two_phase(&ChilldownOptions::default()).unwrap()),
            to_json(
                &build_chilldown_two_phase(&ChilldownOptions {
                    segments: Some(3),
                    length: Some(length()),
                    end_node_layout: Some(w.end_node_layout),
                    end_wall_lumping: Some(w.end_wall_lumping),
                    wall_material: Some(w.wall_material),
                    ..Default::default()
                })
                .unwrap(),
            ),
        ] {
            assert!(c["settings"].get("momentumFlux").is_none());
            assert!(c["settings"].get("kineticEnergy").is_none());
            assert_eq!(c["branches"][0]["component"]["type"], "pipe");
        }
    }

    #[test]
    fn rejects_an_inlet_restriction_without_the_internal_layout_and_a_negative_k() {
        let e1 = build_chilldown_two_phase(&ChilldownOptions {
            segments: Some(3),
            inlet_restriction_k: Some(2.0),
            ..Default::default()
        })
        .unwrap_err();
        assert!(e1.to_string().contains("endNodeLayout"), "{e1}");
        let e2 = build_chilldown_two_phase(&ChilldownOptions {
            segments: Some(3),
            end_node_layout: Some("internal"),
            inlet_restriction_k: Some(-1.0),
            ..Default::default()
        })
        .unwrap_err();
        assert!(e2.to_string().contains("K ≥ 0"), "{e2}");
    }

    #[test]
    fn the_outlet_stays_at_one_atmosphere_the_documented_12_05_psia_is_a_sensitivity_input() {
        assert_eq!(NBS_OUTLET_PRESSURE_PA, 101325.0);
        close(NBS_DOCUMENTED_OUTLET_PRESSURE_PA / 6894.757, 12.05, 3);
    }
}
