//! realMixture nodes in the network solvers: species transport with the
//! mass fractions as Newton unknowns, on the Dalton model of
//! `fluids::real_mixture`.  Every fluid is on HEOS.

mod support;

use openflume_core::fluids::{DaltonMixture, FluidModelExt, FluidPhase, RealFluid};
use openflume_core::schema::{NetworkConfig, TransientResult};
use openflume_core::solver::{
    ProbeOptions, SolveStepOptions, SolverContext, SolverError, StepState, build_solver_context,
    create_initial_state, probe_jacobians, solve_state_step,
};
use openflume_core::validate::{ValidationIssue, validate_network_issues};
use serde_json::{Value, json};
use support::solve::{cfg, steady, transient, try_transient};

const R_UNIVERSAL: f64 = 8.314_462_618; // J/(mol·K), CODATA 2018 (exact)
const M_HE: f64 = 4.002_602e-3; // kg/mol, the HEOS molar mass of Helium
const M_AR: f64 = 39.948e-3; // kg/mol, the HEOS molar mass of Argon

fn heos(name: &str) -> Value {
    json!({ "model": "realFluid", "params": { "fluidName": name, "backend": "heos" } })
}

/// Helium from a 3 bar bottle through an orifice into a 10 L tank of
/// nitrogen at 1 bar, 300 K.
fn he_into_n2(dt: f64, end: f64) -> Value {
    json!({
        "settings": { "mode": "transient", "dt": dt, "endTime": end, "tolerance": 1e-10, "maxIterations": 200 },
        "fluid": heos("Nitrogen"),
        "fluids": {
            "he": heos("Helium"),
            "n2": heos("Nitrogen"),
            "gas": { "model": "realMixture", "params": { "components": ["he", "n2"] } }
        },
        "nodes": [
            { "id": "supply", "type": "boundary", "pressure": 3e5, "temperature": 300, "fluid": "he" },
            { "id": "tank", "type": "internal", "pressure": 1e5, "temperature": 300, "volume": 0.01,
              "fluid": "gas", "massFractions": { "n2": 1 } }
        ],
        "branches": [
            { "id": "orifice", "from": "supply", "to": "tank", "component": { "type": "orifice", "area": 1e-6, "cd": 0.6 } }
        ]
    })
}

/// Helium at 70 bar into a 10 L tank of nitrous oxide at 60 bar, 293 K
/// (the N₂O almost all liquid, on its dome), drained through a second
/// orifice to 20 bar.
fn he_into_n2o(p_tank: f64, y_he: f64) -> Value {
    json!({
        "settings": { "mode": "transient", "dt": 0.01, "endTime": 0.5, "tolerance": 1e-9, "maxIterations": 200 },
        "fluid": heos("NitrousOxide"),
        "fluids": {
            "he": heos("Helium"),
            "n2o": heos("NitrousOxide"),
            "tankMix": { "model": "realMixture", "params": { "components": ["he", "n2o"] } }
        },
        "nodes": [
            { "id": "bottle", "type": "boundary", "pressure": 7e6, "temperature": 293, "fluid": "he" },
            { "id": "tank", "type": "internal", "pressure": p_tank, "temperature": 293, "volume": 0.01,
              "fluid": "tankMix", "massFractions": { "he": y_he, "n2o": 1.0 - y_he } },
            { "id": "dump", "type": "boundary", "pressure": 2e5, "temperature": 293, "fluid": "n2o" }
        ],
        "branches": [
            { "id": "pressurant", "from": "bottle", "to": "tank", "component": { "type": "orifice", "area": 2e-6, "cd": 0.6 } },
            { "id": "outlet", "from": "tank", "to": "dump", "component": { "type": "orifice", "area": 1e-6, "cd": 0.6 } }
        ]
    })
}

/// A He stream at 300 K and an Ar stream at 400 K, both from 2 bar, mixed
/// at a node that vents through an orifice to 1 bar.
fn junction(m_he: f64, m_ar: f64) -> Value {
    json!({
        "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 200 },
        "fluid": heos("Argon"),
        "fluids": {
            "he": heos("Helium"),
            "ar": heos("Argon"),
            "mix": { "model": "realMixture", "params": { "components": ["he", "ar"] } }
        },
        "nodes": [
            { "id": "heIn", "type": "boundary", "pressure": 2e5, "temperature": 300, "fluid": "he" },
            { "id": "arIn", "type": "boundary", "pressure": 2e5, "temperature": 400, "fluid": "ar" },
            { "id": "mix", "type": "internal", "pressure": 1.5e5, "temperature": 350, "fluid": "mix",
              "massFractions": { "he": 0.5, "ar": 0.5 } },
            { "id": "out", "type": "boundary", "pressure": 1e5, "temperature": 300, "fluid": "mix",
              "massFractions": { "he": 0.5, "ar": 0.5 } }
        ],
        "branches": [
            { "id": "fHe", "from": "heIn", "to": "mix", "component": { "type": "flowSource", "massFlow": m_he } },
            { "id": "fAr", "from": "arIn", "to": "mix", "component": { "type": "flowSource", "massFlow": m_ar } },
            { "id": "vent", "from": "mix", "to": "out", "component": { "type": "orifice", "area": 1e-4, "cd": 0.6 } }
        ]
    })
}

/// Advance `steps` fixed steps of `dt` from the initial state.
fn advance(config: &NetworkConfig, dt: f64, steps: usize) -> (SolverContext, StepState) {
    let mut ctx = build_solver_context(config).unwrap();
    let mut state = create_initial_state(&ctx, config).unwrap();
    for k in 1..=steps {
        let prev = state.clone();
        let mut o = SolveStepOptions::new(config.settings.tolerance, 200, 1.0);
        o.dt = Some(dt);
        o.t = Some(dt * k as f64);
        o.prev_state = Some(&prev);
        let res = solve_state_step(&mut ctx, &mut state, &mut o).unwrap();
        assert!(res.converged(), "step {k} did not converge");
    }
    (ctx, state)
}

fn series<'a>(r: &'a TransientResult, node: &str, species: &str) -> &'a [f64] {
    &r.nodes[node]
        .mass_fractions
        .as_ref()
        .expect("mass fractions")[species]
}

/// Per step k of backward Euler, the inventory change of each species of
/// `node` (volume `v`) against the step's net species inflow:
/// ρᵏVYᵏ − ρᵏ⁻¹VYᵏ⁻¹ = dt·(Σ ṁ_in·Y_in − ṁ_out·Yᵏ), the inflow of `inflow`
/// (branch, species) pure and `outflow` carrying the node's composition.
/// Returns the largest imbalance relative to the step's throughput
/// dt·Σ|ṁ| per species.
fn worst_species_imbalance(
    r: &TransientResult,
    node: &str,
    v: f64,
    inflow: &[(&str, &str)],
    outflow: &[&str],
) -> f64 {
    let n = &r.nodes[node];
    let mut worst: f64 = 0.0;
    for species in n.mass_fractions.as_ref().unwrap().keys() {
        let y = series(r, node, species);
        for k in 1..r.times.len() {
            let dt = r.times[k] - r.times[k - 1];
            let mut net = 0.0;
            let mut throughput = 0.0;
            for (b, s) in inflow {
                let m = r.branches[*b].mdot[k];
                throughput += m.abs() * dt;
                if s == species {
                    net += m * dt;
                }
            }
            for b in outflow {
                let m = r.branches[*b].mdot[k];
                throughput += m.abs() * dt;
                net -= m * y[k] * dt;
            }
            let dm = n.density[k] * v * y[k] - n.density[k - 1] * v * y[k - 1];
            worst = worst.max((dm - net).abs() / throughput);
        }
    }
    worst
}

#[test]
fn a_closed_tank_filled_with_helium_conserves_each_species_every_step() {
    // Reference: the discrete species balance of backward Euler, exact for
    // the published ρ, Y and ṁ.  Tolerance 1e-10 of the step's throughput
    // per species: the model's tolerance is 1e-10 on the scaled mass rows,
    // and the species rows are gated at the mass rows' scale.
    let r = transient(&cfg(he_into_n2(0.01, 0.5)));
    assert!(r.converged);
    let worst = worst_species_imbalance(&r, "tank", 0.01, &[("orifice", "he")], &[]);
    assert!(worst < 1e-10, "worst per-step species imbalance {worst:e}");
    // Helium arrives and the fractions stay on the simplex.
    let he = series(&r, "tank", "he");
    let n2 = series(&r, "tank", "n2");
    assert_eq!(he[0], 0.0);
    assert!(*he.last().unwrap() > 1e-3);
    for k in 0..he.len() {
        assert!(he[k] >= 0.0 && n2[k] >= 0.0);
        assert_eq!(n2[k], 1.0 - he[k], "Y_N is the implied 1 − Y_1");
    }
}

#[test]
fn the_composition_results_follow_the_mass_fractions() {
    // Reference: x_k = (Y_k/M_k)/Σ(Y_j/M_j) with the HEOS molar masses,
    // 1e-12 relative; Σ p_k = P to the flash tolerance of the published
    // state (1e-9 relative) for this ideal-like gas.
    let r = transient(&cfg(he_into_n2(0.01, 0.2)));
    let n = &r.nodes["tank"];
    let y = n.mass_fractions.as_ref().unwrap();
    let x = n.mole_fractions.as_ref().unwrap();
    let pp = n.partial_pressures.as_ref().unwrap();
    let cond = n.condensate_fractions.as_ref().unwrap();
    let m_n2 = 28.01348e-3;
    for k in 0..r.times.len() {
        let (yh, yn) = (y["he"][k], y["n2"][k]);
        let xh = (yh / M_HE) / (yh / M_HE + yn / m_n2);
        assert!(
            (x["he"][k] - xh).abs() <= 1e-12 * xh.max(1e-300) || xh == 0.0 && x["he"][k] == 0.0
        );
        let p = n.pressure[k];
        let sum = pp["he"][k] + pp["n2"][k];
        assert!((sum - p).abs() <= 1e-9 * p, "Σp_k {sum} vs P {p}");
        assert_eq!(cond["he"][k], 0.0);
        assert_eq!(cond["n2"][k], 0.0);
    }
}

#[test]
fn helium_pressurization_of_nitrous_oxide_conserves_each_species() {
    // The driving case: He into a tank of N₂O on its dome, liquid drained.
    // Reference and tolerance as for the closed tank (the model tolerance
    // is 1e-9, the gate 1e-9 of throughput; the run is held to it).
    let r = transient(&cfg(he_into_n2o(6e6, 0.002)));
    assert!(r.converged);
    let worst = worst_species_imbalance(&r, "tank", 0.01, &[("pressurant", "he")], &["outlet"]);
    assert!(worst < 1e-9, "worst per-step species imbalance {worst:e}");
    let n = &r.nodes["tank"];
    let p = &n.pressure;
    assert!(p.last().unwrap() > &p[0], "helium raises the tank pressure");
    let he = series(&r, "tank", "he");
    assert!(he.last().unwrap() > &he[0]);
    // Wilke's rule between helium and the NISTIR 8209 N₂O viscosity.
    let mu = n.properties.viscosity.as_ref().unwrap();
    assert!(mu.iter().all(|m| m.is_finite() && *m > 0.0), "{mu:?}");
    // Nearly all of the N₂O is condensed at 60 bar, 293 K.
    let cond = n.condensate_fractions.as_ref().unwrap();
    assert!(cond["n2o"][0] > 0.99, "{}", cond["n2o"][0]);
    assert_eq!(cond["he"][0], 0.0);
}

#[test]
fn a_mixture_of_one_component_reproduces_the_pure_fluid() {
    // Reference: the same blowdown with a pure HEOS nitrogen tank.
    // Tolerance 1e-9 relative in P, T and ρ: the Dalton state at Y = (0, 1)
    // is nitrogen's own HEOS state, reached through the mixture's (P, h)
    // flash (converged to 1e-9 relative) instead of the pure one.
    let mixture = json!({
        "settings": { "mode": "transient", "dt": 0.01, "endTime": 0.3, "tolerance": 1e-10, "maxIterations": 200 },
        "fluid": heos("Nitrogen"),
        "fluids": {
            "he": heos("Helium"),
            "n2": heos("Nitrogen"),
            "gas": { "model": "realMixture", "params": { "components": ["he", "n2"] } }
        },
        "nodes": [
            { "id": "tank", "type": "internal", "pressure": 5e5, "temperature": 300, "volume": 0.01,
              "fluid": "gas", "massFractions": { "n2": 1 } },
            { "id": "ambient", "type": "boundary", "pressure": 1e5, "temperature": 300, "fluid": "n2" }
        ],
        "branches": [
            { "id": "orifice", "from": "tank", "to": "ambient", "component": { "type": "orifice", "area": 1e-5, "cd": 0.6 } }
        ]
    });
    let mut pure = mixture.clone();
    pure.as_object_mut().unwrap().remove("fluids");
    for n in pure["nodes"].as_array_mut().unwrap() {
        let o = n.as_object_mut().unwrap();
        o.remove("fluid");
        o.remove("massFractions");
    }
    let rm = transient(&cfg(mixture));
    let rp = transient(&cfg(pure));
    assert_eq!(rm.times, rp.times);
    let (m, p) = (&rm.nodes["tank"], &rp.nodes["tank"]);
    let rel = |a: f64, b: f64| (a - b).abs() / b.abs();
    for k in 0..rm.times.len() {
        assert!(rel(m.pressure[k], p.pressure[k]) < 1e-9, "P at {k}");
        assert!(rel(m.temperature[k], p.temperature[k]) < 1e-9, "T at {k}");
        assert!(rel(m.density[k], p.density[k]) < 1e-9, "ρ at {k}");
        assert!(
            rel(
                rm.branches["orifice"].mdot[k],
                rp.branches["orifice"].mdot[k]
            ) < 1e-9
                || k == 0,
            "ṁ at {k}"
        );
        assert_eq!(series(&rm, "tank", "he")[k], 0.0);
    }
}

#[test]
fn a_steady_mixing_junction_takes_the_flow_weighted_composition_and_closes_energy() {
    let (m_he, m_ar) = (1e-3, 3e-3);
    let r = steady(&cfg(junction(m_he, m_ar)));
    assert!(r.converged);
    let n = &r.nodes["mix"];
    let y = n.mass_fractions.as_ref().unwrap();
    // Reference: Y_He = ṁ_He/(ṁ_He + ṁ_Ar) = 0.25; tolerance 1e-9 absolute
    // (§1.8 of the design).
    assert!((y["he"] - 0.25).abs() < 1e-9, "{y:?}");
    assert!((y["ar"] - 0.75).abs() < 1e-9, "{y:?}");
    // Reference: Σṁh closure with the inlet enthalpies of the pure HEOS
    // fluids at their boundary states; tolerance 1e-9 relative.
    let h_he = RealFluid::new("Helium")
        .unwrap()
        .enthalpy(2e5, 300.0)
        .unwrap();
    let h_ar = RealFluid::new("Argon")
        .unwrap()
        .enthalpy(2e5, 400.0)
        .unwrap();
    let h_expected = (m_he * h_he + m_ar * h_ar) / (m_he + m_ar);
    let h = n.properties.enthalpy.unwrap();
    assert!(
        (h - h_expected).abs() < 1e-9 * h_expected.abs(),
        "h {h} vs Σṁh/ṁ {h_expected}"
    );
    // Reference: adiabatic mixing of two monatomic ideal gases,
    // c_p = 5R/(2M), T = Σṁc_pT_in / Σṁc_p.  The streams are real gases
    // at 1–2 bar: the tolerance is their enthalpy departure from the ideal
    // gas, bounded from HEOS by the second-virial (linear in P) form
    // h − h_ig ≈ (h(T, P) − h(T, P₀))·P/(P − P₀) with P₀ = 70 kPa (above
    // argon's triple point, where HEOS stops evaluating).
    let cp_he = 2.5 * R_UNIVERSAL / M_HE;
    let cp_ar = 2.5 * R_UNIVERSAL / M_AR;
    let t_ideal = (m_he * cp_he * 300.0 + m_ar * cp_ar * 400.0) / (m_he * cp_he + m_ar * cp_ar);
    let departure = |name: &str, p: f64, t: f64| {
        let f = RealFluid::new(name).unwrap();
        let p0 = 7e4;
        ((f.enthalpy(p, t).unwrap() - f.enthalpy(p0, t).unwrap()) * p / (p - p0)).abs()
    };
    let bound = (m_he
        * (departure("Helium", 2e5, 300.0) + departure("Helium", n.pressure, n.temperature))
        + m_ar * (departure("Argon", 2e5, 400.0) + departure("Argon", n.pressure, n.temperature)))
        / (m_he * cp_he + m_ar * cp_ar);
    assert!(
        (n.temperature - t_ideal).abs() < bound,
        "T {} vs ideal-gas {t_ideal} (departure bound {bound} K)",
        n.temperature
    );
}

/// Entry-by-entry comparison of the hybrid (analytic + FD-patched) Jacobian
/// with the pure finite-difference one at the same state, as
/// `analytic_jacobian.rs` does: per entry
/// tol = max(ABS_FLOOR·rowScale, REL·max(|hybrid|, |fd|)), ABS_FLOOR = 1e-9.
/// REL = 1e-4 for every column of a smooth state: the forward-difference
/// truncation measured there is ≤ 7e-6 relative.  The h columns of a
/// mixture node take the small step max(1e-5·|h|, 100 J/kg), not the 1 %
/// single-phase step whose ≈1 % truncation (ρ ∝ 1/h in a gas) the pure-fluid
/// tests allow 5e-2 for.  `rel_h` and `rel_y` override REL for the h and
/// mass-fraction columns (the states on a component's saturation boundary).
fn assert_jacobians_agree_within(
    ctx: &SolverContext,
    state: &StepState,
    dt: f64,
    rel_h: f64,
    rel_y: f64,
) {
    let prev = state.clone();
    let p = probe_jacobians(
        ctx,
        state,
        ProbeOptions {
            dt: Some(dt),
            t: Some(dt),
            prev_state: Some(&prev),
        },
        None,
    )
    .unwrap();
    let n = p.x.len();
    for i in 0..n {
        let row_scale = (0..n)
            .map(|k| p.hybrid[i][k].abs().max(p.fd[i][k].abs()))
            .fold(0.0, f64::max);
        for k in 0..n {
            let (a, b) = (p.hybrid[i][k], p.fd[i][k]);
            let rel = if is_h_col(ctx, k) {
                rel_h
            } else if is_y_col(ctx, k) {
                rel_y
            } else {
                1e-4
            };
            let tol = (1e-9 * row_scale).max(rel * a.abs().max(b.abs()));
            assert!(
                (a - b).abs() <= tol,
                "J[{i}][{k}]: hybrid {a:e} vs fd {b:e} (tol {tol:e})"
            );
        }
    }
}

fn assert_jacobians_agree(ctx: &SolverContext, state: &StepState, dt: f64) {
    assert_jacobians_agree_within(ctx, state, dt, 1e-4, 1e-4);
}

/// Whether column `k` is an enthalpy column: the energy block follows the
/// internal-node P and branch ṁ columns, one column per internal node here.
fn is_h_col(ctx: &SolverContext, k: usize) -> bool {
    let start = ctx.n_int + ctx.n_branch;
    k >= start && k < start + ctx.n_int
}

/// Whether column `k` is a mass-fraction column: one per two-component
/// mixture node, after the energy block (no interfaces here).
fn is_y_col(ctx: &SolverContext, k: usize) -> bool {
    k >= ctx.n_int + ctx.n_branch + ctx.n_int
}

#[test]
fn the_hybrid_jacobian_matches_finite_differences_in_a_gas_mixture() {
    let config = cfg(he_into_n2(0.01, 0.05));
    let (ctx, state) = advance(&config, 0.01, 3);
    assert_jacobians_agree(&ctx, &state, 0.01);
}

#[test]
fn the_hybrid_jacobian_matches_finite_differences_with_a_dense_vapor() {
    // N₂O vapor at 20 bar with 5 % helium by mass: off the dome, where the
    // state is smooth.
    let config = cfg(he_into_n2o(2e6, 0.05));
    let (ctx, state) = advance(&config, 0.01, 2);
    assert_jacobians_agree(&ctx, &state, 0.01);
}

/// The tank pressure at which the He–N₂O mixture of [`he_into_n2o`]
/// (293 K, helium mass fraction `y_he`) has its N₂O at partial density
/// `(1 + eps)` times N₂O's own saturated-vapor (`dew`) or saturated-liquid
/// density at 293 K, found by bisection on the phase HEOS reports.
fn n2o_edge_pressure(dew: bool, y_he: f64, eps: f64) -> f64 {
    let mix = DaltonMixture::new(&["Helium", "NitrousOxide"]).unwrap();
    let t = 293.0;
    let in_dome = |rho: f64| {
        mix.state_rho_t(rho, t, &[0.0, 1.0], false)
            .unwrap()
            .components[1]
            .unwrap()
            .quality
            .is_some()
    };
    // `out` outside the dome, `inside` in it.
    let (mut out, mut inside) = if dew { (100.0, 300.0) } else { (900.0, 500.0) };
    for _ in 0..200 {
        let mid = 0.5 * (out + inside);
        if in_dome(mid) {
            inside = mid;
        } else {
            out = mid;
        }
    }
    let rho = inside / (1.0 - y_he) * (1.0 + eps);
    mix.state_rho_t(rho, t, &[y_he, 1.0 - y_he], false)
        .unwrap()
        .p
}

#[test]
fn the_hybrid_jacobian_is_exact_on_either_nitrous_oxide_saturation_boundary() {
    // The driving case sits on N₂O's dome: a He-pressurized ullage at fog
    // onset (dew side, condensate 3e-5 of the N₂O) and the nearly all-liquid
    // N₂O of `he_into_n2o` (bubble side, vapor quality 3e-5).  There the
    // equilibrium sound speed of the mixture jumps (261 → 291 m/s at the dew
    // point; 64 → 403 m/s at the bubble point, where the outlet orifice also
    // changes from the Bernoulli to the compressible law) and ρ, T and u
    // have a kink.  With the legacy FD steps (1 % of h, 1e-4 of P, central)
    // the FD Jacobian crossed the boundary: energy row / h column 1.415e2
    // vs 1.286 at the dew point, outlet momentum row / P column −1.06e3 vs
    // 6.74 at the bubble point.
    let cases = [
        // (dew side, Y_He, ε of the N₂O partial density, condensate or
        // quality of the N₂O, its tolerance)
        (true, 0.05, 2.4e-5, 3.0e-5, 0.1),
        (false, 0.002, -1.2e-4, 3.0e-5, 0.1),
    ];
    for (dew, y_he, eps, frac, frac_tol) in cases {
        let config = cfg(he_into_n2o(n2o_edge_pressure(dew, y_he, eps), y_he));
        let ctx = build_solver_context(&config).unwrap();
        let state = create_initial_state(&ctx, &config).unwrap();
        let mix = DaltonMixture::new(&["Helium", "NitrousOxide"]).unwrap();
        let tank = ctx.internal_nodes[0];
        let phases = |p: f64, h: f64, yh: f64| -> Vec<Option<FluidPhase>> {
            mix.state_ph(p, h, &[yh, 1.0 - yh], None, false)
                .unwrap()
                .components
                .iter()
                .map(|c| c.map(|c| c.phase))
                .collect()
        };
        // The state is the one intended: 3e-5 from the boundary (±10 %).
        let st = mix
            .state_ph(
                state.node_p[tank],
                state.h(tank).unwrap(),
                &[y_he, 1.0 - y_he],
                None,
                false,
            )
            .unwrap();
        let q = st.components[1].unwrap().quality.expect("N₂O in its dome");
        let got = if dew { 1.0 - q } else { q };
        assert!((got - frac).abs() <= frac_tol * frac, "dew {dew}: {got:e}");

        let prev = state.clone();
        let opts = || ProbeOptions {
            dt: Some(0.01),
            t: Some(0.01),
            prev_state: Some(&prev),
        };
        let base = probe_jacobians(&ctx, &state, opts(), None).unwrap();
        let n = base.x.len();
        assert_eq!(n, 5, "P, two ṁ, h and Y_He");
        let phases_at = |x: &[f64]| phases(x[0], x[3], x[4]);
        let base_phases = phases_at(&base.x);
        // Reference (arbitration, as in `analytic_jacobian.rs`): central
        // differences of the base residual at steps that stay in the base
        // state's phases on both sides (checked): 1 Pa, 1e-7 kg/s, 0.1 J/kg
        // and 1e-8 in Y.  Their truncation and flash noise are ≤ 1e-7
        // relative (one-sided differences at 1e-3 J/kg … 1 J/kg agree to
        // 1e-6).  The analytic rows (mass, energy, species) must match to
        // 1e-5 relative.  The momentum rows of compressible orifices are
        // FD-patched with the production steps, held to that class (below).
        let deltas = [1.0, 1e-7, 1e-7, 0.1, 1e-8];
        let mut reference = vec![vec![0.0; n]; n];
        for (k, &d) in deltas.iter().enumerate() {
            let (mut xp, mut xm) = (base.x.clone(), base.x.clone());
            xp[k] += d;
            xm[k] -= d;
            assert_eq!(phases_at(&xp), base_phases, "dew {dew}: +δ on column {k}");
            assert_eq!(phases_at(&xm), base_phases, "dew {dew}: −δ on column {k}");
            let rp = probe_jacobians(&ctx, &state, opts(), Some(&xp))
                .unwrap()
                .r0
                .unwrap();
            let rm = probe_jacobians(&ctx, &state, opts(), Some(&xm))
                .unwrap()
                .r0
                .unwrap();
            for i in 0..n {
                reference[i][k] = (rp[i] - rm[i]) / (2.0 * d);
            }
        }
        let momentum = |i: usize| i >= ctx.n_int && i < ctx.n_int + ctx.n_branch;
        for i in (0..n).filter(|&i| !momentum(i)) {
            let row_scale = (0..n)
                .map(|k| base.hybrid[i][k].abs().max(reference[i][k].abs()))
                .fold(0.0, f64::max);
            for k in 0..n {
                let (a, b) = (base.hybrid[i][k], reference[i][k]);
                let tol = (1e-9 * row_scale).max(1e-5 * a.abs().max(b.abs()));
                assert!(
                    (a - b).abs() <= tol,
                    "dew {dew}: J[{i}][{k}] hybrid {a:e} vs reference {b:e}"
                );
            }
        }
        // The production FD against the analytic Jacobian, on the
        // boundary.  P and ṁ columns 1e-4 as everywhere.  The h and Y
        // columns step one-sided away from the boundary, where the state
        // curves strongly: measured 2.5e-3 (h, dew) and 2.0e-4 (Y, bubble,
        // where the 1e-6 step is 5e-4 of Y_He); tolerances 5e-3 and 1e-3.
        assert_jacobians_agree_within(&ctx, &state, 0.01, 5e-3, 1e-3);
    }
}

/// [`he_into_n2`] drained through a second orifice to 1 bar, on a mixture
/// of `components`.
fn he_through_n2(components: &[&str]) -> Value {
    let mut m = he_into_n2(0.01, 0.2);
    m["fluids"]["ar"] = heos("Argon");
    m["fluids"]["gas"]["params"]["components"] = json!(components);
    m["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "id": "dump", "type": "boundary", "pressure": 1e5, "temperature": 300, "fluid": "n2" }));
    m["branches"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "id": "vent", "from": "tank", "to": "dump",
        "component": { "type": "orifice", "area": 1e-6, "cd": 0.6 } }));
    m
}

/// The steady counterpart: 1 g/s of helium and 3 g/s of nitrogen mixed
/// at a node that vents to 1 bar, on a mixture of `components`.
fn he_n2_steady(components: &[&str]) -> Value {
    json!({
        "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 200 },
        "fluid": heos("Nitrogen"),
        "fluids": {
            "he": heos("Helium"),
            "ar": heos("Argon"),
            "n2": heos("Nitrogen"),
            "mix": { "model": "realMixture", "params": { "components": components } }
        },
        "nodes": [
            { "id": "heIn", "type": "boundary", "pressure": 2e5, "temperature": 300, "fluid": "he" },
            { "id": "n2In", "type": "boundary", "pressure": 2e5, "temperature": 350, "fluid": "n2" },
            { "id": "mix", "type": "internal", "pressure": 1.5e5, "temperature": 320, "fluid": "mix",
              "massFractions": { "he": 0.5, "n2": 0.5 } },
            { "id": "out", "type": "boundary", "pressure": 1e5, "temperature": 300, "fluid": "n2" }
        ],
        "branches": [
            { "id": "fHe", "from": "heIn", "to": "mix", "component": { "type": "flowSource", "massFlow": 1e-3 } },
            { "id": "fN2", "from": "n2In", "to": "mix", "component": { "type": "flowSource", "massFlow": 3e-3 } },
            { "id": "vent", "from": "mix", "to": "out", "component": { "type": "orifice", "area": 1e-4, "cd": 0.6 } }
        ]
    })
}

/// `v` with every `"ar"` entry removed, after checking that each one is
/// exactly 0 (a series of them all 0).
fn without_argon(mut v: Value) -> Value {
    fn strip(v: &mut Value) {
        match v {
            Value::Object(o) => {
                if let Some(ar) = o.remove("ar") {
                    let zero = |x: &Value| x.as_f64() == Some(0.0);
                    match &ar {
                        Value::Array(a) => assert!(a.iter().all(zero), "argon {ar}"),
                        x => assert!(zero(x), "argon {ar}"),
                    }
                }
                o.values_mut().for_each(strip);
            }
            Value::Array(a) => a.iter_mut().for_each(strip),
            _ => {}
        }
    }
    strip(&mut v);
    v
}

#[test]
fn a_component_no_stream_supplies_is_zero_and_changes_nothing() {
    // Reference: the same model on the mixture without argon.  Argon is in
    // no initial composition and no node of pure argon touches the mixture,
    // so it carries no mass-fraction column: every published result is
    // bit-identical to the two-component run's and argon's mass fraction,
    // mole fraction, partial pressure and condensate fraction are 0
    // exactly.  The argon listed between the others and listed last (where
    // it would have been the implied fraction) give the same result.
    let two = transient(&cfg(he_through_n2(&["he", "n2"])));
    assert!(two.converged);
    let two = serde_json::to_value(&two).unwrap();
    for order in [["he", "ar", "n2"], ["he", "n2", "ar"]] {
        let config = cfg(he_through_n2(&order));
        let ctx = build_solver_context(&config).unwrap();
        let ar = order.iter().position(|c| *c == "ar").unwrap();
        assert!(!ctx.mixtures[0].present.contains(&ar), "{order:?}");
        let three = transient(&config);
        assert!(three.converged);
        let he = series(&three, "tank", "he");
        assert!(*he.last().unwrap() > 1e-3, "helium arrives");
        assert_eq!(
            without_argon(serde_json::to_value(&three).unwrap()),
            two,
            "{order:?}"
        );
    }
    let two = steady(&cfg(he_n2_steady(&["he", "n2"])));
    assert!(two.converged);
    let two = serde_json::to_value(&two).unwrap();
    for order in [["he", "ar", "n2"], ["he", "n2", "ar"]] {
        let three = steady(&cfg(he_n2_steady(&order)));
        assert!(three.converged);
        assert_eq!(
            without_argon(serde_json::to_value(&three).unwrap()),
            two,
            "{order:?}"
        );
    }
}

#[test]
fn a_component_no_stream_supplies_keeps_each_species_conserved() {
    // Reference and tolerance as for the closed tank: the discrete species
    // balance of backward Euler, 1e-10 of the step's throughput per species
    // (the model tolerance is 1e-10).  Argon's balance is 0 = 0.
    let r = transient(&cfg(he_through_n2(&["he", "ar", "n2"])));
    assert!(r.converged);
    let worst = worst_species_imbalance(&r, "tank", 0.01, &[("orifice", "he")], &["vent"]);
    assert!(worst < 1e-10, "worst per-step species imbalance {worst:e}");
    let (he, n2) = (series(&r, "tank", "he"), series(&r, "tank", "n2"));
    for k in 0..he.len() {
        assert_eq!(series(&r, "tank", "ar")[k], 0.0);
        assert_eq!(n2[k], 1.0 - he[k], "Y_N2 is the implied 1 − Y_He");
    }
}

#[test]
fn the_hybrid_jacobian_matches_finite_differences_with_an_absent_component() {
    // Argon is listed between helium and nitrogen and supplied by nothing:
    // the tank keeps one mass-fraction column (He), and the Jacobian over
    // it is the two-component one, within the tolerances of
    // `assert_jacobians_agree`.
    let config = cfg(he_through_n2(&["he", "ar", "n2"]));
    let (ctx, state) = advance(&config, 0.01, 3);
    let two = cfg(he_through_n2(&["he", "n2"]));
    let (ctx2, state2) = advance(&two, 0.01, 3);
    let probe = |ctx: &SolverContext, state: &StepState| {
        let prev = state.clone();
        probe_jacobians(
            ctx,
            state,
            ProbeOptions {
                dt: Some(0.01),
                t: Some(0.01),
                prev_state: Some(&prev),
            },
            None,
        )
        .unwrap()
    };
    let (p3, p2) = (probe(&ctx, &state), probe(&ctx2, &state2));
    assert_eq!(p3.x.len(), ctx.n_int + ctx.n_branch + ctx.n_int + 1);
    assert_eq!(p3.x, p2.x);
    assert_eq!(p3.hybrid, p2.hybrid);
    assert_jacobians_agree(&ctx, &state, 0.01);
}

#[test]
fn a_mixture_flowing_into_a_pure_internal_node_stops_the_solve() {
    let model = json!({
        "settings": { "mode": "transient", "dt": 0.01, "endTime": 0.05, "tolerance": 1e-9, "maxIterations": 200 },
        "fluid": heos("Nitrogen"),
        "fluids": {
            "he": heos("Helium"),
            "n2": heos("Nitrogen"),
            "gas": { "model": "realMixture", "params": { "components": ["he", "n2"] } }
        },
        "nodes": [
            { "id": "tank", "type": "internal", "pressure": 5e5, "temperature": 300, "volume": 0.01,
              "fluid": "gas", "massFractions": { "he": 0.1, "n2": 0.9 } },
            { "id": "plenum", "type": "internal", "pressure": 1e5, "temperature": 300, "volume": 0.01, "fluid": "n2" },
            { "id": "ambient", "type": "boundary", "pressure": 1e5, "temperature": 300, "fluid": "n2" }
        ],
        "branches": [
            { "id": "a", "from": "tank", "to": "plenum", "component": { "type": "orifice", "area": 1e-6, "cd": 0.6 } },
            { "id": "b", "from": "plenum", "to": "ambient", "component": { "type": "orifice", "area": 1e-6, "cd": 0.6 } }
        ]
    });
    match try_transient(&cfg(model)) {
        Err(SolverError::MixtureIntoPureNode { branch, node, .. }) => {
            assert_eq!(branch.as_str(), "a");
            assert_eq!(node.as_str(), "plenum");
        }
        other => panic!("expected MixtureIntoPureNode, got {other:?}"),
    }
}

#[test]
fn partial_pressures_set_the_initial_pressure_and_composition() {
    // Reference: P = Σp_k, and Y_k = ρ_k/Σρ_j with ρ_k the HEOS density of
    // component k at (p_k, T); tolerance 1e-12 relative (the same calls).
    let mut model = he_into_n2(0.01, 0.01);
    let tank = &mut model["nodes"][1];
    let o = tank.as_object_mut().unwrap();
    o.remove("pressure");
    o.remove("massFractions");
    o.insert("partialPressures".into(), json!({ "he": 2e4, "n2": 8e4 }));
    let r = transient(&cfg(model));
    let n = &r.nodes["tank"];
    assert!(
        (n.pressure[0] - 1e5).abs() <= 1e-12 * 1e5,
        "{}",
        n.pressure[0]
    );
    let rho_he = RealFluid::new("Helium")
        .unwrap()
        .density(2e4, 300.0)
        .unwrap();
    let rho_n2 = RealFluid::new("Nitrogen")
        .unwrap()
        .density(8e4, 300.0)
        .unwrap();
    let y_he = rho_he / (rho_he + rho_n2);
    let got = series(&r, "tank", "he")[0];
    assert!((got - y_he).abs() <= 1e-12 * y_he, "{got} vs {y_he}");
}

fn issues_of(model: Value) -> Vec<ValidationIssue> {
    validate_network_issues(&cfg(model))
}

#[test]
fn validation_refuses_what_a_mixture_node_cannot_carry() {
    let has = |model: Value, f: &dyn Fn(&ValidationIssue) -> bool| {
        let issues = issues_of(model);
        assert!(issues.iter().any(f), "{issues:?}");
    };
    // A mixture is only a named fluid.
    let mut m = he_into_n2(0.01, 0.1);
    m["fluid"] = json!({ "model": "realMixture", "params": { "components": ["he", "n2"] } });
    has(m, &|i| matches!(i, ValidationIssue::MixtureAsDefaultFluid));
    // kineticEnergy with a mixture.
    let mut m = he_into_n2(0.01, 0.1);
    m["settings"]["kineticEnergy"] = json!(true);
    has(m, &|i| matches!(i, ValidationIssue::MixtureSetting { .. }));
    // A branch between a mixture and a fluid it does not list.
    let mut m = he_into_n2(0.01, 0.1);
    m["fluids"]["ar"] = heos("Argon");
    m["nodes"][0]["fluid"] = json!("ar");
    has(m, &|i| {
        matches!(i, ValidationIssue::MixtureBranchFluids { .. })
    });
    // A capillary channel at a mixture node.
    let mut m = he_into_n2(0.01, 0.1);
    m["branches"][0]["component"] = json!({ "type": "capillaryChannel",
        "width": 100e-6, "height": 50e-6, "length": 5e-3, "contactAngle": 30 });
    has(m, &|i| {
        matches!(i, ValidationIssue::MixtureComponentUnsupported { .. })
    });
    // partialPressures on a pure node.
    let mut m = he_into_n2(0.01, 0.1);
    m["nodes"][0]["partialPressures"] = json!({ "he": 3e5 });
    has(m, &|i| {
        matches!(i, ValidationIssue::PartialPressuresWithoutMixture { .. })
    });
    // A phase draw from a mixture node.
    let mut m = he_into_n2o(6e6, 0.002);
    m["branches"][1]["draw"] = json!({ "from": "liquid" });
    has(m, &|i| {
        matches!(i, ValidationIssue::DrawNeedsRealFluid { .. })
    });
    // The base models are clean.
    assert!(issues_of(he_into_n2(0.01, 0.1)).is_empty());
    assert!(issues_of(he_into_n2o(6e6, 0.002)).is_empty());
}

#[test]
fn a_mixture_model_round_trips_through_the_fn_text() {
    use openflume_core::text::{parse_text, serialize_text};
    let config = cfg(he_into_n2(0.01, 0.1));
    let parsed = parse_text(&serialize_text(&config));
    assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
    let doc = parsed.document.unwrap();
    assert_eq!(doc.fluids, config.fluids);
    assert_eq!(doc.nodes[1].mass_fractions, config.nodes[1].mass_fractions);
}
