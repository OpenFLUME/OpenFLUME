//! Port of `rectChannel.test.ts` — RectChannel, the rectangular microchannel
//! with the exact laminar duct law.
//!
//! References: Shah & London, "Laminar Flow Forced Convection in Ducts"
//! (1978), Table 41 (fully developed f·Re of rectangular ducts); Bruus,
//! "Theoretical Microfluidics" (2008) §3.4 / §4.2 (hydraulic resistance).
//!
//! Single-channel cases are also solved as the root of the channel's own
//! momentum balance (see `tests/components.rs`); the `network` module runs the
//! TS cases through `solve_steady`.

use openflume_core::components::{
    BranchComponent, DropContext, RE_LAMINAR, RectChannel, rect_hydraulic_diameter,
    rect_laminar_resistance, rect_poiseuille_number, rect_shape_factor,
};
use openflume_core::dual::{Dual, variable};
use openflume_core::math::DetMath;

const MU: f64 = 1e-3; // water preset viscosity
const RHO: f64 = 998.0; // water preset density
const G: f64 = 9.80665;

fn ctx() -> DropContext<'static> {
    DropContext::default()
}

fn dp(c: &RectChannel, mdot: f64) -> f64 {
    c.pressure_drop(mdot, RHO, MU, &ctx()).unwrap()
}

fn close(a: f64, b: f64, digits: i32) {
    assert!((a - b).abs() < 10f64.dpowi(-digits) / 2.0, "{a} vs {b}");
}

/// Steady flow through the channel for `ΔP = p_from − p_to` (bisection on the
/// monotone momentum balance).
fn solve_mdot(c: &RectChannel, d_p: f64) -> f64 {
    let (mut lo, mut hi) = (-1e3, 1e3);
    for _ in 0..400 {
        let mid = 0.5 * (lo + hi);
        if dp(c, mid) - d_p > 0.0 {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    0.5 * (lo + hi)
}

mod rectangular_duct_laminar_law {
    use super::*;

    #[test]
    fn reproduces_the_shah_and_london_fully_developed_f_re_table() {
        // Darcy f·Re = 4 × the tabulated Fanning value.
        for (alpha, po) in [(1.0, 56.908), (0.5, 62.192), (0.25, 72.932), (0.125, 82.34)] {
            close(rect_poiseuille_number(1.0, alpha), po, 1);
            assert!(((rect_poiseuille_number(1.0, alpha) - po) / po).abs() < 2e-4);
        }
        // Parallel-plate limit.
        close(rect_poiseuille_number(1.0, 1e-4), 96.0, 1);
    }

    #[test]
    fn is_symmetric_in_width_and_height_with_dh_2wh_over_w_plus_h() {
        assert_eq!(
            rect_poiseuille_number(100e-6, 30e-6),
            rect_poiseuille_number(30e-6, 100e-6)
        );
        close(
            rect_hydraulic_diameter(100e-6, 50e-6),
            (2.0 * 100e-6 * 50e-6) / 150e-6,
            18,
        );
        close(rect_shape_factor(1.0, 1.0), 0.42173, 5);
    }

    #[test]
    fn agrees_with_bruus_resistance_formula_and_its_approximation() {
        let (w, h, l): (f64, f64, f64) = (100e-6, 20e-6, 0.01);
        let r = rect_laminar_resistance(w, h, l, MU);
        let approx = (12.0 * MU * l) / (w * h.dpowi(3) * (1.0 - 0.63 * (h / w)));
        // The approximation is quoted good to 0.2 % for h < w (Bruus eq. 4.47).
        assert!((r - approx).abs() / r < 2e-3);
        // And the circle-equivalent hydraulic-diameter pipe is badly off, which
        // is why the dedicated component exists.
        let dh = rect_hydraulic_diameter(w, h);
        let pipe_r = (128.0 * MU * l) / (std::f64::consts::PI * dh.dpowi(4));
        assert!((pipe_r - r).abs() / r > 0.2);
    }
}

mod rect_channel_single_branch {
    use super::*;

    #[test]
    fn solves_to_the_exact_laminar_resistance() {
        let (w, h, l, d_p): (f64, f64, f64, f64) = (100e-6, 50e-6, 0.01, 1e4);
        let c = RectChannel::new(w, h, l);
        let q = solve_mdot(&c, d_p) / RHO;
        let qx = d_p / rect_laminar_resistance(w, h, l, MU);
        assert!(((q - qx) / qx).abs() < 1e-10);
        let v = qx / (w * h);
        let re = (RHO * v * rect_hydraulic_diameter(w, h)) / MU;
        assert!(re < RE_LAMINAR);
        // Component-supplied solver hints
        assert_eq!(c.hydraulic_diameter(), Some(rect_hydraulic_diameter(w, h)));
        assert_eq!(c.default_initial_mdot(), Some(1e-9));
        assert!(c.exact_near_zero_flow());
    }

    #[test]
    fn stays_linear_down_to_nl_per_h_flows_and_through_zero_and_reverse_flow() {
        let (w, h, l) = (20e-6, 10e-6, 0.02);
        let c = RectChannel::new(w, h, l);
        let r = rect_laminar_resistance(w, h, l, MU);
        for d_p in [-500.0, -1e-3, 0.0, 1e-4, 1.0, 1e5] {
            let q = solve_mdot(&c, d_p) / RHO;
            assert!(
                (q - d_p / r).abs() <= 1e-9 * (d_p / r).abs() + 1e-24,
                "dP={d_p}: Q={q} vs {}",
                d_p / r
            );
        }
    }

    #[test]
    fn adds_the_hydrostatic_head_of_a_vertical_channel() {
        let (w, h, l) = (200e-6, 200e-6, 0.05);
        let c = RectChannel::new(w, h, l).with_elevation_change(0.05);
        let q = solve_mdot(&c, 2000.0) / RHO;
        let expected = (2000.0 - RHO * G * 0.05) / rect_laminar_resistance(w, h, l, MU);
        close(q, expected, 15);
    }
}

mod transitional_and_turbulent_regime {
    use super::*;

    fn ch() -> RectChannel {
        RectChannel::new(2e-3, 1e-3, 0.5).with_roughness(1e-6)
    }

    fn mdot_at_re(re: f64) -> f64 {
        let a = 2e-3 * 1e-3;
        let dh = rect_hydraulic_diameter(2e-3, 1e-3);
        (re * MU * a) / dh
    }

    #[test]
    fn is_continuous_at_the_laminar_edge() {
        let c = ch();
        let m = mdot_at_re(RE_LAMINAR);
        let below = dp(&c, m * (1.0 - 1e-9));
        let above = dp(&c, m * (1.0 + 1e-9));
        assert!((above - below).abs() / below < 1e-6);
    }

    #[test]
    fn dual_derivative_matches_central_differences_in_every_regime() {
        let c = ch();
        for re in [1e-6, 10.0, 2000.0, 2500.0, 3500.0, 1e4, 1e5, -50.0, -5e4] {
            let m = mdot_at_re(re);
            let d = c
                .pressure_drop_dual(variable(m), Dual::from(RHO), Dual::from(MU), &ctx())
                .unwrap();
            close(d.v, dp(&c, m), 6);
            let hstep = m.abs() * 1e-6;
            let fd = (dp(&c, m + hstep) - dp(&c, m - hstep)) / (2.0 * hstep);
            assert!(((d.d - fd) / fd).abs() < 1e-5, "Re={re}: {} vs {fd}", d.d);
        }
    }

    #[test]
    fn converges_in_the_turbulent_regime_from_its_laminar_warm_start() {
        // 10 mm × 5 mm duct, 1 m, 20 kPa: Re ≈ 2e4 (component-level: the
        // balance has a root and the flow is turbulent).
        let c = RectChannel::new(10e-3, 5e-3, 1.0);
        let m = solve_mdot(&c, 2e4);
        assert!((dp(&c, m) - 2e4).abs() / 2e4 < 1e-8);
        let a = 10e-3 * 5e-3;
        let re = m.abs() / a * rect_hydraulic_diameter(10e-3, 5e-3) / MU;
        assert!(re > 1e4, "Re={re}");
    }

    #[test]
    fn is_exact_below_the_solver_zero_flow_threshold() {
        // The solver bypasses its zero-flow secant for components flagged
        // `exact_near_zero_flow` (see `solver::pressure_drop`).
        let c = ch();
        assert!(c.exact_near_zero_flow());
        let m = 1e-9;
        // laminar law is exactly linear there
        let r = c.laminar_resistance(MU);
        assert!((dp(&c, m) - r * m / RHO).abs() <= 1e-12 * dp(&c, m).abs());
    }
}

#[test]
fn round_trips_through_the_fn_text_projection() {
    use openflume_core::config::decode_network_config;
    use openflume_core::text::{parse_text_with_validator, serialize_text};
    use openflume_core::validate::references::validate_references;
    let cfg = decode_network_config(&serde_json::json!({
        "meta": { "name": "rect", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 200 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "a", "type": "boundary", "x": 0, "y": 0, "pressure": 101326, "temperature": 300 },
            { "id": "b", "type": "boundary", "x": 0, "y": 0, "pressure": 101325, "temperature": 300 },
        ],
        "branches": [{ "id": "c", "from": "a", "to": "b", "component": {
            "type": "rectChannel", "width": 100e-6, "height": 50e-6, "length": 0.01, "roughness": 1e-7 } }],
    }))
    .unwrap();
    let parsed = parse_text_with_validator(&serialize_text(&cfg), &validate_references);
    assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
    assert_eq!(
        parsed.document.unwrap().branches[0].component,
        cfg.branches[0].component
    );
}

fn rect_network(component: serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "meta": { "name": "rect", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 200 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "a", "type": "boundary", "x": 0, "y": 0, "pressure": 101326, "temperature": 300 },
            { "id": "b", "type": "boundary", "x": 0, "y": 0, "pressure": 101325, "temperature": 300 },
        ],
        "branches": [{ "id": "c", "from": "a", "to": "b", "component": component }],
    })
}

fn validate_rect(component: serde_json::Value) -> Vec<String> {
    use openflume_core::config::decode_network_config;
    openflume_core::validate::validate_network(
        &decode_network_config(&rect_network(component)).unwrap(),
    )
}

#[test]
fn rejects_non_positive_geometry_and_negative_roughness() {
    let errs = validate_rect(serde_json::json!({
        "type": "rectChannel", "width": 0, "height": -1, "length": 0.01, "roughness": -1e-6,
    }));
    assert!(errs.contains(&"Rect channel c width must be positive".to_string()));
    assert!(errs.contains(&"Rect channel c height must be positive".to_string()));
    assert!(errs.iter().any(|e| e.contains("roughness")));
}

#[test]
fn accepts_formula_bound_geometry() {
    // The validate half of the TS case; the steady solve against the
    // laminar-resistance reference is pending the solver port.
    let errs = validate_rect(serde_json::json!({
        "type": "rectChannel", "width": { "expr": "2 * 50e-6" }, "height": 50e-6, "length": 0.01,
    }));
    assert_eq!(errs, Vec::<String>::new());
}

mod network {
    use super::*;
    use openflume_core::config::decode_network_config;
    use serde_json::{Value, json};

    const P0: f64 = 101325.0;

    /// `network()` of the TS file: water between boundary / internal nodes.
    fn network(nodes: &[(&str, f64, bool)], branches: &[(&str, &str, &str, Value)]) -> Value {
        json!({
            "meta": { "name": "rect", "version": 2 },
            "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 200 },
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": nodes.iter().map(|(id, p, internal)| json!({
                "id": id, "type": if *internal { "internal" } else { "boundary" },
                "x": 0, "y": 0, "pressure": p, "temperature": 300 })).collect::<Vec<_>>(),
            "branches": branches.iter().map(|(id, f, t, c)| json!({ "id": id, "from": f, "to": t, "component": c })).collect::<Vec<_>>()
        })
    }

    fn rect(w: f64, h: f64, l: f64) -> Value {
        json!({ "type": "rectChannel", "width": w, "height": h, "length": l })
    }

    fn solve(doc: &Value) -> openflume_core::schema::SteadyResult {
        let c = decode_network_config(doc).unwrap();
        assert_eq!(
            openflume_core::validate::validate_network(&c),
            Vec::<String>::new()
        );
        openflume_core::solver::solve_steady(&c, Default::default()).unwrap()
    }

    #[test]
    fn reports_d_h_based_re_and_converges_quickly() {
        let (w, h, l, d_p) = (100e-6, 50e-6, 0.01, 1e4);
        let r = solve(&network(
            &[("a", P0 + d_p, false), ("b", P0, false)],
            &[("c", "a", "b", rect(w, h, l))],
        ));
        assert!(r.converged);
        let q = r.branches["c"].mdot / RHO;
        let qx = d_p / rect_laminar_resistance(w, h, l, MU);
        assert!((q - qx).abs() / qx < 1e-10);
        let v = qx / (w * h);
        close(r.branches["c"].velocity, v, 10);
        close(
            r.branches["c"].reynolds,
            (RHO * v * rect_hydraulic_diameter(w, h)) / MU,
            8,
        );
        // Converges quickly from the component's laminar warm start.
        assert!(r.iterations < 10, "{}", r.iterations);
    }

    #[test]
    fn matches_an_independent_linear_nodal_solve_on_a_wheatstone_bridge() {
        let geo: [(&str, &str, &str, f64, f64, f64); 5] = [
            ("e0", "in", "A", 100e-6, 50e-6, 0.01),
            ("e1", "in", "B", 60e-6, 50e-6, 0.012),
            ("e2", "A", "out", 80e-6, 40e-6, 0.008),
            ("e3", "B", "out", 100e-6, 25e-6, 0.015),
            ("e4", "A", "B", 50e-6, 50e-6, 0.004),
        ];
        let p_in = P0 + 5000.0;
        let branches: Vec<(&str, &str, &str, Value)> = geo
            .iter()
            .map(|(id, f, t, w, h, l)| (*id, *f, *t, rect(*w, *h, *l)))
            .collect();
        let r = solve(&network(
            &[
                ("in", p_in, false),
                ("A", P0, true),
                ("B", P0, true),
                ("out", P0, false),
            ],
            &branches,
        ));
        assert!(r.converged);
        // Reference: 2×2 nodal conductance system.
        let g: Vec<f64> = geo
            .iter()
            .map(|(_, _, _, w, h, l)| 1.0 / rect_laminar_resistance(*w, *h, *l, MU))
            .collect();
        let (a11, a12, a22) = (g[0] + g[2] + g[4], -g[4], g[1] + g[3] + g[4]);
        let (b1, b2) = (g[0] * p_in + g[2] * P0, g[1] * p_in + g[3] * P0);
        let det = a11 * a22 - a12 * a12;
        let pa = (b1 * a22 - a12 * b2) / det;
        let pb = (a11 * b2 - a12 * b1) / det;
        let p = |n: &str| match n {
            "in" => p_in,
            "A" => pa,
            "B" => pb,
            _ => P0,
        };
        for (k, (id, from, to, ..)) in geo.iter().enumerate() {
            let q_ref = (p(from) - p(to)) * g[k];
            let q = r.branches[*id].mdot / RHO;
            assert!((q - q_ref).abs() / q_ref.abs() < 1e-9, "{id}");
        }
    }

    #[test]
    fn solves_formula_bound_geometry() {
        let c = json!({ "type": "rectChannel", "width": { "expr": "2 * 50e-6" }, "height": 50e-6, "length": 0.01 });
        let r = solve(&network(
            &[("a", P0 + 1000.0, false), ("b", P0, false)],
            &[("c", "a", "b", c)],
        ));
        let q = r.branches["c"].mdot / RHO;
        let expected = 1000.0 / rect_laminar_resistance(100e-6, 50e-6, 0.01, MU);
        // toBeCloseTo(…, 18) on a ~1e-9 m³/s quantity: relative ~1e-9.
        assert!((q - expected).abs() / expected < 1e-9);
    }

    #[test]
    fn solver_zero_flow_secant_bypass_via_component_pressure_drop() {
        use openflume_core::solver::component_pressure_drop;
        let c = RectChannel::new(2e-3, 1e-3, 0.5).with_roughness(1e-6);
        let m = 1e-9;
        assert_eq!(
            component_pressure_drop(m, RHO, MU, &c, &ctx()).unwrap(),
            c.pressure_drop(m, RHO, MU, &ctx()).unwrap()
        );
    }
}
