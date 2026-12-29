//! Helium pressurization of a gas ullage that expels a liquid across a
//! massless diaphragm: the `realMixture` node in a transient with a moving
//! boundary, against an RK4 integration of the lumped ODE on the same
//! Dalton model (design §1.8 of the mixing work).
//!
//! The ullage is a 2 L helium–nitrogen mixture at 20 bar, 300 K (helium mass
//! fraction 0.05).  A flow source feeds it helium at a fixed 2 g/s from a
//! 30 bar, 300 K bottle.  A massless diaphragm of 0.05 m² with a 5 kPa
//! collapse pressure separates it from 20 L of a constant-property liquid
//! (ρ = 1000 kg/m³), which drains through an orifice (Cd·A = 6e-6 m²) to
//! 1 bar.  No heat transfer.
//!
//! Lumped ODE in the states (m_He, m_N₂, U, V) of the ullage:
//!
//! - dm_He/dt = ṁ_in, dm_N₂/dt = 0;
//! - dV/dt = ṁ_out/ρ_l, ṁ_out = Cd·A·√(2 ρ_l (P − ΔP_d − P_b));
//! - dU/dt = ṁ_in·h_in − P·dV/dt;
//!
//! with P = P(ρ_k = m_k/V, T) of the Dalton mixture at the T where
//! u(ρ, T, Y) = U/m (Newton on T with c_v).  h_in is HEOS helium at the
//! bottle state.  The liquid is incompressible and its node pressure is
//! P − ΔP_d, so the ODE has no algebraic part.  The solver integrates the
//! same equations by backward Euler; its first-order error at the working
//! step is the quantity checked.

use openflume_core::fluids::DaltonMixture;
use openflume_heos::{HeosState, InputPair};
use serde_json::json;

use crate::TransientSolver;
use crate::error::{Error, Result};
use crate::network::{decode_config, require_valid};
use openflume_core::schema::NetworkConfig;

/// The stated case (module docs).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DiaphragmCase {
    pub p0: f64,
    pub t0: f64,
    pub y_he0: f64,
    pub v_ullage: f64,
    pub v_liquid: f64,
    pub rho_liquid: f64,
    pub area: f64,
    pub collapse_dp: f64,
    pub mdot_in: f64,
    pub p_bottle: f64,
    pub t_bottle: f64,
    pub cd_a: f64,
    pub p_back: f64,
    pub end_time: f64,
}

pub const DIAPHRAGM_CASE: DiaphragmCase = DiaphragmCase {
    p0: 2e6,
    t0: 300.0,
    y_he0: 0.05,
    v_ullage: 2e-3,
    v_liquid: 2e-2,
    rho_liquid: 1000.0,
    area: 0.05,
    collapse_dp: 5e3,
    mdot_in: 2e-3,
    p_bottle: 3e6,
    t_bottle: 300.0,
    cd_a: 6e-6,
    p_back: 1e5,
    end_time: 10.0,
};

const COMPONENTS: [&str; 2] = ["Helium", "Nitrogen"];

fn heos(name: &str) -> serde_json::Value {
    json!({ "model": "realFluid", "params": { "fluidName": name, "backend": "heos" } })
}

/// The network of the case at time step `dt` \[s\].
pub fn diaphragm_config(c: &DiaphragmCase, dt: f64) -> Result<NetworkConfig> {
    // Cd·A as area 1e-5 m² at Cd 0.6.
    let area = c.cd_a / 0.6;
    let doc = json!({
        "meta": { "name": "Diaphragm ullage pressurization", "version": 2 },
        "settings": { "mode": "transient", "dt": dt, "endTime": c.end_time, "timeStepping": "fixed",
                      "tolerance": 1e-10, "maxIterations": 200 },
        "fluid": { "model": "incompressible", "params": { "rho": c.rho_liquid, "mu": 1e-3, "cp": 4182.0 } },
        "fluids": {
            "he": heos("Helium"),
            "n2": heos("Nitrogen"),
            "gas": { "model": "realMixture", "params": { "components": ["he", "n2"] } }
        },
        "nodes": [
            { "id": "bottle", "type": "boundary", "x": 0, "y": 0, "pressure": c.p_bottle, "temperature": c.t_bottle, "fluid": "he" },
            { "id": "ullage", "type": "internal", "x": 200, "y": 0, "pressure": c.p0, "temperature": c.t0, "volume": c.v_ullage,
              "fluid": "gas", "massFractions": { "he": c.y_he0, "n2": 1.0 - c.y_he0 } },
            { "id": "liquid", "type": "internal", "x": 200, "y": 140, "pressure": c.p0 - c.collapse_dp, "temperature": c.t0,
              "volume": c.v_liquid },
            { "id": "drain", "type": "boundary", "x": 400, "y": 140, "pressure": c.p_back, "temperature": c.t0 }
        ],
        "interfaces": [
            { "id": "diaphragm", "type": "diaphragm", "from": "ullage", "to": "liquid", "area": c.area,
              "pressureDifference": c.collapse_dp,
              "minPosition": -0.5 * c.v_ullage / c.area, "maxPosition": 0.95 * c.v_liquid / c.area }
        ],
        "branches": [
            { "id": "pressurant", "from": "bottle", "to": "ullage",
              "component": { "type": "flowSource", "massFlow": c.mdot_in } },
            { "id": "outlet", "from": "liquid", "to": "drain",
              "component": { "type": "orifice", "area": area, "cd": 0.6 } }
        ]
    });
    let cfg = decode_config("diaphragm ullage", doc)?;
    require_valid("diaphragm ullage", &cfg)?;
    Ok(cfg)
}

/// One trace: times \[s\] and the ullage pressure \[Pa\], temperature \[K\],
/// volume \[m³\], helium mass fraction and the outlet flow \[kg/s\].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UllageTrace {
    pub times: Vec<f64>,
    pub pressure: Vec<f64>,
    pub temperature: Vec<f64>,
    pub volume: Vec<f64>,
    pub y_he: Vec<f64>,
    pub mdot_out: Vec<f64>,
}

fn mixture() -> Result<DaltonMixture> {
    DaltonMixture::new(&COMPONENTS).map_err(|e| Error::Data(format!("He–N₂ mixture: {e}")))
}

fn fluid_err(e: impl std::fmt::Display) -> Error {
    Error::Data(format!("diaphragm ullage reference: {e}"))
}

/// The ullage state (P, T) of the states (m_He, m_N₂, U, V).  T from
/// u(ρ, T, Y) = U/m by Newton with c_v = ∂u/∂T|ρ,Y, converged to 1e-12 K.
fn ullage_state(mix: &DaltonMixture, x: &[f64], t_guess: f64) -> Result<(f64, f64)> {
    let m = x[0] + x[1];
    let (rho, u, y) = (m / x[3], x[2] / m, [x[0] / m, x[1] / m]);
    let mut t = t_guess;
    for _ in 0..50 {
        let st = mix.state_rho_t(rho, t, &y, false).map_err(fluid_err)?;
        let dt = (u - st.u) / st.cv;
        t += dt;
        if dt.abs() < 1e-12 {
            let st = mix.state_rho_t(rho, t, &y, false).map_err(fluid_err)?;
            return Ok((st.p, t));
        }
    }
    Err(fluid_err(format!("no temperature at ρ = {rho}, u = {u}")))
}

/// RK4 of the lumped ODE at step `h` \[s\], sampled every step.
pub fn diaphragm_reference(c: &DiaphragmCase, h: f64) -> Result<UllageTrace> {
    let mix = mixture()?;
    let mut he = HeosState::by_name("Helium").map_err(fluid_err)?;
    he.update(InputPair::PT, c.p_bottle, c.t_bottle)
        .map_err(fluid_err)?;
    let h_in = he.hmass().map_err(fluid_err)?;
    let y0 = [c.y_he0, 1.0 - c.y_he0];
    let st0 = mix.state_pt(c.p0, c.t0, &y0, false).map_err(fluid_err)?;
    let m0 = st0.rho * c.v_ullage;
    let mut x = vec![m0 * y0[0], m0 * y0[1], m0 * st0.u, c.v_ullage];
    let t_guess = std::cell::Cell::new(c.t0);
    let outflow = |p: f64| {
        let dp = p - c.collapse_dp - c.p_back;
        if dp > 0.0 {
            c.cd_a * (2.0 * c.rho_liquid * dp).sqrt()
        } else {
            0.0
        }
    };
    let rhs = |x: &[f64]| -> Result<(Vec<f64>, f64, f64)> {
        let (p, t) = ullage_state(&mix, x, t_guess.get())?;
        t_guess.set(t);
        let mdot_out = outflow(p);
        let dv = mdot_out / c.rho_liquid;
        Ok((vec![c.mdot_in, 0.0, c.mdot_in * h_in - p * dv, dv], p, t))
    };
    let steps = (c.end_time / h).round() as usize;
    let dt = c.end_time / steps as f64;
    let mut out = UllageTrace::default();
    for i in 0..=steps {
        let (k1, p, t) = rhs(&x)?;
        out.times.push(i as f64 * dt);
        out.pressure.push(p);
        out.temperature.push(t);
        out.volume.push(x[3]);
        out.y_he.push(x[0] / (x[0] + x[1]));
        out.mdot_out.push(outflow(p));
        if i == steps {
            break;
        }
        let axpy =
            |s: f64, k: &[f64]| -> Vec<f64> { x.iter().zip(k).map(|(v, d)| v + s * d).collect() };
        let (k2, ..) = rhs(&axpy(dt / 2.0, &k1))?;
        let (k3, ..) = rhs(&axpy(dt / 2.0, &k2))?;
        let (k4, ..) = rhs(&axpy(dt, &k3))?;
        for j in 0..x.len() {
            x[j] += (dt / 6.0) * (k1[j] + 2.0 * k2[j] + 2.0 * k3[j] + k4[j]);
        }
    }
    Ok(out)
}

/// The solver's trace of the case at time step `dt`.
pub fn solve_diaphragm(
    solve: TransientSolver<'_>,
    c: &DiaphragmCase,
    dt: f64,
) -> Result<UllageTrace> {
    let r = solve(&diaphragm_config(c, dt)?)?;
    if !r.converged {
        return Err(Error::Network(
            "diaphragm ullage: the transient did not converge".into(),
        ));
    }
    let node = &r.nodes["ullage"];
    let y_he = node
        .mass_fractions
        .as_ref()
        .and_then(|m| m.get("he"))
        .ok_or_else(|| Error::Network("diaphragm ullage: no helium mass fraction".into()))?;
    let itf = r
        .interfaces
        .as_ref()
        .and_then(|m| m.get("diaphragm"))
        .ok_or_else(|| Error::Network("diaphragm ullage: no interface result".into()))?;
    Ok(UllageTrace {
        times: r.times.clone(),
        pressure: node.pressure.clone(),
        temperature: node.temperature.clone(),
        volume: itf.volume_from.clone(),
        y_he: y_he.clone(),
        mdot_out: r.branches["outlet"].mdot.clone(),
    })
}

/// Largest relative deviation of each solver channel from the reference
/// over the solver's samples after t = 0, the reference read at the same
/// times (`h_ref` divides the solver step).  Returns (P, T, V, Y_He, ṁ_out).
pub fn trace_errors(model: &UllageTrace, reference: &UllageTrace) -> Result<[f64; 5]> {
    let mut err = [0.0_f64; 5];
    for (i, &t) in model.times.iter().enumerate().skip(1) {
        let j = reference
            .times
            .iter()
            .position(|&tr| (tr - t).abs() <= 1e-9 * t.max(1.0))
            .ok_or_else(|| Error::Invalid(format!("no reference sample at t = {t}")))?;
        let pairs = [
            (model.pressure[i], reference.pressure[j]),
            (model.temperature[i], reference.temperature[j]),
            (model.volume[i], reference.volume[j]),
            (model.y_he[i], reference.y_he[j]),
            (model.mdot_out[i], reference.mdot_out[j]),
        ];
        for (e, (a, b)) in err.iter_mut().zip(pairs) {
            *e = e.max((a - b).abs() / b.abs());
        }
    }
    Ok(err)
}
