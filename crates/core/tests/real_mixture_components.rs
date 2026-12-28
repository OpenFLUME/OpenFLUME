//! Heated pipe, heat exchanger and nozzle at `realMixture` nodes: each reads
//! its stream through the composition adapter at the node's mass fractions
//! (`fluids::MixtureAtComposition`).  Every fluid is on HEOS.

mod support;

use std::sync::Arc;

use openflume_core::components::heated_pipe::miropolskii_pipe_h_stub;
use openflume_core::components::isentrope::{Isentrope, hem_mass_flux, search_floor};
use openflume_core::components::{BranchComponent, DropContext, HeatedPipe, Nozzle, SharedFluid};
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
/// Wilke's μ of the Dalton state (±1e-4 P, ±1e-4 h, ±1e-6 Y, forward at
/// Y < 1e-6), or of pure
/// HEOS nitrogen.
fn mu_bounds(ctx: &SolverContext, x: &[f64]) -> Vec<Vec<f64>> {
    let n = x.len();
    let (n_int, n_branch) = (ctx.n_int, ctx.n_branch);
    let h0 = n_int + n_branch;
    let mix = he_n2();
    let n2 = RealFluid::new("Nitrogen").unwrap();
    // A mixture node's Y_He column, when helium is present; a mixture
    // without helium is at Y_He = 0 exactly, with no column.
    let mut y_col = vec![None; n_int];
    let mut is_mix = vec![false; n_int];
    let mut next = h0 + n_int;
    for (ui, &nd) in ctx.internal_nodes.iter().enumerate() {
        if let Some(m) = ctx.node_mixture[nd] {
            is_mix[ui] = true;
            if ctx.mixtures[m].present.len() == 2 {
                y_col[ui] = Some(next);
                next += 1;
            }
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
        let y = match y_col[ui] {
            Some(c) => Some(x[c]),
            None => is_mix[ui].then_some(0.0),
        };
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
            // One-sided at a node that holds (nearly) no helium.
            let dy = 1e-6;
            let lo = if y >= dy { y - dy } else { y };
            let dmu_dy =
                (state(ui, p, h, Some(y + dy)).1 - state(ui, p, h, Some(lo)).1) / (y + dy - lo);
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
    assert_jacobians_agree_at(config, steps, |_, _| Vec::new());
}

/// [`assert_jacobians_agree`] at the advanced state's vector as `edit`
/// changes it.  The columns `edit` returns, with a step, are mixture
/// columns inside a dome, where ρ curves enough that the kernel's one-sided
/// step misses the slope (in h, ρ = 1/(v_f + (h − h_f) v_fg/h_fg): Δv/v ≈
/// 1e-3 at 100 J/kg): their reference is the central difference of the
/// residual at ± the step, whose truncation is the square of that, inside
/// REL.
fn assert_jacobians_agree_at(
    config: &NetworkConfig,
    steps: usize,
    edit: impl Fn(&SolverContext, &mut Vec<f64>) -> Vec<(usize, f64)>,
) {
    let (ctx, state) = advance(config, steps);
    let prev = state.clone();
    let dt = config.settings.dt.unwrap();
    let options = ProbeOptions {
        dt: Some(dt),
        t: Some(dt),
        prev_state: Some(&prev),
    };
    let mut x = probe_jacobians(&ctx, &state, options, None).unwrap().x;
    let central = edit(&ctx, &mut x);
    let mut p = probe_jacobians(&ctx, &state, options, Some(&x)).unwrap();
    let n = p.x.len();
    let residual = |xk: &[f64]| {
        probe_jacobians(&ctx, &state, options, Some(xk))
            .unwrap()
            .r0
            .unwrap()
    };
    for &(k, dh) in &central {
        let (mut xp, mut xm) = (x.clone(), x.clone());
        xp[k] += dh;
        xm[k] -= dh;
        let (rp, rm) = (residual(&xp), residual(&xm));
        for i in 0..n {
            p.fd[i][k] = (rp[i] - rm[i]) / (2.0 * dh);
        }
    }
    // Layout: P per internal node, ṁ per branch, h per internal node (in
    // internal-node order), then the mass fractions of each mixture node:
    // one fewer than its mixture's present components (none for a stream
    // of nitrogen alone, whose helium is absent).
    let n_mix: usize = ctx
        .internal_nodes
        .iter()
        .filter_map(|&nd| ctx.node_mixture[nd])
        .map(|m| ctx.mixtures[m].present.len() - 1)
        .sum();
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

/// Steady: saturated nitrogen (2.2 bar, quality 0.5, a pure `n2` boundary)
/// fed through a pipe into a mixture node that holds no helium, so its
/// stream lies inside nitrogen's dome; a heated pipe (UA = 2 W/K, wall at
/// 120 K) takes it to a second mixture node, drawn off at 1.2 g/s by a flow
/// source.
fn dome_heated_pipe() -> Value {
    let mut inlet = node("inlet", "boundary", 2.2e5, 0.0, json!({ "fluid": "n2" }));
    inlet.as_object_mut().unwrap().remove("temperature");
    inlet["quality"] = json!(0.5);
    model(
        "steady",
        vec![
            inlet,
            node("sat", "internal", 2.1e5, 90.0, gas(0.0)),
            node("mid", "internal", 2.0e5, 90.0, gas(0.0)),
            node("out", "boundary", 1e5, 300.0, gas(0.0)),
        ],
        json!([
            { "id": "feed", "from": "inlet", "to": "sat", "component": { "type": "pipe",
              "length": 1.0, "diameter": 0.01, "roughness": 1e-6 } },
            { "id": "hp", "from": "sat", "to": "mid", "component": { "type": "heatedPipe",
              "length": 1.0, "diameter": 0.01, "roughness": 1e-6, "ua": 2.0, "wallTemperature": 120.0 } },
            { "id": "vent", "from": "mid", "to": "out", "component": { "type": "flowSource", "massFlow": 1.2e-3 } }
        ]),
    )
}

#[test]
fn a_heated_pipe_fed_inside_the_dome_of_a_mixture_component_transfers_ua_times_the_wall_difference()
{
    let r = steady(&cfg(dome_heated_pipe()));
    assert!(r.converged);
    let (sat, mid) = (&r.nodes["sat"], &r.nodes["mid"]);
    assert_eq!(sat.mass_fractions.as_ref().unwrap()["he"], 0.0);
    // Reference: nitrogen's saturation temperature at the node pressure
    // (pure HEOS); 1e-12 relative, the Dalton state at Y = (0, 1) being
    // nitrogen's own two-phase HEOS state.
    let n2 = RealFluid::new("Nitrogen").unwrap();
    let t_sat = n2.saturation_temperature(sat.pressure).unwrap();
    assert!(
        rel(sat.temperature, t_sat) < 1e-12,
        "{} vs {t_sat}",
        sat.temperature
    );
    // Reference: the c_p → ∞ limit of the ε-NTU law, Q = UA (T_w − T_sat),
    // against the steady energy balance ṁ (h_mid − h_sat).  Tolerance 1e-9
    // relative of Q (the solve's tolerance is 1e-10).
    let q = 2.0 * (120.0 - t_sat);
    let mdot = r.branches["hp"].mdot;
    let dh = mid.properties.enthalpy.unwrap() - sat.properties.enthalpy.unwrap();
    assert!(rel(mdot * dh, q) < 1e-9, "ṁΔh {} vs UA·ΔT {q}", mdot * dh);
    // The heat changes the quality: the outlet stays at saturation, 1e-12.
    let t_sat_mid = n2.saturation_temperature(mid.pressure).unwrap();
    assert!(rel(mid.temperature, t_sat_mid) < 1e-12);
    let c = r.energy_closure.as_ref().unwrap();
    assert!(c.worst_node_relative < 1e-9, "{c:?}");
}

#[test]
fn a_heated_pipe_fed_inside_the_dome_of_a_pure_nitrogen_mixture_matches_the_pure_fluid() {
    // Reference: the same network on pure HEOS nitrogen, whose heated pipe
    // takes UA (T_w − T_sat) in its dome.  Tolerances of
    // `assert_same_steady`, as the single-phase pure limit.
    let m = dome_heated_pipe();
    let rm = steady(&cfg(m.clone()));
    let rp = steady(&cfg(pure_nitrogen(m)));
    assert!(rm.converged && rp.converged);
    assert_same_steady(&rm, &rp, 1e-9);
    let h = |r: &SteadyResult| r.nodes["mid"].properties.enthalpy.unwrap();
    assert!(rel(h(&rm), h(&rp)) < 1e-9, "{} vs {}", h(&rm), h(&rp));
}

#[test]
fn the_heat_into_nitrogen_fog_tends_to_ua_times_the_wall_difference_as_helium_vanishes() {
    // A heated pipe (UA = 2 W/K, wall at 120 K) fed 10 g/s of He–N₂ at
    // 2 bar and the enthalpy of saturated nitrogen at quality 0.5.  With
    // helium present the nitrogen is fog, a two-phase state that publishes
    // no c_p, as nitrogen inside its dome at Y_He = 0.
    let n2 = RealFluid::new("Nitrogen").unwrap();
    let (p, mdot, ua, t_w) = (2e5, 0.01, 2.0, 120.0);
    let h = n2.enthalpy_pq(p, 0.5).unwrap();
    let hp = HeatedPipe::new(
        1.0,
        0.01,
        1e-6,
        0.0,
        ua,
        t_w,
        None,
        None,
        miropolskii_pipe_h_stub,
    );
    let mix = he_n2();
    let heat = |y_he: f64| {
        let f: SharedFluid = Arc::new(mix.at_composition(&[y_he, 1.0 - y_he]).unwrap());
        let ph = f.state_ph(p, h).unwrap();
        let q = hp
            .branch_heat(mdot, ph.t, ph.cp.unwrap_or(0.0), Some(&f), Some(p), Some(h))
            .unwrap();
        (q, ph.cp)
    };
    // Reference: Q = UA (T_w − T_sat) with T_sat of pure HEOS nitrogen,
    // 1e-12 relative.
    let (q0, cp0) = heat(0.0);
    assert!(cp0.is_none());
    let q_limit = ua * (t_w - n2.saturation_temperature(p).unwrap());
    assert!(rel(q0, q_limit) < 1e-12, "{q0} vs {q_limit}");
    // Continuity in composition.  To first order in Y_He, helium's partial
    // pressure p_He = Y_He ρ R_He T ≈ 2.9e6 Pa · Y_He (ρ ≈ 16.6 kg/m³ at
    // quality 0.5) lowers nitrogen's saturation temperature by
    // (dT_sat/dP) p_He, with dT_sat/dP ≈ T v_fg/h_fg ≈ 5.0e-5 K/Pa
    // (Clausius–Clapeyron): T_w − T rises by 145 K·Y_He, Q by 4.0 Y_He
    // relative.  Along the pipe T rises on the chord of the mixture's
    // bubble and dew edges, c_p,d = Δh/ΔT ≈ 23.5 J/(kg·K)/Y_He, which takes
    // back N/2 = UA/(2 ṁ c_p,d) ≈ 4.3 Y_He.  Bound: |Q/Q₀ − 1| < 5 Y_He.
    for y_he in [1e-3, 1e-4, 1e-5, 1e-6] {
        let (q, cp) = heat(y_he);
        assert!(cp.is_none(), "Y_He {y_he}");
        assert!(rel(q, q0) < 5.0 * y_he, "Y_He {y_he}: {q} vs {q0}");
    }
}

#[test]
fn the_hybrid_jacobian_matches_finite_differences_with_a_heated_pipe_fed_inside_a_dome() {
    // Both mixture nodes moved into nitrogen's dome at their pressures
    // (quality 0.5 and 0.8 of pure HEOS nitrogen).
    let n2 = RealFluid::new("Nitrogen").unwrap();
    assert_jacobians_agree_at(&transient_of(dome_heated_pipe()), 2, |ctx, x| {
        let h0 = ctx.n_int + ctx.n_branch;
        [("sat", 0.5), ("mid", 0.8)]
            .into_iter()
            .map(|(id, q)| {
                let i = ctx.internal_index(id).unwrap();
                x[h0 + i] = n2.enthalpy_pq(x[i], q).unwrap();
                (h0 + i, 100.0)
            })
            .collect()
    });
}

/// Steady: saturated nitrogen (2.2 bar, quality 0.5, a pure `n2` boundary)
/// fed through a pipe into a mixture node that holds no helium, vented
/// through `restriction` to a mixture boundary at `p_out`: the vent's
/// upstream state lies inside nitrogen's dome.
fn dome_restriction(restriction: Value, p_out: f64) -> Value {
    let mut inlet = node("inlet", "boundary", 2.2e5, 0.0, json!({ "fluid": "n2" }));
    inlet.as_object_mut().unwrap().remove("temperature");
    inlet["quality"] = json!(0.5);
    model(
        "steady",
        vec![
            inlet,
            node("sat", "internal", 2.1e5, 90.0, gas(0.0)),
            node("out", "boundary", p_out, 300.0, gas(0.0)),
        ],
        json!([
            { "id": "feed", "from": "inlet", "to": "sat", "component": { "type": "pipe",
              "length": 1.0, "diameter": 0.01, "roughness": 1e-6 } },
            { "id": "vent", "from": "sat", "to": "out", "component": restriction }
        ]),
    )
}

fn orifice() -> Value {
    json!({ "type": "orifice", "area": 2e-6, "cd": 0.6 })
}

fn valve() -> Value {
    json!({ "type": "valve", "area": 4e-6, "cd": 0.6, "position": 0.5 })
}

/// The homogeneous-equilibrium flux of `fluid` from `(p, h)` into `p_out`
/// and the critical pressure p* of its isentrope.
fn hem(fluid: &dyn FluidModel, p: f64, h: f64, p_out: f64) -> (f64, f64) {
    let g = hem_mass_flux(fluid, p, h, p_out).unwrap();
    let ise = Isentrope::new(fluid, p, h).unwrap();
    let (p_star, _) = ise.critical(search_floor(fluid, 1.0)).unwrap();
    (g, p_star)
}

#[test]
fn the_homogeneous_equilibrium_flux_of_a_pure_nitrogen_mixture_is_the_pure_fluids() {
    // Reference: the HEM flux of pure HEOS nitrogen (Dyer et al., AIAA
    // 2007-5702, eq. 29) from saturated nitrogen at 2.2 bar, quality 0.2
    // and 0.5.  Tolerance 1e-9 relative: the Dalton state at Y = (0, 1) is
    // nitrogen's own HEOS state through flashes converged to 1e-13, and the
    // golden-section search's flux error is of the order of the square of
    // its 1e-9 width.  1.0 bar is below p* (choked), 2.0 bar above it.
    let n2 = RealFluid::new("Nitrogen").unwrap();
    let mix = he_n2();
    let fluid = mix.at_composition(&[0.0, 1.0]).unwrap();
    let p = 2.2e5;
    for q in [0.2, 0.5] {
        let h = n2.enthalpy_pq(p, q).unwrap();
        for (p_out, choked) in [(1.0e5, true), (2.0e5, false)] {
            let (g_pure, p_star) = hem(&n2, p, h, p_out);
            let (g_mix, p_star_mix) = hem(&fluid, p, h, p_out);
            assert_eq!(p_out < p_star, choked, "q {q}: p* {p_star} Pa");
            assert!(
                rel(p_star_mix, p_star) < 1e-6,
                "p* {p_star_mix} vs {p_star}"
            );
            assert!(
                rel(g_mix, g_pure) < 1e-9,
                "q {q}, {p_out} Pa: {g_mix} vs {g_pure}"
            );
        }
    }
}

#[test]
fn a_restriction_at_a_two_phase_mixture_node_holding_no_helium_matches_the_pure_fluid() {
    // Reference: the same network on pure HEOS nitrogen, whose restriction
    // takes the homogeneous-equilibrium law at its two-phase node.
    // Tolerances of `assert_same_steady` (ṁ to the 2e-10 kg/s steady bar,
    // 1.3e-7 of the 1.5 g/s flow), and the vent's ṁ against C_d A G(P, h)
    // of the law on pure nitrogen at the mixture node's published state,
    // 1e-9 relative (`the_homogeneous_equilibrium_flux_of_a_pure_nitrogen_mixture_is_the_pure_fluids`).
    // At 1 bar the vent is choked, at 2 bar it is not.
    let n2 = RealFluid::new("Nitrogen").unwrap();
    for (restriction, cd_a) in [(orifice(), 0.6 * 2e-6), (valve(), 0.6 * 4e-6 * 0.5)] {
        for p_out in [1.0e5, 2.0e5] {
            let m = dome_restriction(restriction.clone(), p_out);
            let rm = steady(&cfg(m.clone()));
            let rp = steady(&cfg(pure_nitrogen(m)));
            assert!(rm.converged && rp.converged);
            assert_same_steady(&rm, &rp, 1e-9);
            let sat = &rm.nodes["sat"];
            let h = sat.properties.enthalpy.unwrap();
            let q = rp.nodes["sat"].quality.unwrap();
            assert!(q > 0.0 && q < 1.0, "pure node quality {q}");
            let law = cd_a * hem_mass_flux(&n2, sat.pressure, h, p_out).unwrap();
            let mdot = rm.branches["vent"].mdot;
            assert!(rel(mdot, law) < 1e-9, "{p_out} Pa: ṁ {mdot} vs law {law}");
        }
    }
}

#[test]
fn the_homogeneous_equilibrium_flux_of_nitrogen_fog_tends_to_the_pure_fluids_as_helium_vanishes() {
    // He–N₂ at 2.2 bar and the enthalpy of saturated nitrogen at quality
    // 0.5, expanded into 1 bar (choked) and 2 bar (unchoked).  With helium
    // present the nitrogen is fog in a gas; at Y_He = 0 the state is inside
    // nitrogen's dome.  Reference: the pure HEOS nitrogen flux G₀.  To
    // first order in Y_He the flux moves in proportion to Y_He (the Dalton
    // state is smooth in Y at fixed (P, h) while a component stays inside
    // its dome); the bound is |G/G₀ − 1| < 10 Y_He (measured slopes 4.4 at
    // 1 bar and 4.9 at 2 bar), and the three decades of Y_He must shrink
    // the gap by more than 100.
    let n2 = RealFluid::new("Nitrogen").unwrap();
    let mix = he_n2();
    let p = 2.2e5;
    let h = n2.enthalpy_pq(p, 0.5).unwrap();
    for p_out in [1.0e5, 2.0e5] {
        let g0 = hem_mass_flux(&n2, p, h, p_out).unwrap();
        let mut gaps = Vec::new();
        for y_he in [1e-3, 1e-4, 1e-5, 1e-6] {
            let fluid = mix.at_composition(&[y_he, 1.0 - y_he]).unwrap();
            let st = fluid.state_ph_full(p, h).unwrap();
            assert!(st.0.has_two_phase_component(), "Y_He {y_he}: fog");
            let g = hem_mass_flux(&fluid, p, h, p_out).unwrap();
            let gap = rel(g, g0);
            assert!(gap < 10.0 * y_he, "{p_out} Pa, Y_He {y_he}: {g} vs {g0}");
            gaps.push(gap);
        }
        assert!(gaps[3] * 100.0 < gaps[0], "{gaps:?}");
    }
}

/// Transient: a 1 L tank of He–N₂ at 2.2 bar and 84 K with helium mass
/// fraction `y_he`, vented through `restriction` to a mixture boundary at
/// `p_out`.  Nitrogen's vapor pressure at 84 K is below 2.2 bar, so with
/// Y_He = 3e-3 or 1e-3 helium takes the difference and the nitrogen is fog
/// (a vapor capped at p_sat and condensate, mixture density about 25 and
/// 75 kg/m³).
fn fog_tank(restriction: Value, p_out: f64, y_he: f64) -> Value {
    let mut m = model(
        "transient",
        vec![
            node("tank", "internal", 2.2e5, 84.0, gas(y_he)),
            node("out", "boundary", p_out, 300.0, gas(y_he)),
        ],
        json!([{ "id": "vent", "from": "tank", "to": "out", "component": restriction }]),
    );
    // A tolerance of 1e-8 Pa: the flux along the isentrope carries the
    // (P, s) flashes' 1e-13 relative error, a residual noise of about
    // 1e-8 Pa in this row, which a pure two-phase tank shares; below it the
    // steps take about a hundred Newton iterations instead of ten.  It bounds
    // the ṁ error by ρ (C_d A)² R/ṁ ≈ 4e-16 kg/s.
    m["settings"]["tolerance"] = json!(1e-8);
    m
}

#[test]
fn a_restriction_fed_by_nitrogen_fog_in_helium_follows_the_homogeneous_equilibrium_law() {
    // Reference: the HEM law itself on the Dalton adapter at the tank's
    // published (P, h, Y) of every step, C_d A G(P, h, P_out), to 1e-9
    // relative (the step solved to 1e-10), as the nozzle's test does; the
    // tank holds fog at every step.
    let mix = he_n2();
    for (restriction, cd_a) in [(orifice(), 0.6 * 2e-6), (valve(), 0.6 * 4e-6 * 0.5)] {
        for p_out in [1.0e5, 2.0e5] {
            for y0 in [3e-3, 1e-3] {
                let r = transient(&cfg(fog_tank(restriction.clone(), p_out, y0)));
                assert!(r.converged, "{p_out} Pa, Y_He {y0}");
                let n = &r.nodes["tank"];
                let y = &n.mass_fractions.as_ref().unwrap()["he"];
                let h = n.properties.enthalpy.as_ref().unwrap();
                for k in 1..r.times.len() {
                    let fluid = mix.at_composition(&[y[k], 1.0 - y[k]]).unwrap();
                    let st = fluid.state_ph_full(n.pressure[k], h[k]).unwrap();
                    assert!(st.0.has_two_phase_component(), "step {k}: fog");
                    let law = cd_a * hem_mass_flux(&fluid, n.pressure[k], h[k], p_out).unwrap();
                    let mdot = r.branches["vent"].mdot[k];
                    assert!(
                        rel(mdot, law) < 1e-9,
                        "{p_out} Pa, Y_He {y0}, step {k}: ṁ {mdot} vs law {law}"
                    );
                }
            }
        }
    }
}

#[test]
fn the_hybrid_jacobian_matches_finite_differences_with_a_restriction_fed_by_fog() {
    // The vent's row is left to the finite-difference patch at a mixture
    // node (the law carries no composition partial); its entries, and the
    // rest of the analytic rows, against the full FD Jacobian, choked and
    // unchoked.  The tank's h and Y_He columns are inside the dome: their
    // reference is the central difference at ±100 J/kg and ±1e-7
    // (`assert_jacobians_agree_at`).
    for restriction in [orifice(), valve()] {
        for p_out in [1.0e5, 2.0e5] {
            let m = fog_tank(restriction.clone(), p_out, 1e-3);
            assert_jacobians_agree_at(&cfg(m), 2, |ctx, _| {
                let i = ctx.internal_index("tank").unwrap();
                let h = ctx.n_int + ctx.n_branch + i;
                vec![(h, 100.0), (h + ctx.n_int, 1e-7)]
            });
        }
    }
}
