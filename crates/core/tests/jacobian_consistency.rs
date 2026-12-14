//! Port of `jacobianConsistency.test.ts`: dual-number (AD) derivatives of the
//! components and fluids against central finite differences, and the hybrid
//! (analytic + FD-patched) vs pure-FD Newton Jacobians on whole networks.

mod support;

use openflume_core::components::{
    AreaChange, Bend, BranchComponent, CheckValve, DropContext, DynamicCheckValve, FlowResistance,
    Orifice, Pipe, Valve,
};
use openflume_core::dual::{Dual, derivative, variable};
use openflume_core::fluids::{ExpandableLiquid, FluidModel, FluidModelExt, IdealGas};
use openflume_core::schema::{NetworkConfig, SteadyResult};
use openflume_core::solver::{
    ProbeOptions, build_solver_context, create_initial_state, probe_jacobians,
};
use serde_json::{Value, json};
use support::solve::cfg;

/// Central finite-difference derivative for a scalar function.
fn fd_derivative(f: impl Fn(f64) -> f64, x: f64) -> f64 {
    let h = 1e-6;
    (f(x + h) - f(x - h)) / (2.0 * h)
}

/// Mixed relative/absolute tolerance for comparing AD vs FD.
fn agree(a: f64, b: f64, rel_tol: f64) -> bool {
    (a - b).abs() <= f64::max(1e-8, rel_tol * f64::max(a.abs(), b.abs()))
}

const RHO: f64 = 998.0;
const MU: f64 = 1e-3;

fn check(c: &dyn BranchComponent, mdot: f64, rel_tol: f64) {
    let ctx = DropContext::default();
    let d_p = derivative(
        c.pressure_drop_dual(variable(mdot), Dual::from(RHO), Dual::from(MU), &ctx)
            .unwrap(),
    );
    let d_p_fd = fd_derivative(|m| c.pressure_drop(m, RHO, MU, &ctx).unwrap(), mdot);
    assert!(
        agree(d_p, d_p_fd, rel_tol),
        "{} at {mdot}: AD {d_p} vs FD {d_p_fd}",
        c.type_name()
    );
}

mod component_dual_vs_fd_derivatives {
    use super::*;

    #[test]
    fn pipe_laminar() {
        check(&Pipe::new(10.0, 0.01, 0.0), 0.007, 1e-4);
    }

    #[test]
    fn pipe_turbulent() {
        check(&Pipe::new(10.0, 0.05, 1e-5), 2.0, 1e-5); // Re ≈ 100000
    }

    #[test]
    fn pipe_blend_region_re_3000() {
        let pipe = Pipe::new(10.0, 0.05, 1e-5);
        let v = (3000.0 * MU) / (RHO * pipe.diameter);
        check(&pipe, RHO * pipe.area().unwrap() * v, 1e-5);
    }

    #[test]
    fn orifice() {
        check(&Orifice::new(0.001, 0.6), 0.5, 1e-5);
    }

    #[test]
    fn flow_resistance() {
        check(&FlowResistance::new(10.0, 0.01), 1.0, 1e-5);
    }

    #[test]
    fn valve_half_open() {
        check(&Valve::new(0.001, 0.6, 0.5, None), 0.3, 1e-5);
    }

    #[test]
    fn area_change_expansion() {
        check(&AreaChange::new(0.001, 0.002), 0.5, 1e-5);
    }

    #[test]
    fn area_change_contraction() {
        check(&AreaChange::new(0.002, 0.001), 0.5, 1e-5);
    }

    #[test]
    fn bend_smooth_turbulent() {
        check(&Bend::new(0.05, 90.0, 2.0, 0.0), 2.0, 1e-5);
    }

    #[test]
    fn check_valve_forward() {
        check(&CheckValve::new(0.001, 0.6), 0.5, 1e-5);
    }

    #[test]
    fn check_valve_reverse() {
        check(&CheckValve::new(0.001, 0.6), -0.5, 1e-5);
    }

    #[test]
    fn dynamic_check_valve_half_open() {
        check(
            &DynamicCheckValve::new(0.001, 0.6, 0.05, 5000.0, 50.0, 5.0, 0.005, None, 0.5),
            0.3,
            1e-5,
        );
    }
}

mod fluid_dual_vs_fd_derivatives {
    use super::*;

    #[test]
    fn ideal_gas_density_wrt_p() {
        let gas = IdealGas::air();
        let (p, t) = (200000.0, 300.0);
        let d_rho = derivative(gas.state_pt_dual(variable(p), t).map(|s| s.rho).unwrap());
        let d_rho_fd = fd_derivative(|p| gas.density(p, t).unwrap(), p);
        assert!(agree(d_rho, d_rho_fd, 1e-5));
    }

    #[test]
    fn expandable_liquid_density_is_constant_wrt_p() {
        let liq = ExpandableLiquid::water_expandable();
        assert_eq!(
            derivative(
                liq.state_pt_dual(variable(100000.0), 300.0)
                    .map(|s| s.rho)
                    .unwrap()
            ),
            0.0
        );
    }
}

fn make_config(nodes: Value, branches: Value) -> Value {
    json!({
        "meta": { "name": "test", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 500, "relaxation": 0.9 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": nodes, "branches": branches
    })
}

fn solve_with(doc: &Value, jacobian: &str) -> SteadyResult {
    let mut d = doc.clone();
    d["settings"]["jacobian"] = json!(jacobian);
    let r = support::solve::steady(&cfg(d));
    assert!(r.converged, "{jacobian}");
    r
}

fn pipe(id: &str, from: &str, to: &str, l: f64, d: f64, rough: f64) -> Value {
    json!({ "id": id, "from": from, "to": to, "component": { "type": "pipe", "length": l, "diameter": d, "roughness": rough } })
}

fn bnd(id: &str, p: f64) -> Value {
    json!({ "id": id, "type": "boundary", "pressure": p, "temperature": 300 })
}

fn int(id: &str, p: f64) -> Value {
    json!({ "id": id, "type": "internal", "pressure": p, "temperature": 300 })
}

mod network_solve_consistency_hybrid_vs_pure_fd {
    use super::*;

    #[test]
    fn three_pipe_junction() {
        let doc = make_config(
            json!([
                bnd("in", 300000.0),
                int("j", 250000.0),
                bnd("out1", 200000.0),
                bnd("out2", 150000.0)
            ]),
            json!([
                pipe("b1", "in", "j", 2.0, 0.03, 1e-5),
                pipe("b2", "j", "out1", 3.0, 0.02, 1e-5),
                pipe("b3", "j", "out2", 4.0, 0.015, 1e-5)
            ]),
        );
        let (h, f) = (solve_with(&doc, "hybrid"), solve_with(&doc, "fd"));
        for id in ["in", "j", "out1", "out2"] {
            assert!(
                (h.nodes[id].pressure - f.nodes[id].pressure).abs() < 1e-6,
                "{id}"
            );
        }
        for id in ["b1", "b2", "b3"] {
            assert!(
                (h.branches[id].mdot - f.branches[id].mdot).abs() < 1e-9,
                "{id}"
            );
        }
    }

    #[test]
    fn ideal_gas_orifices_unchoked_and_choked() {
        // Supply → orifice → tank → orifice → ambient: the first orifice runs
        // unchoked, the second choked, so both regimes of the FD-patched
        // compressible orifice row are compared.
        let doc = json!({
            "meta": { "name": "test", "version": 2 },
            "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 500, "relaxation": 0.9 },
            "fluid": { "model": "idealGas", "preset": "air" },
            "nodes": [bnd("supply", 500000.0), int("tank", 300000.0), bnd("out", 101325.0)],
            "branches": [
                { "id": "o0", "from": "supply", "to": "tank", "component": { "type": "orifice", "area": 0.0001, "cd": 0.6 } },
                { "id": "o1", "from": "tank", "to": "out", "component": { "type": "orifice", "area": 0.0001, "cd": 0.6 } }
            ]
        });
        let (h, f) = (solve_with(&doc, "hybrid"), solve_with(&doc, "fd"));
        assert!((h.nodes["tank"].pressure - f.nodes["tank"].pressure).abs() < 1e-6);
        assert!((h.branches["o1"].mdot - f.branches["o1"].mdot).abs() < 1e-9);
        assert!(h.branches["o1"].mdot > 0.0);
        assert!((h.branches["o0"].mdot - h.branches["o1"].mdot).abs() < 1e-9);
    }

    #[test]
    fn pipe_friction_laminar() {
        let doc = make_config(
            json!([bnd("A", 200000.0), bnd("B", 200000.0 - 5000.0)]),
            json!([pipe("p1", "A", "B", 10.0, 0.01, 0.0)]),
        );
        let (h, f) = (solve_with(&doc, "hybrid"), solve_with(&doc, "fd"));
        assert!((h.branches["p1"].mdot - f.branches["p1"].mdot).abs() < 1e-10);
    }

    #[test]
    fn pipe_friction_turbulent() {
        let doc = make_config(
            json!([bnd("A", 300000.0), bnd("B", 300000.0 - 20000.0)]),
            json!([pipe("p1", "A", "B", 10.0, 0.05, 1e-5)]),
        );
        let (h, f) = (solve_with(&doc, "hybrid"), solve_with(&doc, "fd"));
        assert!((h.branches["p1"].mdot - f.branches["p1"].mdot).abs() < 1e-10);
    }

    #[test]
    fn elevation_change_pipe_natural_circulation() {
        let doc = make_config(
            json!([
                bnd("bot", 300000.0),
                bnd("top", 300000.0 - 998.0 * 9.80665 * 10.0)
            ]),
            json!([{ "id": "p1", "from": "bot", "to": "top",
                "component": { "type": "pipe", "length": 10, "diameter": 0.02, "roughness": 0, "elevationChange": 10 } }]),
        );
        let (h, f) = (solve_with(&doc, "hybrid"), solve_with(&doc, "fd"));
        assert!((h.branches["p1"].mdot - f.branches["p1"].mdot).abs() < 1e-9);
    }

    #[test]
    fn valve_bend_area_change_in_series() {
        let doc = make_config(
            json!([bnd("A", 300000.0), int("M", 250000.0), bnd("B", 200000.0)]),
            json!([
                { "id": "v1", "from": "A", "to": "M", "component": { "type": "valve", "area": 0.001, "cd": 0.6, "position": 0.5 } },
                { "id": "b1", "from": "M", "to": "B", "component": { "type": "bend", "diameter": 0.03, "angle": 90, "rOverD": 2, "roughness": 1e-5 } }
            ]),
        );
        let (h, f) = (solve_with(&doc, "hybrid"), solve_with(&doc, "fd"));
        assert!((h.nodes["M"].pressure - f.nodes["M"].pressure).abs() < 1e-6);
        assert!((h.branches["v1"].mdot - f.branches["v1"].mdot).abs() < 1e-9);
    }
}

mod orifice_ideal_gas_closure_momentum_row_carries_its_enthalpy_coupling {
    use super::*;

    /// Ideal-gas duct with an orifice between two INTERNAL nodes, under
    /// `settings.kineticEnergy` so every internal node owns an h unknown and
    /// the momentum/energy rows are solved as one coupled system.  The branch
    /// fluid supplies R/gamma, so this orifice uses the isentropic/choked
    /// closure automatically.
    fn build_config() -> Value {
        let n = |id: &str, kind: &str, p: f64, t: f64| json!({ "id": id, "type": kind, "x": 0, "y": 0, "pressure": p, "temperature": t });
        json!({
            "meta": { "name": "orifice h-coupling", "version": 2 },
            "settings": { "mode": "steady", "tolerance": 1e-8, "maxIterations": 200, "relaxation": 1.0, "kineticEnergy": true },
            "fluid": { "model": "idealGas", "params": { "R": 296.8, "gamma": 1.4, "mu": 1.78e-5, "cp": 1038.8 } },
            "nodes": [n("up", "boundary", 5e5, 400.0), n("m1", "internal", 4.5e5, 400.0), n("m2", "internal", 2.5e5, 380.0), n("down", "boundary", 2e5, 300.0)],
            "branches": [
                pipe("pIn", "up", "m1", 1.0, 0.02, 1e-5),
                { "id": "oc", "from": "m1", "to": "m2", "component": { "type": "orifice", "area": 1e-4, "cd": 0.6 } },
                pipe("pOut", "m2", "down", 1.0, 0.02, 1e-5)
            ]
        })
    }

    #[test]
    fn the_h_columns_of_both_endpoints_are_fd_patched_not_left_at_zero() {
        // The choked-flow closure is value-only in the dual path (it reads the
        // UPSTREAM temperature through a non-differentiable branch), so the
        // row's touching columns are handed to the per-column FD patch.  The h
        // columns used to be omitted from that list: nothing patched them, so
        // the coupled h-system saw NO ṁ–h coupling for this component.
        let config: NetworkConfig = cfg(build_config());
        let ctx = build_solver_context(&config).unwrap();
        let mut state = create_initial_state(&ctx, &config).unwrap();
        state.mdots.fill(0.02);
        let probe = probe_jacobians(&ctx, &state, ProbeOptions::default(), None).unwrap();
        // Sanity: this network really is in the coupled-h layout (P | ṁ | h).
        assert_eq!(probe.x.len(), 2 * ctx.n_int + ctx.n_branch);
        let oc_row = ctx.n_int + 1; // momentum row of branch "oc"
        let h_col = |id: &str| ctx.n_int + ctx.n_branch + ctx.internal_index(id).unwrap();
        for id in ["m1", "m2"] {
            let k = h_col(id);
            let (a, b) = (probe.hybrid[oc_row][k], probe.fd[oc_row][k]);
            // Patched entries come from the same FD column on the same base
            // residual in both builders, so they agree to round-off.
            let scale = f64::max(1e-12, f64::max(a.abs(), b.abs()));
            assert!(
                (a - b).abs() / scale < 1e-6,
                "mom:oc / h:{id}: hybrid={a} fd={b}"
            );
        }
        // The upstream enthalpy genuinely moves the row (ṁ_choked ∝ P/√T and
        // T = T(h)), so the fixed entry is nonzero.
        assert!(probe.fd[oc_row][h_col("m1")].abs() > 1e-12);
        assert_ne!(probe.hybrid[oc_row][h_col("m1")], 0.0);
    }

    #[test]
    fn hybrid_and_pure_fd_solves_land_on_the_same_state() {
        let doc = build_config();
        let (h, f) = (solve_with(&doc, "hybrid"), solve_with(&doc, "fd"));
        assert!((h.branches["oc"].mdot - f.branches["oc"].mdot).abs() < 1e-9);
        for id in ["m1", "m2"] {
            assert!(
                (h.nodes[id].pressure - f.nodes[id].pressure).abs() < 1e-4,
                "{id}"
            );
            assert!(
                (h.nodes[id].temperature - f.nodes[id].temperature).abs() < 1e-6,
                "{id}"
            );
        }
    }
}
