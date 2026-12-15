//! Developed cavitation of liquid hydrogen in a venturi — Hord, Anderson &
//! Hall, NASA CR-2054 (1972), Table A-1b — against the throat-pressure
//! assumption of OpenFLUME's `cavitating_venturi` closure.
//!
//! The closure chokes the flow with the throat at the vapor pressure of the
//! inlet liquid, P_v(T0): ṁ = C_d A √(2 ρ0 (P0 − P_v(T0))).  Hord measured,
//! for 32 developed (super)cavities, the inlet state (P0, T0) and the wall
//! pressures and temperatures at seven ports along the cavity on both walls.
//! Evaporative cooling of the cavity ("thermodynamic suppression") holds the
//! cavity below T0, and therefore below P_v(T0).  This module quantifies
//! that, and what it means for the closure:
//!
//!   1. the vapor pressure OpenFLUME evaluates at T0 (CoolProp
//!      ParaHydrogen) against the value Hord tabulates (`pstar`, which equals
//!      ρ g h* — the saturation head at T0 — for every row);
//!   2. the measured cavity pressure at the leading edge, p_c (port 2, the
//!      port nearest the throat, mean of the two walls), and the minimum
//!      over all ports and both walls, against P_v(T0);
//!   3. the mass flux the closure predicts (an OpenFLUME solve, C_d = 1)
//!      against the flux a choked throat at the measured p_c would pass,
//!      G_c = √(2 ρ0 (P0 − p_c)).  Both carry the same C_d and area, so the
//!      ratio needs no venturi geometry;
//!   4. as a check on the data, each port's pressure against the saturation
//!      pressure at that port's measured temperature.
//!
//! Measured mass flow is not compared: the table gives a velocity "at the
//! test-section inlet" but the digitized record does not establish the area
//! it refers to, and with the throat diameter (1.905 cm) and the listed
//! inlet diameter (3.175 cm) the velocity head would exceed P0 − P_v.  The
//! hydrofoil and ogive sets (CR-2156, CR-2242) are external flows over
//! bodies with no network-component counterpart and are out of scope.

use serde_json::json;

use crate::SteadySolver;
use crate::data::{Cell, ExperimentalTable, hord1972_lh2_venturi};
use crate::error::{Error, Result};
use crate::network::{decode_config, require_valid};
use crate::real_fluid::{REFERENCE_BACKEND, real_fluid};
use openflume_core::fluids::FluidModelExt;
use openflume_core::schema::{NetworkConfig, SteadyResult};

const N_CM2: f64 = 1e4;
const FLUID: &str = "ParaHydrogen";
const AREA: f64 = 1e-4;

const PORTS: [&str; 7] = ["2", "4", "5", "6", "7", "8", "9"];

#[derive(Debug, Clone, PartialEq)]
pub struct HordPort {
    pub port: &'static str,
    /// Port wall pressure \[Pa\].
    pub p: f64,
    /// The second wall's pressure \[Pa\], where measured.
    pub p_top: Option<f64>,
    /// Port wall temperature \[K\].
    pub t: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HordRun {
    pub run: String,
    pub t0: f64,
    pub p0: f64,
    /// Tabulated vapor pressure at T0 (`pstar`) \[Pa\].
    pub pv_tab: f64,
    pub cavity_length_cm: f64,
    pub kv: f64,
    /// Port wall pressures \[Pa\] (both walls) and temperatures \[K\].
    pub ports: Vec<HordPort>,
}

fn col<'a>(t: &ExperimentalTable, row: &'a [Cell], name: &str) -> Result<&'a Cell> {
    t.cell(row, name)
}

fn n(c: &Cell) -> Result<f64> {
    match c {
        Cell::Num(v) => Ok(*v),
        other => Err(Error::Data(format!(
            "non-numeric cell {}",
            other.js_string()
        ))),
    }
}

fn n_or_null(c: &Cell) -> Option<f64> {
    match c {
        Cell::Num(v) => Some(*v),
        _ => None,
    }
}

pub fn hord_runs() -> Result<Vec<HordRun>> {
    let t = hord1972_lh2_venturi();
    t.rows
        .iter()
        .map(|row| {
            let ports = PORTS
                .iter()
                .map(|&k| {
                    Ok(HordPort {
                        port: k,
                        p: n(col(t, row, &format!("p{k}_N_cm2"))?)? * N_CM2,
                        p_top: n_or_null(col(t, row, &format!("p{k}top_N_cm2"))?)
                            .map(|v| v * N_CM2),
                        t: n(col(t, row, &format!("T{k}_K"))?)?,
                    })
                })
                .collect::<Result<Vec<_>>>()?;
            Ok(HordRun {
                run: col(t, row, "run")?.js_string(),
                t0: n(col(t, row, "T0_K")?)?,
                p0: n(col(t, row, "P0_N_cm2")?)? * N_CM2,
                pv_tab: n(col(t, row, "pstar_cavity_N_cm2")?)? * N_CM2,
                cavity_length_cm: n(col(t, row, "ell_cavity_cm")?)?,
                kv: n(col(t, row, "Kv")?)?,
                ports,
            })
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct HordResult {
    pub run: HordRun,
    /// OpenFLUME `P_v(T0)` \[Pa\].
    pub pv: f64,
    /// Leading-edge cavity pressure (port 2, mean of both walls) \[Pa\].
    pub p_c: f64,
    /// Minimum measured cavity wall pressure \[Pa\] and its port.
    pub p_min: f64,
    pub p_min_port: String,
    /// Closure mass flux (OpenFLUME solve, C_d = 1) \[kg/(m²·s)\].
    pub g_closure: f64,
    /// Flux through a choked throat at the measured p_c \[kg/(m²·s)\].
    pub g_at_pc: f64,
    pub converged: bool,
    /// Port pressure / P_sat(port temperature), one per measured port.
    pub port_saturation_ratios: Vec<f64>,
}

/// The reference quantities of one run that need no solve: `P_v(T0)`, `p_c`,
/// `p_min`, the saturation ratios, and the closure-check network.
#[derive(Debug, Clone, PartialEq)]
pub struct HordPrepared {
    pub pv: f64,
    pub p_c: f64,
    pub p_min: f64,
    pub p_min_port: String,
    pub rho0: f64,
    pub port_saturation_ratios: Vec<f64>,
    pub config: NetworkConfig,
}

/// Everything of [`evaluate_hord`] before the solve.
///
/// The reference quantities (P_v, P/P_v of the ports, ρ₀) and the solve's
/// inputs (downstream pressure, flow guess) are evaluated on
/// [`REFERENCE_BACKEND`]; the network's fluid is whatever backend the solver
/// pins (see `crate::real_fluid`).
pub fn prepare_hord(r: &HordRun) -> Result<HordPrepared> {
    let fluid = real_fluid(FLUID, REFERENCE_BACKEND)?;
    let pv = fluid.saturation_pressure(r.t0)?;
    let mut p_min = f64::INFINITY;
    let mut p_min_port = String::new();
    let mut port_saturation_ratios = Vec::new();
    for p in &r.ports {
        for v in [Some(p.p), p.p_top].into_iter().flatten() {
            if v < p_min {
                p_min = v;
                p_min_port = p.port.to_string();
            }
        }
        port_saturation_ratios.push(p.p / fluid.saturation_pressure(p.t)?);
    }
    let p2 = &r.ports[0];
    let p_c = match p2.p_top {
        None => p2.p,
        Some(top) => 0.5 * (p2.p + top),
    };
    let rho0 = fluid.density(r.p0, r.t0)?;
    let config = decode_config(
        "Hord venturi closure check",
        json!({
            "meta": { "name": "Hord venturi closure check", "version": 2 },
            "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 200 },
            "fluid": { "model": "realFluid", "params": { "fluidName": FLUID } },
            "nodes": [
                { "id": "up", "type": "boundary", "x": 0, "y": 0, "pressure": r.p0, "temperature": r.t0 },
                { "id": "dn", "type": "boundary", "x": 100, "y": 0, "pressure": 0.5 * pv, "temperature": r.t0 },
            ],
            "branches": [{
                "id": "v", "from": "up", "to": "dn",
                "initialMdot": AREA * (2.0 * rho0 * (r.p0 - pv)).sqrt(),
                "component": { "type": "cavitatingVenturi", "throatArea": AREA, "cd": 1, "recoveryFactor": 0 },
            }],
        }),
    )?;
    require_valid("Hord venturi closure check", &config)?;
    Ok(HordPrepared {
        pv,
        p_c,
        p_min,
        p_min_port,
        rho0,
        port_saturation_ratios,
        config,
    })
}

/// Combine a solve of [`HordPrepared::config`] with the reference quantities.
pub fn hord_result_from_result(
    r: &HordRun,
    prep: HordPrepared,
    res: &SteadyResult,
) -> Result<HordResult> {
    let v = res
        .branches
        .get("v")
        .ok_or_else(|| Error::Network("Hord result has no branch v".into()))?;
    Ok(HordResult {
        run: r.clone(),
        pv: prep.pv,
        p_c: prep.p_c,
        p_min: prep.p_min,
        p_min_port: prep.p_min_port,
        g_closure: v.mdot / AREA,
        g_at_pc: (2.0 * prep.rho0 * (r.p0 - prep.p_c)).sqrt(),
        converged: res.converged,
        port_saturation_ratios: prep.port_saturation_ratios,
    })
}

pub fn evaluate_hord(solve: SteadySolver<'_>, r: &HordRun) -> Result<HordResult> {
    let prep = prepare_hord(r)?;
    let res = solve(&prep.config)?;
    hord_result_from_result(r, prep, &res)
}
