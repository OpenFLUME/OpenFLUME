//! Heated pipe, heat exchanger and nozzle at `realMixture` nodes: each reads
//! its stream through the composition adapter at the node's mass fractions
//! (`fluids::MixtureAtComposition`).  Every fluid is on HEOS.

mod support;

use std::sync::Arc;

use openflume_core::components::{DropContext, Nozzle};
use openflume_core::fluids::{DaltonMixture, FluidModel, FluidModelExt, RealFluid};
use openflume_core::math::DetMath;
use openflume_core::schema::{NetworkConfig, SteadyResult};
use openflume_core::solver::{
    ProbeOptions, SolveStepOptions, SolverContext, StepState, build_solver_context,
    create_initial_state, probe_jacobians, solve_state_step,
};
use openflume_core::validate::{ValidationIssue, validate_network_issues};
use serde_json::{Value, json};
use support::solve::{cfg, steady, transient};

fn heos(name: &str) -> Value {
    json!({ "model": "realFluid", "params": { "fluidName": name, "backend": "heos" } })
}

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs()
}

/// The He–N₂ mixture of the fixtures, in component order (He, N₂).
fn he_n2() -> Arc<DaltonMixture> {
    Arc::new(DaltonMixture::new(&["Helium", "Nitrogen"]).unwrap())
}

/// A mixture node's fluid and composition fields for helium mass fraction
/// `y_he`.
fn gas(y_he: f64) -> Value {
    json!({ "fluid": "gas", "massFractions": { "he": y_he, "n2": 1.0 - y_he } })
}

fn node(id: &str, kind: &str, p: f64, t: f64, fluid: Value) -> Value {
    let mut n = json!({ "id": id, "type": kind, "pressure": p, "temperature": t });
    if kind == "internal" {
        n["volume"] = json!(1e-3);
    }
    for (k, v) in fluid.as_object().unwrap() {
        n[k] = v.clone();
    }
    n
}

fn model(mode: &str, nodes: Vec<Value>, branches: Value) -> Value {
    json!({
        "settings": { "mode": mode, "dt": 0.01, "endTime": 0.05, "tolerance": 1e-10, "maxIterations": 200 },
        "fluid": heos("Nitrogen"),
        "fluids": {
            "he": heos("Helium"),
            "n2": heos("Nitrogen"),
            "gas": { "model": "realMixture", "params": { "components": ["he", "n2"] } }
        },
        "nodes": nodes,
        "branches": branches
    })
}

/// The same network with every mixture node turned into a pure nitrogen
/// node (the default fluid): the pure limit of a model whose mixture nodes
/// all hold Y_He = 0.
fn pure_nitrogen(mut m: Value) -> Value {
    m.as_object_mut().unwrap().remove("fluids");
    for n in m["nodes"].as_array_mut().unwrap() {
        let o = n.as_object_mut().unwrap();
        o.remove("fluid");
        o.remove("massFractions");
    }
    m
}

/// Steady: a He–N₂ stream from 2 bar, 300 K through a heated pipe (wall at
/// 400 K) into a node vented through an orifice to 1 bar.
fn heated_pipe(y_he: f64) -> Value {
    model(
        "steady",
        vec![
            node("inlet", "boundary", 2e5, 300.0, gas(y_he)),
            node("mid", "internal", 1.5e5, 350.0, gas(y_he)),
            node("out", "boundary", 1e5, 300.0, gas(y_he)),
        ],
        json!([
            { "id": "hp", "from": "inlet", "to": "mid", "component": { "type": "heatedPipe",
              "length": 1.0, "diameter": 0.01, "roughness": 1e-6, "ua": 2.0, "wallTemperature": 400.0 } },
            { "id": "vent", "from": "mid", "to": "out", "component": { "type": "orifice", "area": 2e-5, "cd": 0.6 } }
        ]),
    )
}

#[test]
fn a_heated_pipe_heats_a_mixture_stream_by_its_own_specific_heat() {
    let y_he = 0.2;
    let r = steady(&cfg(heated_pipe(y_he)));
    assert!(r.converged);
    let mdot = r.branches["hp"].mdot;
    let n = &r.nodes["mid"];
    // Reference: a single stream keeps its composition, 1e-9 absolute.
    assert!((n.mass_fractions.as_ref().unwrap()["he"] - y_he).abs() < 1e-9);
    // Reference: the heated pipe's ε-NTU law on the inlet state,
    // Q = ṁ c_p (1 − e^{−UA/(ṁ c_p)}) (T_w − T_in), with c_p of the Dalton
    // mixture at the inlet (P, T); and the steady energy balance
    // ṁ (h_mid − h_in) = Q.  Tolerance 1e-9 relative of Q (the solve's
    // tolerance is 1e-10).
    let mix = he_n2();
    let inlet = mix
        .state_pt(2e5, 300.0, &[y_he, 1.0 - y_he], false)
        .unwrap();
    let cp = inlet.cp.unwrap();
    let q = mdot * cp * (1.0 - (-2.0 / (mdot * cp)).dexp()) * (400.0 - 300.0);
    let q_balance = mdot * (n.properties.enthalpy.unwrap() - inlet.h);
    assert!(rel(q_balance, q) < 1e-9, "ṁΔh {q_balance} vs ε-NTU {q}");
    let c = r.energy_closure.as_ref().unwrap();
    assert!(c.worst_node_relative < 1e-9, "{c:?}");
}

/// Compare the nodes and branches of two steady results: P, T and ρ to
/// `tol` relative; ṁ to the steady convergence bar, whose mass rows are
/// absolute \[kg/s\] at `settings.tolerance` (1e-10): each solve's ṁ is
/// within that of its root, so the two differ by at most 2e-10 kg/s.
fn assert_same_steady(a: &SteadyResult, b: &SteadyResult, tol: f64) {
    for (id, na) in &a.nodes {
        let nb = &b.nodes[id];
        assert!(rel(na.pressure, nb.pressure) < tol, "P at {id}");
        assert!(rel(na.temperature, nb.temperature) < tol, "T at {id}");
        assert!(rel(na.density, nb.density) < tol, "ρ at {id}");
    }
    for (id, ba) in &a.branches {
        let mb = b.branches[id].mdot;
        assert!(
            (ba.mdot - mb).abs() <= 2e-10,
            "ṁ at {id}: {} vs {mb}",
            ba.mdot
        );
    }
}

#[test]
fn a_heated_pipe_of_pure_nitrogen_as_a_mixture_matches_the_pure_fluid() {
    // Reference: the same network on pure HEOS nitrogen.  Tolerance 1e-9
    // relative in P, T and ρ: the Dalton state at Y = (0, 1) is nitrogen's
    // own HEOS state, reached through the mixture flash (converged to 1e-13)
    // instead of the pure one; ṁ to the steady bar (`assert_same_steady`).
    let m = heated_pipe(0.0);
    let rm = steady(&cfg(m.clone()));
    let rp = steady(&cfg(pure_nitrogen(m)));
    assert!(rm.converged && rp.converged);
    assert_same_steady(&rm, &rp, 1e-9);
}

/// Steady counterflow exchanger: a hot He–N₂ stream (flowSource 4 g/s from
/// 3 bar, 400 K) gives heat to a cold nitrogen stream (5 g/s from 2 bar,
/// 300 K).  `segments` = 0 is the lumped mode.
fn exchanger(y_he: f64, segments: u32) -> Value {
    let mut hx = json!({ "type": "heatExchanger", "otherBranch": "cx", "arrangement": "counterflow",
                         "ua": 5.0, "k": 1.0, "area": 1e-4 });
    if segments > 0 {
        hx["segments"] = json!(segments);
    }
    let n2 = json!({ "fluid": "n2" });
    model(
        "steady",
        vec![
            node("hin", "boundary", 3e5, 400.0, gas(y_he)),
            node("a", "internal", 2.5e5, 400.0, gas(y_he)),
            node("b", "internal", 2.0e5, 350.0, gas(y_he)),
            node("hout", "boundary", 1e5, 300.0, gas(y_he)),
            node("cin", "boundary", 2e5, 300.0, n2.clone()),
            node("d", "internal", 1.9e5, 320.0, n2.clone()),
            node("cout", "boundary", 1e5, 300.0, n2),
        ],
        json!([
            { "id": "h0", "from": "hin", "to": "a", "component": { "type": "flowSource", "massFlow": 4e-3 } },
            { "id": "hx", "from": "a", "to": "b", "component": hx },
            { "id": "h2", "from": "b", "to": "hout", "component": { "type": "pipe", "length": 1.0, "diameter": 0.01, "roughness": 1e-6 } },
            { "id": "cx", "from": "cin", "to": "d", "component": { "type": "pipe", "length": 1.0, "diameter": 0.01, "roughness": 1e-6 } },
            { "id": "c2", "from": "d", "to": "cout", "component": { "type": "flowSource", "massFlow": 5e-3 } }
        ]),
    )
}

/// Both streams' steady energy balances against the exchanger's reported
/// heat rate into the mixture stream, 1e-9 relative of the duty.
fn assert_exchanger_closes(r: &SteadyResult) -> f64 {
    let q_this = r.heat_exchangers.as_ref().unwrap()["hx"].this_heat_rate;
    let h = |id: &str| r.nodes[id].properties.enthalpy.unwrap();
    let hot = r.branches["hx"].mdot * (h("b") - h("a"));
    let n2 = RealFluid::new("Nitrogen").unwrap();
    let cold = r.branches["cx"].mdot * (h("d") - n2.enthalpy(2e5, 300.0).unwrap());
    assert!(q_this < 0.0, "the mixture stream is the hot one");
    assert!(rel(hot, q_this) < 1e-9, "hot ṁΔh {hot} vs Q {q_this}");
    assert!(rel(cold, -q_this) < 1e-9, "cold ṁΔh {cold} vs −Q {q_this}");
    q_this
}

#[test]
fn a_lumped_exchanger_with_a_mixture_stream_follows_counterflow_effectiveness() {
    let y_he = 0.2;
    let r = steady(&cfg(exchanger(y_he, 0)));
    assert!(r.converged);
    let q_this = assert_exchanger_closes(&r);
    assert!((r.nodes["b"].mass_fractions.as_ref().unwrap()["he"] - y_he).abs() < 1e-9);
    // Reference: counterflow ε(NTU, C_r) of Incropera, DeWitt, Bergman &
    // Lavine, Fundamentals of Heat and Mass Transfer, 6th ed. (2007),
    // Table 11.3, with C = ṁ c_p at each stream's inlet: the Dalton mixture
    // at node a, pure HEOS nitrogen at the cold boundary.  Tolerance 1e-9
    // relative (the same closed form on c_p read through two code paths that
    // agree to the flash tolerance).
    let a = &r.nodes["a"];
    let mix = he_n2();
    let cp_h = mix
        .state_pt(a.pressure, a.temperature, &[y_he, 1.0 - y_he], false)
        .unwrap()
        .cp
        .unwrap();
    let cp_c = RealFluid::new("Nitrogen")
        .unwrap()
        .state_pt(2e5, 300.0)
        .unwrap()
        .cp;
    let (c_h, c_c) = (4e-3 * cp_h, 5e-3 * cp_c);
    let (c_min, c_max) = (c_h.min(c_c), c_h.max(c_c));
    let (ntu, cr) = (5.0 / c_min, c_min / c_max);
    let e = |x: f64| x.dexp();
    let eps = (1.0 - e(-ntu * (1.0 - cr))) / (1.0 - cr * e(-ntu * (1.0 - cr)));
    let q = eps * c_min * (300.0 - a.temperature);
    assert!(rel(q_this, q) < 1e-9, "Q {q_this} vs ε-NTU {q}");
}

#[test]
fn a_segmented_exchanger_with_a_mixture_stream_closes_both_balances() {
    let r = steady(&cfg(exchanger(0.2, 8)));
    assert!(r.converged);
    assert_exchanger_closes(&r);
}

#[test]
fn an_exchanger_with_a_pure_nitrogen_mixture_stream_matches_the_pure_fluid() {
    // Reference and tolerance as for the heated pipe's pure limit.
    for segments in [0, 8] {
        let m = exchanger(0.0, segments);
        let rm = steady(&cfg(m.clone()));
        let rp = steady(&cfg(pure_nitrogen(m)));
        assert!(rm.converged && rp.converged);
        assert_same_steady(&rm, &rp, 1e-9);
        let (qm, qp) = (
            rm.heat_exchangers.as_ref().unwrap()["hx"].duty,
            rp.heat_exchangers.as_ref().unwrap()["hx"].duty,
        );
        assert!(rel(qm, qp) < 1e-9, "segments {segments}: {qm} vs {qp}");
    }
}

/// A transient He fill and nozzle blowdown: helium from 20 bar through an
/// orifice into a 1 L tank of He–N₂ at 10 bar, 300 K, which exhausts
/// through a nozzle to 1 bar of nitrogen.
fn nozzle_tank() -> Value {
    let mut m = model(
        "transient",
        vec![
            node("supply", "boundary", 2e6, 300.0, json!({ "fluid": "he" })),
            node("tank", "internal", 1e6, 300.0, gas(0.1)),
            node("ambient", "boundary", 1e5, 300.0, json!({ "fluid": "n2" })),
        ],
        json!([
            { "id": "fill", "from": "supply", "to": "tank", "component": { "type": "orifice", "area": 2e-6, "cd": 0.6 } },
            { "id": "nozzle", "from": "tank", "to": "ambient",
              "component": { "type": "nozzle", "throatArea": 1e-6, "areaRatio": 4.0 } }
        ]),
    );
    m["settings"]["endTime"] = json!(0.3);
    m
}

#[test]
fn a_nozzle_expands_the_chamber_mixture_at_its_current_composition() {
    let r = transient(&cfg(nozzle_tank()));
    assert!(r.converged);
    let n = &r.nodes["tank"];
    let y = &n.mass_fractions.as_ref().unwrap()["he"];
    assert!(
        y.last().unwrap() > &(y[0] + 0.01),
        "the fill changes the composition"
    );
    // Reference: the nozzle law itself (`Nozzle::real_mass_flow`, the
    // isentropic expansion of Sutton & Biblarz ch. 3 along the chamber's
    // isentrope) on the Dalton adapter at each published (P, h, Y).  It
    // catches a closure read at any other composition (the initial one
    // differs by ≥ 0.01 in Y_He by the end).  Tolerance 1e-9 relative: the
    // same function at the published state, which the step solved to 1e-10.
    let mix = he_n2();
    let nozzle = Nozzle {
        throat_area: 1e-6,
        area_ratio: 4.0,
        discharge_coefficient: 1.0,
        thrust_efficiency: 1.0,
    };
    let h = n.properties.enthalpy.as_ref().unwrap();
    for k in 1..r.times.len() {
        let fluid = mix.at_composition(&[y[k], 1.0 - y[k]]).unwrap();
        let law = nozzle
            .real_mass_flow(&fluid as &dyn FluidModel, n.pressure[k], h[k], 1e5)
            .unwrap();
        let mdot = r.branches["nozzle"].mdot[k];
        assert!(rel(mdot, law) < 1e-9, "step {k}: ṁ {mdot} vs law {law}");
    }
}

#[test]
fn a_nozzle_fed_by_a_pure_nitrogen_mixture_chamber_matches_the_pure_fluid() {
    // Steady: a chamber boundary at 10 bar, 300 K.  Reference: the same
    // nozzle on pure HEOS nitrogen (the chamber state is nitrogen's own HEOS
    // state through the mixture's flash, and the exit search starts from
    // nitrogen's own lowest valid pressure).
    let m = model(
        "steady",
        vec![
            node("chamber", "boundary", 1e6, 300.0, gas(0.0)),
            node("ambient", "boundary", 1e5, 300.0, json!({ "fluid": "n2" })),
        ],
        json!([
            { "id": "nozzle", "from": "chamber", "to": "ambient",
              "component": { "type": "nozzle", "throatArea": 1e-6, "areaRatio": 4.0 } }
        ]),
    );
    let mut pure = pure_nitrogen(m.clone());
    pure["nodes"][1].as_object_mut().unwrap().remove("fluid");
    let rm = steady(&cfg(m));
    let rp = steady(&cfg(pure));
    assert!(rm.converged && rp.converged);
    let (bm, bp) = (&rm.branches["nozzle"], &rp.branches["nozzle"]);
    // ṁ to the steady bar of the mass rows (2e-10 kg/s, see
    // `assert_same_steady`), thrust ∝ ṁ to the same share plus 1e-9.
    assert!(
        (bm.mdot - bp.mdot).abs() <= 2e-10,
        "{} vs {}",
        bm.mdot,
        bp.mdot
    );
    let thrust =
        |b: &openflume_core::schema::SteadyBranchResult| b.nozzle.as_ref().unwrap().thrust.unwrap();
    assert!(rel(thrust(bm), thrust(bp)) < 2e-10 / bp.mdot + 1e-9);
}

/// Advance `steps` fixed steps of the model's dt from the initial state.
fn advance(config: &NetworkConfig, steps: usize) -> (SolverContext, StepState) {
    let dt = config.settings.dt.unwrap();
    let mut ctx = build_solver_context(config).unwrap();
    let mut state = create_initial_state(&ctx, config).unwrap();
    for k in 1..=steps {
        let prev = state.clone();
        let mut o = SolveStepOptions::new(config.settings.tolerance, 200, 1.0);
        o.dt = Some(dt);
        o.t = Some(dt * k as f64);
        o.prev_state = Some(&prev);
        assert!(
            solve_state_step(&mut ctx, &mut state, &mut o)
                .unwrap()
                .converged()
        );
    }
    (ctx, state)
}

/// First-principles bound on the frozen-viscosity gap of the momentum rows,
/// as `analytic_jacobian.rs` computes it: the analytic path holds μ fixed
/// (μ.d ≡ 0), dropping (∂ΔP/∂μ)(∂μ/∂x_k) for the P, h and Y columns of the
/// branch's internal upstream node.  ∂ΔP/∂μ from the component at the
/// upstream ρ and μ (central, ±1e-4 μ); ∂μ/∂x_k by central differences of
/// Wilke's μ of the Dalton state (±1e-4 P, ±1e-4 h, ±1e-6 Y), or of pure
/// HEOS nitrogen.
fn mu_bounds(ctx: &SolverContext, x: &[f64]) -> Vec<Vec<f64>> {
    let n = x.len();
    let (n_int, n_branch) = (ctx.n_int, ctx.n_branch);
    let h0 = n_int + n_branch;
    let mix = he_n2();
    let n2 = RealFluid::new("Nitrogen").unwrap();
    let mut y_col = vec![None; n_int];
    let mut next = h0 + n_int;
    for (ui, &nd) in ctx.internal_nodes.iter().enumerate() {
        if ctx.node_mixture[nd].is_some() {
            y_col[ui] = Some(next);
            next += 1;
        }
    }
    let state = |ui: usize, p: f64, h: f64, y: Option<f64>| -> (f64, f64) {
        match y {
            Some(y) => {
                let st = mix.state_ph(p, h, &[y, 1.0 - y], None, true).unwrap();
                (st.rho, mix.transport(&st).mu.unwrap())
            }
            None => {
                let _ = ui;
                let st = n2.state_ph(p, h).unwrap();
                (st.rho, st.mu)
            }
        }
    };
    let mut out = vec![vec![0.0; n]; n];
    for (j, b) in ctx.branches.iter().enumerate() {
        let mdot = x[n_int + j];
        let up = if mdot >= 0.0 { &b.from } else { &b.to };
        let Some(ui) = ctx.internal_index(up) else {
            continue;
        };
        let (p, h) = (x[ui], x[h0 + ui]);
        let y = y_col[ui].map(|c| x[c]);
        let (rho, mu) = state(ui, p, h, y);
        let d_mu = mu * 1e-4;
        let dctx = DropContext::default();
        let dd_dmu = (b
            .component
            .pressure_drop(mdot, rho, mu + d_mu, &dctx)
            .unwrap()
            - b.component
                .pressure_drop(mdot, rho, mu - d_mu, &dctx)
                .unwrap())
            / (2.0 * d_mu);
        let (dp, dh) = (p * 1e-4, h.abs() * 1e-4);
        let dmu_dp = (state(ui, p + dp, h, y).1 - state(ui, p - dp, h, y).1) / (2.0 * dp);
        let dmu_dh = (state(ui, p, h + dh, y).1 - state(ui, p, h - dh, y).1) / (2.0 * dh);
        out[n_int + j][ui] = (dd_dmu * dmu_dp).abs();
        out[n_int + j][h0 + ui] = (dd_dmu * dmu_dh).abs();
        if let (Some(c), Some(y)) = (y_col[ui], y) {
            let dy = 1e-6;
            let dmu_dy =
                (state(ui, p, h, Some(y + dy)).1 - state(ui, p, h, Some(y - dy)).1) / (2.0 * dy);
            out[n_int + j][c] = (dd_dmu * dmu_dy).abs();
        }
    }
    out
}

/// The hybrid (analytic + FD-patched) Jacobian against the pure FD one,
/// entry by entry as in `real_mixture_network.rs`: tol =
/// max(1e-9·rowScale, REL·max(|hybrid|, |fd|), 1.5·μ-bound), REL = 1e-4,
/// except the h column of a pure real-fluid node, whose FD step is 1 % of h
/// with ≈1 % truncation: 5e-2 there, the class of `analytic_jacobian.rs`,
/// whose margin of 1.5 on the frozen-μ bound ([`mu_bounds`]) is used too.
fn assert_jacobians_agree(config: &NetworkConfig, steps: usize) {
    let (ctx, state) = advance(config, steps);
    let prev = state.clone();
    let dt = config.settings.dt.unwrap();
    let p = probe_jacobians(
        &ctx,
        &state,
        ProbeOptions {
            dt: Some(dt),
            t: Some(dt),
            prev_state: Some(&prev),
        },
        None,
    )
    .unwrap();
    let n = p.x.len();
    // Layout: P per internal node, ṁ per branch, h per internal node (in
    // internal-node order), then one mass fraction per mixture node.
    let n_mix = ctx
        .internal_nodes
        .iter()
        .filter(|&&nd| ctx.node_mixture[nd].is_some())
        .count();
    assert_eq!(n, 2 * ctx.n_int + ctx.n_branch + n_mix);
    let h0 = ctx.n_int + ctx.n_branch;
    let pure_h = |k: usize| {
        k >= h0 && k < h0 + ctx.n_int && ctx.node_mixture[ctx.internal_nodes[k - h0]].is_none()
    };
    let mu_b = mu_bounds(&ctx, &p.x);
    for i in 0..n {
        let row_scale = (0..n)
            .map(|k| p.hybrid[i][k].abs().max(p.fd[i][k].abs()))
            .fold(0.0, f64::max);
        for k in 0..n {
            let rel_tol = if pure_h(k) { 5e-2 } else { 1e-4 };
            let (a, b) = (p.hybrid[i][k], p.fd[i][k]);
            let tol = (1e-9 * row_scale)
                .max(rel_tol * a.abs().max(b.abs()))
                .max(1.5 * mu_b[i][k]);
            assert!(
                (a - b).abs() <= tol,
                "J[{i}][{k}]: hybrid {a:e} vs fd {b:e} (tol {tol:e})"
            );
        }
    }
}

fn transient_of(mut m: Value) -> NetworkConfig {
    m["settings"]["mode"] = json!("transient");
    cfg(m)
}

#[test]
fn the_hybrid_jacobian_matches_finite_differences_with_heated_pipes_exchangers_and_nozzles() {
    assert_jacobians_agree(&transient_of(heated_pipe(0.2)), 2);
    assert_jacobians_agree(&transient_of(exchanger(0.2, 0)), 2);
    assert_jacobians_agree(&transient_of(exchanger(0.2, 8)), 2);
    assert_jacobians_agree(&cfg(nozzle_tank()), 2);
}

#[test]
fn a_boiling_model_on_a_heated_pipe_at_a_mixture_node_is_refused() {
    let mut m = heated_pipe(0.2);
    m["branches"][0]["component"]["boilingModel"] = json!("miropolskii");
    let issues = validate_network_issues(&cfg(m));
    assert!(
        issues
            .iter()
            .any(|i| matches!(i, ValidationIssue::MixtureBoilingModel { .. })),
        "{issues:?}"
    );
    for m in [heated_pipe(0.2), exchanger(0.2, 8), nozzle_tank()] {
        assert!(validate_network_issues(&cfg(m)).is_empty());
    }
}
