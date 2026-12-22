//! Pure-limit conformance of every component kind at a `realMixture` node.
//!
//! A Dalton mixture of a substance with helium at Y_He = 0 is the pure
//! substance: the Helmholtz energy `a = Σ Y_k a_k(T, Y_k ρ)` reduces to the
//! substance's own HEOS function (`fluids::real_mixture`).  Each case builds
//! a minimal network around one component kind, solves it on the pure fluid
//! (HEOS) and as the mixture at Y_He = 0, 1e-9 and 2e-9, steady and
//! transient, and compares every node state, every branch flow and every
//! component output the result carries.
//!
//! * Pure limit, Y_He = 0 against the pure fluid: 1e-9 relative, or 1e-12
//!   absolute near zero.  The mass rows close to 1e-10 kg/s and the mixture
//!   flash converges to 1e-13 relative, so two solves of the same physics
//!   agree inside that bar or sit at the solve tolerance, which the matrix
//!   reports as such.
//! * Continuity at Y_He → 0: the step from Y_He = 0 to 1e-9 against the step
//!   from 1e-9 to 2e-9 (`compare_continuity`).  The first-order effect of
//!   the helium is physical and passes; a jump at 0⁺ fails.
//!
//! Inlet regimes: subcooled liquid, two-phase at x ≈ 0.05, 0.5 and 0.95,
//! vapor below T_c, gas above T_c below P_c, and supercritical, of N₂ for
//! every kind and of N₂O for the kinds whose closure reads the phase,
//! vapor pressure or isentrope of a liquid feed.  A two-phase inlet is an
//! internal node fed at a fixed flow from a supercritical reservoir whose
//! enthalpy is the target state's: a mixture node cannot be set by quality
//! (`enthalpy_pq` needs a saturation curve).
//!
//! The six kinds `validate::mixtures` refuses at a mixture node are solved
//! through the solver kernel without validation (`build_solver_context`,
//! `solve_state_step`) on both sides, and their node states and flows are
//! compared.
//!
//! The target builds with the `pure-limit` feature.  A failing case is
//! `#[ignore = "pure-limit: <cause>"]`; `pure_limit_matrix` prints the matrix
//! of every case (`docs/dev/mixture-pure-limit.md`).

mod support;

use std::fmt::Write as _;

use openflume_core::fluids::{FluidModel, FluidModelExt, RealFluid};
use openflume_core::schema::{ComponentKind, NetworkConfig};
use openflume_core::solver::step_controls::{steady_step_controls, transient_step_controls};
use openflume_core::solver::{
    SolverContext, StepState, build_solver_context, create_initial_state, solve_state_step,
};
use openflume_core::solver::{SteadyOptions, solve_steady};
use openflume_core::transient::{TransientOptions, solve_transient};
use openflume_core::validate::{ValidationIssue, validate_network_issues};
use serde_json::{Map, Value, json};
use support::solve::cfg;

// ── the cases ─────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Substance {
    N2,
    N2o,
}

impl Substance {
    fn heos_name(self) -> &'static str {
        match self {
            Substance::N2 => "Nitrogen",
            Substance::N2o => "NitrousOxide",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Substance::N2 => "N2",
            Substance::N2o => "N2O",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Regime {
    Liquid,
    X05,
    X50,
    X95,
    Vapor,
    /// Gas above the critical temperature below the critical pressure.
    HotGas,
    Supercritical,
}

impl Regime {
    const ALL: [Regime; 7] = [
        Regime::Liquid,
        Regime::X05,
        Regime::X50,
        Regime::X95,
        Regime::Vapor,
        Regime::HotGas,
        Regime::Supercritical,
    ];

    fn label(self) -> &'static str {
        match self {
            Regime::Liquid => "liquid",
            Regime::X05 => "x=0.05",
            Regime::X50 => "x=0.5",
            Regime::X95 => "x=0.95",
            Regime::Vapor => "vapor",
            Regime::HotGas => "hot gas",
            Regime::Supercritical => "supercritical",
        }
    }

    /// The target inlet quality of a two-phase regime.
    fn quality(self) -> Option<f64> {
        match self {
            Regime::X05 => Some(0.05),
            Regime::X50 => Some(0.5),
            Regime::X95 => Some(0.95),
            Regime::Liquid | Regime::Vapor | Regime::HotGas | Regime::Supercritical => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Variant {
    Pure,
    /// A `realMixture` of the substance and helium at this helium mass
    /// fraction.
    Mixture(f64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Steady,
    Transient,
}

impl Mode {
    fn as_str(self) -> &'static str {
        match self {
            Mode::Steady => "steady",
            Mode::Transient => "transient",
        }
    }
}

/// The kinds `validate::mixtures::supports_mixture` refuses at a mixture
/// node.  Kept in step with it by `refused_kinds_are_the_ones_validation_refuses`.
fn refused(kind: ComponentKind) -> bool {
    match kind {
        ComponentKind::CavitatingVenturi
        | ComponentKind::Pump
        | ComponentKind::CapillaryChannel
        | ComponentKind::Injector
        | ComponentKind::Turbine
        | ComponentKind::Compressor => true,
        ComponentKind::Pipe
        | ComponentKind::Orifice
        | ComponentKind::Resistance
        | ComponentKind::Valve
        | ComponentKind::CheckValve
        | ComponentKind::DynamicCheckValve
        | ComponentKind::ReliefValve
        | ComponentKind::Bend
        | ComponentKind::AreaChange
        | ComponentKind::FlowSource
        | ComponentKind::Regulator
        | ComponentKind::HeatedPipe
        | ComponentKind::DpTable
        | ComponentKind::CustomResistance
        | ComponentKind::RectChannel
        | ComponentKind::UserComponent
        | ComponentKind::HeatExchanger
        | ComponentKind::Nozzle => false,
    }
}

/// The kinds run on N₂O as well: closures that read the phase, vapor
/// pressure or isentrope of a liquid feed.
fn runs_on_n2o(kind: ComponentKind) -> bool {
    matches!(
        kind,
        ComponentKind::Pipe
            | ComponentKind::Orifice
            | ComponentKind::CavitatingVenturi
            | ComponentKind::Pump
            | ComponentKind::HeatedPipe
            | ComponentKind::Injector
    )
}

// ── state levels ──────────────────────────────────────────────────────────

/// Inlet and outlet levels of a single-phase regime: `(P_in, T_in, P_out)`
/// \[Pa, K, Pa\].  N₂: T_sat(1 MPa) = 103.8 K, P_c = 3.396 MPa, T_c =
/// 126.19 K.  N₂O: T_sat(5 MPa) = 291 K, T_sat(2 MPa) = 253 K, P_c =
/// 7.245 MPa, T_c = 309.5 K.
fn single_phase_levels(s: Substance, r: Regime) -> (f64, f64, f64) {
    match (s, r) {
        (Substance::N2, Regime::Liquid) => (1.0e6, 80.0, 0.9e6),
        (Substance::N2, Regime::Vapor) => (1.0e6, 115.0, 0.9e6),
        (Substance::N2, Regime::HotGas) => (1.0e6, 200.0, 0.9e6),
        (Substance::N2, Regime::Supercritical) => (5.0e6, 200.0, 4.5e6),
        (Substance::N2o, Regime::Liquid) => (5.0e6, 270.0, 4.5e6),
        (Substance::N2o, Regime::Vapor) => (2.0e6, 300.0, 1.8e6),
        (Substance::N2o, Regime::HotGas) => (2.0e6, 350.0, 1.8e6),
        (Substance::N2o, Regime::Supercritical) => (9.0e6, 350.0, 8.1e6),
        (_, Regime::X05 | Regime::X50 | Regime::X95) => unreachable!("two-phase regime"),
    }
}

/// Two-phase levels: the outlet pressure the inlet sits just above, and the
/// supercritical reservoir pressure \[Pa\].
fn two_phase_levels(s: Substance) -> (f64, f64) {
    match s {
        Substance::N2 => (0.5e6, 5.0e6),
        Substance::N2o => (3.0e6, 10.0e6),
    }
}

/// The imposed feed flow of a two-phase inlet \[kg/s\].
const FEED_MDOT: f64 = 5e-3;

/// The reservoir temperature whose enthalpy at `p_src` is `h` (bisection
/// on the pure fluid, monotone at a supercritical pressure; 1e-10 K).
fn temperature_for_enthalpy(f: &RealFluid, p_src: f64, h: f64) -> f64 {
    let (mut lo, mut hi) = match f.metadata().name {
        Some("NitrousOxide") => (183.0, 600.0),
        _ => (64.0, 500.0),
    };
    for _ in 0..200 {
        let mid = 0.5 * (lo + hi);
        if f.enthalpy(p_src, mid).unwrap() < h {
            lo = mid;
        } else {
            hi = mid;
        }
        if hi - lo < 1e-10 {
            break;
        }
    }
    0.5 * (lo + hi)
}

// ── the networks ──────────────────────────────────────────────────────────

fn heos(name: &str) -> Value {
    json!({ "model": "realFluid", "params": { "fluidName": name, "backend": "heos" } })
}

struct Builder {
    variant: Variant,
    nodes: Vec<Value>,
    branches: Vec<Value>,
}

impl Builder {
    fn node(&mut self, id: &str, boundary: bool, p: f64, t: f64, volume: f64) {
        let mut n = json!({ "id": id, "type": if boundary { "boundary" } else { "internal" },
                            "pressure": p, "temperature": t });
        if !boundary {
            n["volume"] = json!(volume);
        }
        if let Variant::Mixture(y) = self.variant {
            n["fluid"] = json!("gas");
            n["massFractions"] = json!({ "he": y, "sub": 1.0 - y });
        }
        self.nodes.push(n);
    }

    fn branch(&mut self, id: &str, from: &str, to: &str, component: Value) {
        self.branches
            .push(json!({ "id": id, "from": from, "to": to, "component": component }));
    }
}

const USER_K_CODE: &str = r#"
    const metadata = #{ name: "kRes", params: [#{ name: "K", "default": 2, min: 0 }] };
    fn pressure_drop(args) {
        args.params.K * args.mdot * abs(args.mdot) / (2.0 * args.rho * args.area * args.area)
    }
"#;

fn compressor_map() -> Value {
    let speeds = [30000.0, 40000.0, 50000.0];
    let flow: Vec<Vec<f64>> = speeds
        .iter()
        .map(|n| [0.20, 0.26, 0.30, 0.31].map(|w| w * n / 50000.0).to_vec())
        .collect();
    let pr: Vec<Vec<f64>> = speeds
        .iter()
        .map(|n| {
            let k = (n / 50000.0) * (n / 50000.0);
            [1.6, 1.4, 1.0, 0.5].map(|r| 1.0 + r * k).to_vec()
        })
        .collect();
    json!({
        "speeds": speeds, "betas": [0.0, 0.4, 0.8, 1.0], "flow": flow, "pressureRatio": pr,
        "efficiency": [[0.70, 0.78, 0.76, 0.68], [0.72, 0.80, 0.78, 0.70], [0.71, 0.79, 0.77, 0.69]],
        "source": "parametric test map"
    })
}

/// The component under test, given its inlet `(P, T)` and the pressure it
/// discharges toward.
fn component(kind: ComponentKind, p_in: f64, t_in: f64, p_down: f64) -> Value {
    match kind {
        ComponentKind::Pipe => {
            json!({ "type": "pipe", "length": 1.0, "diameter": 0.004, "roughness": 1e-6 })
        }
        ComponentKind::Orifice => json!({ "type": "orifice", "area": 1e-5, "cd": 0.6 }),
        ComponentKind::CavitatingVenturi => json!({ "type": "cavitatingVenturi",
            "throatArea": 1e-5, "cd": 0.9, "recoveryFactor": 0.55 }),
        ComponentKind::Resistance => json!({ "type": "resistance", "k": 2.0, "area": 1e-5 }),
        ComponentKind::Valve => {
            json!({ "type": "valve", "area": 1e-5, "cd": 0.6, "position": 0.5 })
        }
        ComponentKind::CheckValve => json!({ "type": "checkValve", "area": 1e-5, "cd": 0.6 }),
        ComponentKind::DynamicCheckValve => json!({ "type": "dynamicCheckValve",
            "area": 1e-5, "cd": 0.6, "mass": 0.01, "springRate": 100.0, "preload": 0.01,
            "damping": 1.0, "stroke": 0.005, "initialPosition": 1.0 }),
        ComponentKind::ReliefValve => json!({ "type": "reliefValve",
            "crackPressure": 1e3, "fullOpenPressure": 1e4, "area": 1e-5, "cd": 0.6 }),
        ComponentKind::Pump => json!({ "type": "pump",
            "curve": [[0.0, 1e5], [1e-3, 5e4], [2e-3, 0.0]], "efficiency": 0.7 }),
        ComponentKind::Bend => json!({ "type": "bend", "diameter": 0.004, "angle": 90,
            "rOverD": 2, "roughness": 1e-6 }),
        ComponentKind::AreaChange => {
            json!({ "type": "areaChange", "areaIn": 1e-5, "areaOut": 2e-5 })
        }
        ComponentKind::FlowSource => json!({ "type": "flowSource", "massFlow": FEED_MDOT }),
        ComponentKind::Regulator => json!({ "type": "regulator",
            "setPressure": 0.5 * (p_in + p_down), "maxCdA": 1e-5 }),
        ComponentKind::HeatedPipe => json!({ "type": "heatedPipe", "length": 1.0,
            "diameter": 0.004, "roughness": 1e-6, "ua": 2.0, "wallTemperature": t_in + 50.0 }),
        ComponentKind::DpTable => {
            json!({ "type": "dpTable", "points": [[0.0, 0.0], [0.01, 1e4], [1.0, 1e8]] })
        }
        ComponentKind::CustomResistance => {
            json!({ "type": "customResistance", "k": 2.0, "area": 1e-5 })
        }
        ComponentKind::RectChannel => json!({ "type": "rectChannel",
            "width": 1e-3, "height": 5e-4, "length": 0.1 }),
        ComponentKind::CapillaryChannel => json!({ "type": "capillaryChannel",
            "width": 100e-6, "height": 50e-6, "length": 5e-3, "contactAngle": 30 }),
        ComponentKind::Injector => json!({ "type": "injector", "area": 1e-5, "cd": 0.75 }),
        ComponentKind::Nozzle => {
            json!({ "type": "nozzle", "throatArea": 1e-6, "areaRatio": 4.0 })
        }
        ComponentKind::HeatExchanger => json!({ "type": "heatExchanger", "otherBranch": "cx",
            "arrangement": "counterflow", "ua": 2.0, "k": 1.0, "area": 1e-5 }),
        ComponentKind::Turbine => json!({ "type": "turbine", "speed": 30000,
            "flowModel": "ellipse", "designMassFlow": 0.01, "designInletPressure": p_in,
            "designInletTemperature": t_in, "designPressureRatio": p_in / p_down,
            "efficiency": 0.8 }),
        ComponentKind::Compressor => {
            json!({ "type": "compressor", "speed": 40000, "map": compressor_map() })
        }
        ComponentKind::UserComponent => {
            json!({ "type": "userComponent", "component": "kRes", "area": 1e-5 })
        }
    }
}

/// The network of one case, or `None` when the variant cannot express it.
fn network(
    kind: ComponentKind,
    s: Substance,
    regime: Regime,
    mode: Mode,
    variant: Variant,
) -> Value {
    let f = RealFluid::new(s.heos_name()).unwrap();
    let mut b = Builder {
        variant,
        nodes: Vec::new(),
        branches: Vec::new(),
    };
    let (end_time, inlet_t);
    if let Some(x) = regime.quality() {
        // src (supercritical, h = h(P_t, x)) → flowSource → in → c → m → r
        // → out.
        let (p_t, p_src) = two_phase_levels(s);
        let sat = f.saturation(p_t).unwrap();
        let h = sat.hf + x * (sat.hg - sat.hf);
        let t_src = temperature_for_enthalpy(&f, p_src, h);
        let t_vap = sat.tsat + 10.0;
        inlet_t = sat.tsat;
        // The inlet starts as vapor (a mixture node cannot start from a
        // quality) and fills with the feed: 1e-6 m³ of N₂ vapor at 0.5 MPa
        // is 2e-5 kg, and of the x = 0.05 mixture 2.6e-4 kg, against
        // 2.5e-3 kg fed in 0.5 s.
        end_time = 0.5;
        b.node("src", true, p_src, t_src, 0.0);
        b.node("in", false, p_t * 1.02, t_vap, 1e-6);
        b.node("m", false, p_t * 1.01, t_vap, 1e-6);
        b.node("out", true, p_t, t_vap, 0.0);
        let resistance = json!({ "type": "resistance", "k": 2.0, "area": 1e-5 });
        if kind == ComponentKind::FlowSource {
            b.branch("c", "src", "in", component(kind, p_src, t_src, p_t));
            b.branch("r0", "in", "m", resistance.clone());
        } else {
            b.branch(
                "feed",
                "src",
                "in",
                json!({ "type": "flowSource", "massFlow": FEED_MDOT }),
            );
            b.branch(
                "c",
                "in",
                "m",
                component(kind, p_t * 1.02, sat.tsat, p_t * 1.01),
            );
        }
        b.branch("r", "m", "out", resistance);
    } else {
        // in → c → m → r → out.
        let (p_in, t_in, p_out) = single_phase_levels(s, regime);
        // A pump lifts the stream: the downstream resistance takes it back
        // to the inlet pressure.
        let p_out = if kind == ComponentKind::Pump {
            p_in
        } else {
            p_out
        };
        let p_mid = 0.5 * (p_in + p_out);
        inlet_t = t_in;
        end_time = 0.05;
        b.node("in", true, p_in, t_in, 0.0);
        b.node("m", false, p_mid, t_in, 1e-4);
        b.node("out", true, p_out, t_in, 0.0);
        b.branch("c", "in", "m", component(kind, p_in, t_in, p_mid));
        b.branch(
            "r",
            "m",
            "out",
            json!({ "type": "resistance", "k": 2.0, "area": 1e-5 }),
        );
    }
    if kind == ComponentKind::HeatExchanger {
        // The other stream: vapor of the same fluid, 100 K warmer than the
        // inlet under test (or 300 K above its saturation temperature).
        let p = 1.0e6;
        let t_hot = inlet_t + 100.0;
        b.node("cin", true, p, t_hot, 0.0);
        b.node("cm", false, 0.95 * p, t_hot, 1e-4);
        b.node("cout", true, 0.9 * p, t_hot, 0.0);
        b.branch(
            "cx",
            "cin",
            "cm",
            json!({ "type": "pipe", "length": 1.0, "diameter": 0.004, "roughness": 1e-6 }),
        );
        b.branch(
            "c2",
            "cm",
            "cout",
            json!({ "type": "resistance", "k": 2.0, "area": 1e-5 }),
        );
    }
    let mut m = json!({
        "settings": { "mode": mode.as_str(), "dt": 0.01, "endTime": end_time,
                      "tolerance": 1e-10, "maxIterations": 200 },
        "fluid": heos(s.heos_name()),
        "nodes": b.nodes,
        "branches": b.branches,
    });
    if let Variant::Mixture(_) = variant {
        m["fluids"] = json!({
            "he": heos("Helium"),
            "sub": heos(s.heos_name()),
            "gas": { "model": "realMixture", "params": { "components": ["he", "sub"] } }
        });
    }
    if kind == ComponentKind::UserComponent {
        m["componentLibrary"] = json!({ "kRes": { "code": USER_K_CODE } });
    }
    m
}

// ── solving ───────────────────────────────────────────────────────────────

/// A solve's comparable content, or why it has none.
type Outcome = Result<Value, String>;

/// Keys of solver bookkeeping: iteration counts, residual norms and
/// continuation records, which are not physical outputs.
const BOOKKEEPING: &[&str] = &[
    "iterations",
    "newtonIterations",
    "residual",
    "ptcDeltaTau",
    "ptcShrinks",
    "stepResiduals",
    "stepResidualsScaled",
    "stepNewtonIterations",
    "stepOuterIterations",
    "outerCapSteps",
    "energyClosure",
    "perf",
    "timing",
];

fn strip(v: &mut Value) {
    match v {
        Value::Object(o) => {
            for k in BOOKKEEPING {
                o.remove(*k);
            }
            for (_, c) in o.iter_mut() {
                strip(c);
            }
        }
        Value::Array(a) => a.iter_mut().for_each(strip),
        _ => {}
    }
}

/// The public solve: the full result as JSON.
fn solve_public(c: &NetworkConfig, mode: Mode) -> Outcome {
    let r = match mode {
        Mode::Steady => solve_steady(c, SteadyOptions::default())
            .map_err(|e| e.to_string())
            .and_then(|r| {
                if r.converged {
                    serde_json::to_value(&r).map_err(|e| e.to_string())
                } else {
                    Err("not converged".into())
                }
            }),
        Mode::Transient => solve_transient(c, TransientOptions::default())
            .map_err(|e| e.to_string())
            .and_then(|r| {
                if r.converged {
                    serde_json::to_value(&r).map_err(|e| e.to_string())
                } else {
                    Err("not converged".into())
                }
            }),
    };
    r.map(|mut v| {
        strip(&mut v);
        v
    })
}

/// The node states and branch flows of a kernel state.
fn state_json(ctx: &SolverContext, s: &StepState) -> Value {
    let mut nodes = Map::new();
    for (i, n) in ctx.nodes.iter().enumerate() {
        nodes.insert(
            n.id.to_string(),
            json!({
                "pressure": s.node_p[i], "temperature": s.node_t[i], "density": s.node_rho[i],
                "enthalpy": s.h(i), "quality": s.quality(i),
                "phase": s.node_phase.as_ref().and_then(|p| p[i]).map(|p| p.as_str()),
            }),
        );
    }
    let mut branches = Map::new();
    for (j, b) in ctx.branches.iter().enumerate() {
        branches.insert(b.id.to_string(), json!({ "mdot": s.mdots[j] }));
    }
    json!({ "nodes": nodes, "branches": branches })
}

/// The solver kernel without validation (the refused kinds): steady, or
/// fixed backward-Euler steps of `dt` to `endTime`, each state recorded.
fn solve_kernel(c: &NetworkConfig, mode: Mode) -> Outcome {
    let mut ctx = build_solver_context(c).map_err(|e| e.to_string())?;
    let mut state = create_initial_state(&ctx, c).map_err(|e| e.to_string())?;
    match mode {
        Mode::Steady => {
            let mut o = steady_step_controls(&c.settings).options();
            let r = solve_state_step(&mut ctx, &mut state, &mut o).map_err(|e| e.to_string())?;
            if !r.converged() {
                return Err("not converged".into());
            }
            Ok(state_json(&ctx, &state))
        }
        Mode::Transient => {
            let dt = c.settings.dt.unwrap();
            let steps = (c.settings.end_time.unwrap() / dt).round() as usize;
            let mut history = Vec::new();
            for k in 1..=steps {
                let prev = state.clone();
                let mut o = transient_step_controls(&c.settings).options();
                o.dt = Some(dt);
                o.t = Some(dt * k as f64);
                o.prev_state = Some(&prev);
                let r =
                    solve_state_step(&mut ctx, &mut state, &mut o).map_err(|e| e.to_string())?;
                if !r.converged() {
                    return Err(format!("step {k} not converged"));
                }
                history.push(state_json(&ctx, &state));
            }
            Ok(Value::Array(history))
        }
    }
}

// ── comparison ────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
struct Disagreement {
    path: String,
    reference: String,
    value: String,
    /// Relative size for numbers; infinite for a shape or text mismatch.
    rel: f64,
}

/// The scale floor of a quantity with an arbitrary reference: specific
/// enthalpy and internal energy \[J/kg\] pass through zero at the
/// reference state of the equation of state, so their relative difference
/// is taken against 1e5 J/kg (the order of N₂'s latent heat, 2.0e5 J/kg at
/// 0.1 MPa), entropy against 1e3 J/(kg·K).
fn reference_floor(path: &str) -> f64 {
    let field = path
        .rsplit('.')
        .next()
        .unwrap_or("")
        .split('[')
        .next()
        .unwrap_or("");
    match field {
        "enthalpy" | "internalEnergy" | "h" => 1e5,
        "entropy" => 1e3,
        _ => 0.0,
    }
}

fn compare(path: &str, a: &Value, b: &Value, rel_tol: f64, out: &mut Vec<Disagreement>) {
    let mut push = |rel: f64| {
        out.push(Disagreement {
            path: path.to_string(),
            reference: a.to_string(),
            value: b.to_string(),
            rel,
        });
    };
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            let (x, y) = (x.as_f64().unwrap(), y.as_f64().unwrap());
            let d = (x - y).abs();
            let scale = x.abs().max(y.abs()).max(reference_floor(path));
            if d > 1e-12 && d > rel_tol * scale {
                push(d / scale);
            }
        }
        (Value::Object(x), Value::Object(y)) => {
            for (k, va) in x {
                match y.get(k) {
                    Some(vb) => compare(&format!("{path}.{k}"), va, vb, rel_tol, out),
                    None if va.is_null() => {}
                    None => out.push(Disagreement {
                        path: format!("{path}.{k}"),
                        reference: va.to_string(),
                        value: "absent".into(),
                        rel: f64::INFINITY,
                    }),
                }
            }
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
            for (i, (va, vb)) in x.iter().zip(y).enumerate() {
                compare(&format!("{path}[{i}]"), va, vb, rel_tol, out);
            }
        }
        _ if a == b => {}
        _ => push(f64::INFINITY),
    }
}

/// Continuity at Y_He → 0: the step `d₁` from Y_He = 0 to `y` against the
/// step `d₂` from `y` to `2y`.  A property continuous and differentiable in
/// Y_He has `d₁ = d₂ + O(y²)`; a jump at 0⁺ has `d₁ ≫ d₂`.  A field fails
/// when `d₁ > 2 d₂` beyond the pure-limit bar (1e-9 relative, 1e-12
/// absolute); a field whose shape changes between 0 and `y` fails outright.
fn compare_continuity(path: &str, z: &Value, s: &Value, s2: &Value, out: &mut Vec<Disagreement>) {
    match (z, s, s2) {
        (Value::Number(a), Value::Number(b), Value::Number(c)) => {
            let (a, b, c) = (
                a.as_f64().unwrap(),
                b.as_f64().unwrap(),
                c.as_f64().unwrap(),
            );
            let (d1, d2) = ((b - a).abs(), (c - b).abs());
            let scale = a.abs().max(b.abs()).max(reference_floor(path));
            let bar = (PURE_TOL * scale).max(1e-12);
            if d1 > bar && d1 > 2.0 * d2 + bar {
                out.push(Disagreement {
                    path: path.to_string(),
                    reference: a.to_string(),
                    value: format!("{b} (2y: {c})"),
                    rel: d1 / scale,
                });
            }
        }
        (Value::Object(x), Value::Object(y), Value::Object(w)) => {
            for (k, va) in x {
                match (y.get(k), w.get(k)) {
                    (Some(vb), Some(vc)) => {
                        compare_continuity(&format!("{path}.{k}"), va, vb, vc, out);
                    }
                    (None, _) if va.is_null() => {}
                    (vb, _) => out.push(Disagreement {
                        path: format!("{path}.{k}"),
                        reference: va.to_string(),
                        value: vb.map_or("absent".into(), Value::to_string),
                        rel: f64::INFINITY,
                    }),
                }
            }
        }
        (Value::Array(x), Value::Array(y), Value::Array(w))
            if x.len() == y.len() && y.len() == w.len() =>
        {
            for (i, ((va, vb), vc)) in x.iter().zip(y).zip(w).enumerate() {
                compare_continuity(&format!("{path}[{i}]"), va, vb, vc, out);
            }
        }
        _ if z == s => {}
        _ => out.push(Disagreement {
            path: path.to_string(),
            reference: z.to_string(),
            value: s.to_string(),
            rel: f64::INFINITY,
        }),
    }
}

/// The continuity verdict of the runs at Y_He = 0, `y` and `2y`.
fn continuity_verdict(zero: &Outcome, small: &Outcome, small2: &Outcome) -> Verdict {
    let z = match zero {
        Ok(z) => z,
        Err(e) => return Verdict::NotApplicable(e.clone()),
    };
    let (s, s2) = match (small, small2) {
        (Err(e), _) | (_, Err(e)) => return Verdict::Error(e.clone()),
        (Ok(s), Ok(s2)) => (s, s2),
    };
    let (mut z, mut s, mut s2) = (z.clone(), s.clone(), s2.clone());
    for v in [&mut z, &mut s, &mut s2] {
        drop_mixture_only(v);
    }
    let mut out = Vec::new();
    compare_continuity("", &z, &s, &s2, &mut out);
    if out.is_empty() {
        Verdict::Pass
    } else {
        Verdict::Differs(out)
    }
}

/// Keys only the mixture result carries (its composition).
fn drop_mixture_only(v: &mut Value) {
    match v {
        Value::Object(o) => {
            o.remove("massFractions");
            o.remove("partialPressures");
            o.remove("condensateFractions");
            o.remove("moleFractions");
            for (_, c) in o.iter_mut() {
                drop_mixture_only(c);
            }
        }
        Value::Array(a) => a.iter_mut().for_each(drop_mixture_only),
        _ => {}
    }
}

/// The outcome of one (mode, comparison).
#[derive(Debug, Clone)]
enum Verdict {
    /// The pure reference itself does not solve: not applicable.
    NotApplicable(String),
    Pass,
    /// The mixture run errs where the pure one solves.
    Error(String),
    Differs(Vec<Disagreement>),
}

impl Verdict {
    fn is_failure(&self) -> bool {
        matches!(self, Verdict::Error(_) | Verdict::Differs(_))
    }

    fn summary(&self) -> String {
        match self {
            Verdict::NotApplicable(e) => format!("n/a ({})", short(e)),
            Verdict::Pass => "pass".into(),
            Verdict::Error(e) => format!("error: {}", short(e)),
            Verdict::Differs(d) => groups(d)
                .iter()
                .take(4)
                .map(|g| g.line())
                .collect::<Vec<_>>()
                .join("; "),
        }
    }
}

/// Disagreements of one field, over nodes or branches and time steps.
struct Group {
    field: String,
    count: usize,
    worst: Disagreement,
}

impl Group {
    fn line(&self) -> String {
        let size = if self.worst.rel.is_finite() {
            format!("{:.1e}", self.worst.rel)
        } else {
            format!(
                "{} vs {}",
                short(&self.worst.reference),
                short(&self.worst.value)
            )
        };
        format!("{} ×{} {}", self.field, self.count, size)
    }
}

/// `nodes.in.quality[3]` → `node quality`; `branches.c.mach` → `c mach`.
fn field_of(path: &str) -> String {
    let p: String = path
        .split('[')
        .enumerate()
        .map(|(i, s)| {
            if i == 0 {
                s
            } else {
                s.split_once(']').map_or("", |(_, r)| r)
            }
        })
        .collect();
    p.trim_start_matches('.').to_string()
}

/// Groups by field, numeric ones first by size, then shape mismatches.
fn groups(d: &[Disagreement]) -> Vec<Group> {
    let mut out: Vec<Group> = Vec::new();
    for x in d {
        let field = field_of(&x.path);
        match out.iter_mut().find(|g| g.field == field) {
            Some(g) => {
                g.count += 1;
                if x.rel > g.worst.rel {
                    g.worst = x.clone();
                }
            }
            None => out.push(Group {
                field,
                count: 1,
                worst: x.clone(),
            }),
        }
    }
    out.sort_by(|a, b| {
        let key = |g: &Group| (g.worst.rel.is_infinite(), -g.worst.rel);
        let (ka, kb) = (key(a), key(b));
        ka.0.cmp(&kb.0).then(ka.1.total_cmp(&kb.1))
    });
    out
}

fn short(s: &str) -> String {
    let s = s.replace('|', "/").replace('\n', " ");
    if s.chars().count() > 90 {
        format!("{}…", s.chars().take(90).collect::<String>())
    } else {
        s
    }
}

fn verdict(reference: &Outcome, run: &Outcome, rel_tol: f64) -> Verdict {
    let a = match reference {
        Ok(a) => a,
        Err(e) => return Verdict::NotApplicable(e.clone()),
    };
    match run {
        Err(e) => Verdict::Error(e.clone()),
        Ok(b) => {
            let (mut a, mut b) = (a.clone(), b.clone());
            drop_mixture_only(&mut a);
            drop_mixture_only(&mut b);
            let mut out = Vec::new();
            compare("", &a, &b, rel_tol, &mut out);
            if out.is_empty() {
                Verdict::Pass
            } else {
                Verdict::Differs(out)
            }
        }
    }
}

/// The class of one field disagreement, for the matrix.
///
/// * `Q` the dome report: phase `twoPhase` read as `vapor`, the quality
///   absent, and the properties a pure two-phase state does not publish
///   (conductivity, sound speed, Mach) published.
/// * `L` the phase label of a gas above T_c below P_c (`vapor` read as
///   `supercritical`).
/// * `M` a liquid read as `vapor` once a second component is present.
/// * `C` the isobaric specific heat in the dome: absent at Y_He = 0, finite
///   and of order 1e12 J/(kg·K) or more at Y_He = 1e-9.
/// * `O` a component output of another shape (a nozzle regime, a thrust
///   reported or not, a warning).
/// * `X` a numeric disagreement; the matrix gives the worst relative size.
fn class_of(g: &Group) -> char {
    let leaf = g.field.rsplit('.').next().unwrap_or("");
    let (a, b) = (g.worst.reference.as_str(), g.worst.value.as_str());
    match leaf {
        "phase" if a.contains("twoPhase") => 'Q',
        "phase" if a.contains("liquid") || b.contains("liquid") => 'M',
        "phase" => 'L',
        "quality" => 'Q',
        "thermalConductivity" | "speedOfSound" | "mach" if a == "null" || b == "null" => 'Q',
        "specificHeat" if a == "null" || b == "null" => 'C',
        _ if g.worst.rel.is_finite() => 'X',
        _ => 'O',
    }
}

/// The matrix cell of one verdict: `ok`, `n/a`, an error code (`F` the
/// mixture `(P, h)` flash fails, `N` the mixture solve does not converge,
/// `E` another error), or the disagreement classes with the worst numeric
/// size.
fn cell(v: &Verdict) -> String {
    match v {
        Verdict::NotApplicable(_) => "n/a".into(),
        Verdict::Pass => "ok".into(),
        Verdict::Error(e) if e.contains("flash did not converge") => "F".into(),
        Verdict::Error(e) if e.contains("not converged") => "N".into(),
        Verdict::Error(e) if e.contains("isobaric specific heat") => "Ecp".into(),
        Verdict::Error(_) => "E".into(),
        Verdict::Differs(d) => {
            let gs = groups(d);
            let mut classes: Vec<char> = gs.iter().map(class_of).collect();
            classes.sort_unstable();
            classes.dedup();
            let worst = gs
                .iter()
                .filter(|g| class_of(g) == 'X')
                .map(|g| g.worst.rel)
                .fold(0.0, f64::max);
            classes
                .iter()
                .map(|c| {
                    if *c == 'X' {
                        format!("X{worst:.0e}")
                    } else {
                        c.to_string()
                    }
                })
                .collect::<Vec<_>>()
                .join(",")
        }
    }
}

/// Y_He of the continuity run.
const Y_SMALL: f64 = 1e-9;
/// Tolerance of the pure limit (Y_He = 0 against the pure fluid).
const PURE_TOL: f64 = 1e-9;

struct ModeReport {
    mode: Mode,
    /// Y_He = 0 against the pure fluid.
    limit: Verdict,
    /// Y_He = 1e-9 against Y_He = 0.
    continuity: Verdict,
    /// The public solve refused the mixture (a refused kind).
    refusal: Option<String>,
}

struct CaseReport {
    kind: ComponentKind,
    substance: Substance,
    regime: Regime,
    modes: Vec<ModeReport>,
}

impl CaseReport {
    fn failed(&self) -> bool {
        self.modes
            .iter()
            .any(|m| m.limit.is_failure() || m.continuity.is_failure())
    }

    fn details(&self) -> String {
        let mut s = String::new();
        for m in &self.modes {
            if let Some(e) = &m.refusal {
                let _ = writeln!(s, "{} public solve: {}", m.mode.as_str(), short(e));
            }
            for (what, v) in [("limit", &m.limit), ("continuity", &m.continuity)] {
                let _ = writeln!(s, "{} {}: {}", m.mode.as_str(), what, v.summary());
                if let Verdict::Differs(d) = v {
                    for g in groups(d) {
                        let _ = writeln!(
                            s,
                            "    {} ×{}: worst {}: {} vs {} (rel {:.2e})",
                            g.field,
                            g.count,
                            g.worst.path,
                            short(&g.worst.reference),
                            short(&g.worst.value),
                            g.worst.rel
                        );
                    }
                }
            }
        }
        s
    }
}

fn run_case(kind: ComponentKind, substance: Substance, regime: Regime) -> CaseReport {
    let mut modes = Vec::new();
    for mode in [Mode::Steady, Mode::Transient] {
        let c = |v| cfg(network(kind, substance, regime, mode, v));
        let pure = solve_public(&c(Variant::Pure), mode);
        let solve = |v| {
            if refused(kind) {
                solve_kernel(&c(v), mode)
            } else {
                solve_public(&c(v), mode)
            }
        };
        let refusal = if refused(kind) {
            solve_public(&c(Variant::Mixture(0.0)), mode).err()
        } else {
            None
        };
        let zero = solve(Variant::Mixture(0.0));
        let small = solve(Variant::Mixture(Y_SMALL));
        let small2 = solve(Variant::Mixture(2.0 * Y_SMALL));
        // The refused kinds run the kernel path on both sides, so the
        // comparison is like for like; the public pure solve only gates
        // applicability.
        let pure = if refused(kind) {
            pure.and_then(|_| solve_kernel(&c(Variant::Pure), mode))
        } else {
            pure
        };
        modes.push(ModeReport {
            mode,
            limit: verdict(&pure, &zero, PURE_TOL),
            continuity: match &pure {
                Err(e) => Verdict::NotApplicable(e.clone()),
                Ok(_) => continuity_verdict(&zero, &small, &small2),
            },
            refusal,
        });
    }
    CaseReport {
        kind,
        substance,
        regime,
        modes,
    }
}

fn check(kind: ComponentKind, substance: Substance, regime: Regime) {
    let r = run_case(kind, substance, regime);
    assert!(
        !r.failed(),
        "{} {} {}:\n{}",
        kind.as_str(),
        substance.label(),
        regime.label(),
        r.details()
    );
}

// ── the case list ─────────────────────────────────────────────────────────

macro_rules! cases {
    ($( $(#[$attr:meta])* $name:ident: $kind:ident, $sub:ident, $regime:ident; )*) => {
        $(
            #[test]
            $(#[$attr])*
            fn $name() {
                check(ComponentKind::$kind, Substance::$sub, Regime::$regime);
            }
        )*
        const CASES: &[(ComponentKind, Substance, Regime)] = &[
            $( (ComponentKind::$kind, Substance::$sub, Regime::$regime), )*
        ];
    };
}

cases! {
    #[ignore = "pure-limit: compressed-liquid (P, h) flash does not converge"]
    pipe_n2_liquid: Pipe, N2, Liquid;
    #[ignore = "pure-limit: dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    pipe_n2_x05: Pipe, N2, X05;
    #[ignore = "pure-limit: dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    pipe_n2_x50: Pipe, N2, X50;
    #[ignore = "pure-limit: dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    pipe_n2_x95: Pipe, N2, X95;
    pipe_n2_vapor: Pipe, N2, Vapor;
    #[ignore = "pure-limit: gas above T_c labeled supercritical"]
    pipe_n2_hot_gas: Pipe, N2, HotGas;
    #[ignore = "pure-limit: mixture solve stalls at the 1e-10 bar"]
    pipe_n2_supercritical: Pipe, N2, Supercritical;
    #[ignore = "pure-limit: liquid labeled vapor with a trace gas"]
    pipe_n2o_liquid: Pipe, N2o, Liquid;
    #[ignore = "pure-limit: mixture solve fails in the dome; dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+; differs at the solve tolerance"]
    pipe_n2o_x05: Pipe, N2o, X05;
    #[ignore = "pure-limit: dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    pipe_n2o_x50: Pipe, N2o, X50;
    #[ignore = "pure-limit: dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    pipe_n2o_x95: Pipe, N2o, X95;
    #[ignore = "pure-limit: compressed-liquid (P, h) flash does not converge"]
    orifice_n2_liquid: Orifice, N2, Liquid;
    #[ignore = "pure-limit: restriction misses the HEM law (no two-phase flag, no quality); dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    orifice_n2_x05: Orifice, N2, X05;
    #[ignore = "pure-limit: restriction misses the HEM law (no two-phase flag, no quality); mixture solve fails in the dome; dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    orifice_n2_x50: Orifice, N2, X50;
    #[ignore = "pure-limit: restriction misses the HEM law (no two-phase flag, no quality); mixture solve fails in the dome; dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    orifice_n2_x95: Orifice, N2, X95;
    orifice_n2_vapor: Orifice, N2, Vapor;
    #[ignore = "pure-limit: gas above T_c labeled supercritical"]
    orifice_n2_hot_gas: Orifice, N2, HotGas;
    orifice_n2_supercritical: Orifice, N2, Supercritical;
    #[ignore = "pure-limit: liquid labeled vapor with a trace gas"]
    orifice_n2o_liquid: Orifice, N2o, Liquid;
    #[ignore = "pure-limit: restriction misses the HEM law (no two-phase flag, no quality); dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    orifice_n2o_x05: Orifice, N2o, X05;
    #[ignore = "pure-limit: restriction misses the HEM law (no two-phase flag, no quality); dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    orifice_n2o_x50: Orifice, N2o, X50;
    #[ignore = "pure-limit: restriction misses the HEM law (no two-phase flag, no quality); dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    orifice_n2o_x95: Orifice, N2o, X95;
    #[ignore = "pure-limit: compressed-liquid (P, h) flash does not converge"]
    cavitating_venturi_n2_liquid: CavitatingVenturi, N2, Liquid;
    cavitating_venturi_n2_x05: CavitatingVenturi, N2, X05;
    cavitating_venturi_n2_x50: CavitatingVenturi, N2, X50;
    cavitating_venturi_n2_x95: CavitatingVenturi, N2, X95;
    #[ignore = "pure-limit: no vapor pressure (saturation unsupported)"]
    cavitating_venturi_n2_vapor: CavitatingVenturi, N2, Vapor;
    cavitating_venturi_n2_hot_gas: CavitatingVenturi, N2, HotGas;
    cavitating_venturi_n2_supercritical: CavitatingVenturi, N2, Supercritical;
    #[ignore = "pure-limit: no vapor pressure (saturation unsupported); liquid labeled vapor with a trace gas"]
    cavitating_venturi_n2o_liquid: CavitatingVenturi, N2o, Liquid;
    cavitating_venturi_n2o_x05: CavitatingVenturi, N2o, X05;
    cavitating_venturi_n2o_x50: CavitatingVenturi, N2o, X50;
    cavitating_venturi_n2o_x95: CavitatingVenturi, N2o, X95;
    #[ignore = "pure-limit: compressed-liquid (P, h) flash does not converge"]
    resistance_n2_liquid: Resistance, N2, Liquid;
    #[ignore = "pure-limit: dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    resistance_n2_x05: Resistance, N2, X05;
    #[ignore = "pure-limit: dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    resistance_n2_x50: Resistance, N2, X50;
    #[ignore = "pure-limit: dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    resistance_n2_x95: Resistance, N2, X95;
    resistance_n2_vapor: Resistance, N2, Vapor;
    #[ignore = "pure-limit: gas above T_c labeled supercritical"]
    resistance_n2_hot_gas: Resistance, N2, HotGas;
    resistance_n2_supercritical: Resistance, N2, Supercritical;
    #[ignore = "pure-limit: compressed-liquid (P, h) flash does not converge"]
    valve_n2_liquid: Valve, N2, Liquid;
    #[ignore = "pure-limit: restriction misses the HEM law (no two-phase flag, no quality); dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    valve_n2_x05: Valve, N2, X05;
    #[ignore = "pure-limit: restriction misses the HEM law (no two-phase flag, no quality); dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    valve_n2_x50: Valve, N2, X50;
    #[ignore = "pure-limit: restriction misses the HEM law (no two-phase flag, no quality); dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    valve_n2_x95: Valve, N2, X95;
    valve_n2_vapor: Valve, N2, Vapor;
    #[ignore = "pure-limit: gas above T_c labeled supercritical"]
    valve_n2_hot_gas: Valve, N2, HotGas;
    valve_n2_supercritical: Valve, N2, Supercritical;
    #[ignore = "pure-limit: compressed-liquid (P, h) flash does not converge"]
    check_valve_n2_liquid: CheckValve, N2, Liquid;
    #[ignore = "pure-limit: dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    check_valve_n2_x05: CheckValve, N2, X05;
    #[ignore = "pure-limit: dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    check_valve_n2_x50: CheckValve, N2, X50;
    #[ignore = "pure-limit: dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    check_valve_n2_x95: CheckValve, N2, X95;
    check_valve_n2_vapor: CheckValve, N2, Vapor;
    #[ignore = "pure-limit: gas above T_c labeled supercritical"]
    check_valve_n2_hot_gas: CheckValve, N2, HotGas;
    #[ignore = "pure-limit: mixture solve stalls at the 1e-10 bar"]
    check_valve_n2_supercritical: CheckValve, N2, Supercritical;
    #[ignore = "pure-limit: compressed-liquid (P, h) flash does not converge"]
    dynamic_check_valve_n2_liquid: DynamicCheckValve, N2, Liquid;
    #[ignore = "pure-limit: dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    dynamic_check_valve_n2_x05: DynamicCheckValve, N2, X05;
    #[ignore = "pure-limit: dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    dynamic_check_valve_n2_x50: DynamicCheckValve, N2, X50;
    #[ignore = "pure-limit: dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    dynamic_check_valve_n2_x95: DynamicCheckValve, N2, X95;
    dynamic_check_valve_n2_vapor: DynamicCheckValve, N2, Vapor;
    #[ignore = "pure-limit: gas above T_c labeled supercritical"]
    dynamic_check_valve_n2_hot_gas: DynamicCheckValve, N2, HotGas;
    #[ignore = "pure-limit: mixture solve stalls at the 1e-10 bar"]
    dynamic_check_valve_n2_supercritical: DynamicCheckValve, N2, Supercritical;
    #[ignore = "pure-limit: compressed-liquid (P, h) flash does not converge"]
    relief_valve_n2_liquid: ReliefValve, N2, Liquid;
    #[ignore = "pure-limit: dome read as vapor without quality"]
    relief_valve_n2_x05: ReliefValve, N2, X05;
    #[ignore = "pure-limit: dome read as vapor without quality"]
    relief_valve_n2_x50: ReliefValve, N2, X50;
    #[ignore = "pure-limit: dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    relief_valve_n2_x95: ReliefValve, N2, X95;
    relief_valve_n2_vapor: ReliefValve, N2, Vapor;
    #[ignore = "pure-limit: gas above T_c labeled supercritical"]
    relief_valve_n2_hot_gas: ReliefValve, N2, HotGas;
    relief_valve_n2_supercritical: ReliefValve, N2, Supercritical;
    #[ignore = "pure-limit: compressed-liquid (P, h) flash does not converge"]
    pump_n2_liquid: Pump, N2, Liquid;
    #[ignore = "pure-limit: dome read as vapor without quality"]
    pump_n2_x05: Pump, N2, X05;
    #[ignore = "pure-limit: dome read as vapor without quality"]
    pump_n2_x50: Pump, N2, X50;
    #[ignore = "pure-limit: dome read as vapor without quality"]
    pump_n2_x95: Pump, N2, X95;
    #[ignore = "pure-limit: differs at the solve tolerance"]
    pump_n2_vapor: Pump, N2, Vapor;
    #[ignore = "pure-limit: gas above T_c labeled supercritical; differs at the solve tolerance"]
    pump_n2_hot_gas: Pump, N2, HotGas;
    pump_n2_supercritical: Pump, N2, Supercritical;
    #[ignore = "pure-limit: mixture solve stalls at the 1e-10 bar; liquid labeled vapor with a trace gas"]
    pump_n2o_liquid: Pump, N2o, Liquid;
    #[ignore = "pure-limit: mixture solve fails in the dome; dome read as vapor without quality"]
    pump_n2o_x05: Pump, N2o, X05;
    #[ignore = "pure-limit: mixture solve fails in the dome; dome read as vapor without quality"]
    pump_n2o_x50: Pump, N2o, X50;
    #[ignore = "pure-limit: mixture solve fails in the dome; dome read as vapor without quality"]
    pump_n2o_x95: Pump, N2o, X95;
    #[ignore = "pure-limit: compressed-liquid (P, h) flash does not converge"]
    bend_n2_liquid: Bend, N2, Liquid;
    #[ignore = "pure-limit: dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    bend_n2_x05: Bend, N2, X05;
    #[ignore = "pure-limit: dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    bend_n2_x50: Bend, N2, X50;
    #[ignore = "pure-limit: dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    bend_n2_x95: Bend, N2, X95;
    bend_n2_vapor: Bend, N2, Vapor;
    #[ignore = "pure-limit: gas above T_c labeled supercritical"]
    bend_n2_hot_gas: Bend, N2, HotGas;
    #[ignore = "pure-limit: mixture solve stalls at the 1e-10 bar"]
    bend_n2_supercritical: Bend, N2, Supercritical;
    #[ignore = "pure-limit: compressed-liquid (P, h) flash does not converge"]
    area_change_n2_liquid: AreaChange, N2, Liquid;
    #[ignore = "pure-limit: mixture solve fails in the dome"]
    area_change_n2_x05: AreaChange, N2, X05;
    #[ignore = "pure-limit: mixture solve fails in the dome"]
    area_change_n2_x50: AreaChange, N2, X50;
    #[ignore = "pure-limit: compressed-liquid (P, h) flash does not converge"]
    area_change_n2_x95: AreaChange, N2, X95;
    area_change_n2_vapor: AreaChange, N2, Vapor;
    #[ignore = "pure-limit: gas above T_c labeled supercritical"]
    area_change_n2_hot_gas: AreaChange, N2, HotGas;
    #[ignore = "pure-limit: mixture solve stalls at the 1e-10 bar"]
    area_change_n2_supercritical: AreaChange, N2, Supercritical;
    #[ignore = "pure-limit: compressed-liquid (P, h) flash does not converge"]
    flow_source_n2_liquid: FlowSource, N2, Liquid;
    #[ignore = "pure-limit: dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    flow_source_n2_x05: FlowSource, N2, X05;
    #[ignore = "pure-limit: dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    flow_source_n2_x50: FlowSource, N2, X50;
    #[ignore = "pure-limit: dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    flow_source_n2_x95: FlowSource, N2, X95;
    flow_source_n2_vapor: FlowSource, N2, Vapor;
    #[ignore = "pure-limit: gas above T_c labeled supercritical"]
    flow_source_n2_hot_gas: FlowSource, N2, HotGas;
    flow_source_n2_supercritical: FlowSource, N2, Supercritical;
    #[ignore = "pure-limit: compressed-liquid (P, h) flash does not converge"]
    regulator_n2_liquid: Regulator, N2, Liquid;
    #[ignore = "pure-limit: mixture solve fails in the dome; dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    regulator_n2_x05: Regulator, N2, X05;
    #[ignore = "pure-limit: dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    regulator_n2_x50: Regulator, N2, X50;
    #[ignore = "pure-limit: dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    regulator_n2_x95: Regulator, N2, X95;
    regulator_n2_vapor: Regulator, N2, Vapor;
    #[ignore = "pure-limit: gas above T_c labeled supercritical"]
    regulator_n2_hot_gas: Regulator, N2, HotGas;
    regulator_n2_supercritical: Regulator, N2, Supercritical;
    #[ignore = "pure-limit: compressed-liquid (P, h) flash does not converge"]
    heated_pipe_n2_liquid: HeatedPipe, N2, Liquid;
    #[ignore = "pure-limit: mixture solve fails in the dome; dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+; differs at the solve tolerance"]
    heated_pipe_n2_x05: HeatedPipe, N2, X05;
    #[ignore = "pure-limit: dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+; dome closure switches at Y_He = 0+"]
    heated_pipe_n2_x50: HeatedPipe, N2, X50;
    #[ignore = "pure-limit: dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+; dome closure switches at Y_He = 0+"]
    heated_pipe_n2_x95: HeatedPipe, N2, X95;
    #[ignore = "pure-limit: differs at the solve tolerance"]
    heated_pipe_n2_vapor: HeatedPipe, N2, Vapor;
    #[ignore = "pure-limit: gas above T_c labeled supercritical"]
    heated_pipe_n2_hot_gas: HeatedPipe, N2, HotGas;
    #[ignore = "pure-limit: mixture solve stalls at the 1e-10 bar"]
    heated_pipe_n2_supercritical: HeatedPipe, N2, Supercritical;
    #[ignore = "pure-limit: liquid labeled vapor with a trace gas"]
    heated_pipe_n2o_liquid: HeatedPipe, N2o, Liquid;
    #[ignore = "pure-limit: mixture solve fails in the dome; dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+; differs at the solve tolerance"]
    heated_pipe_n2o_x05: HeatedPipe, N2o, X05;
    #[ignore = "pure-limit: mixture solve fails in the dome; dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+; differs at the solve tolerance"]
    heated_pipe_n2o_x50: HeatedPipe, N2o, X50;
    #[ignore = "pure-limit: dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+; dome closure switches at Y_He = 0+"]
    heated_pipe_n2o_x95: HeatedPipe, N2o, X95;
    #[ignore = "pure-limit: compressed-liquid (P, h) flash does not converge"]
    dp_table_n2_liquid: DpTable, N2, Liquid;
    #[ignore = "pure-limit: mixture solve fails in the dome; dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    dp_table_n2_x05: DpTable, N2, X05;
    #[ignore = "pure-limit: mixture solve fails in the dome; dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    dp_table_n2_x50: DpTable, N2, X50;
    #[ignore = "pure-limit: dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    dp_table_n2_x95: DpTable, N2, X95;
    dp_table_n2_vapor: DpTable, N2, Vapor;
    #[ignore = "pure-limit: gas above T_c labeled supercritical"]
    dp_table_n2_hot_gas: DpTable, N2, HotGas;
    dp_table_n2_supercritical: DpTable, N2, Supercritical;
    #[ignore = "pure-limit: compressed-liquid (P, h) flash does not converge"]
    custom_resistance_n2_liquid: CustomResistance, N2, Liquid;
    #[ignore = "pure-limit: dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    custom_resistance_n2_x05: CustomResistance, N2, X05;
    #[ignore = "pure-limit: dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    custom_resistance_n2_x50: CustomResistance, N2, X50;
    #[ignore = "pure-limit: dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    custom_resistance_n2_x95: CustomResistance, N2, X95;
    custom_resistance_n2_vapor: CustomResistance, N2, Vapor;
    #[ignore = "pure-limit: gas above T_c labeled supercritical"]
    custom_resistance_n2_hot_gas: CustomResistance, N2, HotGas;
    custom_resistance_n2_supercritical: CustomResistance, N2, Supercritical;
    #[ignore = "pure-limit: compressed-liquid (P, h) flash does not converge"]
    rect_channel_n2_liquid: RectChannel, N2, Liquid;
    #[ignore = "pure-limit: mixture solve fails in the dome"]
    rect_channel_n2_x05: RectChannel, N2, X05;
    rect_channel_n2_x50: RectChannel, N2, X50;
    rect_channel_n2_x95: RectChannel, N2, X95;
    rect_channel_n2_vapor: RectChannel, N2, Vapor;
    #[ignore = "pure-limit: gas above T_c labeled supercritical"]
    rect_channel_n2_hot_gas: RectChannel, N2, HotGas;
    #[ignore = "pure-limit: mixture solve stalls at the 1e-10 bar"]
    rect_channel_n2_supercritical: RectChannel, N2, Supercritical;
    capillary_channel_n2_liquid: CapillaryChannel, N2, Liquid;
    capillary_channel_n2_x05: CapillaryChannel, N2, X05;
    capillary_channel_n2_x50: CapillaryChannel, N2, X50;
    capillary_channel_n2_x95: CapillaryChannel, N2, X95;
    capillary_channel_n2_vapor: CapillaryChannel, N2, Vapor;
    capillary_channel_n2_hot_gas: CapillaryChannel, N2, HotGas;
    capillary_channel_n2_supercritical: CapillaryChannel, N2, Supercritical;
    #[ignore = "pure-limit: compressed-liquid (P, h) flash does not converge"]
    injector_n2_liquid: Injector, N2, Liquid;
    #[ignore = "pure-limit: no vapor pressure (saturation unsupported); dome read as vapor without quality"]
    injector_n2_x05: Injector, N2, X05;
    #[ignore = "pure-limit: no vapor pressure (saturation unsupported); dome read as vapor without quality"]
    injector_n2_x50: Injector, N2, X50;
    #[ignore = "pure-limit: no vapor pressure (saturation unsupported); dome read as vapor without quality"]
    injector_n2_x95: Injector, N2, X95;
    #[ignore = "pure-limit: no vapor pressure (saturation unsupported)"]
    injector_n2_vapor: Injector, N2, Vapor;
    #[ignore = "pure-limit: gas above T_c labeled supercritical"]
    injector_n2_hot_gas: Injector, N2, HotGas;
    injector_n2_supercritical: Injector, N2, Supercritical;
    #[ignore = "pure-limit: liquid labeled vapor with a trace gas"]
    injector_n2o_liquid: Injector, N2o, Liquid;
    #[ignore = "pure-limit: no vapor pressure (saturation unsupported); dome read as vapor without quality"]
    injector_n2o_x05: Injector, N2o, X05;
    #[ignore = "pure-limit: no vapor pressure (saturation unsupported); dome read as vapor without quality"]
    injector_n2o_x50: Injector, N2o, X50;
    #[ignore = "pure-limit: no vapor pressure (saturation unsupported); dome read as vapor without quality"]
    injector_n2o_x95: Injector, N2o, X95;
    #[ignore = "pure-limit: compressed-liquid (P, h) flash does not converge"]
    nozzle_n2_liquid: Nozzle, N2, Liquid;
    #[ignore = "pure-limit: sound speed published in the dome; (P, s) flash fails at Y_He > 0; mixture solve fails in the dome; dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    nozzle_n2_x05: Nozzle, N2, X05;
    #[ignore = "pure-limit: sound speed published in the dome; (P, s) flash fails at Y_He > 0; dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    nozzle_n2_x50: Nozzle, N2, X50;
    #[ignore = "pure-limit: sound speed published in the dome; (P, s) flash fails at Y_He > 0; dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    nozzle_n2_x95: Nozzle, N2, X95;
    #[ignore = "pure-limit: sound speed published in the dome; (P, s) flash fails at Y_He > 0"]
    nozzle_n2_vapor: Nozzle, N2, Vapor;
    #[ignore = "pure-limit: sound speed published in the dome; (P, s) flash fails at Y_He > 0; gas above T_c labeled supercritical"]
    nozzle_n2_hot_gas: Nozzle, N2, HotGas;
    #[ignore = "pure-limit: sound speed published in the dome; (P, s) flash fails at Y_He > 0"]
    nozzle_n2_supercritical: Nozzle, N2, Supercritical;
    #[ignore = "pure-limit: compressed-liquid (P, h) flash does not converge"]
    heat_exchanger_n2_liquid: HeatExchanger, N2, Liquid;
    #[ignore = "pure-limit: c_p of a dome state read as vapor; mixture solve fails in the dome; dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+; gas above T_c labeled supercritical"]
    heat_exchanger_n2_x05: HeatExchanger, N2, X05;
    #[ignore = "pure-limit: mixture solve fails in the dome"]
    heat_exchanger_n2_x50: HeatExchanger, N2, X50;
    #[ignore = "pure-limit: c_p of a dome state read as vapor; mixture solve fails in the dome"]
    heat_exchanger_n2_x95: HeatExchanger, N2, X95;
    #[ignore = "pure-limit: gas above T_c labeled supercritical"]
    heat_exchanger_n2_vapor: HeatExchanger, N2, Vapor;
    #[ignore = "pure-limit: gas above T_c labeled supercritical"]
    heat_exchanger_n2_hot_gas: HeatExchanger, N2, HotGas;
    #[ignore = "pure-limit: mixture solve stalls at the 1e-10 bar; gas above T_c labeled supercritical"]
    heat_exchanger_n2_supercritical: HeatExchanger, N2, Supercritical;
    #[ignore = "pure-limit: compressed-liquid (P, h) flash does not converge"]
    turbine_n2_liquid: Turbine, N2, Liquid;
    #[ignore = "pure-limit: dome read as vapor without quality"]
    turbine_n2_x05: Turbine, N2, X05;
    #[ignore = "pure-limit: dome read as vapor without quality"]
    turbine_n2_x50: Turbine, N2, X50;
    #[ignore = "pure-limit: dome read as vapor without quality"]
    turbine_n2_x95: Turbine, N2, X95;
    turbine_n2_vapor: Turbine, N2, Vapor;
    #[ignore = "pure-limit: gas above T_c labeled supercritical"]
    turbine_n2_hot_gas: Turbine, N2, HotGas;
    turbine_n2_supercritical: Turbine, N2, Supercritical;
    compressor_n2_liquid: Compressor, N2, Liquid;
    #[ignore = "pure-limit: dome read as vapor without quality"]
    compressor_n2_x05: Compressor, N2, X05;
    #[ignore = "pure-limit: dome read as vapor without quality"]
    compressor_n2_x50: Compressor, N2, X50;
    #[ignore = "pure-limit: dome read as vapor without quality"]
    compressor_n2_x95: Compressor, N2, X95;
    #[ignore = "pure-limit: gas above T_c labeled supercritical"]
    compressor_n2_vapor: Compressor, N2, Vapor;
    #[ignore = "pure-limit: mixture solve stalls at the 1e-10 bar; gas above T_c labeled supercritical"]
    compressor_n2_hot_gas: Compressor, N2, HotGas;
    #[ignore = "pure-limit: mixture solve stalls at the 1e-10 bar"]
    compressor_n2_supercritical: Compressor, N2, Supercritical;
    #[ignore = "pure-limit: compressed-liquid (P, h) flash does not converge"]
    user_component_n2_liquid: UserComponent, N2, Liquid;
    #[ignore = "pure-limit: dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    user_component_n2_x05: UserComponent, N2, X05;
    #[ignore = "pure-limit: dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    user_component_n2_x50: UserComponent, N2, X50;
    #[ignore = "pure-limit: dome read as vapor without quality; c_p in the dome jumps at Y_He = 0+"]
    user_component_n2_x95: UserComponent, N2, X95;
    user_component_n2_vapor: UserComponent, N2, Vapor;
    #[ignore = "pure-limit: gas above T_c labeled supercritical"]
    user_component_n2_hot_gas: UserComponent, N2, HotGas;
    user_component_n2_supercritical: UserComponent, N2, Supercritical;
}

#[test]
fn every_component_kind_and_regime_is_a_case() {
    for kind in ComponentKind::ALL {
        for regime in Regime::ALL {
            assert!(
                CASES.contains(&(kind, Substance::N2, regime)),
                "no N2 case for {} {}",
                kind.as_str(),
                regime.label()
            );
            if runs_on_n2o(kind) && (regime.quality().is_some() || regime == Regime::Liquid) {
                assert!(
                    CASES.contains(&(kind, Substance::N2o, regime)),
                    "no N2O case for {} {}",
                    kind.as_str(),
                    regime.label()
                );
            }
        }
    }
}

#[test]
#[ignore = "slow: prints the kind × regime matrix of docs/dev/mixture-pure-limit.md"]
fn pure_limit_matrix() {
    let mut rows = String::new();
    let mut detail = String::new();
    // The cases are independent: solve them on every core, report in order.
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let next = std::sync::atomic::AtomicUsize::new(0);
    let reports: Vec<std::sync::Mutex<Option<CaseReport>>> =
        CASES.iter().map(|_| std::sync::Mutex::new(None)).collect();
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(&(kind, sub, regime)) = CASES.get(i) else {
                        break;
                    };
                    *reports[i].lock().unwrap() = Some(run_case(kind, sub, regime));
                }
            });
        }
    });
    for (i, &(kind, sub, regime)) in CASES.iter().enumerate() {
        let r = reports[i].lock().unwrap().take().unwrap();
        let cells: Vec<String> = r
            .modes
            .iter()
            .map(|m| {
                let c = cell(&m.continuity);
                if c == "ok" || c == "n/a" {
                    cell(&m.limit)
                } else {
                    format!("{}; c: {}", cell(&m.limit), c)
                }
            })
            .collect();
        let _ = writeln!(
            rows,
            "| {} | {} | {} | {} | {} |",
            r.kind.as_str(),
            r.substance.label(),
            r.regime.label(),
            cells[0],
            cells[1]
        );
        if r.failed() {
            let _ = writeln!(
                detail,
                "== {} {} {}\n{}",
                kind.as_str(),
                sub.label(),
                regime.label(),
                r.details()
            );
        }
    }
    println!(
        "| kind | fluid | inlet | steady | transient |\n| --- | --- | --- | --- | --- |\n{rows}"
    );
    eprintln!("{detail}");
}

/// The kinds this file runs through the kernel are the ones validation
/// refuses at a mixture node.
#[test]
fn refused_kinds_are_the_ones_validation_refuses() {
    for kind in ComponentKind::ALL {
        let c = cfg(network(
            kind,
            Substance::N2,
            Regime::Vapor,
            Mode::Steady,
            Variant::Mixture(0.0),
        ));
        let refuses = validate_network_issues(&c).iter().any(|i| {
            matches!(i, ValidationIssue::MixtureComponentUnsupported { kind: k, .. } if *k == kind)
        });
        assert_eq!(refuses, refused(kind), "{}", kind.as_str());
    }
}
