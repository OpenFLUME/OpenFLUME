//! Scientific tier: the analytic real-fluid Jacobian vs finite differences —
//! permanent entry-by-entry regression guard.
//!
//! For real-fluid networks at several states the Jacobian is built BOTH ways at
//! the SAME state (via `solver::probe_jacobians`: the hybrid analytic +
//! FD-patched path and the pure-FD escape hatch) and compared entry by entry.
//!
//! States covered: LN₂ chilldown line (N = 4) all-liquid (8 kJ/kg subcooled),
//! all-vapor, all two-phase at q = 0.5, dome-straddling, near-dome-edge
//! (q = 0.01 / 0.99); the N₂O cavitating venturi at its shipped initial state
//! (throat on the dome edge); two FD-patch networks (cavitatingVenturi
//! momentum row; HeatedPipe energy row); and a small-step central-FD
//! arbitration proving the analytic h-column entries are the accurate side.
//!
//! Tolerance structure (mixed absolute/relative, per entry):
//!   tol(i,k) = max( ABS_FLOOR·rowScale(i),
//!                   REL_class·max(|hybrid|, |fd|),
//!                   MU_MARGIN·muBound(i,k) )
//!  * `REL_DEFAULT = 1e-4` for P / ṁ columns (FD's own accuracy there is
//!    1e-6..1e-8);
//!  * `REL_H = 5e-2` for h columns — the PRODUCTION FD Jacobian is the
//!    inaccurate side there (fixed h steps carry up to 1.6e-2 relative
//!    truncation at q = 0.01, where dρ/dh jumps ~50×); the analytic side is
//!    exact (small-step arbitration below matches it to ≤ 7e-5);
//!  * `muBound` — momentum-row (P, h)-of-upstream-node entries ONLY: the
//!    analytic path deliberately freezes viscosity (μ.d ≡ 0), dropping the
//!    ∂dP/∂μ·∂μ/∂seed friction term FD sees.  Computed from first principles
//!    and multiplied by `MU_MARGIN = 1.5`; exactly zero for NitrousOxide.

mod support;

use openflume_core::components::{CavitatingVenturi, DropContext, SharedFluid};
use openflume_core::fluids::FluidPhase;
use openflume_core::schema::{JacobianKind, NetworkConfig};
use openflume_core::solver::{
    ProbeOptions, SolveStepOptions, SolverContext, StepState, build_solver_context,
    create_initial_state, probe_jacobians, solve_state_step,
};
use serde_json::{Value, json};
use support::solve::cfg;

const REL_DEFAULT: f64 = 1e-4;
const REL_H: f64 = 5e-2;
const ABS_FLOOR: f64 = 1e-9;
const MU_MARGIN: f64 = 1.5;
/// Patched (non-differentiable) entries: same FD code path in both Jacobians,
/// same base residual — identical up to EOS evaluation-order last-bit noise.
const PATCH_TOL: f64 = 1e-9;

/* ----------------------------- network builders ----------------------------- */

/// Water: boundary → pipe → nIn → pump (η = 0.7) → nOut → orifice → boundary.
/// The pump's shaft power enters the nOut energy row with exact partials in
/// ṁ_pump and the (P, h) of nIn (its momentum row is FD-patched).
fn build_pump_work() -> NetworkConfig {
    cfg(json!({
        "meta": { "name": "pump work probe", "version": 2 },
        "settings": { "mode": "transient", "dt": 0.01, "endTime": 0.01, "tolerance": 1e-6, "maxIterations": 100, "relaxation": 0.7 },
        "fluid": { "model": "realFluid", "params": { "fluidName": "Water" } },
        "nodes": [
            { "id": "inlet", "type": "boundary", "x": 0, "y": 0, "pressure": 1.0e6, "temperature": 300 },
            { "id": "nIn", "type": "internal", "x": 1, "y": 0, "pressure": 0.95e6, "temperature": 300, "volume": 1e-4 },
            { "id": "nOut", "type": "internal", "x": 2, "y": 0, "pressure": 1.0e7, "temperature": 302, "volume": 1e-4 },
            { "id": "outlet", "type": "boundary", "x": 3, "y": 0, "pressure": 1.0e6, "temperature": 300 }
        ],
        "branches": [
            { "id": "feed", "from": "inlet", "to": "nIn", "component": { "type": "pipe", "length": 1, "diameter": 0.02, "roughness": 1e-5 } },
            { "id": "pump", "from": "nIn", "to": "nOut", "component": { "type": "pump", "curve": [[0.0, 1.05e7], [0.01, 0.95e7]], "efficiency": 0.7 } },
            { "id": "inj", "from": "nOut", "to": "outlet", "component": { "type": "orifice", "area": 1.5e-5, "cd": 0.65 } }
        ]
    }))
}

/// LN₂ chilldown line, N = 4 segments of the full 60.96 m line, saturated-liquid
/// inlet at 0.5169 MPa — the audit chilldown network with `endTime` = dt = 10.
fn build_ln2_chilldown() -> NetworkConfig {
    let mut v = support::audit::audit_chilldown_json();
    v["meta"]["name"] = json!("LN2 chilldown (Jacobian probe)");
    v["settings"]["endTime"] = json!(10);
    v["settings"]["dt"] = json!(10);
    cfg(v)
}

/// N₂O cavitating venturi — exact copy of the shipped example (throat seeded at q = 0.001).
fn build_n2o_venturi() -> NetworkConfig {
    let areas: [(&str, &str, &str, f64, f64); 11] = [
        ("ac_c1", "inlet", "c1", 1.2674e-4, 4.2875e-5),
        ("ac_c2", "c1", "c2", 4.2875e-5, 1.4509e-5),
        ("ac_c3", "c2", "c3", 1.4509e-5, 4.9087e-6),
        ("ac_c4", "c3", "throat", 4.9087e-6, 4.9087e-6),
        ("ac_d1", "throat", "d1", 4.9087e-6, 8.4352e-6),
        ("ac_d2", "d1", "d2", 8.4352e-6, 1.4493e-5),
        ("ac_d3", "d2", "d3", 1.4493e-5, 2.4894e-5),
        ("ac_d4", "d3", "d4", 2.4894e-5, 4.2764e-5),
        ("ac_d5", "d4", "d5", 4.2764e-5, 7.3472e-5),
        ("ac_d6", "d5", "d6", 7.3472e-5, 1.2617e-4),
        ("ac_d7", "d6", "outlet", 1.2617e-4, 1.2674e-4),
    ];
    let internal = |id: &str, vol: f64| json!({ "id": id, "type": "internal", "pressure": 4.0e6, "temperature": 244.26, "volume": vol });
    let mut nodes = vec![
        json!({ "id": "inlet", "type": "boundary", "x": 0, "y": 0, "pressure": 5.5158e6, "temperature": 244.26 }),
    ];
    nodes.extend(["c1", "c2", "c3"].iter().map(|id| internal(id, 1e-6)));
    nodes.push(json!({ "id": "throat", "type": "internal", "pressure": 1.365235e6, "quality": 0.001, "volume": 1e-5 }));
    nodes.extend(
        ["d1", "d2", "d3", "d4", "d5", "d6"]
            .iter()
            .map(|id| internal(id, 1e-6)),
    );
    nodes.push(json!({ "id": "outlet", "type": "boundary", "x": 1, "y": 0, "pressure": 3.4474e6, "temperature": 244.26 }));
    let branches: Vec<Value> = areas
        .iter()
        .map(|(id, f, t, a_in, a_out)| {
            json!({ "id": id, "from": f, "to": t,
            "component": { "type": "areaChange", "areaIn": a_in, "areaOut": a_out } })
        })
        .collect();
    cfg(json!({
        "meta": { "name": "N₂O cavitating venturi (Jacobian probe)", "version": 2 },
        "settings": { "mode": "transient", "dt": 0.01, "endTime": 0.01, "tolerance": 1e-6, "maxIterations": 200, "relaxation": 0.5 },
        "fluid": { "model": "realFluid", "params": { "fluidName": "NitrousOxide" } },
        "nodes": nodes, "branches": branches
    }))
}

/// N₂O: boundary → cavitatingVenturi (no pressureDropDual → FD-patched
/// momentum row) → internal node → pipe → boundary.
fn build_cv_patch() -> NetworkConfig {
    cfg(json!({
        "meta": { "name": "cv FD-patch probe", "version": 2 },
        "settings": { "mode": "transient", "dt": 0.01, "endTime": 0.01, "tolerance": 1e-6, "maxIterations": 100, "relaxation": 0.7 },
        "fluid": { "model": "realFluid", "params": { "fluidName": "NitrousOxide" } },
        "nodes": [
            { "id": "inlet", "type": "boundary", "x": 0, "y": 0, "pressure": 5.5158e6, "temperature": 244.26 },
            { "id": "tank", "type": "internal", "x": 1, "y": 0, "pressure": 4.0e6, "temperature": 244.26, "volume": 1e-4 },
            { "id": "outlet", "type": "boundary", "x": 2, "y": 0, "pressure": 3.4474e6, "temperature": 244.26 }
        ],
        "branches": [
            { "id": "cv", "from": "inlet", "to": "tank", "component": { "type": "cavitatingVenturi", "throatArea": 4.9087e-6, "cd": 0.84, "recoveryFactor": 0.55 } },
            { "id": "pipe", "from": "tank", "to": "outlet", "component": { "type": "pipe", "length": 1, "diameter": 0.01, "roughness": 1e-5 } }
        ]
    }))
}

/// LN₂: boundary → pipe → nA (two-phase q = 0.3) → heatedPipe (miropolskii;
/// branch heat is FD-patched on the downstream energy row) → nB (two-phase) →
/// pipe → boundary.  nA MUST be two-phase: the boiling-model switch keys on
/// the UPSTREAM node state.
fn build_heated_pipe_patch() -> NetworkConfig {
    let pipe = |id: &str, from: &str, to: &str| {
        json!({ "id": id, "from": from, "to": to,
        "component": { "type": "pipe", "length": 10, "diameter": 0.015875, "roughness": 1.5e-6 } })
    };
    cfg(json!({
        "meta": { "name": "heatedPipe FD-patch probe", "version": 2 },
        "settings": { "mode": "transient", "dt": 10, "endTime": 10, "tolerance": 1e-6, "maxIterations": 100, "relaxation": 0.7 },
        "fluid": { "model": "realFluid", "params": { "fluidName": "Nitrogen" } },
        "nodes": [
            { "id": "inlet", "type": "boundary", "x": 0, "y": 0, "pressure": 0.5169e6, "quality": 0 },
            { "id": "nA", "type": "internal", "x": 1, "y": 0, "pressure": 0.45e6, "quality": 0.3, "volume": 3e-3 },
            { "id": "nB", "type": "internal", "x": 2, "y": 0, "pressure": 0.35e6, "quality": 0.5, "volume": 3e-3 },
            { "id": "outlet", "type": "boundary", "x": 3, "y": 0, "pressure": 101325, "temperature": 300 }
        ],
        "branches": [
            pipe("pipeA", "inlet", "nA"),
            { "id": "hp", "from": "nA", "to": "nB", "component": { "type": "heatedPipe", "length": 10, "diameter": 0.015875,
                "roughness": 1.5e-6, "ua": 2000, "wallTemperature": 300, "boilingModel": "miropolskii" } },
            pipe("pipeB", "nB", "outlet")
        ]
    }))
}

/// All-liquid LN₂ two-pipe step for the jacobian:'fd' escape-hatch solve.
fn build_liquid_step() -> NetworkConfig {
    let (d, roughness, seg_l) = (0.015875_f64, 1.5e-6, 30.48);
    let vol = (std::f64::consts::PI / 4.0) * d * d * seg_l;
    cfg(json!({
        "meta": { "name": "fd escape-hatch step", "version": 2 },
        "settings": { "mode": "transient", "dt": 10, "endTime": 10, "tolerance": 1e-6, "maxIterations": 200, "relaxation": 0.7 },
        "fluid": { "model": "realFluid", "params": { "fluidName": "Nitrogen" } },
        "nodes": [
            { "id": "f0", "type": "boundary", "x": 0, "y": 0, "pressure": 0.4e6, "temperature": 85 },
            { "id": "f1", "type": "internal", "x": 1, "y": 0, "pressure": 0.32e6, "temperature": 87, "volume": vol },
            { "id": "f2", "type": "boundary", "x": 2, "y": 0, "pressure": 0.25e6, "temperature": 85 }
        ],
        "branches": [
            { "id": "pipe0", "from": "f0", "to": "f1", "component": { "type": "pipe", "length": seg_l, "diameter": d, "roughness": roughness } },
            { "id": "pipe1", "from": "f1", "to": "f2", "component": { "type": "pipe", "length": seg_l, "diameter": d, "roughness": roughness } }
        ]
    }))
}

/* --------------------------------- helpers --------------------------------- */

enum PhaseTarget {
    Liquid,
    Dome(f64),
    Vapor,
}

/// Retarget each internal node's (P, h) to a chosen phase region, keeping all
/// derived state fields consistent with `state_ph`.
fn set_internal_phases(
    ctx: &SolverContext,
    state: &mut StepState,
    targets: &[(&str, PhaseTarget)],
    mdot: f64,
) {
    let real = &*ctx.fluid;
    for (id, tg) in targets {
        let i = ctx.node_index[*id];
        let p = state.node_p[i];
        let sat = real.saturation(p).unwrap();
        let h = match tg {
            PhaseTarget::Liquid => sat.hf - 8000.0,
            PhaseTarget::Vapor => sat.hg + 8000.0,
            PhaseTarget::Dome(q) => sat.hf + q * (sat.hg - sat.hf),
        };
        let ph = ctx.fluid.state_ph(p, h).unwrap();
        state.node_h.as_mut().unwrap()[i] = h;
        state.node_t[i] = ph.t;
        state.node_rho[i] = ph.rho;
        state.node_mu[i] = ph.mu;
        state.node_quality.as_mut().unwrap()[i] = ph.quality;
        state.node_phase.as_mut().unwrap()[i] = Some(ph.phase);
    }
    state.mdots.fill(mdot);
}

fn col_label(ctx: &SolverContext, k: usize) -> String {
    let (n_int, n_branch) = (ctx.n_int, ctx.n_branch);
    if k < n_int {
        format!("P:{}", ctx.internal_ids[k])
    } else if k < n_int + n_branch {
        format!("mdot:{}", ctx.branches[k - n_int].id)
    } else {
        format!("h:{}", ctx.internal_ids[k - n_int - n_branch])
    }
}

fn row_label(ctx: &SolverContext, i: usize) -> String {
    let (n_int, n_branch) = (ctx.n_int, ctx.n_branch);
    if i < n_int {
        format!("mass:{}", ctx.internal_ids[i])
    } else if i < n_int + n_branch {
        format!("mom:{}", ctx.branches[i - n_int].id)
    } else {
        format!("energy:{}", ctx.internal_ids[i - n_int - n_branch])
    }
}

/// First-principles bound on the frozen-μ gap for momentum rows:
/// |(∂dP/∂μ)·(∂μ/∂seed)| with ∂dP/∂μ from the branch component and ∂μ/∂seed
/// from `state_ph` FDs.  Zero where μ ≡ 0 (NitrousOxide) or the row has no
/// internal upstream node.
fn compute_mu_bounds(ctx: &SolverContext, x: &[f64]) -> Vec<Vec<f64>> {
    let (n_int, n_branch) = (ctx.n_int, ctx.n_branch);
    let fluid: &SharedFluid = &ctx.fluid;
    let n = x.len();
    let mut mu_b = vec![vec![0.0; n]; n];
    let dctx = DropContext::default();
    for (j, b) in ctx.branches.iter().enumerate() {
        let mdot = x[n_int + j];
        let up = if mdot >= 0.0 { &b.from } else { &b.to };
        let Some(ui) = ctx.internal_index(up) else {
            continue;
        };
        let (p, h) = (x[ui], x[n_int + n_branch + ui]);
        let ph = fluid.state_ph(p, h).unwrap();
        let d_mu = (ph.mu * 1e-4).max(1e-12);
        let dd_dmu = (b
            .component
            .pressure_drop(mdot, ph.rho, ph.mu + d_mu, &dctx)
            .unwrap()
            - b.component
                .pressure_drop(mdot, ph.rho, ph.mu - d_mu, &dctx)
                .unwrap())
            / (2.0 * d_mu);
        let d_pp = (p * 1e-4).max(10.0);
        let dmu_dp = (fluid.state_ph(p + d_pp, h).unwrap().mu
            - fluid.state_ph(p - d_pp, h).unwrap().mu)
            / (2.0 * d_pp);
        let d_h = (h.abs() * 1e-4).max(50.0);
        let dmu_dh = (fluid.state_ph(p, h + d_h).unwrap().mu
            - fluid.state_ph(p, h - d_h).unwrap().mu)
            / (2.0 * d_h);
        mu_b[n_int + j][ui] = (dd_dmu * dmu_dp).abs();
        mu_b[n_int + j][n_int + n_branch + ui] = (dd_dmu * dmu_dh).abs();
    }
    mu_b
}

struct ProbeOutcome {
    x: Vec<f64>,
    hybrid: Vec<Vec<f64>>,
    fd: Vec<Vec<f64>>,
    row_scale: Vec<f64>,
    mu_b: Vec<Vec<f64>>,
}

fn run_probe(ctx: &SolverContext, state: &StepState, dt: f64) -> ProbeOutcome {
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
    let r0 =
        p.r0.as_ref()
            .expect("base residual evaluation failed at probe state");
    let n = p.x.len();
    for i in 0..n {
        assert!(r0[i].is_finite(), "R0[{i}] not finite");
        for k in 0..n {
            // The 'fd' escape hatch must always produce a finite Jacobian.
            assert!(p.fd[i][k].is_finite(), "fd[{i}][{k}] not finite");
            assert!(p.hybrid[i][k].is_finite(), "hybrid[{i}][{k}] not finite");
        }
    }
    let row_scale: Vec<f64> = (0..n)
        .map(|i| {
            (0..n)
                .map(|k| p.hybrid[i][k].abs().max(p.fd[i][k].abs()))
                .fold(0.0, f64::max)
        })
        .collect();
    let mu_b = compute_mu_bounds(ctx, &p.x);
    ProbeOutcome {
        x: p.x,
        hybrid: p.hybrid.to_rows(),
        fd: p.fd.to_rows(),
        row_scale,
        mu_b,
    }
}

/// Entry-by-entry comparison with the tolerance structure above; asserts zero
/// violations.
fn expect_jacobians_agree(label: &str, ctx: &SolverContext, probe: &ProbeOutcome) {
    let (n_int, n_branch) = (ctx.n_int, ctx.n_branch);
    let n = probe.x.len();
    let mut violations = Vec::new();
    for i in 0..n {
        for k in 0..n {
            let (a, b) = (probe.hybrid[i][k], probe.fd[i][k]);
            let is_h_col = k >= n_int + n_branch;
            let tol = f64::max(
                f64::max(
                    ABS_FLOOR * probe.row_scale[i],
                    (if is_h_col { REL_H } else { REL_DEFAULT }) * a.abs().max(b.abs()),
                ),
                MU_MARGIN * probe.mu_b[i][k],
            );
            let m = (a - b).abs() / tol;
            if m > 1.0 {
                violations.push(format!(
                    "{} / {}: hybrid={a:e} fd={b:e} |Δ|={:e} > tol={tol:e} (margin {m:.2})",
                    row_label(ctx, i),
                    col_label(ctx, k),
                    (a - b).abs()
                ));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "{label}: {} Jacobian entries disagree beyond tolerance:\n{}",
        violations.len(),
        violations
            .iter()
            .take(8)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

/// Mirror of the solver's fd-row marking for the two non-differentiable
/// component kinds used here — cavitatingVenturi momentum rows and HeatedPipe
/// branch heat on energy rows.  Patched entries must be (near-)bitwise
/// identical to the pure-FD Jacobian.
fn expected_patched_entries(ctx: &SolverContext, x: &[f64]) -> Vec<(usize, usize)> {
    let (n_int, n_branch) = (ctx.n_int, ctx.n_branch);
    let cols_for_node = |id: &str| -> Vec<usize> {
        ctx.internal_index(id)
            .map(|i| vec![i, n_int + n_branch + i])
            .unwrap_or_default()
    };
    let mut out = Vec::new();
    for (j, b) in ctx.branches.iter().enumerate() {
        let mdot = x[n_int + j];
        if b.component
            .as_any()
            .downcast_ref::<CavitatingVenturi>()
            .is_some()
        {
            let row = n_int + j;
            for c in std::iter::once(n_int + j)
                .chain(cols_for_node(b.from.as_str()))
                .chain(cols_for_node(b.to.as_str()))
            {
                out.push((row, c));
            }
        }
        if b.component.has_branch_heat() {
            let dn = if mdot >= 0.0 { &b.to } else { &b.from };
            if let Some(di) = ctx.internal_index(dn) {
                let up = if mdot >= 0.0 { &b.from } else { &b.to };
                let row = n_int + n_branch + di;
                for c in std::iter::once(n_int + j).chain(cols_for_node(up.as_str())) {
                    out.push((row, c));
                }
            }
        }
    }
    out
}

fn expect_patched_identical(ctx: &SolverContext, probe: &ProbeOutcome) {
    let patched = expected_patched_entries(ctx, &probe.x);
    assert!(!patched.is_empty());
    for (i, k) in patched {
        let (a, b) = (probe.hybrid[i][k], probe.fd[i][k]);
        let scale = 1.0_f64.max(a.abs()).max(b.abs());
        assert!(
            (a - b).abs() <= PATCH_TOL * scale,
            "patched {} / {}: hybrid={a:e} fd={b:e}",
            row_label(ctx, i),
            col_label(ctx, k)
        );
    }
}

/* ----------------------------------- tests ----------------------------------- */

mod analytic_real_fluid_jacobian_vs_fd {
    use super::*;
    use PhaseTarget::{Dome, Liquid, Vapor};

    fn probe_ln2_state(label: &str, targets: &[(&str, PhaseTarget)]) {
        let config = build_ln2_chilldown();
        let ctx = build_solver_context(&config).unwrap();
        let mut state = create_initial_state(&ctx, &config).unwrap();
        set_internal_phases(&ctx, &mut state, targets, 0.05);
        let probe = run_probe(&ctx, &state, 10.0);
        expect_jacobians_agree(label, &ctx, &probe);
    }

    #[test]
    fn ln2_single_phase_liquid_8_kj_kg_subcooled() {
        probe_ln2_state(
            "LN2 all-liquid",
            &[("f1", Liquid), ("f2", Liquid), ("f3", Liquid)],
        );
    }

    #[test]
    fn ln2_single_phase_vapor_8_kj_kg_superheated() {
        probe_ln2_state(
            "LN2 all-vapor",
            &[("f1", Vapor), ("f2", Vapor), ("f3", Vapor)],
        );
    }

    #[test]
    fn ln2_well_inside_the_two_phase_dome_q_0_5() {
        probe_ln2_state(
            "LN2 two-phase q=0.5",
            &[("f1", Dome(0.5)), ("f2", Dome(0.5)), ("f3", Dome(0.5))],
        );
    }

    #[test]
    fn ln2_dome_straddling_f1_liquid_f2_two_phase_f3_vapor() {
        probe_ln2_state(
            "LN2 dome-straddle",
            &[("f1", Liquid), ("f2", Dome(0.5)), ("f3", Vapor)],
        );
    }

    #[test]
    fn ln2_near_dome_edges_where_fd_is_worst() {
        probe_ln2_state(
            "LN2 near-dome q=0.01/0.99",
            &[("f1", Dome(0.01)), ("f2", Dome(0.99)), ("f3", Dome(0.5))],
        );
    }

    #[test]
    fn n2o_cavitating_venturi_at_shipped_initial_state_throat_on_dome_edge() {
        let config = build_n2o_venturi();
        let ctx = build_solver_context(&config).unwrap();
        let mut state = create_initial_state(&ctx, &config).unwrap();
        state.mdots.fill(0.385); // realistic choked-mdot scale
        let probe = run_probe(&ctx, &state, 0.01);
        expect_jacobians_agree("N2O venturi (throat q=0.001)", &ctx, &probe);
    }

    /// Pump work on the outlet energy row: the analytic entries (∂W/∂ṁ =
    /// (ΔP_rise + Q ΔP_rise′)/(ρη), and the ρ(P, h) partials of the inlet
    /// node) agree with FD under the default tolerances.
    #[test]
    fn pump_work_on_the_outlet_energy_row() {
        let config = build_pump_work();
        let ctx = build_solver_context(&config).unwrap();
        assert_eq!(ctx.pumps.len(), 1);
        let mut state = create_initial_state(&ctx, &config).unwrap();
        state.mdots.fill(1.3);
        let probe = run_probe(&ctx, &state, 0.01);
        let energy_out = ctx.n_int + ctx.n_branch + ctx.internal_index("nOut").unwrap();
        // The term is present: without it the nOut energy row would not
        // depend on the inlet pressure (advection carries h_nIn only); the
        // work does, through ρ(P, h) of nIn.
        let p_in = ctx.internal_index("nIn").unwrap();
        assert!(probe.hybrid[energy_out][p_in] != 0.0);
        assert!(probe.fd[energy_out][p_in] != 0.0);
        expect_jacobians_agree("water pump work", &ctx, &probe);
    }

    /// Reverse flow through the pump (H < 0): the pump takes no shaft power
    /// and the real fluid no work, so the nIn energy row (the node the flow
    /// discharges into) has no entry in the pressure of nOut, the node it
    /// leaves, on either side, and the rest agrees with FD.
    #[test]
    fn pump_work_under_reverse_flow_on_the_inlet_energy_row() {
        let config = build_pump_work();
        let ctx = build_solver_context(&config).unwrap();
        let mut state = create_initial_state(&ctx, &config).unwrap();
        state.mdots.fill(-1.3);
        let probe = run_probe(&ctx, &state, 0.01);
        let energy_in = ctx.n_int + ctx.n_branch + ctx.internal_index("nIn").unwrap();
        let p_out = ctx.internal_index("nOut").unwrap();
        assert_eq!(probe.hybrid[energy_in][p_out], 0.0);
        assert_eq!(probe.fd[energy_in][p_out], 0.0);
        expect_jacobians_agree("water pump work, reverse flow", &ctx, &probe);
    }

    #[test]
    fn fd_patch_cavitating_venturi_momentum_row_patched_entries_are_identical_to_pure_fd() {
        let config = build_cv_patch();
        let ctx = build_solver_context(&config).unwrap();
        let mut state = create_initial_state(&ctx, &config).unwrap();
        state.mdots.fill(0.3);
        let probe = run_probe(&ctx, &state, 0.01);
        expect_patched_identical(&ctx, &probe);
        // The patch provably FIRED: the analytic-alone derivative of the cv
        // momentum row w.r.t. the downstream-node pressure column is exactly 0
        // (the dual row is ṁ − constant(expected ṁ)); the patched value is the
        // nonzero FD derivative of the cavitation closure w.r.t. pDown.
        let cv_row = ctx.n_int;
        let tank_p_col = ctx.internal_index("tank").unwrap();
        assert!(probe.hybrid[cv_row][tank_p_col].abs() > 1e-12);
        expect_jacobians_agree("N2O cv FD-patch", &ctx, &probe);
    }

    #[test]
    fn fd_patch_heated_pipe_branch_heat_on_energy_row_patched_entries_are_identical_to_pure_fd() {
        let config = build_heated_pipe_patch();
        let ctx = build_solver_context(&config).unwrap();
        let mut state = create_initial_state(&ctx, &config).unwrap();
        state.mdots.fill(0.05);
        // Sanity: BOTH internal nodes are two-phase (nB because the probe is its
        // energy row, nA because the boiling-model switch keys on the UPSTREAM
        // state, so the miropolskii film-boiling branch is the active closure).
        let h = state.node_h.as_ref().unwrap();
        for id in ["nA", "nB"] {
            let i = ctx.node_index[id];
            assert_eq!(
                ctx.fluid.state_ph(state.node_p[i], h[i]).unwrap().phase,
                FluidPhase::TwoPhase,
                "{id}"
            );
        }
        let probe = run_probe(&ctx, &state, 10.0);
        expect_patched_identical(&ctx, &probe);
        // The patch provably FIRED.  The analytic-alone derivative of the nB
        // energy row w.r.t. h:nA is exactly the advection term ṁ = 0.05 (the
        // dual path adds the branch heat as a VALUE and patches); the patched FD
        // entry additionally carries the wall-heat derivative.  At this state
        // the Miropolskii dome coefficient (138 W/(m²·K) over πDL = 0.50 m²,
        // 14 kW at ΔT = 208 K) dries the 0.05 kg/s stream out (6.2 kW) within
        // the first half of the pipe, and UA = 2000 W/K then takes the vapor
        // to the wall within e^{−N}, N ≈ 17: the outlet enthalpy is independent
        // of h:nA, so ∂Q/∂h:nA = −ṁ and the patched entry is ṁ + ∂Q/∂h ≈ 0.
        // Bar: |entry| < 1e-3·ṁ, far below the unpatched ṁ; measured
        // 2.5e-6·ṁ, the truncation of the one-sided FD step.
        let energy_b = ctx.n_int + ctx.n_branch + ctx.internal_index("nB").unwrap();
        let h_a_col = ctx.n_int + ctx.n_branch + ctx.internal_index("nA").unwrap();
        let mdot_hp = probe.x[ctx.n_int + 1];
        assert_eq!(mdot_hp, 0.05);
        let entry = probe.hybrid[energy_b][h_a_col];
        assert!(
            entry.abs() < 1e-3 * mdot_hp,
            "patch fired: the outlet is pinned at the wall, so the entry {entry} must be ≈ 0, not ṁ = {mdot_hp}"
        );
        expect_jacobians_agree("LN2 heatedPipe FD-patch", &ctx, &probe);
    }

    #[test]
    fn arbitration_analytic_h_column_entries_match_a_small_step_reference_fd_the_production_fd_is_the_inaccurate_side()
     {
        // Near-dome state (f1 at q = 0.01).  Reference: central FD of the base
        // residual at δ = 20 J/kg around the SAME x, a step that stays inside
        // the dome on both sides and is small enough that FD truncation is
        // ~1e-5 relative.  The production FD Jacobian must use its fixed
        // ~1000 J/kg one-sided step here, carrying ~1.6e-2 truncation.
        let config = build_ln2_chilldown();
        let ctx = build_solver_context(&config).unwrap();
        let mut state = create_initial_state(&ctx, &config).unwrap();
        set_internal_phases(
            &ctx,
            &mut state,
            &[("f1", Dome(0.01)), ("f2", Dome(0.99)), ("f3", Dome(0.5))],
            0.05,
        );
        let prev = state.clone();
        let opts = || ProbeOptions {
            dt: Some(10.0),
            t: Some(10.0),
            prev_state: Some(&prev),
        };
        let base = probe_jacobians(&ctx, &state, opts(), None).unwrap();
        assert!(base.r0.is_some());
        let (n_int, n_branch) = (ctx.n_int, ctx.n_branch);
        let f1 = ctx.internal_index("f1").unwrap();
        let col_hf1 = n_int + n_branch + f1;
        let (mass_f1, energy_f1) = (f1, n_int + n_branch + f1);
        let delta = 20.0;
        let (mut xp, mut xm) = (base.x.clone(), base.x.clone());
        xp[col_hf1] += delta;
        xm[col_hf1] -= delta;
        let rp = probe_jacobians(&ctx, &state, opts(), Some(&xp))
            .unwrap()
            .r0
            .unwrap();
        let rm = probe_jacobians(&ctx, &state, opts(), Some(&xm))
            .unwrap()
            .r0
            .unwrap();
        for i in [mass_f1, energy_f1] {
            let reference = (rp[i] - rm[i]) / (2.0 * delta);
            let (a, b) = (base.hybrid[i][col_hf1], base.fd[i][col_hf1]);
            let hybrid_err = (a - reference).abs() / reference.abs();
            let fd_err = (b - reference).abs() / reference.abs();
            // Analytic side agrees with the reference to FD's sweet-spot
            // accuracy (TS measured 1.1e-5 at δ = 20; 100× margin).
            assert!(
                hybrid_err < 1e-4,
                "{} / h:f1: hybrid={a:e} ref={reference:e}",
                row_label(&ctx, i)
            );
            // …and the production FD is the outlier (~1.6e-2 measured).  If a
            // future change makes the FD Jacobian more accurate here, this
            // fails loudly — tighten REL_H at that point.
            assert!(
                fd_err > 1e-3,
                "production fd unexpectedly accurate at {} / h:f1 ({fd_err:e})",
                row_label(&ctx, i)
            );
        }
    }
}

mod settings_jacobian_fd_escape_hatch {
    use super::*;
    use openflume_core::solver::{SteadyOptions, solve_steady};

    #[test]
    fn transient_all_liquid_ln2_step_fd_path_converges_to_the_same_state_as_hybrid() {
        let mut results: Vec<(f64, f64, Vec<f64>)> = Vec::new();
        for jacobian in [JacobianKind::Hybrid, JacobianKind::Fd] {
            let config = build_liquid_step();
            let mut ctx = build_solver_context(&config).unwrap();
            let mut state = create_initial_state(&ctx, &config).unwrap();
            let prev = state.clone();
            let mut o = SolveStepOptions::new(1e-6, 200, 0.7);
            o.dt = Some(10.0);
            o.t = Some(10.0);
            o.prev_state = Some(&prev);
            o.jacobian = Some(jacobian);
            let res = solve_state_step(&mut ctx, &mut state, &mut o).unwrap();
            assert!(
                res.converged(),
                "jacobian={jacobian:?} did not converge the smooth step"
            );
            let i = ctx.node_index["f1"];
            results.push((
                state.node_p[i],
                state.node_h.as_ref().unwrap()[i],
                state.mdots.clone(),
            ));
        }
        let (hy, fd) = (&results[0], &results[1]);
        // Same discrete root (smooth single-phase system, same tol).
        assert!((fd.0 - hy.0).abs() / hy.0 < 1e-6);
        assert!((fd.1 - hy.1).abs() < 1.0); // J/kg
        for j in 0..2 {
            assert!((fd.2[j] - hy.2[j]).abs() < 1e-6);
        }
    }

    #[test]
    fn steady_n2o_cavitating_venturi_closure_fd_path_converges_to_the_same_mdot() {
        let mut mdots = Vec::new();
        for jacobian in ["hybrid", "fd"] {
            let c = cfg(json!({
                "meta": { "name": "cv steady (fd escape hatch)", "version": 2 },
                "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 200, "relaxation": 0.9, "jacobian": jacobian },
                "fluid": { "model": "realFluid", "params": { "fluidName": "NitrousOxide" } },
                "nodes": [
                    { "id": "inlet", "type": "boundary", "x": 0, "y": 0, "pressure": 5.5158e6, "temperature": 244.26 },
                    { "id": "outlet", "type": "boundary", "x": 300, "y": 0, "pressure": 3.4474e6, "temperature": 244.26 }
                ],
                "branches": [{ "id": "cv", "from": "inlet", "to": "outlet",
                    "component": { "type": "cavitatingVenturi", "throatArea": 4.9087e-6, "cd": 0.84, "recoveryFactor": 0.55 } }]
            }));
            let res = solve_steady(&c, SteadyOptions::default()).unwrap();
            assert!(
                res.converged,
                "jacobian={jacobian} steady solve did not converge"
            );
            mdots.push(res.branches["cv"].mdot);
        }
        assert!((mdots[1] - mdots[0]).abs() / mdots[0] < 1e-6);
    }
}
