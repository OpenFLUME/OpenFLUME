//! Anzelius–Schumann verification case: network builder, closed-form
//! comparison and convergence helpers.  Shared by the CI gates
//! (src/validation/__tests__/schumannConjugate.test.ts) and the thermal
//! validation report (scripts/thermal-validation-report.ts, case 6).
//!
//! Setup (Cross, Majumdar, Bennett and Malla 2002, model 1 geometry): a 26 in
//! long, 3/16 in ID, 1/2 in OD aluminium tube.  The fluid is incompressible
//! with ρ = 10 kg/m³ and c_p = 14 434 J/kg·K (hydrogen-like heat capacity).
//! It enters at T_f0 through a constant mass-flow source and leaves through a
//! pressure boundary.  Wall and fluid properties are constant, the wall
//! conductivity along the tube is 1e-9 W/m·K (the closed form has no axial
//! conduction), the film coefficient is a constant h (a convection conductor
//! with no correlation), and the outer wall is adiabatic.
//!
//! Discretisation: N segments, N + 1 fluid nodes and N + 1 wall solid nodes at
//! z = j·L/N (half-volume end nodes), one convection conductor per
//! fluid/wall pair, backward Euler in time.
//!
//! The case is parameterised by the two closed-form groups
//!   a = h·P/(ρ_w c_w A_w) [1/s],    b = h·P/(ṁ c_f) [1/m],
//! from which h and ṁ follow for the fixed geometry.

use openflume_core::math::DetMath;
use serde_json::{Value, json};

use crate::error::{Error, Result};
use crate::network::{decode_config, pos_x};
use crate::schumann::{SchumannParams, schumann_wall_temperature};
use crate::station_interp::interpolate_at_position;
use openflume_core::js_compat::{js_max_all, js_number_to_string};
use openflume_core::schema::{NetworkConfig, NodeKind, TransientResult};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SchumannGeometry {
    /// Tube length \[m\] (26 in).
    pub l: f64,
    /// Inside diameter \[m\] (3/16 in).
    pub id: f64,
    /// Outside diameter \[m\] (1/2 in).
    pub od: f64,
}

pub const SCHUMANN_GEOMETRY: SchumannGeometry = SchumannGeometry {
    l: 26.0 * 0.0254,
    id: (3.0 / 16.0) * 0.0254,
    od: 0.5 * 0.0254,
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SchumannProperties {
    pub rho_w: f64,
    pub c_w: f64,
    pub rho_f: f64,
    pub c_f: f64,
    /// Fluid inlet temperature \[K\].
    pub tf0: f64,
    /// Initial wall and fluid temperature \[K\].
    pub tw0: f64,
}

pub const SCHUMANN_PROPERTIES: SchumannProperties = SchumannProperties {
    rho_w: 2700.0,
    c_w: 900.0,
    rho_f: 10.0,
    c_f: 14434.0,
    tf0: 33.15,
    tw0: 300.0,
};

/// Wall temperature comparison stations \[m\] (Cross et al. 2002: z = 1.79, 12.56, 23.32 in).
pub const SCHUMANN_STATIONS_M: [f64; 3] = [0.0455, 0.319, 0.5923];

/// Inverse wall time constant `a = hP/(ρ_w c_w A_w)` of the exploratory and report runs \[1/s\].
pub const SCHUMANN_A: f64 = 0.038;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SchumannSpec {
    /// Number of axial segments.
    pub n: usize,
    /// Fixed time step \[s\].
    pub dt: f64,
    /// `b = hP/(ṁ c_f)` \[1/m\].
    pub b: f64,
    /// `a = hP/(ρ_w c_w A_w)` \[1/s\]; defaults to [`SCHUMANN_A`].
    pub a: Option<f64>,
    /// End time \[s\]; defaults to 150.
    pub t_end: Option<f64>,
    /// Axial wall conductivity \[W/m·K\]; defaults to 1e-9 (none).
    pub k_axial: Option<f64>,
}

impl SchumannSpec {
    pub fn new(n: usize, dt: f64, b: f64) -> Self {
        SchumannSpec {
            n,
            dt,
            b,
            a: None,
            t_end: None,
            k_axial: None,
        }
    }
}

/// Derived physical parameters of a spec.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SchumannDerived {
    pub a: f64,
    pub af: f64,
    pub aw: f64,
    pub pw: f64,
    pub hp: f64,
    pub h: f64,
    pub mdot: f64,
    pub u: f64,
    pub closed_form: SchumannParams,
}

pub fn schumann_parameters(spec: &SchumannSpec) -> SchumannDerived {
    let SchumannGeometry { id, od, .. } = SCHUMANN_GEOMETRY;
    let SchumannProperties {
        rho_w,
        c_w,
        rho_f,
        c_f,
        tf0,
        tw0,
    } = SCHUMANN_PROPERTIES;
    let a = spec.a.unwrap_or(SCHUMANN_A);
    let af = (std::f64::consts::PI / 4.0) * id * id;
    let aw = (std::f64::consts::PI / 4.0) * (od * od - id * id);
    let pw = std::f64::consts::PI * id;
    let hp = a * rho_w * c_w * aw;
    let h = hp / pw;
    let mdot = hp / (spec.b * c_f);
    let u = mdot / (rho_f * af);
    SchumannDerived {
        a,
        af,
        aw,
        pw,
        hp,
        h,
        mdot,
        u,
        closed_form: SchumannParams {
            a,
            b: spec.b,
            u,
            tf0,
            tw0,
        },
    }
}

/// Build the OpenFLUME network of an Anzelius–Schumann case.
pub fn build_schumann_network(spec: &SchumannSpec) -> Result<NetworkConfig> {
    let SchumannGeometry { l, id, .. } = SCHUMANN_GEOMETRY;
    let SchumannProperties {
        rho_w,
        c_w,
        rho_f,
        c_f,
        tf0,
        tw0,
    } = SCHUMANN_PROPERTIES;
    let p = schumann_parameters(spec);
    let n = spec.n;
    let seg_l = l / n as f64;
    let p0 = 2e5;

    let mut nodes: Vec<Value> = Vec::new();
    let mut solid_nodes: Vec<Value> = Vec::new();
    let mut conductors: Vec<Value> = Vec::new();
    let mut branches: Vec<Value> = Vec::new();

    nodes.push(json!({
        "id": "f0", "type": "boundary", "x": 0, "y": 0, "position": pos_x(-0.05),
        "pressure": p0, "temperature": tf0,
    }));
    for j in 0..=n {
        let frac = if j == 0 || j == n { 0.5 } else { 1.0 };
        let xc = (j + 1) as f64 * 170.0;
        nodes.push(json!({
            "id": format!("f{}", j + 1), "type": "internal", "x": xc, "y": 0,
            "position": pos_x(j as f64 * seg_l),
            "pressure": p0, "temperature": tw0, "volume": p.af * seg_l * frac,
        }));
        solid_nodes.push(json!({
            "id": format!("s{j}"), "type": "solid", "x": xc, "y": 80,
            "position": pos_x(j as f64 * seg_l),
            "temperature": tw0, "mass": rho_w * p.aw * seg_l * frac, "cp": c_w,
        }));
        conductors.push(json!({
            "id": format!("conv{j}"), "from": format!("f{}", j + 1), "to": format!("s{j}"),
            "type": { "kind": "convection", "h": p.h, "area": p.pw * seg_l * frac },
        }));
    }
    nodes.push(json!({
        "id": format!("f{}", n + 2), "type": "boundary", "x": (n + 2) as f64 * 170.0, "y": 0,
        "position": pos_x(l + 0.05), "pressure": p0, "temperature": tw0,
    }));
    for j in 0..n {
        conductors.push(json!({
            "id": format!("cond{j}"), "from": format!("s{j}"), "to": format!("s{}", j + 1),
            "type": { "kind": "conduction", "k": spec.k_axial.unwrap_or(1e-9), "area": p.aw, "length": seg_l },
        }));
    }
    let pipe = |length: f64| json!({ "type": "pipe", "length": length, "diameter": id, "roughness": 1.5e-6 });
    branches.push(json!({
        "id": "pipe0", "from": "f0", "to": "f1",
        "component": { "type": "flowSource", "massFlow": p.mdot },
    }));
    for j in 1..=n {
        branches.push(json!({
            "id": format!("pipe{j}"), "from": format!("f{j}"), "to": format!("f{}", j + 1),
            "component": pipe(seg_l),
        }));
    }
    branches.push(json!({
        "id": format!("pipe{}", n + 1), "from": format!("f{}", n + 1), "to": format!("f{}", n + 2),
        "component": pipe(0.05),
    }));

    decode_config(
        "Anzelius-Schumann",
        json!({
            "meta": {
                "name": format!(
                    "Anzelius-Schumann N={n} dt={} b={}",
                    js_number_to_string(spec.dt),
                    js_number_to_string(spec.b)
                ),
                "version": 2,
            },
            "settings": {
                "mode": "transient", "tolerance": 1e-10, "maxIterations": 100, "relaxation": 1.0,
                "endTime": spec.t_end.unwrap_or(150.0), "dt": spec.dt, "timeStepping": "fixed",
            },
            "fluid": { "model": "incompressible", "params": { "rho": rho_f, "cp": c_f, "mu": 1e-5 } },
            "nodes": nodes,
            "solidNodes": solid_nodes,
            "conductors": conductors,
            "branches": branches,
        }),
    )
}

#[derive(Debug, Clone, PartialEq)]
pub struct SchumannStationRun {
    pub z: f64,
    pub analytic: Vec<f64>,
    pub numeric: Vec<f64>,
    /// `max_t |ΔT| / (T_w0 − T_f0)`
    pub max_error: f64,
    /// rms over time of `|ΔT| / (T_w0 − T_f0)`
    pub rms_error: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SchumannRun {
    pub spec: SchumannSpec,
    pub converged: bool,
    /// Steps whose scaled inner-Newton residual is at or above 0.01 (stalled).
    pub stalled_steps: usize,
    pub wall_seconds: f64,
    pub times: Vec<f64>,
    /// Per station: closed-form and OpenFLUME wall temperature traces \[K\].
    pub stations: Vec<SchumannStationRun>,
    /// max over stations of the station maximum errors.
    pub max_error: f64,
    /// Global energy closure at the end time:
    /// `|ΔE_wall + ΔE_fluid − ∫ṁ c_f (T_f0 − T_out) dt| / |ΔE_wall|`, where the
    /// outflow temperature is the last fluid node (backward-Euler enthalpy flux).
    pub energy_closure: f64,
}

/// Compare a transient solve of [`build_schumann_network`] with the closed
/// form (the post-processing half of `runSchumannCase`; the solve itself
/// waits for the transient solver port).
pub fn schumann_run_from_result(
    spec: &SchumannSpec,
    cfg: &NetworkConfig,
    res: &TransientResult,
    wall_seconds: f64,
) -> Result<SchumannRun> {
    let p = schumann_parameters(spec);
    let SchumannProperties {
        c_w,
        rho_f,
        c_f,
        tf0,
        tw0,
        ..
    } = SCHUMANN_PROPERTIES;
    let bad = |what: &str| Error::Invalid(format!("runSchumannCase: result lacks {what}"));

    let solid = cfg.solid_nodes.as_deref().unwrap_or_default();
    let wall_x: Vec<f64> = solid
        .iter()
        .map(|s| {
            s.position
                .as_ref()
                .and_then(|p| p.x.as_ref())
                .and_then(|x| x.value())
                .ok_or_else(|| bad("solid-node positions"))
        })
        .collect::<Result<_>>()?;
    let solid_res = res.solid_nodes.as_ref().ok_or_else(|| bad("solidNodes"))?;
    let times = &res.times;
    let span = tw0 - tf0;

    let mut stations = Vec::with_capacity(SCHUMANN_STATIONS_M.len());
    for &z in &SCHUMANN_STATIONS_M {
        // Linear interpolation in z between the wall nodes, trace by trace.
        let mut numeric = Vec::with_capacity(times.len());
        for k in 0..times.len() {
            let col: Vec<f64> = solid
                .iter()
                .map(|s| {
                    solid_res
                        .get(&s.id)
                        .and_then(|r| r.temperature.get(k))
                        .copied()
                        .unwrap_or(f64::NAN)
                })
                .collect();
            numeric.push(interpolate_at_position(&wall_x, &col, z)?);
        }
        let analytic: Vec<f64> = times
            .iter()
            .map(|&t| schumann_wall_temperature(&p.closed_form, z, t))
            .collect::<Result<_>>()?;
        let err: Vec<f64> = numeric
            .iter()
            .zip(&analytic)
            .map(|(v, a)| (v - a).abs() / span)
            .collect();
        stations.push(SchumannStationRun {
            z,
            max_error: js_max_all(err.iter().copied()),
            rms_error: (err.iter().fold(0.0, |s, e| s + e * e) / err.len() as f64).sqrt(),
            analytic,
            numeric,
        });
    }

    // Energy closure over the whole solve.
    let last = times.len() - 1;
    let mut d_e_wall = 0.0;
    for s in solid {
        let mass = s.mass.as_ref().and_then(|m| m.value()).unwrap_or(f64::NAN);
        d_e_wall += mass * c_w * (solid_res[&s.id].temperature[last] - tw0);
    }
    let mut d_e_fluid = 0.0;
    let fluid_nodes: Vec<_> = cfg
        .nodes
        .iter()
        .filter(|n| n.node_type == NodeKind::Internal)
        .collect();
    let seg_l = SCHUMANN_GEOMETRY.l / spec.n as f64;
    for (j, n) in fluid_nodes.iter().enumerate() {
        let frac = if j == 0 || j == spec.n { 0.5 } else { 1.0 };
        d_e_fluid += rho_f * p.af * seg_l * frac * c_f * (res.nodes[&n.id].temperature[last] - tw0);
    }
    let out_id = &fluid_nodes[fluid_nodes.len() - 1].id;
    let mut flow_in = 0.0;
    for k in 1..=last {
        flow_in +=
            p.mdot * c_f * (tf0 - res.nodes[out_id].temperature[k]) * (times[k] - times[k - 1]);
    }
    let energy_closure = (d_e_wall + d_e_fluid - flow_in).abs() / d_e_wall.abs();

    let sr = res.step_residuals_scaled.as_deref().unwrap_or_default();
    Ok(SchumannRun {
        spec: *spec,
        converged: res.converged,
        stalled_steps: sr.iter().filter(|x| **x >= 0.01).count(),
        wall_seconds,
        times: times.clone(),
        max_error: js_max_all(stations.iter().map(|s| s.max_error)),
        stations,
        energy_closure,
    })
}

/// Solve one case and compare the wall temperature with the closed form
/// (`runSchumannCase`; `solve` is the transient solver).
pub fn run_schumann_case(
    solve: crate::TransientSolver<'_>,
    spec: &SchumannSpec,
) -> Result<SchumannRun> {
    let cfg = build_schumann_network(spec)?;
    let t0 = std::time::Instant::now();
    let res = solve(&cfg)?;
    let wall_seconds = t0.elapsed().as_secs_f64();
    schumann_run_from_result(spec, &cfg, &res, wall_seconds)
}

/// Observed convergence order between consecutive (h, error) pairs,
/// `p = ln(e₁/e₂) / ln(h₁/h₂)`, for a sequence ordered from coarse to fine.
pub fn observed_orders(series: &[(f64, f64)]) -> Vec<f64> {
    (1..series.len())
        .map(|i| (series[i - 1].1 / series[i].1).dln() / (series[i - 1].0 / series[i].0).dln())
        .collect()
}
