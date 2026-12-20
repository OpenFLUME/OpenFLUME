//! Energy conservation across a convection tie between a finite-capacity
//! solid node and an internal fluid node (issue #89).
//!
//! The solid-wall subsystem is solved segregated from the fluid unknowns; the
//! fluid energy balances read the walls through their linearized response
//! (`WallResponse`).  Each check is a statement of the first law with its
//! reference, tolerance and units.
//!
//!  A. The six repro models of issue #89 (100 s helium blowdown, ideal-gas
//!     blowdown, flow-through water volume, each tied to a 5 kg,
//!     800 J/(kg·K) wall or to an ambient): the fluid gain ΔU + ∫ṁh dt equals
//!     the conductor heat ∫Q dt, and the wall loss m·cp·ΔT equals the same
//!     heat.  Before the fix the solid ties missed by 32 % (helium,
//!     hA = 1e5 W/K), 18 % (ideal gas) and 3.6 % (water) at tolerance 1e-6.
//!  B. A closed rigid ideal-gas tank and a wall: backward Euler conserves
//!     C_f·T_f + C_s·T_s exactly and the temperature difference follows the
//!     closed-form recurrence D_{n+1} = D_n / (1 + G·dt·(1/C_f + 1/C_s)).
//!  C. Steady: a wall with a heat input tied to a flow-through water node.
//!     The first law gives T = T_in + Q/(ṁ·cp) and T_s = T + Q/(hA).  Before
//!     the fix the solve at hA = 1e6 W/K reported convergence with the water
//!     at the inlet temperature, 23.9 K short.

mod support;

use openflume_core::text::parse_text;
use serde_json::Value;
use support::solve::{steady, transient};

fn model(text: &str) -> openflume_core::schema::NetworkConfig {
    let parsed = parse_text(text);
    assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
    parsed.config.expect("valid model")
}

fn series(v: &Value, path: &[&str]) -> Vec<f64> {
    let mut v = v;
    for p in path {
        v = &v[*p];
    }
    v.as_array()
        .unwrap_or_else(|| panic!("{path:?} is a series"))
        .iter()
        .map(|x| x.as_f64().expect("number"))
        .collect()
}

/// The issue's energy check: (conductor heat ∫Q dt, fluid gain ΔU + ∫ṁh dt,
/// wall loss m·cp·(T_s0 − T_s,end)) \[J\] of node `tank` with volume `v`
/// \[m³\].  Q is the rate at each step end (backward Euler), `o` drains the
/// tank to `out`, an optional `i` feeds it from `in`.
fn energy_check(r: &Value, v: f64, wall_mc: Option<f64>) -> (f64, f64, f64) {
    let t = series(r, &["times"]);
    let rho = series(r, &["nodes", "tank", "density"]);
    let u = series(r, &["nodes", "tank", "internalEnergy"]);
    let h = series(r, &["nodes", "tank", "enthalpy"]);
    let h_out = series(r, &["nodes", "out", "enthalpy"]);
    let q = series(r, &["conductors", "tie", "heatRate"]);
    let m_o = series(r, &["branches", "o", "mdot"]);
    let feed = r["branches"].get("i").map(|_| {
        (
            series(r, &["branches", "i", "mdot"]),
            series(r, &["nodes", "in", "enthalpy"]),
        )
    });
    let n = t.len();
    let mut heat = 0.0;
    let mut out = 0.0;
    for k in 1..n {
        let dt = t[k] - t[k - 1];
        heat += q[k] * dt;
        out += m_o[k] * if m_o[k] >= 0.0 { h[k] } else { h_out[k] } * dt;
        if let Some((m_i, h_in)) = &feed {
            out -= m_i[k] * if m_i[k] >= 0.0 { h_in[k] } else { h[k] } * dt;
        }
    }
    let gain = v * (rho[n - 1] * u[n - 1] - rho[0] * u[0]) + out;
    let loss = wall_mc.map_or(f64::NAN, |mc| {
        let ts = series(r, &["solidNodes", "wall", "temperature"]);
        mc * (ts[0] - ts[n - 1])
    });
    (heat, gain, loss)
}

const HELIUM: &str = r#"{"model":"realFluid","params":{"fluidName":"Helium"}}"#;
const IDEAL_HELIUM: &str =
    r#"{"model":"idealGas","params":{"R":2077.1,"gamma":1.6667,"mu":1.99e-5,"cp":5193.0}}"#;
const WATER: &str = r#"{"model":"incompressible","params":{"rho":998.0,"mu":0.001,"cp":4180.0}}"#;

/// 67 L gas tank at 10 MPa, 298.15 K blowing down through an orifice to
/// 2 MPa for 100 s at dt = 0.2 s, tied by `h`·1 m² to `wall`.
fn blowdown(fluid: &str, wall: &str, h: f64) -> String {
    format!(
        r#"// Fluid Network config v2
network "blowdown" {{
settings: {{"mode":"transient","dt":0.2,"endTime":100,"timeStepping":"fixed","tolerance":1e-6,"maxIterations":100,"relaxation":1}}
fluid: {fluid}
node "tank" internal @ (0, 0) data: {{"pressure":10000000,"temperature":298.15,"volume":0.067}}
node "out" boundary @ (200, 0) data: {{"pressure":2000000,"temperature":298.15}}
branch "o": "tank" -> "out" orifice data: {{"area":2e-7,"cd":1,"initialMdot":0}}
{wall}
conductor "tie": "wall" -> "tank" convection data: {{"h":{h},"area":1}}
}}
"#
    )
}

/// 1 L water volume between 0.2 MPa and 0.1 MPa boundaries at 300 K.
fn water_volume(wall: &str, h: f64) -> String {
    format!(
        r#"// Fluid Network config v2
network "water volume" {{
settings: {{"mode":"transient","dt":0.2,"endTime":100,"timeStepping":"fixed","tolerance":1e-6,"maxIterations":100,"relaxation":1}}
fluid: {WATER}
node "in" boundary @ (-200, 0) data: {{"pressure":200000,"temperature":300}}
node "tank" internal @ (0, 0) data: {{"pressure":150000,"temperature":300,"volume":0.001}}
node "out" boundary @ (200, 0) data: {{"pressure":100000,"temperature":300}}
branch "i": "in" -> "tank" orifice data: {{"area":1e-5,"cd":1,"initialMdot":0}}
branch "o": "tank" -> "out" orifice data: {{"area":1e-5,"cd":1,"initialMdot":0}}
{wall}
conductor "tie": "wall" -> "tank" convection data: {{"h":{h},"area":1}}
}}
"#
    )
}

fn solid_wall(t: f64) -> String {
    format!(r#"solid "wall" solid @ (0, -100) data: {{"temperature":{t},"mass":5,"cp":800}}"#)
}

fn ambient(t: f64) -> String {
    format!(r#"solid "wall" ambient @ (0, -100) data: {{"temperature":{t}}}"#)
}

/// Wall heat capacity of `solid_wall` \[J/K\].
const WALL_MC: f64 = 5.0 * 800.0;

fn closure(text: &str, v: f64, wall_mc: Option<f64>) -> (f64, f64, f64) {
    let r = transient(&model(text));
    assert!(r.converged, "transient converged");
    energy_check(&serde_json::to_value(&r).unwrap(), v, wall_mc)
}

mod issue_89_repros {
    use super::*;

    /// Relative closure of the fluid gain on the conductor heat, and of the
    /// wall loss on the same heat.
    fn assert_solid_tie_closes(text: &str, v: f64, gain_bar: f64) {
        let (heat, gain, loss) = closure(text, v, Some(WALL_MC));
        let fluid = (gain - heat) / heat.abs();
        let wall = (loss - heat) / heat.abs();
        assert!(
            fluid.abs() < gain_bar,
            "fluid gain {gain} J vs conductor heat {heat} J: {fluid:e}"
        );
        // The wall rows are solved to their own Newton tolerance (100·tol
        // in K) and the storage telescopes: m·cp·ΔT = Σ Q·dt.
        assert!(
            wall.abs() < 1e-9,
            "wall loss {loss} J vs conductor heat {heat} J: {wall:e}"
        );
    }

    /// Helium (`realFluid`) at hA = 1e5 and 1e6 W/K.  The extended system
    /// solves h in the Newton, so the tie closes to the residual of the
    /// energy rows: below 1e-6 of the 59 kJ conductor heat (60 mJ).
    #[test]
    fn helium_tank_tied_to_a_solid_closes() {
        for h in [1e5, 1e6] {
            assert_solid_tie_closes(&blowdown(HELIUM, &solid_wall(298.15), h), 0.067, 1e-6);
        }
    }

    /// Ideal-gas helium: the segregated temperature update settles to its
    /// own bar (tol·1e3 K per outer), which leaves the same 4e-5 of the
    /// conductor heat as the ambient tie of the next test.  Bar 1e-4.
    #[test]
    fn ideal_gas_tank_tied_to_a_solid_closes() {
        for h in [1e5, 1e6] {
            assert_solid_tie_closes(&blowdown(IDEAL_HELIUM, &solid_wall(298.15), h), 0.067, 1e-4);
        }
    }

    /// Water (`incompressible`) at hA = 1e5 and 1e6 W/K, the wall at 350 K:
    /// below 1e-6 of the 199 kJ conductor heat.
    #[test]
    fn water_volume_tied_to_a_solid_closes() {
        for h in [1e5, 1e6] {
            assert_solid_tie_closes(&water_volume(&solid_wall(350.0), h), 0.001, 1e-6);
        }
    }

    /// The ambient ties of the issue close at every hA, and the solid tie
    /// closes as tightly as the ambient tie of the same fluid.
    #[test]
    fn solid_ties_close_like_ambient_ties() {
        let cases = [
            (
                blowdown(HELIUM, &ambient(298.15), 1e5),
                blowdown(HELIUM, &solid_wall(298.15), 1e5),
                0.067,
            ),
            (
                blowdown(IDEAL_HELIUM, &ambient(298.15), 1e5),
                blowdown(IDEAL_HELIUM, &solid_wall(298.15), 1e5),
                0.067,
            ),
            (
                water_volume(&ambient(350.0), 1e5),
                water_volume(&solid_wall(350.0), 1e5),
                0.001,
            ),
        ];
        for (amb, solid, v) in cases {
            let (q_a, g_a, _) = closure(&amb, v, None);
            let (q_s, g_s, _) = closure(&solid, v, Some(WALL_MC));
            let e_a = ((g_a - q_a) / q_a).abs();
            let e_s = ((g_s - q_s) / q_s).abs();
            // 1e-6 of the conductor heat on top of the ambient closure.
            assert!(e_s < e_a + 1e-6, "solid tie {e_s:e} vs ambient tie {e_a:e}");
        }
    }

    /// As hA grows the gas and the wall approach a common temperature set by
    /// their combined heat capacity, so the conductor heat over the blowdown
    /// grows monotonically toward that limit and the gas temperature
    /// excursion shrinks.  Before the fix the excursion moved the other way
    /// (−14.91 K at 3e3 W/K, −1.02 K at 1e6 W/K, 26× the wall heat into the
    /// gas).
    #[test]
    fn helium_excursion_approaches_the_combined_capacity_limit() {
        let mut last_heat = f64::NEG_INFINITY;
        let mut last_min_t = f64::NEG_INFINITY;
        for h in [3e3, 3e4, 1e5, 1e6] {
            let r = transient(&model(&blowdown(HELIUM, &solid_wall(298.15), h)));
            let v = serde_json::to_value(&r).unwrap();
            let (heat, _, _) = energy_check(&v, 0.067, Some(WALL_MC));
            let min_t = series(&v, &["nodes", "tank", "temperature"])
                .into_iter()
                .fold(f64::INFINITY, |m, x| if x < m { x } else { m });
            assert!(
                heat > last_heat,
                "hA {h} W/K: heat {heat} J after {last_heat} J"
            );
            assert!(
                min_t > last_min_t,
                "hA {h} W/K: T_min {min_t} K after {last_min_t} K"
            );
            last_heat = heat;
            last_min_t = min_t;
        }
    }
}

/// B. Closed rigid ideal-gas tank (67 L, 10 MPa, 298.15 K) and a 5 kg,
/// 800 J/(kg·K) wall at 350 K, G = 1e5 W/K, dt = 0.2 s.  With no flow the
/// backward-Euler step is C_f·(T_f' − T_f) = G·dt·(T_s' − T_f') and
/// C_s·(T_s' − T_s) = −G·dt·(T_s' − T_f'), C_f = m·c_v.  It conserves
/// C_f·T_f + C_s·T_s and divides D = T_s − T_f by 1 + G·dt·(1/C_f + 1/C_s)
/// each step.  Tolerances: 1e-9 K on D, 1e-12 relative on the energy.
#[test]
fn closed_tank_and_wall_follow_the_backward_euler_recurrence() {
    let text = r#"// Fluid Network config v2
network "closed tank and wall" {
settings: {"mode":"transient","dt":0.2,"endTime":2,"timeStepping":"fixed","tolerance":1e-6,"maxIterations":100,"relaxation":1}
fluid: {"model":"idealGas","params":{"R":2077.1,"gamma":1.6667,"mu":1.99e-5,"cp":5193.0}}
node "tank" internal @ (0, 0) data: {"pressure":10000000,"temperature":298.15,"volume":0.067}
node "out" boundary @ (200, 0) data: {"pressure":10000000,"temperature":298.15}
branch "o": "tank" -> "out" flowSource data: {"massFlow":0}
solid "wall" solid @ (0, -100) data: {"temperature":350,"mass":5,"cp":800}
conductor "tie": "wall" -> "tank" convection data: {"h":100000,"area":1}
}
"#;
    let r = transient(&model(text));
    assert!(r.converged);
    let v = serde_json::to_value(&r).unwrap();
    let t_f = series(&v, &["nodes", "tank", "temperature"]);
    let t_s = series(&v, &["solidNodes", "wall", "temperature"]);
    let rho = series(&v, &["nodes", "tank", "density"]);
    let (g, dt, c_s) = (1e5, 0.2, WALL_MC);
    let c_f = rho[0] * 0.067 * (5193.0 - 2077.1);
    let e0 = c_f * t_f[0] + c_s * t_s[0];
    let mut d = t_s[0] - t_f[0];
    for k in 1..t_f.len() {
        d /= 1.0 + g * dt * (1.0 / c_f + 1.0 / c_s);
        let e = c_f * t_f[k] + c_s * t_s[k];
        assert!(
            (t_s[k] - t_f[k] - d).abs() < 1e-9,
            "step {k}: T_s − T_f = {} K, recurrence {d} K",
            t_s[k] - t_f[k]
        );
        assert!(
            ((e - e0) / e0).abs() < 1e-12,
            "step {k}: energy {e} J vs {e0} J"
        );
    }
}

/// C. Steady: 0.01 kg/s of water (cp 4180 J/(kg·K)) entering at 300 K, a
/// wall with a 1000 W heat input tied to the node.  First law: T = 300 +
/// 1000/41.8 K, T_s = T + 1000/hA.  Tolerance 1e-6 K.
#[test]
fn steady_wall_heat_input_reaches_the_fluid() {
    for h in [1e3, 1e5, 1e6] {
        let text = format!(
            r#"// Fluid Network config v2
network "heated wall" {{
settings: {{"mode":"steady","tolerance":1e-6,"maxIterations":100,"relaxation":1}}
fluid: {WATER}
node "in" boundary @ (-200, 0) data: {{"pressure":200000,"temperature":300}}
node "tank" internal @ (0, 0) data: {{"pressure":150000,"temperature":300,"volume":0.001}}
node "out" boundary @ (200, 0) data: {{"pressure":100000,"temperature":300}}
branch "i": "in" -> "tank" flowSource data: {{"massFlow":0.01}}
branch "o": "tank" -> "out" orifice data: {{"area":1e-5,"cd":1,"initialMdot":0}}
solid "wall" solid @ (0, -100) data: {{"temperature":300,"mass":5,"cp":800,"heatInput":1000}}
conductor "tie": "wall" -> "tank" convection data: {{"h":{h},"area":1}}
}}
"#
        );
        let r = steady(&model(&text));
        assert!(r.converged, "hA {h} W/K converged");
        let v = serde_json::to_value(&r).unwrap();
        let t = v["nodes"]["tank"]["temperature"].as_f64().unwrap();
        let t_s = v["solidNodes"]["wall"]["temperature"].as_f64().unwrap();
        let expected = 300.0 + 1000.0 / (0.01 * 4180.0);
        assert!(
            (t - expected).abs() < 1e-6,
            "hA {h} W/K: T = {t} K, expected {expected} K"
        );
        assert!(
            (t_s - expected - 1000.0 / h).abs() < 1e-6,
            "hA {h} W/K: T_s = {t_s} K, expected {} K",
            expected + 1000.0 / h
        );
    }
}

/// The energy rows read the wall through its response, so the row of one
/// tank depends on the enthalpy of the other tank tied to the same wall.
/// Analytic (dual) Jacobian against a central difference of the residual at
/// δh = 1 J/kg on single-phase helium (truncation ~1e-8 relative): every
/// energy-row entry on an h column agrees to 1e-6 relative of the row's
/// largest entry, and the cross entry is nonzero.
#[test]
fn energy_rows_through_the_wall_response_match_finite_differences() {
    use openflume_core::solver::{
        ProbeOptions, build_solver_context, create_initial_state, probe_jacobians,
    };
    let text = r#"// Fluid Network config v2
network "two tanks on one wall" {
settings: {"mode":"transient","dt":0.2,"endTime":1,"timeStepping":"fixed","tolerance":1e-6,"maxIterations":100,"relaxation":1}
fluid: {"model":"realFluid","params":{"fluidName":"Helium"}}
node "t1" internal @ (0, 0) data: {"pressure":10000000,"temperature":298.15,"volume":0.067}
node "t2" internal @ (100, 0) data: {"pressure":8000000,"temperature":280,"volume":0.03}
node "out" boundary @ (200, 0) data: {"pressure":2000000,"temperature":298.15}
branch "a": "t1" -> "t2" orifice data: {"area":2e-7,"cd":1,"initialMdot":0}
branch "b": "t2" -> "out" orifice data: {"area":2e-7,"cd":1,"initialMdot":0}
solid "wall" solid @ (0, -100) data: {"temperature":320,"mass":5,"cp":800}
conductor "c1": "wall" -> "t1" convection data: {"h":1e5,"area":1}
conductor "c2": "wall" -> "t2" convection data: {"h":3e4,"area":1}
}
"#;
    let config = model(text);
    let ctx = build_solver_context(&config).unwrap();
    let state = create_initial_state(&ctx, &config).unwrap();
    let prev = state.clone();
    let opts = || ProbeOptions {
        dt: Some(0.2),
        t: Some(0.2),
        prev_state: Some(&prev),
    };
    let base = probe_jacobians(&ctx, &state, opts(), None).unwrap();
    let (n_int, n_branch) = (ctx.n_int, ctx.n_branch);
    let h_col = |id: &str| n_int + n_branch + ctx.internal_index(id).unwrap();
    let delta = 1.0;
    for col in [h_col("t1"), h_col("t2")] {
        let (mut xp, mut xm) = (base.x.clone(), base.x.clone());
        xp[col] += delta;
        xm[col] -= delta;
        let rp = probe_jacobians(&ctx, &state, opts(), Some(&xp))
            .unwrap()
            .r0
            .unwrap();
        let rm = probe_jacobians(&ctx, &state, opts(), Some(&xm))
            .unwrap()
            .r0
            .unwrap();
        for row in [h_col("t1"), h_col("t2")] {
            let reference = (rp[row] - rm[row]) / (2.0 * delta);
            let scale = base.hybrid[row]
                .iter()
                .fold(0.0, |m: f64, v| if v.abs() > m { v.abs() } else { m });
            let a = base.hybrid[row][col];
            assert!(
                (a - reference).abs() < 1e-6 * scale,
                "row {row} col {col}: analytic {a:e}, central FD {reference:e}"
            );
        }
    }
    let cross = base.hybrid[h_col("t1")][h_col("t2")];
    assert!(
        cross.abs() > 1e-6,
        "∂R(t1)/∂h(t2) = {cross:e} through the wall"
    );
}
