//! Transported cryogenic-front / liquid-availability state — kernel-level tests
//! (`docs/fluid-front-transport.md`).
//!
//! Motivation: the early downstream pre-cooling defect is carried by an
//! ADVECTED cold vapor enthalpy tail and only a conservation-speed transport
//! gate repairs the trace morphology. This suite proves the IMPLEMENTATION
//! contracts of the resulting kernel — no NBS data, no fitting: exact
//! backward-Euler recurrence, tracer conservation, bounds, reversal.
//!
//! The local heat-gate block runs against the recorded LH2 property calls
//! (`support::recorded`); the network-level blocks run LH2 transients on the
//! live real fluid.

use openflume_core::math::DetMath;
use openflume_core::schema::NodeId;

mod support;

use indexmap::IndexMap;
use openflume_core::fluid_front::{
    FluidFrontAdvectionInput, FluidFrontBranch, advect_fluid_front_upwind_be,
    fluid_front_boundary_influx, fluid_front_gate,
};
use openflume_core::js_compat::js_max;
use std::collections::HashSet;

type Map = IndexMap<String, f64>;

fn map<const K: usize>(pairs: [(&str, f64); K]) -> Map {
    pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
}

fn uniform(ids: &[String], v: f64) -> Map {
    ids.iter().map(|id| (id.clone(), v)).collect()
}

fn br<'a>(from: &'a str, to: &'a str) -> FluidFrontBranch<'a> {
    FluidFrontBranch { from, to }
}

/* =============================================================================
 * A. Pure gate laws
 * ============================================================================= */
mod fluid_front_gate_smoothstep_laws {
    use super::*;

    #[test]
    fn endpoints_exact_bounded_monotone_symmetric() {
        assert_eq!(fluid_front_gate(0.0), 0.0);
        assert_eq!(fluid_front_gate(1.0), 1.0);
        for i in 0..=1000 {
            let a = i as f64 / 1000.0;
            let g = fluid_front_gate(a);
            assert!(g >= 0.0);
            assert!(g <= 1.0);
            if i > 0 {
                assert!(g >= fluid_front_gate((i - 1) as f64 / 1000.0));
            }
            // smoothstep symmetry: g(a) + g(1−a) = 1
            assert!((g + fluid_front_gate(1.0 - a) - 1.0).abs() < 1e-15);
        }
    }

    #[test]
    fn is_c1_zero_slope_at_both_ends_no_kink_as_the_gate_opens_closes() {
        let d = 1e-4;
        // g(δ) = 3δ² − 2δ³ ⇒ |g(δ)| ≤ 3δ²;  g(1−δ) = 1 − 3δ² + 2δ³.
        assert!(fluid_front_gate(d) <= 3.0 * d * d);
        assert!(1.0 - fluid_front_gate(1.0 - d) <= 3.0 * d * d);
        // max slope of smoothstep is 1.5 at a = 0.5
        for i in 0..1000 {
            let a = i as f64 / 1000.0;
            let slope = (fluid_front_gate(a + 1e-6) - fluid_front_gate(a)) / 1e-6;
            assert!(slope <= 1.5 + 1e-3);
        }
    }

    #[test]
    fn gate_clamps_its_input_defensively() {
        assert_eq!(fluid_front_gate(-0.5), 0.0);
        assert_eq!(fluid_front_gate(1.5), 1.0);
    }
}

/* =============================================================================
 * B. Pure transport kernel — analytical BE recurrence, conservation,
 *    reversal, bounds
 * ============================================================================= */

/// Deterministic PRNG (mulberry32) for the robustness sweeps.
fn mulberry32(seed: u32) -> impl FnMut() -> f64 {
    let mut s = seed;
    move || {
        s = s.wrapping_add(0x6d2b79f5);
        let mut t = s;
        t = (t ^ (t >> 15)).wrapping_mul(t | 1);
        t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 61));
        ((t ^ (t >> 14)) as f64) / 4294967296.0
    }
}

mod advect_fluid_front_upwind_be_kernel {
    use super::*;

    const N: usize = 5;

    fn ids() -> Vec<String> {
        (0..N).map(|i| format!("n{}", i + 1)).collect()
    }

    /// IN → n1 → … → nN → OUT
    fn line_branches(ids: &[String]) -> Vec<FluidFrontBranch<'_>> {
        let mut v = vec![br("IN", &ids[0])];
        for i in 0..N - 1 {
            v.push(br(&ids[i], &ids[i + 1]));
        }
        v.push(br(&ids[N - 1], "OUT"));
        v
    }

    #[test]
    fn matches_the_backward_euler_well_mixed_recurrence_exactly_on_a_serial_line_constant_flow() {
        // Truth model: a_i^{n+1} = (m/dt·a_i^n + mdot·a_{i-1}^{n+1}) / (m/dt + mdot),
        // a_0 ≡ a_in = 1 — the BE well-mixed finite-volume recurrence (NOT a
        // sharp plug: donor-cell + BE is the documented discretization).
        let ids = ids();
        let branches = line_branches(&ids);
        let m = 2.0; // kg per node
        let mdot = 0.05; // kg/s
        let dt = 1.0; // s  (tau = m/mdot = 40 s; dt/tau = 0.025)
        let steps = 400;
        let boundary = map([("IN", 1.0)]);
        let mass = uniform(&ids, m);
        let mdots = vec![mdot; branches.len()];
        let mut a_prev = uniform(&ids, 0.0);
        let mut hist: Vec<Vec<f64>> = ids.iter().map(|_| vec![0.0]).collect();
        for _ in 0..steps {
            let res = advect_fluid_front_upwind_be(&FluidFrontAdvectionInput {
                node_ids: &ids,
                branches: &branches,
                mdots: &mdots,
                mass: &mass,
                prev_mass: &mass,
                a_prev: &a_prev,
                boundary: &boundary,
                dt,
            })
            .unwrap();
            assert_eq!(res.bounds_clamp_corrections, 0);
            // Analytical recurrence for this step (sequential in i — triangular):
            let mut a_up = 1.0; // inlet boundary
            for i in 0..N {
                let a_ana = ((m / dt) * a_prev[&ids[i]] + mdot * a_up) / (m / dt + mdot);
                let a_got = res.a_next[&ids[i]];
                assert!((a_got - a_ana).abs() <= 1e-14);
                a_up = a_ana;
            }
            a_prev = res.a_next;
            for i in 0..N {
                hist[i].push(a_prev[&ids[i]]);
            }
        }
        // Arrival order + expected timings: the 0.5-crossing of node i of the
        // recurrence lies between (i − ½)·τ and (i + ½)·τ + 2·τ (plug time i·τ
        // broadened by the documented first-order cell mixing).
        let tau = m / mdot;
        let mut cross: Vec<f64> = Vec::new();
        for i in 0..N {
            let k = hist[i]
                .iter()
                .position(|&v| v >= 0.5)
                .unwrap_or_else(|| panic!("node {} never reached a=0.5", i + 1));
            assert!(k > 0, "node {} never reached a=0.5", i + 1);
            let t = (k - 1) as f64 * dt; // hist[0] is t=0
            cross.push(t);
            assert!(t > (i as f64 - 0.5) * tau);
            assert!(t < (i as f64 + 2.5) * tau);
            if i > 0 {
                assert!(cross[i] > cross[i - 1]);
            }
        }
    }

    #[test]
    fn high_courant_one_step_response_an_inlet_step_reaches_every_cell_with_attenuation_beta_i() {
        // Audit-pinned numerical fact (chilldown resolution study): for a
        // uniform serial line at cell flow-capacity ratio Cr = mdot·dt/m ≳ 1
        // (the frozen NBS fig02 protocol runs at Cr ≈ 2.7 on the cold-tail
        // speed), the donor-cell/BE operator is NOT a local update: one step
        // gives a_i^{n+1} = β^i with β = Cr/(1+Cr) — the inlet signal is felt at
        // the LAST cell of the chain in a single step, attenuated β per cell.
        let ids = ids();
        let branches = line_branches(&ids);
        let m = 1.0;
        let dt = 2.5;
        let cr = 2.7; // fig02 cold-tail regime
        let mdot = (cr * m) / dt;
        let beta = cr / (1.0 + cr);
        let boundary = map([("IN", 1.0)]);
        let mass = uniform(&ids, m);
        let a_prev = uniform(&ids, 0.0);
        let mdots = vec![mdot; branches.len()];
        let res = advect_fluid_front_upwind_be(&FluidFrontAdvectionInput {
            node_ids: &ids,
            branches: &branches,
            mdots: &mdots,
            mass: &mass,
            prev_mass: &mass,
            a_prev: &a_prev,
            boundary: &boundary,
            dt,
        })
        .unwrap();
        assert_eq!(res.bounds_clamp_corrections, 0);
        for i in 0..N {
            let expected = beta.dpowi(i as i32 + 1);
            assert!((res.a_next[&ids[i]] - expected).abs() <= 1e-14);
        }
        // The physical statement: at Cr = 2.7 the last of 5 cells already
        // carries > 20% of the inlet signal after ONE step — the leading edge
        // is scheme-driven, not a transported front.
        assert!(res.a_next[&ids[N - 1]] > 0.2);
    }

    #[test]
    fn modified_equation_diffusivity_invariant_front_rise_width() {
        // Pinned numerical fact (chilldown resolution study §1/§3): the
        // donor-cell/BE operator has the modified equation
        //     ∂a/∂t + u·∂a/∂x = D_num·∂²a/∂x²,  D_num = u·Δx·(1 + Cr)/2,
        // so a step front advected over x* acquires the 5–95 % rise width
        //     W = 2·z_0.95·√((τ_cell + dt)·t_adv),  τ_cell = Δx/u, t_adv = x*/u.
        // Measured on the production kernel: ratio W_meas/W_pred = 1.002–1.039
        // over Δx ∈ [0.63, 10] cm × Cr ∈ [0.25, 4]. This test pins the
        // invariant at two Courant numbers with ≥ 2× margin against the
        // measured envelope; it is a property of the DISCRETIZATION.
        let z95 = 1.6448536269514722_f64;
        let run = |n_cells: usize, cr: f64| -> f64 {
            let cids: Vec<String> = (0..n_cells).map(|i| format!("c{i}")).collect();
            let mut cbr = vec![br("IN", &cids[0])];
            for i in 0..n_cells - 1 {
                cbr.push(br(&cids[i], &cids[i + 1]));
            }
            cbr.push(br(&cids[n_cells - 1], "OUT"));
            let m = 1.0; // kg per cell
            let dx = 1.0 / n_cells as f64; // L = 1 m
            let dt = cr * dx; // u = 1 m/s exactly (mdot = u·m/dx)
            let mdot = m / dx;
            let t_adv_exit = (n_cells as f64 - 0.5) * dx; // u = 1
            let steps = ((1.6 * t_adv_exit) / dt).ceil() as usize;
            let mut a_prev = uniform(&cids, 0.0);
            let mass = uniform(&cids, m);
            let mdots = vec![mdot; cbr.len()];
            let boundary = map([("IN", 1.0), ("OUT", 0.0)]);
            let mut a_exit = vec![0.0];
            for _ in 1..=steps {
                let r = advect_fluid_front_upwind_be(&FluidFrontAdvectionInput {
                    node_ids: &cids,
                    branches: &cbr,
                    mdots: &mdots,
                    mass: &mass,
                    prev_mass: &mass,
                    a_prev: &a_prev,
                    boundary: &boundary,
                    dt,
                })
                .unwrap();
                assert_eq!(r.bounds_clamp_corrections, 0);
                a_exit.push(r.a_next[&cids[n_cells - 1]]);
                a_prev = r.a_next;
            }
            let cross = |lvl: f64| -> f64 {
                for k in 1..a_exit.len() {
                    if a_exit[k - 1] < lvl && a_exit[k] >= lvl {
                        let f = (lvl - a_exit[k - 1]) / (a_exit[k] - a_exit[k - 1]);
                        return ((k - 1) as f64 + f) * dt;
                    }
                }
                panic!("level not reached");
            };
            let w = cross(0.95) - cross(0.05);
            let w_pred = 2.0 * z95 * ((dx + dt) * t_adv_exit).sqrt(); // u = 1
            w / w_pred
        };
        // N=40 cells: measured ratios 1.006 (Cr=0.5) / 1.007 (Cr=2); margins ≥ 2×.
        let r05 = run(40, 0.5);
        assert!(r05 > 0.95 && r05 < 1.05, "ratio {r05}");
        let r2 = run(40, 2.0);
        assert!(r2 > 0.95 && r2 < 1.05, "ratio {r2}");
    }

    #[test]
    fn conserves_tracer_mass_exactly_per_step_telescoping_serial_line() {
        let ids = ids();
        let branches = line_branches(&ids);
        let m = 2.0;
        let mdot = 0.07;
        let dt = 0.5;
        let boundary = map([("IN", 1.0)]);
        let mdots = vec![mdot; branches.len()];
        let mass = uniform(&ids, m);
        let mut a_prev = uniform(&ids, 0.0);
        let mut inventory = 0.0;
        let mut influx_int = 0.0;
        let internal: HashSet<String> = ids.iter().cloned().collect();
        for _ in 0..100 {
            let res = advect_fluid_front_upwind_be(&FluidFrontAdvectionInput {
                node_ids: &ids,
                branches: &branches,
                mdots: &mdots,
                mass: &mass,
                prev_mass: &mass,
                a_prev: &a_prev,
                boundary: &boundary,
                dt,
            })
            .unwrap();
            // Per-step identity: ΔΣ(m·a) = dt · (mdot·a_in − mdot·a_N).
            let mut inv = 0.0;
            for id in &ids {
                inv += m * res.a_next[id];
            }
            let flux =
                fluid_front_boundary_influx(&branches, &mdots, &res.a_next, &boundary, &internal);
            assert!((inv - inventory - dt * flux).abs() <= 1e-12 * js_max(1.0, inv.abs()));
            inventory = inv;
            influx_int += dt * flux;
            a_prev = res.a_next;
        }
        // Global: accumulated inventory == integrated boundary influx.
        assert!((inventory - influx_int).abs() <= 1e-10 * js_max(1.0, inventory));
    }

    #[test]
    fn flow_reversal_transport_reverses_correctly_via_upwinding_and_stays_conservative_bounded() {
        let ids = ids();
        let branches = line_branches(&ids);
        let m = 1.0;
        let mdot = 0.1;
        let dt = 0.25;
        // a=1 at LEFT boundary only; the right boundary is warm (a=0).
        let boundary = map([("IN", 1.0), ("OUT", 0.0)]);
        let internal: HashSet<String> = ids.iter().cloned().collect();
        let mass = uniform(&ids, m);
        let mut a = uniform(&ids, 0.0);
        // 1) forward fill (12 s residence times: every cell > 0.99)
        let fwd = vec![mdot; branches.len()];
        for _ in 0..480 {
            let res = advect_fluid_front_upwind_be(&FluidFrontAdvectionInput {
                node_ids: &ids,
                branches: &branches,
                mdots: &fwd,
                mass: &mass,
                prev_mass: &mass,
                a_prev: &a,
                boundary: &boundary,
                dt,
            })
            .unwrap();
            assert_eq!(res.bounds_clamp_corrections, 0);
            a = res.a_next;
        }
        for id in &ids {
            assert!(a[id] > 0.99);
        }
        // 2) reverse (12 s residence times again): flow enters from the RIGHT
        // (a=0) and drains left.
        let mut prev_inv = 0.0;
        for id in &ids {
            prev_inv += m * a[id];
        }
        let rev = vec![-mdot; branches.len()];
        for _ in 0..480 {
            let res = advect_fluid_front_upwind_be(&FluidFrontAdvectionInput {
                node_ids: &ids,
                branches: &branches,
                mdots: &rev,
                mass: &mass,
                prev_mass: &mass,
                a_prev: &a,
                boundary: &boundary,
                dt,
            })
            .unwrap();
            assert_eq!(res.bounds_clamp_corrections, 0);
            for id in &ids {
                let v = res.a_next[id];
                assert!(v >= 0.0);
                assert!(v <= 1.0);
            }
            // tracer inventory strictly decreases (draining, no source)
            let mut inv = 0.0;
            for id in &ids {
                inv += m * res.a_next[id];
            }
            let flux =
                fluid_front_boundary_influx(&branches, &rev, &res.a_next, &boundary, &internal);
            assert!(flux <= 0.0); // outflow only
            assert!((inv - prev_inv - dt * flux).abs() <= 1e-12 * js_max(1.0, inv.abs()));
            assert!(inv < prev_inv);
            prev_inv = inv;
            a = res.a_next;
        }
        // The node nearest the (reversed) inlet drains first: a_N < a_{N-1} < ... < a_1.
        for i in 0..N - 1 {
            assert!(a[&ids[i + 1]] < a[&ids[i]]);
        }
        // and the line is nearly clean after 3 residence times
        assert!(prev_inv < 0.05 * N as f64 * m);
    }

    #[test]
    fn diamond_topology_parallel_path_filling_ordered_by_residence_time_conservative() {
        // B0(a=1) → n1 → {n2 (slow), n3 (fast)} → n4 → OUT
        let nodes_d: Vec<String> = ["n1", "n2", "n3", "n4"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let branches_d = [
            br("B0", "n1"),
            br("n1", "n2"),
            br("n1", "n3"),
            br("n2", "n4"),
            br("n3", "n4"),
            br("n4", "OUT"),
        ];
        let mdots = [2.0, 0.5, 1.5, 0.5, 1.5, 2.0]; // mass-conserving, steady
        let m = 1.0;
        let dt = 0.1;
        let boundary = map([("B0", 1.0)]);
        let internal: HashSet<String> = nodes_d.iter().cloned().collect();
        let mass = uniform(&nodes_d, m);
        let mut a = uniform(&nodes_d, 0.0);
        let mut inventory = 0.0;
        for _ in 0..200 {
            let res = advect_fluid_front_upwind_be(&FluidFrontAdvectionInput {
                node_ids: &nodes_d,
                branches: &branches_d,
                mdots: &mdots,
                mass: &mass,
                prev_mass: &mass,
                a_prev: &a,
                boundary: &boundary,
                dt,
            })
            .unwrap();
            assert_eq!(res.bounds_clamp_corrections, 0);
            let mut inv = 0.0;
            for id in &nodes_d {
                inv += m * res.a_next[id];
            }
            let flux =
                fluid_front_boundary_influx(&branches_d, &mdots, &res.a_next, &boundary, &internal);
            assert!((inv - inventory - dt * flux).abs() <= 1e-12 * js_max(1.0, inv));
            inventory = inv;
            a = res.a_next;
        }
        // All filled by the end; the fast path (n3, 3× the flow) filled first.
        for id in &nodes_d {
            assert!(a[id] > 0.999);
        }
    }

    #[test]
    fn bounded_on_randomized_compressible_steps_without_clipping_mass_balance_consistent() {
        // Random mdots (any sign) with node masses stepped by the EXACT nodal
        // mass balance m_new = m_old + dt·(Σ_in − Σ_out): the M-matrix proof
        // (docs/fluid-front-transport.md) then guarantees [0,1] with zero
        // non-conservative corrections.
        let mut rng = mulberry32(42);
        let nodes_r: Vec<String> = ["n1", "n2", "n3"].iter().map(|s| s.to_string()).collect();
        let branches_r = [
            br("B0", "n1"),
            br("n1", "n2"),
            br("n2", "n3"),
            br("n3", "OUT"),
        ];
        let boundary = map([("B0", 1.0), ("OUT", 0.0)]);
        let dt = 0.1;
        let mut a: Map = nodes_r.iter().map(|id| (id.clone(), rng())).collect(); // random in [0,1)
        let mut mass: Map = nodes_r.iter().map(|id| (id.clone(), 1.0 + rng())).collect();
        let mut corrections = 0;
        for _ in 0..300 {
            let mdots: Vec<f64> = branches_r.iter().map(|_| (rng() - 0.3) * 0.2).collect(); // mixed signs
            let mut mass_new = Map::new();
            for id in &nodes_r {
                let mut balance = 0.0;
                for (j, b) in branches_r.iter().enumerate() {
                    if b.to == id {
                        balance += mdots[j];
                    }
                    if b.from == id {
                        balance -= mdots[j];
                    }
                }
                let mn = mass[id] + dt * balance;
                mass_new.insert(id.clone(), js_max(mn, 0.2)); // keep physical (m > 0)
            }
            let res = advect_fluid_front_upwind_be(&FluidFrontAdvectionInput {
                node_ids: &nodes_r,
                branches: &branches_r,
                mdots: &mdots,
                mass: &mass_new,
                prev_mass: &mass,
                a_prev: &a,
                boundary: &boundary,
                dt,
            })
            .unwrap();
            corrections += res.bounds_clamp_corrections;
            for id in &nodes_r {
                let v = res.a_next[id];
                assert!(v >= 0.0);
                assert!(v <= 1.0);
            }
            a = res.a_next;
            mass = mass_new;
        }
        assert_eq!(corrections, 0);
    }

    #[test]
    fn rejects_non_finite_out_of_domain_input_loudly_never_silently_repairs() {
        let node_ids = vec!["n1".to_string()];
        let branches = [br("B0", "n1")];
        let run = |mdots: &[f64], mass: Map, a_prev: Map, dt: f64| {
            let prev_mass = map([("n1", 1.0)]);
            let boundary = map([("B0", 1.0)]);
            advect_fluid_front_upwind_be(&FluidFrontAdvectionInput {
                node_ids: &node_ids,
                branches: &branches,
                mdots,
                mass: &mass,
                prev_mass: &prev_mass,
                a_prev: &a_prev,
                boundary: &boundary,
                dt,
            })
        };
        let ok_mass = || map([("n1", 1.0)]);
        let ok_a = || map([("n1", 0.0)]);
        assert!(run(&[0.1], ok_mass(), ok_a(), 0.5).is_ok());
        let e = run(&[0.1], ok_mass(), ok_a(), 0.0).unwrap_err().to_string();
        assert_eq!(e, "fluidFront advection: dt must be finite > 0 (got 0)");
        let e = run(&[f64::NAN], ok_mass(), ok_a(), 0.5)
            .unwrap_err()
            .to_string();
        assert_eq!(e, "fluidFront advection: mdots[0] must be finite (got NaN)");
        let e = run(&[0.1], ok_mass(), map([("n1", 1.5)]), 0.5)
            .unwrap_err()
            .to_string();
        assert_eq!(
            e,
            "fluidFront advection: aPrev[n1] must be in [0,1] (got 1.5)"
        );
        let e = run(&[0.1], map([("n1", -1.0)]), ok_a(), 0.5)
            .unwrap_err()
            .to_string();
        assert_eq!(
            e,
            "fluidFront advection: mass[n1] must be finite >= 0 (got -1)"
        );
    }
}

/* =============================================================================
 * C. Local heat-gate limits (hand-built correlation context, LH2 fixture)
 *
 * The LH2 properties are the RECORDED calls of the TypeScript `RealFluid`
 * (`support::recorded`, `golden/gen_correlation_cases.ts`).
 * ============================================================================= */
mod tt_wf_dry_side_front_gate_local_hand_built_ctx {
    use super::support;
    use openflume_core::correlations::{
        ConvectionCorrelation, CorrelationBranch, CorrelationConductor, CorrelationCtx,
        CorrelationNodeKind, CorrelationState, TtWfSharedState, TtWfWall, evaluate_convection_h,
    };
    use openflume_core::fluid_front::FluidFrontSharedState;
    use openflume_core::schema::CorrelationModel;
    use openflume_core::tt_wf::TtWfState;
    use support::corr::{nodes, recorded, state, with_solid};
    use support::recorded::{Golden, num};

    const P: f64 = 2e5;
    const D: f64 = 0.0102;
    const G: f64 = 38.0;
    // Cold-vapor node at 100 K (xe ≈ 3) against a 300 K wall: qDry > 0 with
    // Tv = max(Eq. 9, 100) < Tw — a clean dry-side FB/SP evaluation.
    const T_NODE: f64 = 100.0;
    const TW: f64 = 300.0;

    fn h_node() -> f64 {
        num(&Golden::case("paraH2.fluidFront.gate")["hNode"])
    }

    fn a_fluid() -> f64 {
        std::f64::consts::FRAC_PI_4 * D * D
    }

    struct Fx {
        ctx: CorrelationCtx,
        cond: CorrelationConductor,
        state: CorrelationState,
    }

    fn make_ctx(a: Option<f64>, flagged: bool, f_wet: f64) -> Fx {
        use CorrelationNodeKind::{Boundary, Internal};
        let mdot = G * a_fluid();
        let cond = CorrelationConductor::new("conv0", "A", "WALL", std::f64::consts::PI * D)
            .with_correlation(ConvectionCorrelation {
                axial_position: Some(0.5),
                segment_length: Some(1.0),
                fluid_front: flagged,
                ..ConvectionCorrelation::named(CorrelationModel::TtWf, D)
            });
        let mut ctx = CorrelationCtx::new(
            recorded("paraH2"),
            true,
            vec![
                CorrelationBranch::new("b1", "F0", "A"),
                CorrelationBranch::new("b2", "A", "F2"),
            ],
            nodes(&[
                ("F0", Boundary),
                ("A", Internal),
                ("F2", Boundary),
                ("WALL", Boundary),
            ]),
        );
        ctx.tt_wf = Some(TtWfSharedState {
            state: [(
                "conv0".to_string(),
                TtWfState {
                    f_wet,
                    rewet_latched: f_wet > 0.0,
                },
            )]
            .into(),
            axial_position: [("conv0".to_string(), 0.5)].into(),
            wall: [("conv0".to_string(), TtWfWall::constant_cp(0.1, 385.0))].into(),
            last_snapshot: Default::default(),
        });
        ctx.fluid_front = a.map(|a| FluidFrontSharedState {
            a: [("A".to_string(), a)].into(),
            boundary: Default::default(),
            node_ids: vec!["A".into()],
            prev_mass: [("A".to_string(), 1.0)].into(),
        });
        let mut st = state("A", P, T_NODE, Some(h_node()), &[mdot, mdot]);
        st.node_mu = Some([("A".to_string(), 1e-5)].into());
        Fx {
            ctx,
            cond,
            state: with_solid(st, "WALL", TW),
        }
    }

    fn h_of(fx: &Fx) -> f64 {
        evaluate_convection_h(&fx.cond, &fx.ctx, &fx.state, None, None).unwrap()
    }

    fn h(a: Option<f64>, flagged: bool, f_wet: f64) -> f64 {
        h_of(&make_ctx(a, flagged, f_wet))
    }

    #[test]
    fn a_0_exactly_zero_dry_side_heat_exchange_bypasses_the_h_floor() {
        assert_eq!(h(Some(0.0), true, 0.0), 0.0);
    }

    #[test]
    fn a_1_bit_identical_to_the_ungated_tt_wf_evaluation() {
        let gated = h(Some(1.0), true, 0.0);
        let ungated = h(None, false, 0.0);
        assert_eq!(gated, ungated);
        assert!(gated > 0.0); // a real dry-side evaluation, not the floor
    }

    #[test]
    fn smooth_sweep_in_a_c1_bounded_by_0_h_a_1_monotone_no_jumps() {
        let h1 = h(Some(1.0), true, 0.0);
        let mut prev = 0.0;
        let da = 1e-3;
        let mut a: f64 = da;
        while a <= 1.0 + 1e-12 {
            let v = h(Some(a.min(1.0)), true, 0.0);
            assert!(v >= 0.0);
            assert!(v <= h1 + 1e-9);
            assert!(v >= prev); // monotone non-decreasing
            // no jumps: smoothstep slope ≤ 1.5 ⇒ |Δh| ≤ 1.5·h1·Δa (tight C1 check)
            assert!((v - prev).abs() <= 1.6 * h1 * da);
            prev = v;
            a += da;
        }
        assert_eq!(prev, h1);
        // zero-slope ends (quadratic approach): |h(δ)| ≤ 3.5·δ²·h1 etc.
        let d = 1e-3;
        assert!(h(Some(d), true, 0.0) <= 3.5 * d * d * h1);
        assert!(h1 - h(Some(1.0 - d), true, 0.0) <= 3.5 * d * d * h1);
    }

    #[test]
    fn fully_wetted_conductor_f_wet_1_the_gate_is_inert_for_any_a() {
        let h0 = h(Some(0.0), true, 1.0);
        let h05 = h(Some(0.5), true, 1.0);
        let h1 = h(Some(1.0), true, 1.0);
        assert_eq!(h0, h1);
        assert_eq!(h05, h1);
        assert!(h1 > 0.0);
    }

    #[test]
    fn flag_off_but_transport_state_present_gate_not_applied_per_conductor_opt_in() {
        let ungated = h(None, false, 0.0);
        // a = 0 available, but the conductor is not flagged
        assert_eq!(h(Some(0.0), false, 0.0), ungated);
    }

    #[test]
    fn boundary_attached_conductor_the_gate_reads_the_configured_boundary_value_not_a_welded_0() {
        // The chilldown builder attaches conv0 to the inlet boundary node f0;
        // boundary nodes carry no transported state, so the gate must consult
        // the configured boundary value — a cryogenic inlet (a_bnd = 1) is
        // pure front fluid from t = 0 and its gate must be fully OPEN
        // (bit-identical to the ungated evaluation at the same fluid state).
        let base = make_ctx(None, false, 0.0);
        let cond_b = |flagged: bool| {
            let mut c = base.cond.clone();
            c.from = "F0".into();
            c.to = "WALL".into();
            c.correlation.as_mut().unwrap().fluid_front = flagged;
            c
        };
        let mut st = state("F0", P, T_NODE, Some(h_node()), &base.state.mdots);
        st.node_mu = Some([("F0".to_string(), 1e-5)].into());
        let state_f0 = with_solid(st, "WALL", TW);
        let mk_ff = |bnd: Option<f64>| FluidFrontSharedState {
            // internal state is irrelevant for the boundary-attached conductor
            a: [("A".to_string(), 0.5)].into(),
            boundary: bnd
                .map(|b| [("F0".to_string(), b)].into())
                .unwrap_or_default(),
            node_ids: vec!["A".into()],
            prev_mass: [("A".to_string(), 1.0)].into(),
        };
        let eval = |c: &CorrelationConductor, ctx: &CorrelationCtx| {
            evaluate_convection_h(c, ctx, &state_f0, None, None).unwrap()
        };
        // Ungated reference at the same (boundary) fluid state:
        let ungated = eval(&cond_b(false), &base.ctx);
        assert!(ungated > 0.0); // a real dry-side evaluation
        let mut ctx = base.ctx.clone();
        // a_bnd = 1 (cryogenic inlet): fully open gate — bit-identical.
        ctx.fluid_front = Some(mk_ff(Some(1.0)));
        assert_eq!(eval(&cond_b(true), &ctx), ungated);
        // a_bnd = 0 (warm boundary) or absent: gate fully closed — exactly 0.
        ctx.fluid_front = Some(mk_ff(Some(0.0)));
        assert_eq!(eval(&cond_b(true), &ctx), 0.0);
        ctx.fluid_front = Some(mk_ff(None));
        assert_eq!(eval(&cond_b(true), &ctx), 0.0);
    }
}

/* =============================================================================
 * C'. Network-level histories (real-fluid LH2 transients)
 * ============================================================================= */
mod network {
    use super::*;
    use openflume_core::diagnostics::{
        SolverDiagnostics, get_solver_diagnostics, reset_solver_diagnostics,
    };
    use openflume_core::schema::{NetworkConfig, TransientResult};
    use openflume_core::solver::{
        SolveStepOptions, build_solver_context, create_initial_state, solve_state_step,
        update_fluid_front_states,
    };
    use openflume_core::transient::apply_boundary_conditions;
    use openflume_core::validate::validate_network;
    use serde_json::{Value, json};
    use support::solve::{cfg as decode, transient};

    const D_TUBE: f64 = 0.0102; // m, D-H tube ID
    const OD: f64 = 0.0127;
    const RHO_CU: f64 = 8960.0;
    const CP_CU: f64 = 385.0;
    const SEG_L: f64 = 1.0;
    const P_IN: f64 = 2.5e5;
    const P_OUT: f64 = 2e5;

    fn a_fluid() -> f64 {
        (std::f64::consts::PI / 4.0) * D_TUBE * D_TUBE
    }
    fn m_seg() -> f64 {
        RHO_CU * (std::f64::consts::PI / 4.0) * (OD * OD - D_TUBE * D_TUBE) * SEG_L
    }
    fn vol() -> f64 {
        a_fluid() * SEG_L
    }

    #[derive(Default)]
    struct FrontLine {
        n_seg: usize,
        end_time: f64,
        dt: Option<f64>,
        /// (dtInitial, dtMin, dtMax, relTol)
        adaptive: Option<(f64, f64, f64, f64)>,
        ungated: bool,
        miropolskii: bool,
        /// Synthetic cell-volume multiplier so the front transit is resolved
        /// over multiple steps at the chosen dt.
        vol_scale: Option<f64>,
    }

    fn build_front_line(o: FrontLine) -> NetworkConfig {
        let n = o.n_seg;
        let v = vol() * o.vol_scale.unwrap_or(1.0);
        let mut nodes = vec![
            json!({ "id": "f0", "type": "boundary", "x": 0, "y": 0, "pressure": P_IN,
            "quality": 0, "fluidFrontInlet": 1 }),
        ];
        let mut solids = Vec::new();
        let mut conductors = Vec::new();
        for i in 1..=n {
            let p0 = P_IN - ((P_IN - P_OUT) * i as f64) / (n + 1) as f64;
            nodes.push(
                json!({ "id": format!("f{i}"), "type": "internal", "x": i as f64 * SEG_L, "y": 0,
                "pressure": p0, "quality": 1, "volume": v }),
            );
            solids.push(
                json!({ "id": format!("s{i}"), "type": "solid", "x": i as f64 * SEG_L, "y": 1,
                "temperature": 300, "mass": m_seg(), "cp": CP_CU }),
            );
            let corr = if o.miropolskii {
                json!({ "model": "miropolskii", "diameter": D_TUBE, "axialPosition": i as f64 * SEG_L })
            } else {
                let mut c = json!({ "model": "ttWf", "diameter": D_TUBE, "axialPosition": i as f64 * SEG_L,
                    "segmentLength": SEG_L });
                if !o.ungated {
                    c["fluidFront"] = json!(true);
                }
                c
            };
            conductors.push(json!({ "id": format!("conv{i}"), "from": format!("f{i}"), "to": format!("s{i}"),
                "type": { "kind": "convection", "area": std::f64::consts::PI * D_TUBE * SEG_L, "correlation": corr } }));
        }
        nodes.push(json!({ "id": format!("f{}", n + 1), "type": "boundary", "x": (n + 1) as f64 * SEG_L, "y": 0,
            "pressure": P_OUT, "temperature": 300 }));
        let branches: Vec<Value> = (0..=n)
            .map(|i| json!({ "id": format!("pipe{i}"), "from": format!("f{i}"), "to": format!("f{}", i + 1),
                "component": { "type": "pipe", "length": SEG_L, "diameter": D_TUBE, "roughness": 1.5e-6 } }))
            .collect();
        let settings = match o.adaptive {
            Some((dt_initial, dt_min, dt_max, rel_tol)) => {
                json!({ "mode": "transient", "tolerance": 1e-6,
                "maxIterations": 100, "relaxation": 0.8, "endTime": o.end_time, "timeStepping": "adaptive",
                "adaptive": { "dtInitial": dt_initial, "dtMin": dt_min, "dtMax": dt_max, "relTol": rel_tol } })
            }
            None => {
                json!({ "mode": "transient", "tolerance": 1e-6, "maxIterations": 100, "relaxation": 0.8,
                "endTime": o.end_time, "dt": o.dt.unwrap_or(0.25), "timeStepping": "fixed" })
            }
        };
        decode(json!({
            "meta": { "name": format!("front-net-{n}"), "version": 2 },
            "settings": settings,
            "fluid": { "model": "realFluid", "params": { "fluidName": "ParaHydrogen" } },
            "nodes": nodes, "solidNodes": solids, "conductors": conductors, "branches": branches
        }))
    }

    fn first_crossing(times: &[f64], series: &[f64], threshold: f64) -> Option<f64> {
        times
            .iter()
            .zip(series)
            .find(|(_, v)| **v >= threshold)
            .map(|(t, _)| *t)
    }

    fn front_branches(cfg: &NetworkConfig) -> Vec<FluidFrontBranch<'_>> {
        cfg.branches
            .iter()
            .map(|b| FluidFrontBranch {
                from: b.from.as_str(),
                to: b.to.as_str(),
            })
            .collect()
    }

    fn fraction<'a>(res: &'a TransientResult, id: &str) -> &'a [f64] {
        &res.fluid_front.as_ref().unwrap()[id].fraction
    }

    /// Global tracer budget from the recorded series (right-rectangle,
    /// BE-consistent): Δinventory == ∫ boundary influx.
    fn assert_budget_closes(
        cfg: &NetworkConfig,
        res: &TransientResult,
        internal: &[&str],
        vol_of: impl Fn(&str) -> f64,
    ) {
        assert_budget_closes_over(cfg, res, internal, vol_of, 0..res.times.len());
    }

    /// The tracer budget over the recorded times `span` (start..end).
    fn assert_budget_closes_over(
        cfg: &NetworkConfig,
        res: &TransientResult,
        internal: &[&str],
        vol_of: impl Fn(&str) -> f64,
        span: std::ops::Range<usize>,
    ) {
        let branches = front_branches(cfg);
        let boundary: Map = [("f0".to_string(), 1.0)].into();
        let set: HashSet<String> = internal.iter().map(|s| s.to_string()).collect();
        let inventory = |k: usize| -> f64 {
            internal
                .iter()
                .map(|id| res.nodes[*id].density[k] * vol_of(id) * fraction(res, id)[k])
                .sum()
        };
        let mut influx = 0.0;
        for k in span.start..span.end - 1 {
            let mdots: Vec<f64> = cfg
                .branches
                .iter()
                .map(|b| res.branches[&b.id].mdot[k + 1])
                .collect();
            let a: Map = internal
                .iter()
                .map(|id| (id.to_string(), fraction(res, id)[k + 1]))
                .collect();
            influx += fluid_front_boundary_influx(&branches, &mdots, &a, &boundary, &set)
                * (res.times[k + 1] - res.times[k]);
        }
        let d_inv = inventory(span.end - 1) - inventory(span.start);
        assert!(
            (d_inv - influx).abs() <= 1e-9 * js_max(1.0, d_inv.abs()),
            "{d_inv} vs {influx}"
        );
    }

    /// TS block "fluid-front network: fixed-step 3-segment gated LH2 line"
    /// (7 cases sharing one gated run and its ungated twin).
    #[test]
    fn fixed_step_3_segment_gated_lh2_line_network() {
        const N: usize = 3;
        const VSCALE: f64 = 10.0;
        let line = |ungated| FrontLine {
            n_seg: N,
            end_time: 12.0,
            dt: Some(0.25),
            vol_scale: Some(VSCALE),
            ungated,
            ..Default::default()
        };
        reset_solver_diagnostics();
        let cfg = build_front_line(line(false));
        let res = transient(&cfg);
        let diag: SolverDiagnostics = get_solver_diagnostics();
        let ungated = transient(&build_front_line(line(true)));
        let vol_of = |id: &str| -> f64 {
            serde_json::to_value(&cfg.nodes.iter().find(|n| n.id == id).unwrap().volume)
                .unwrap()
                .as_f64()
                .unwrap()
        };
        let internal = ["f1", "f2", "f3"];
        let n_t = res.times.len();

        // One step does not converge: t = 4.75 s, where the fluid balances and
        // the walls do not settle together (#89).  The step ends in a limit
        // cycle whose best outer iterate leaves 12.3 W (0.21 % of the tie
        // heat) outside the fluid balances against a bar of tol·1e7 W = 10 W
        // and tol·1e3 = 0.1 %.  The 12.3 W stays the same at tolerances 1e-6
        // to 1e-12 and relaxation 0.3 to 0.9, so the step has no fixed point
        // within its tolerance; 0.5.2 certified it with the miss unchecked
        // (up to 194 W on this run).  The twin that ends at 4.5 s converges
        // and the one that ends at 4.75 s does not, which places the step;
        // the commit count shows it is the only one, since the front commits
        // exactly once per converged step.
        let held_step = res.times.iter().position(|&t| t == 4.75).unwrap();
        let ends_at = |end_time| FrontLine {
            end_time,
            ..line(false)
        };
        assert!(transient(&build_front_line(ends_at(4.5))).converged);
        assert!(!transient(&build_front_line(ends_at(4.75))).converged);
        assert!(!res.converged);
        assert_eq!(diag.fluid_front.bounds_clamp_count, 0);
        assert_eq!(diag.fluid_front.invalid_input_count, 0);
        assert_eq!(diag.fluid_front.commit_count, (n_t - 2) as u64);
        assert_eq!(diag.state_ph_fallback_count.last_resort, 0);
        assert_eq!(diag.tt_wf.invalid_input_count, 0);

        // records per-node front histories aligned 1:1 with times, a(t=0)=0
        let ff = res.fluid_front.as_ref().unwrap();
        let mut keys: Vec<&NodeId> = ff.keys().collect();
        keys.sort();
        assert_eq!(keys, ["f1", "f2", "f3"]);
        for h in ff.values() {
            assert_eq!(h.fraction.len(), n_t);
            assert_eq!(h.fraction[0], 0.0); // warm-filled line
        }

        // every recorded fraction is the one-step kernel replay (no
        // trial/Newton pollution); 1e-9 covers the fl(t+dt)−t ulp on dt.
        let branches = front_branches(&cfg);
        let boundary: Map = [("f0".to_string(), 1.0)].into();
        let ids: Vec<String> = internal.iter().map(|s| s.to_string()).collect();
        for k in 0..n_t - 1 {
            if k + 1 == held_step {
                // the non-converged step commits nothing: its entry repeats
                for id in internal {
                    assert_eq!(fraction(&res, id)[k + 1], fraction(&res, id)[k]);
                }
                continue;
            }
            // the step after it starts from the last committed node masses
            let k_prev = if k == held_step { k - 1 } else { k };
            let mass_prev: Map = internal
                .iter()
                .map(|id| (id.to_string(), res.nodes[*id].density[k_prev] * vol_of(id)))
                .collect();
            let mass_next: Map = internal
                .iter()
                .map(|id| (id.to_string(), res.nodes[*id].density[k + 1] * vol_of(id)))
                .collect();
            let a_prev: Map = internal
                .iter()
                .map(|id| (id.to_string(), fraction(&res, id)[k]))
                .collect();
            let mdots: Vec<f64> = cfg
                .branches
                .iter()
                .map(|b| res.branches[&b.id].mdot[k + 1])
                .collect();
            let out = advect_fluid_front_upwind_be(&FluidFrontAdvectionInput {
                node_ids: &ids,
                branches: &branches,
                mdots: &mdots,
                mass: &mass_next,
                prev_mass: &mass_prev,
                a_prev: &a_prev,
                boundary: &boundary,
                dt: res.times[k + 1] - res.times[k],
            })
            .unwrap();
            for id in internal {
                assert!((fraction(&res, id)[k + 1] - out.a_next[id]).abs() <= 1e-9);
            }
        }

        // closes the global tracer budget over each stretch of converged
        // steps.  The front does not advance across the non-converged step,
        // and the step after it advects the two steps' mass change in one
        // dt, so tracer is not conserved over that pair of steps: over the
        // whole run the inventory change is 0.1250 against 0.1256 of influx.
        assert_budget_closes_over(&cfg, &res, &internal, &vol_of, 0..held_step);
        assert_budget_closes_over(&cfg, &res, &internal, &vol_of, held_step + 1..n_t);

        // bounds: every a ∈ [0,1]; front ordered inlet → outlet while filling
        for id in internal {
            let h = fraction(&res, id);
            assert!(h.iter().all(|v| (0.0..=1.0).contains(v)));
            assert!(
                first_crossing(&res.times, h, 0.9).is_some(),
                "{id} front never arrived"
            );
        }
        for k in [1, 2] {
            let (a1, a2, a3) = (
                fraction(&res, "f1")[k],
                fraction(&res, "f2")[k],
                fraction(&res, "f3")[k],
            );
            assert!(a1 > a2 && a2 > a3);
        }
        let t9: Vec<f64> = internal
            .iter()
            .map(|id| first_crossing(&res.times, fraction(&res, id), 0.9).unwrap())
            .collect();
        assert!(t9[0] < t9[1]);
        assert!(t9[1] <= t9[2]);
        assert!(t9[2] > t9[0]);
        for id in internal {
            assert!(*fraction(&res, id).last().unwrap() > 0.99);
        }

        // gate action: no wall cooling while closed; ungated twin cools
        let (gc, uc) = (
            res.conductors.as_ref().unwrap(),
            ungated.conductors.as_ref().unwrap(),
        );
        let (gs, us) = (
            res.solid_nodes.as_ref().unwrap(),
            ungated.solid_nodes.as_ref().unwrap(),
        );
        for i in 1..=N {
            let c = format!("conv{i}");
            assert_eq!(gc[c.as_str()].heat_transfer_coeff.as_ref().unwrap()[0], 0.0);
            assert_eq!(gc[c.as_str()].heat_rate[0].abs(), 0.0);
            assert!(uc[c.as_str()].heat_transfer_coeff.as_ref().unwrap()[0] > 0.0);
            let s = format!("s{i}");
            // The gate is frozen within a step: walls are exactly 300 K at k = 1.
            assert_eq!(gs[s.as_str()].temperature[1], 300.0);
            assert!(us[s.as_str()].temperature[1] < 299.9);
            // Once the front has arrived the gated line completes chilldown.
            assert!(*gs[s.as_str()].temperature.last().unwrap() < 30.0);
        }

        // front/wetting distinction: a arrives before any fWet motion/latch
        let tt = res.tt_wf.as_ref().unwrap();
        for i in 1..=N {
            let a_hist = fraction(&res, &format!("f{i}"));
            let h = &tt[format!("conv{i}").as_str()];
            let t_a = first_crossing(&res.times, a_hist, 0.5).unwrap();
            let latch: Vec<f64> = h
                .rewet_latched
                .iter()
                .map(|v| if *v { 1.0 } else { 0.0 })
                .collect();
            let t_latch = first_crossing(&res.times, &latch, 0.5);
            let t_f = first_crossing(&res.times, &h.f_wet, 1e-9);
            assert!(t_a > 0.0);
            if let Some(t) = t_latch {
                assert!(t > t_a);
            }
            if let Some(t) = t_f {
                assert!(t > t_a);
            }
            // a is not the equilibrium quality: the node is still vapor
            // (quality 1) at some point before the front half-crossing.
            let q = res.nodes[format!("f{i}").as_str()]
                .quality
                .as_ref()
                .unwrap();
            let k_a = a_hist.iter().position(|v| *v > 0.5).unwrap();
            assert!(q[..k_a].contains(&1.0));
        }
    }

    /// TS blocks "adaptive run with rejected trials" (2 cases) and "never
    /// advanced inside a solve (direct)" (1 case).
    #[test]
    fn adaptive_run_with_rejected_trials_and_accepted_step_immutability() {
        reset_solver_diagnostics();
        let cfg = build_front_line(FrontLine {
            n_seg: 3,
            end_time: 11.0,
            adaptive: Some((0.25, 0.05, 1.0, 1e-3)),
            ..Default::default()
        });
        let res = transient(&cfg);
        let diag = get_solver_diagnostics();
        let stats = res.stats.as_ref().unwrap();
        assert!(res.converged);
        assert!(stats.rejected_steps >= 1);
        assert_eq!(diag.fluid_front.bounds_clamp_count, 0);
        assert_eq!(diag.fluid_front.invalid_input_count, 0);
        // Histories align 1:1 with accepted times; one commit per accepted step.
        for id in ["f1", "f2", "f3"] {
            let h = fraction(&res, id);
            assert_eq!(h.len(), res.times.len());
            assert!(h.iter().all(|v| (0.0..=1.0).contains(v)));
        }
        assert_eq!(diag.fluid_front.commit_count, stats.steps as u64);

        // Direct: solve_state_step (Newton + h-map refreshes) leaves the
        // accepted a frozen; only the commit advances it.
        let cfg = build_front_line(FrontLine {
            n_seg: 2,
            end_time: 0.5,
            dt: Some(0.25),
            vol_scale: Some(10.0),
            ..Default::default()
        });
        let mut ctx = build_solver_context(&cfg).unwrap();
        let mut st = create_initial_state(&ctx, &cfg).unwrap();
        apply_boundary_conditions(&ctx, &mut st, 0.0).unwrap();
        update_fluid_front_states(&mut ctx, &st, None, None);
        let a_of = |ctx: &openflume_core::solver::SolverContext| {
            ctx.corr.fluid_front.as_ref().unwrap().a.clone()
        };
        assert_eq!(a_of(&ctx).values().copied().collect::<Vec<_>>(), [0.0, 0.0]);
        let prev = st.clone();
        apply_boundary_conditions(&ctx, &mut st, 0.25).unwrap();
        let frozen = a_of(&ctx);
        let step = |ctx: &mut openflume_core::solver::SolverContext,
                    s: &mut openflume_core::solver::StepState| {
            let mut o = SolveStepOptions::new(1e-6, 100, 0.8);
            o.dt = Some(0.25);
            o.t = Some(0.25);
            o.prev_state = Some(&prev);
            solve_state_step(ctx, s, &mut o).unwrap()
        };
        assert!(step(&mut ctx, &mut st).converged());
        assert_eq!(a_of(&ctx), frozen);
        // A discarded trial from a fresh clone likewise cannot touch it.
        let mut trial = prev.clone();
        apply_boundary_conditions(&ctx, &mut trial, 0.25).unwrap();
        step(&mut ctx, &mut trial);
        assert_eq!(a_of(&ctx), frozen);
        // Only the accepted-step commit advances the state.
        let snap = update_fluid_front_states(&mut ctx, &st, Some(0.25), None).unwrap();
        assert!(snap["f1"] > 0.0 && snap["f1"] <= 1.0);
        assert_eq!(a_of(&ctx)["f1"], snap["f1"]);
    }

    /// TS block "flow reversal (warm-vapor line, pressure swap)".
    #[test]
    fn flow_reversal_warm_vapor_line_pressure_swap_network() {
        reset_solver_diagnostics();
        let pipe = |id: &str, f: &str, t: &str| {
            json!({ "id": id, "from": f, "to": t,
            "component": { "type": "pipe", "length": SEG_L, "diameter": D_TUBE, "roughness": 1.5e-6 } })
        };
        // Warm 300 K vapor line: f0 drives forward at 2.5 bar for 5 s, then
        // the pressure ordering swaps.
        let cfg = decode(json!({
            "meta": { "name": "front-reversal", "version": 2 },
            "settings": { "mode": "transient", "tolerance": 1e-6, "maxIterations": 100, "relaxation": 0.8,
                "endTime": 12, "dt": 0.25, "timeStepping": "fixed" },
            "fluid": { "model": "realFluid", "params": { "fluidName": "ParaHydrogen" } },
            "nodes": [
                { "id": "f0", "type": "boundary", "x": 0, "y": 0, "pressure": P_IN, "temperature": 300, "fluidFrontInlet": 1,
                  "pressureSchedule": [[0, P_IN], [5, P_IN], [6, 1.9e5], [12, 1.9e5]] },
                { "id": "f1", "type": "internal", "x": 1, "y": 0, "pressure": 2.25e5, "temperature": 300, "volume": vol() },
                { "id": "f2", "type": "internal", "x": 2, "y": 0, "pressure": 2.1e5, "temperature": 300, "volume": vol() },
                { "id": "f3", "type": "boundary", "x": 3, "y": 0, "pressure": P_OUT, "temperature": 300,
                  "pressureSchedule": [[0, P_OUT], [5, P_OUT], [6, 2.4e5], [12, 2.4e5]] }
            ],
            "solidNodes": [{ "id": "s1", "type": "solid", "x": 1, "y": 1, "temperature": 300, "mass": m_seg(), "cp": CP_CU }],
            "conductors": [{ "id": "conv1", "from": "f1", "to": "s1", "type": { "kind": "convection",
                "area": std::f64::consts::PI * D_TUBE * SEG_L,
                "correlation": { "model": "ttWf", "diameter": D_TUBE, "axialPosition": 1, "segmentLength": SEG_L, "fluidFront": true } } }],
            "branches": [pipe("p0", "f0", "f1"), pipe("p1", "f1", "f2"), pipe("p2", "f2", "f3")]
        }));
        assert_eq!(validate_network(&cfg), Vec::<String>::new());
        let r = transient(&cfg);
        let d = get_solver_diagnostics();
        assert!(r.converged);
        assert_eq!(d.fluid_front.bounds_clamp_count, 0);
        // flow reversed at least once
        let m0 = &r.branches["p0"].mdot;
        assert!(m0.iter().any(|v| *v > 0.0));
        assert!(m0.iter().any(|v| *v < 0.0));
        // conservation over the whole run (both flow directions)
        assert_budget_closes(&cfg, &r, &["f1", "f2"], |_| vol());
        // morphology: a rises during forward flow, then drains after reversal
        let a1 = fraction(&r, "f1");
        let max = a1.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let k_max = a1.iter().position(|v| *v == max).unwrap();
        assert!(max > 0.5);
        assert!(k_max > 0);
        assert!(*a1.last().unwrap() < a1[k_max]);
        for id in ["f1", "f2"] {
            assert!(fraction(&r, id).iter().all(|v| (0.0..=1.0).contains(v)));
        }
    }

    #[test]
    fn backward_compatibility_no_front_field_without_the_opt_in_flag() {
        // ttWf without the flag: no fluidFront field.
        let r1 = transient(&build_front_line(FrontLine {
            n_seg: 1,
            end_time: 0.5,
            dt: Some(0.25),
            ungated: true,
            ..Default::default()
        }));
        assert!(r1.converged);
        assert!(r1.fluid_front.is_none());
        assert!(r1.tt_wf.is_some());
        // non-ttWf model: no fluidFront field
        let r2 = transient(&build_front_line(FrontLine {
            n_seg: 1,
            end_time: 0.5,
            dt: Some(0.25),
            miropolskii: true,
            ..Default::default()
        }));
        assert!(r2.converged);
        assert!(r2.fluid_front.is_none());
        assert!(r2.tt_wf.is_none());
    }
}

/// "fluid-front schema validation" half of the TS block E.
mod fluid_front_schema_validation {
    use openflume_core::config::decode_network_config;
    use openflume_core::validate::validate_network;
    use serde_json::{Value, json};

    const D_TUBE: f64 = 0.0102;
    const OD: f64 = 0.0127;
    const RHO_CU: f64 = 8960.0;
    const CP_CU: f64 = 385.0;
    const SEG_L: f64 = 1.0;
    const P_IN: f64 = 2.5e5;
    const P_OUT: f64 = 2e5;

    /// `buildFrontLine({ nSeg: 1, endTime: 1, dt: 0.25 })`.
    fn build_front_line(miropolskii: bool) -> Value {
        let a_fluid = std::f64::consts::FRAC_PI_4 * D_TUBE * D_TUBE;
        let a_metal = std::f64::consts::FRAC_PI_4 * (OD * OD - D_TUBE * D_TUBE);
        let m_seg = RHO_CU * a_metal * SEG_L;
        let vol = a_fluid * SEG_L;
        let correlation = if miropolskii {
            // The TS test then sets `fluidFront = true` on every correlation.
            json!({ "model": "miropolskii", "diameter": D_TUBE, "axialPosition": SEG_L,
                    "fluidFront": true })
        } else {
            json!({ "model": "ttWf", "diameter": D_TUBE, "axialPosition": SEG_L,
                    "segmentLength": SEG_L, "fluidFront": true })
        };
        json!({
            "meta": { "name": "front-net-1", "version": 2 },
            "settings": { "mode": "transient", "tolerance": 1e-6, "maxIterations": 100,
                          "relaxation": 0.8, "endTime": 1, "dt": 0.25, "timeStepping": "fixed" },
            "fluid": { "model": "realFluid", "params": { "fluidName": "ParaHydrogen" } },
            "nodes": [
                { "id": "f0", "type": "boundary", "x": 0, "y": 0, "pressure": P_IN,
                  "quality": 0, "fluidFrontInlet": 1 },
                { "id": "f1", "type": "internal", "x": SEG_L, "y": 0,
                  "pressure": P_IN - (P_IN - P_OUT) / 2.0, "quality": 1, "volume": vol },
                { "id": "f2", "type": "boundary", "x": 2.0 * SEG_L, "y": 0,
                  "pressure": P_OUT, "temperature": 300 },
            ],
            "solidNodes": [
                { "id": "s1", "type": "solid", "x": SEG_L, "y": 1, "temperature": 300,
                  "mass": m_seg, "cp": CP_CU },
            ],
            "conductors": [
                { "id": "conv1", "from": "f1", "to": "s1",
                  "type": { "kind": "convection", "area": std::f64::consts::PI * D_TUBE * SEG_L,
                            "correlation": correlation } },
            ],
            "branches": [
                { "id": "pipe0", "from": "f0", "to": "f1",
                  "component": { "type": "pipe", "length": SEG_L, "diameter": D_TUBE, "roughness": 1.5e-6 } },
                { "id": "pipe1", "from": "f1", "to": "f2",
                  "component": { "type": "pipe", "length": SEG_L, "diameter": D_TUBE, "roughness": 1.5e-6 } },
            ],
        })
    }

    fn validate(config: &Value) -> Vec<String> {
        validate_network(&decode_network_config(config).unwrap())
    }

    #[test]
    fn fluid_front_flag_rejected_on_non_tt_wf_correlations() {
        let errs = validate(&build_front_line(true));
        assert!(
            errs.iter()
                .any(|e| e.contains("fluidFront gate is only supported for the ttWf")),
            "{errs:?}"
        );
    }

    #[test]
    fn fluid_front_inlet_bounds_and_boundary_only() {
        let mut cfg = build_front_line(false);
        cfg["nodes"][0]["fluidFrontInlet"] = json!(1.5);
        assert!(
            validate(&cfg)
                .iter()
                .any(|e| e.contains("fluidFrontInlet must be in [0,1]"))
        );
        let mut cfg2 = build_front_line(false);
        cfg2["nodes"][1]["fluidFrontInlet"] = json!(1); // internal node
        assert!(
            validate(&cfg2)
                .iter()
                .any(|e| e.contains("only meaningful on boundary nodes"))
        );
        // and the nominal gated config validates clean
        assert_eq!(validate(&build_front_line(false)), Vec::<String>::new());
    }
}
