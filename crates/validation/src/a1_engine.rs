//! NASA SP-125 A-1 stage engine balance case (750 klbf LOX/RP-1, gas
//! generator cycle): network builder, nested balance and post-processing.
//! Shared by the CI gate and the validation report.  The data, the imposed
//! inputs, the free parameter and the metrics are fixed in
//! docs/validation/engine-balance-protocol.md, committed before any run.
//!
//! Structure.  One steady network holds the LOX and RP-1 feed lines (one
//! square-law orifice per printed pressure drop), the two pumps (pressure rise
//! versus volumetric flow, a quadratic head-flow shape through the design
//! point, rebuilt for each shaft speed by the affinity laws), a reacting
//! junction chamber (CEA lox-rp1 table) with a choked throat, the gas
//! generator liquid branches and the turbine as a choked orifice with the
//! book's gas state.  Two script-level loops sit around it.  An inner scalar
//! root find sets the gas generator injector end pressure so that the liquid
//! flow into the gas generator equals the turbine flow.  An outer secant
//! iteration sets the common shaft speed so that the turbine power equals the
//! pump powers plus the auxiliary drive.  OpenFLUME has no turbine component
//! and no shaft unknown, so the turbine power is post-processed.

use indexmap::IndexMap;
use serde_json::{Value, json};

use crate::SteadySolver;
use crate::error::{Error, Result};
use crate::network::decode_config;
use openflume_core::components::orifice::Orifice;
use openflume_core::js_compat::{js_pow, js_sign};
use openflume_core::schema::{NetworkConfig, SteadyResult};

/* ------------------------------------------------------------------ */
/* Units                                                               */
/* ------------------------------------------------------------------ */

pub const LB: f64 = 0.45359237;
pub const PSI: f64 = 6894.757293168;
pub const FT: f64 = 0.3048;
pub const IN2: f64 = 0.0254 * 0.0254;
pub const G0: f64 = 9.80665;
const BTU_PER_LB_F: f64 = 4186.8;
/// One mechanical horsepower, 550 ft lbf/s \[W\].
pub const HP: f64 = 550.0 * 1.3558179483314;
const FT_LBF: f64 = 1.3558179483314;

/* ------------------------------------------------------------------ */
/* SP-125 data (printed values, see the protocol for page citations)   */
/* ------------------------------------------------------------------ */

/// The printed SP-125 inputs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct A1Data {
    pub rho_lox: f64,
    pub rho_rp1: f64,
    pub lox_inlet_p: f64,
    pub fuel_inlet_p: f64,
    pub lox_discharge_p: f64,
    pub fuel_discharge_p: f64,
    pub injector_end_p: f64,
    pub nozzle_stag_p: f64,
    pub mdot_ox: f64,
    pub mdot_fuel: f64,
    pub gg_mdot_ox: f64,
    pub gg_mdot_fuel: f64,
    pub hx_mdot: f64,
    pub lox_pump_mdot: f64,
    pub fuel_pump_mdot: f64,
    pub throat_area: f64,
    pub cstar_eff: f64,
    pub eta_lox_pump: f64,
    pub eta_fuel_pump: f64,
    pub eta_turbine: f64,
    pub n_design: f64,
    pub aux_hp: f64,
    pub turbine_inlet_p: f64,
    pub turbine_exhaust_p: f64,
    pub turbine_t: f64,
    pub turbine_cp: f64,
    pub turbine_gamma: f64,
    /// Printed R of Table 6-4, 53.6 ft lbf/(lb R), in J/(kg K).
    pub turbine_r: f64,
    pub gg_injector_end_p: f64,
    pub combustor_drop_p: f64,
    /// Printed drops, psi, in flow order from the pump discharge.
    pub drops_lox: [(&'static str, f64); 4],
    pub drops_fuel: [(&'static str, f64); 5],
    pub drops_gg_lox: [(&'static str, f64); 5],
    pub drops_gg_fuel: [(&'static str, f64); 5],
}

pub const A1: A1Data = A1Data {
    rho_lox: 71.38 * (LB / (FT * FT * FT)),
    rho_rp1: 50.45 * (LB / (FT * FT * FT)),
    lox_inlet_p: 55.0 * PSI,
    fuel_inlet_p: 45.0 * PSI,
    lox_discharge_p: 1505.0 * PSI,
    fuel_discharge_p: 1720.0 * PSI,
    injector_end_p: 1095.0 * PSI,
    nozzle_stag_p: 1000.0 * PSI,
    mdot_ox: 1941.0 * LB,
    mdot_fuel: 827.0 * LB,
    gg_mdot_ox: 26.7 * LB,
    gg_mdot_fuel: 65.3 * LB,
    hx_mdot: 3.0 * LB,
    lox_pump_mdot: 1971.0 * LB,
    fuel_pump_mdot: 892.0 * LB,
    throat_area: 487.0 * IN2,
    cstar_eff: 0.975,
    eta_lox_pump: 0.707,
    eta_fuel_pump: 0.658,
    eta_turbine: 0.582,
    n_design: 7000.0,
    aux_hp: 500.0,
    turbine_inlet_p: 640.0 * PSI,
    turbine_exhaust_p: 27.0 * PSI,
    turbine_t: 1860.0 / 1.8,
    turbine_cp: 0.653 * BTU_PER_LB_F,
    turbine_gamma: 1.124,
    turbine_r: (53.6 * FT_LBF * 1.8) / LB,
    gg_injector_end_p: 710.0 * PSI,
    combustor_drop_p: 70.0 * PSI,
    drops_lox: [
        ("line", 25.0),
        ("valve", 35.0),
        ("dome", 150.0),
        ("injector", 200.0),
    ],
    drops_fuel: [
        ("line", 10.0),
        ("valve", 15.0),
        ("calibration", 110.0),
        ("jacket", 290.0),
        ("injector", 200.0),
    ],
    drops_gg_lox: [
        ("entrance", 25.0),
        ("line", 25.0),
        ("control", 615.0),
        ("valve", 10.0),
        ("injector", 120.0),
    ],
    drops_gg_fuel: [
        ("entrance", 25.0),
        ("line", 25.0),
        ("control", 800.0),
        ("valve", 20.0),
        ("injector", 140.0),
    ],
};

/// Printed book values compared in the report.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BookValues {
    pub mdot_ox: f64,
    pub mdot_fuel: f64,
    pub of: f64,
    pub gg_ox: f64,
    pub gg_fuel: f64,
    pub gg_of: f64,
    pub turbine_mdot: f64,
    pub lox_pump_mdot: f64,
    pub fuel_pump_mdot: f64,
    pub pc: f64,
    pub cstar: f64,
    pub injector_end: f64,
    pub gg_injector_end: f64,
    pub turbine_inlet: f64,
    pub turbine_pr: f64,
    pub lox_head: f64,
    pub fuel_head: f64,
    pub lox_hp: f64,
    pub fuel_hp: f64,
    pub turbine_hp: f64,
    pub aux_hp: f64,
    pub torque: f64,
    pub rpm: f64,
}

pub const BOOK: BookValues = BookValues {
    mdot_ox: 1941.0,
    mdot_fuel: 827.0,
    of: 2.35,
    gg_ox: 26.7,
    gg_fuel: 65.3,
    gg_of: 0.408,
    turbine_mdot: 92.0,
    lox_pump_mdot: 1971.0,
    fuel_pump_mdot: 892.0,
    pc: 1000.0,
    cstar: 5660.0,
    injector_end: 1095.0,
    gg_injector_end: 710.0,
    turbine_inlet: 640.0,
    turbine_pr: 23.7,
    lox_head: 2930.0,
    fuel_head: 4790.0,
    lox_hp: 14850.0,
    fuel_hp: 11790.0,
    turbine_hp: 27140.0,
    aux_hp: 500.0,
    torque: 20380.0,
    rpm: 7000.0,
};

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct A1Options {
    /// Common shaft speed over the design speed.
    pub speed_ratio: Option<f64>,
    /// Common scale of the two gas generator control orifice areas.
    pub gg_orifice_scale: Option<f64>,
    /// Pump shut-off head over design head.
    pub shutoff: Option<f64>,
    /// Turbine gas constant \[J/(kg K)\].
    pub turbine_r: Option<f64>,
    /// Scale the combustor drop with the square of the gas generator flow.
    pub scale_combustor_drop: Option<bool>,
}

/// [`A1Options`] with the defaults applied.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct A1Resolved {
    pub speed_ratio: f64,
    pub gg_orifice_scale: f64,
    pub shutoff: f64,
    pub turbine_r: f64,
    pub scale_combustor_drop: bool,
}

impl A1Options {
    pub fn resolved(&self) -> A1Resolved {
        A1Resolved {
            speed_ratio: self.speed_ratio.unwrap_or(1.0),
            gg_orifice_scale: self.gg_orifice_scale.unwrap_or(1.0),
            shutoff: self.shutoff.unwrap_or(1.2),
            turbine_r: self.turbine_r.unwrap_or(A1.turbine_r),
            scale_combustor_drop: self.scale_combustor_drop.unwrap_or(false),
        }
    }
}

/// Effective area of a square-law restriction from flow and drop \[m^2\].
fn area_for(mdot: f64, drop_psi: f64, rho: f64) -> f64 {
    mdot / (2.0 * rho * drop_psi * PSI).sqrt()
}

/// Choked mass flow of the turbine orifice per unit effective area.
fn turbine_flux_per_area(r: f64) -> f64 {
    Orifice::new(1.0, 1.0).mass_flow(
        A1.turbine_inlet_p,
        A1.turbine_exhaust_p,
        A1.turbine_t,
        r,
        A1.turbine_gamma,
    )
}

/// Turbine effective area giving 92 lb/s at the printed inlet state.
pub fn turbine_area(r: f64) -> f64 {
    (92.0 * LB) / turbine_flux_per_area(r)
}

/// Pump curve (volumetric flow \[m3/s\], rise \[Pa\]) at a speed ratio.
pub fn pump_curve(
    q_design: f64,
    rise_design: f64,
    speed_ratio: f64,
    shutoff: f64,
) -> Vec<[f64; 2]> {
    (0..=44)
        .map(|i| {
            let q = f64::from(i) * 0.05;
            let h = shutoff - (shutoff - 1.0) * q * q;
            [
                q * q_design * speed_ratio,
                openflume_core::js_compat::js_max(h, 0.0) * rise_design * speed_ratio * speed_ratio,
            ]
        })
        .collect()
}

/* ------------------------------------------------------------------ */
/* Network                                                             */
/* ------------------------------------------------------------------ */

struct Chain<'a> {
    prefix: &'a str,
    from: &'a str,
    /// Final node id (a boundary or the chamber).
    to: &'a str,
    fluid: &'a str,
    rho: f64,
    mdot: f64,
    drops: &'a [(&'a str, f64)],
    /// `(drop name, area scale)` entries; others are 1.
    area_scale: Vec<(&'a str, f64)>,
    p0: f64,
}

fn chain_elements(c: &Chain<'_>, nodes: &mut Vec<Value>, branches: &mut Vec<Value>) {
    let mut p = c.p0;
    let mut prev = c.from.to_string();
    for (i, (name, drop)) in c.drops.iter().enumerate() {
        let last = i == c.drops.len() - 1;
        let id = format!("{}_{}", c.prefix, name);
        p -= drop * PSI;
        let to = if last {
            c.to.to_string()
        } else {
            format!("{}_after_{}", c.prefix, name)
        };
        if !last {
            nodes.push(json!({
                "id": to, "type": "internal", "x": 0, "y": 0, "pressure": p,
                "temperature": if c.fluid == "lox" { 90.17 } else { 300.0 },
                "fluid": c.fluid, "label": format!("{} after {}", c.prefix, name),
            }));
        }
        let scale = c
            .area_scale
            .iter()
            .find(|(n, _)| n == name)
            .map_or(1.0, |(_, s)| *s);
        branches.push(json!({
            "id": id, "from": prev, "to": to, "initialMdot": c.mdot,
            "component": { "type": "orifice", "area": area_for(c.mdot, *drop, c.rho) * scale, "cd": 1 },
            "label": format!("{} {}", c.prefix, name),
        }));
        prev = to;
    }
}

/// Build the engine network at a gas generator injector end pressure
/// `p_gg` \[Pa\].  The gas generator end nodes and the turbine inlet are
/// boundary nodes at the values the inner loop sets.
pub fn build_a1_network(
    p_gg: f64,
    options: &A1Options,
    gg_flow_for_drop: Option<f64>,
) -> Result<NetworkConfig> {
    let o = options.resolved();
    let r = o.turbine_r;
    let q_lox = A1.lox_pump_mdot / A1.rho_lox;
    let q_fuel = A1.fuel_pump_mdot / A1.rho_rp1;
    let rise_lox = A1.lox_discharge_p - A1.lox_inlet_p;
    let rise_fuel = A1.fuel_discharge_p - A1.fuel_inlet_p;

    let drop = match (o.scale_combustor_drop, gg_flow_for_drop) {
        (true, Some(f)) => A1.combustor_drop_p * js_pow(f / (92.0 * LB), 2.0),
        _ => A1.combustor_drop_p,
    };

    let bnd = |id: &str, p: f64, t: f64, fluid: &str, label: &str| {
        json!({ "id": id, "type": "boundary", "x": 0, "y": 0, "pressure": p, "temperature": t,
                "fluid": fluid, "label": label })
    };
    let int = |id: &str, p: f64, t: f64, fluid: &str, label: &str| {
        json!({ "id": id, "type": "internal", "x": 0, "y": 0, "pressure": p, "temperature": t,
                "fluid": fluid, "label": label })
    };
    let mut nodes: Vec<Value> = vec![
        bnd(
            "loxTank",
            A1.lox_inlet_p,
            90.17,
            "lox",
            "LOX tank (pump inlet)",
        ),
        int(
            "loxPumpOut",
            A1.lox_discharge_p,
            90.17,
            "lox",
            "LOX pump discharge",
        ),
        bnd("loxHx", 1e6, 90.17, "lox", "Heat exchanger sink"),
        bnd(
            "fuelTank",
            A1.fuel_inlet_p,
            300.0,
            "rp1",
            "RP-1 tank (pump inlet)",
        ),
        int(
            "fuelPumpOut",
            A1.fuel_discharge_p,
            300.0,
            "rp1",
            "Fuel pump discharge",
        ),
        int(
            "chamber",
            A1.injector_end_p,
            3000.0,
            "gas",
            "Chamber (reacting junction, injector end)",
        ),
        bnd("exhaust", 101325.0, 1500.0, "gas", "Exhaust"),
        bnd(
            "ggLoxEnd",
            p_gg,
            90.17,
            "lox",
            "Gas generator injector end (LOX side)",
        ),
        bnd(
            "ggFuelEnd",
            p_gg,
            300.0,
            "rp1",
            "Gas generator injector end (fuel side)",
        ),
        bnd(
            "turbIn",
            p_gg - drop,
            A1.turbine_t,
            "ggGas",
            "Turbine inlet",
        ),
        bnd(
            "turbOut",
            A1.turbine_exhaust_p,
            900.0,
            "ggGas",
            "Turbine exhaust",
        ),
    ];
    let mut branches: Vec<Value> = vec![
        json!({
            "id": "loxPump", "from": "loxTank", "to": "loxPumpOut", "initialMdot": A1.lox_pump_mdot,
            "component": { "type": "pump", "curve": pump_curve(q_lox, rise_lox, o.speed_ratio, o.shutoff) },
            "label": "LOX pump",
        }),
        json!({
            "id": "fuelPump", "from": "fuelTank", "to": "fuelPumpOut", "initialMdot": A1.fuel_pump_mdot,
            "component": { "type": "pump", "curve": pump_curve(q_fuel, rise_fuel, o.speed_ratio, o.shutoff) },
            "label": "Fuel pump",
        }),
        json!({
            "id": "loxHxFlow", "from": "loxPumpOut", "to": "loxHx",
            "component": { "type": "flowSource", "massFlow": A1.hx_mdot },
            "label": "Heat exchanger LOX flow",
        }),
        json!({
            "id": "throat", "from": "chamber", "to": "exhaust", "initialMdot": A1.mdot_ox + A1.mdot_fuel,
            "component": { "type": "orifice", "area": A1.throat_area, "cd": A1.nozzle_stag_p / A1.injector_end_p },
            "label": "Choked throat",
        }),
        json!({
            "id": "turbine", "from": "turbIn", "to": "turbOut", "initialMdot": 92.0 * LB,
            "component": { "type": "orifice", "area": turbine_area(r), "cd": 1 },
            "label": "Turbine nozzles (choked)",
        }),
    ];

    let chains = [
        Chain {
            prefix: "lox",
            from: "loxPumpOut",
            to: "chamber",
            fluid: "lox",
            rho: A1.rho_lox,
            mdot: A1.mdot_ox,
            drops: &A1.drops_lox,
            area_scale: vec![],
            p0: A1.lox_discharge_p,
        },
        Chain {
            prefix: "fuel",
            from: "fuelPumpOut",
            to: "chamber",
            fluid: "rp1",
            rho: A1.rho_rp1,
            mdot: A1.mdot_fuel,
            drops: &A1.drops_fuel,
            area_scale: vec![],
            p0: A1.fuel_discharge_p,
        },
        Chain {
            prefix: "ggLox",
            from: "loxPumpOut",
            to: "ggLoxEnd",
            fluid: "lox",
            rho: A1.rho_lox,
            mdot: A1.gg_mdot_ox,
            drops: &A1.drops_gg_lox,
            area_scale: vec![("control", o.gg_orifice_scale)],
            p0: A1.lox_discharge_p,
        },
        Chain {
            prefix: "ggFuel",
            from: "fuelPumpOut",
            to: "ggFuelEnd",
            fluid: "rp1",
            rho: A1.rho_rp1,
            mdot: A1.gg_mdot_fuel,
            drops: &A1.drops_gg_fuel,
            area_scale: vec![("control", o.gg_orifice_scale)],
            p0: A1.fuel_discharge_p,
        },
    ];
    for c in &chains {
        chain_elements(c, &mut nodes, &mut branches);
    }

    decode_config(
        "SP-125 A-1 stage engine balance",
        json!({
            "meta": { "name": "SP-125 A-1 stage engine balance", "version": 2 },
            "settings": {
                "mode": "steady", "tolerance": 1e-8, "maxIterations": 800, "relaxation": 0.6,
                "kineticEnergy": true,
            },
            "fluid": {
                "model": "idealGas",
                "params": { "R": 363.633, "gamma": 1.126691, "mu": 0.00010611, "cp": 3235.32 },
            },
            "fluids": {
                "gas": {
                    "model": "idealGas",
                    "params": { "R": 363.633, "gamma": 1.126691, "mu": 0.00010611, "cp": 3235.32 },
                },
                "ggGas": {
                    "model": "idealGas",
                    "params": { "R": r, "gamma": A1.turbine_gamma, "mu": 4e-5, "cp": A1.turbine_cp },
                },
                "lox": {
                    "model": "incompressible",
                    "params": { "rho": A1.rho_lox, "mu": 0.000195, "cp": 1700 },
                },
                "rp1": {
                    "model": "incompressible",
                    "params": { "rho": A1.rho_rp1, "mu": 0.0017, "cp": 2000 },
                },
            },
            "junctions": [{
                "id": "mainCombustor",
                "label": "LOX/RP-1 main chamber",
                "node": "chamber",
                "inlets": [
                    { "branch": "lox_injector", "role": "oxidizer" },
                    { "branch": "fuel_injector", "role": "fuel" },
                ],
                "model": {
                    "type": "ceaTable",
                    "propellants": "lox-rp1",
                    "efficiency": A1.cstar_eff * A1.cstar_eff,
                },
                "productFluid": "gas",
            }],
            "nodes": nodes,
            "branches": branches,
        }),
    )
}

/* ------------------------------------------------------------------ */
/* Solves                                                              */
/* ------------------------------------------------------------------ */

#[derive(Debug, Clone, PartialEq)]
pub struct A1Point {
    pub result: SteadyResult,
    pub p_gg: f64,
    pub speed_ratio: f64,
    pub inner_solves: usize,
    pub inner_residual: f64,
}

fn branch_mdot(res: &SteadyResult, id: &str) -> Result<f64> {
    res.branches
        .get(id)
        .map(|b| b.mdot)
        .ok_or_else(|| Error::Network(format!("A-1 result has no branch {id}")))
}

struct Eval {
    res: SteadyResult,
    f: f64,
}

fn run_once(
    solve: SteadySolver<'_>,
    p_gg: f64,
    o: &A1Options,
    gg_flow: Option<f64>,
) -> Result<Eval> {
    let config = build_a1_network(p_gg, o, gg_flow)?;
    let res = solve(&config)?;
    if !res.converged {
        return Err(Error::Network(format!(
            "A-1 network did not converge at pGg = {} psia",
            openflume_core::js_compat::js_number_to_string(p_gg / PSI)
        )));
    }
    let gg_in = branch_mdot(&res, "ggLox_injector")? + branch_mdot(&res, "ggFuel_injector")?;
    let turb = branch_mdot(&res, "turbine")?;
    Ok(Eval {
        f: gg_in - turb,
        res,
    })
}

/// Network solve with the inner loop closed, so the liquid flow into the gas
/// generator equals the turbine flow (secant on the injector end pressure).
/// `solve` is the steady solver.
pub fn solve_a1(solve: SteadySolver<'_>, options: &A1Options) -> Result<A1Point> {
    let o = options.resolved();
    let mut solves = 0usize;
    let mut g = |p: f64, flow: Option<f64>| -> Result<Eval> {
        solves += 1;
        run_once(solve, p, options, flow)
    };
    let mut p0 = A1.gg_injector_end_p;
    let mut a = g(p0, None)?;
    let mut flow = branch_mdot(&a.res, "turbine")?;
    if o.scale_combustor_drop {
        a = g(p0, Some(flow))?;
    }
    let mut p1 = p0 * (1.0 + 0.02 * js_sign(if a.f == 0.0 || a.f.is_nan() { 1.0 } else { a.f }));
    let mut b = g(p1, o.scale_combustor_drop.then_some(flow))?;
    // The reference tracks `best = {p, r}`.  After any loop iteration, and when
    // the tolerance test fires, it is the latest `(p1, b)`; only a loop that
    // exits on a degenerate slope before iterating keeps the initial pick.
    let initial_is_a = a.f.abs() < b.f.abs();
    let mut best_is_latest_b = false;
    for _ in 0..30 {
        let tol = 1e-9 * 92.0 * LB;
        if b.f.abs() < tol {
            best_is_latest_b = true;
            break;
        }
        let slope = (b.f - a.f) / (p1 - p0);
        if !slope.is_finite() || slope == 0.0 {
            break;
        }
        let p2 = p1 - b.f / slope;
        p0 = p1;
        flow = branch_mdot(&b.res, "turbine")?;
        a = b;
        p1 = p2;
        b = g(p1, o.scale_combustor_drop.then_some(flow))?;
        best_is_latest_b = true;
    }
    let (best_p, best) = if best_is_latest_b || !initial_is_a {
        (p1, b)
    } else {
        (p0, a)
    };
    Ok(A1Point {
        inner_residual: best.f,
        result: best.res,
        p_gg: best_p,
        speed_ratio: o.speed_ratio,
        inner_solves: solves,
    })
}

/* ------------------------------------------------------------------ */
/* Post-processing                                                     */
/* ------------------------------------------------------------------ */

#[derive(Debug, Clone, PartialEq)]
pub struct OxStar {
    pub cstar_cea: f64,
    pub gamma: f64,
    pub t0: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct A1Metrics {
    pub mdot_ox: f64,
    pub mdot_fuel: f64,
    pub of: f64,
    pub gg_ox: f64,
    pub gg_fuel: f64,
    pub gg_of: f64,
    pub turbine_mdot: f64,
    pub lox_pump_mdot: f64,
    pub fuel_pump_mdot: f64,
    /// Station pressures \[psia\].
    pub lox: IndexMap<String, f64>,
    pub fuel: IndexMap<String, f64>,
    pub gg_injector_end: f64,
    pub turbine_inlet: f64,
    pub turbine_pr: f64,
    pub injector_end: f64,
    pub pc: f64,
    pub cstar: f64,
    pub lox_head: f64,
    pub fuel_head: f64,
    pub lox_hp: f64,
    pub fuel_hp: f64,
    pub aux_hp: f64,
    pub turbine_hp: f64,
    pub residual_hp: f64,
    pub residual_fraction: f64,
    pub torque: f64,
    pub rpm: f64,
    pub ox_star: OxStar,
}

/// Turbine shaft power \[hp\] by equations 6-18 and 6-19 (`gamma` defaults to
/// `A1.turbine_gamma`).
pub fn turbine_power_hp(mdot: f64, pr: f64, gamma: Option<f64>) -> f64 {
    let gamma = gamma.unwrap_or(A1.turbine_gamma);
    let dh = A1.turbine_cp * A1.turbine_t * (1.0 - js_pow(1.0 / pr, (gamma - 1.0) / gamma));
    (A1.eta_turbine * mdot * dh) / HP
}

pub fn a1_metrics(pt: &A1Point) -> Result<A1Metrics> {
    let r = &pt.result;
    let n = |id: &str| {
        r.nodes
            .get(id)
            .ok_or_else(|| Error::Network(format!("A-1 result has no node {id}")))
    };
    let psia = |id: &str| -> Result<f64> { Ok(n(id)?.pressure / PSI) };
    let ox = branch_mdot(r, "lox_injector")?;
    let fu = branch_mdot(r, "fuel_injector")?;
    let total = ox + fu;
    let jn = r
        .junctions
        .as_ref()
        .and_then(|j| j.get("mainCombustor"))
        .ok_or_else(|| Error::Network("A-1 result has no mainCombustor junction summary".into()))?;
    let chamber = n("chamber")?.pressure;
    let pc_pa = chamber / (A1.injector_end_p / A1.nozzle_stag_p);
    let cstar = (pc_pa * A1.throat_area) / total / FT;
    let lox_rise = n("loxPumpOut")?.pressure - n("loxTank")?.pressure;
    let fuel_rise = n("fuelPumpOut")?.pressure - n("fuelTank")?.pressure;
    let lox_mdot = branch_mdot(r, "loxPump")?;
    let fuel_mdot = branch_mdot(r, "fuelPump")?;
    let lox_hp = ((lox_mdot / A1.rho_lox) * lox_rise) / A1.eta_lox_pump / HP;
    let fuel_hp = ((fuel_mdot / A1.rho_rp1) * fuel_rise) / A1.eta_fuel_pump / HP;
    let turb_mdot = branch_mdot(r, "turbine")?;
    let pr = n("turbIn")?.pressure / n("turbOut")?.pressure;
    let turb_hp = turbine_power_hp(turb_mdot, pr, None);
    let resid = turb_hp - lox_hp - fuel_hp - A1.aux_hp;
    let rpm = BOOK.rpm * pt.speed_ratio;
    let station = |pairs: &[(&str, &str)]| -> Result<IndexMap<String, f64>> {
        pairs
            .iter()
            .map(|(k, id)| Ok(((*k).to_string(), psia(id)?)))
            .collect()
    };
    Ok(A1Metrics {
        mdot_ox: ox / LB,
        mdot_fuel: fu / LB,
        of: ox / fu,
        gg_ox: branch_mdot(r, "ggLox_injector")? / LB,
        gg_fuel: branch_mdot(r, "ggFuel_injector")? / LB,
        gg_of: branch_mdot(r, "ggLox_injector")? / branch_mdot(r, "ggFuel_injector")?,
        turbine_mdot: turb_mdot / LB,
        lox_pump_mdot: lox_mdot / LB,
        fuel_pump_mdot: fuel_mdot / LB,
        lox: station(&[
            ("pump", "loxPumpOut"),
            ("line", "lox_after_line"),
            ("valve", "lox_after_valve"),
            ("dome", "lox_after_dome"),
            ("injector", "chamber"),
        ])?,
        fuel: station(&[
            ("pump", "fuelPumpOut"),
            ("line", "fuel_after_line"),
            ("valve", "fuel_after_valve"),
            ("calibration", "fuel_after_calibration"),
            ("jacket", "fuel_after_jacket"),
            ("injector", "chamber"),
        ])?,
        gg_injector_end: pt.p_gg / PSI,
        turbine_inlet: n("turbIn")?.pressure / PSI,
        turbine_pr: pr,
        injector_end: psia("chamber")?,
        pc: pc_pa / PSI,
        cstar,
        lox_head: lox_rise / (A1.rho_lox * G0) / FT,
        fuel_head: fuel_rise / (A1.rho_rp1 * G0) / FT,
        lox_hp,
        fuel_hp,
        aux_hp: A1.aux_hp,
        turbine_hp: turb_hp,
        residual_hp: resid,
        residual_fraction: resid / turb_hp,
        torque: (turb_hp * 550.0) / ((2.0 * std::f64::consts::PI * rpm) / 60.0),
        rpm,
        ox_star: OxStar {
            cstar_cea: jn.gas.cstar,
            gamma: jn.gas.gamma,
            t0: jn.gas.t0,
        },
    })
}

/* ------------------------------------------------------------------ */
/* Outer balance                                                       */
/* ------------------------------------------------------------------ */

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FreeParameter {
    Speed,
    GgOrificeScale,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BalanceStep {
    pub x: f64,
    pub residual_hp: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct A1Balance {
    pub parameter: FreeParameter,
    pub value: f64,
    pub iterations: usize,
    pub history: Vec<BalanceStep>,
    pub point: A1Point,
    pub metrics: A1Metrics,
    pub solves: usize,
}

/// Close the power balance by a secant iteration on one free parameter.
/// Tolerance is a residual below 1e-6 of the turbine power.
pub fn balance_a1(
    solve: SteadySolver<'_>,
    parameter: FreeParameter,
    options: &A1Options,
) -> Result<A1Balance> {
    let at = |x: f64| -> Result<(A1Point, A1Metrics)> {
        let o = match parameter {
            FreeParameter::Speed => A1Options {
                speed_ratio: Some(x),
                ..*options
            },
            FreeParameter::GgOrificeScale => A1Options {
                gg_orifice_scale: Some(x),
                ..*options
            },
        };
        let pt = solve_a1(solve, &o)?;
        let m = a1_metrics(&pt)?;
        Ok((pt, m))
    };
    let mut history: Vec<BalanceStep> = Vec::new();
    let mut solves = 0usize;
    let mut x0 = 1.0;
    let mut e0 = at(x0)?;
    solves += e0.0.inner_solves;
    history.push(BalanceStep {
        x: x0,
        residual_hp: e0.1.residual_hp,
    });
    let mut x1 = x0 * 1.02;
    let mut e1 = at(x1)?;
    solves += e1.0.inner_solves;
    history.push(BalanceStep {
        x: x1,
        residual_hp: e1.1.residual_hp,
    });
    for _ in 0..30 {
        if e1.1.residual_fraction.abs() < 1e-6 {
            break;
        }
        let slope = (e1.1.residual_hp - e0.1.residual_hp) / (x1 - x0);
        if !slope.is_finite() || slope == 0.0 {
            break;
        }
        let x2 = x1 - e1.1.residual_hp / slope;
        x0 = x1;
        e0 = e1;
        x1 = x2;
        e1 = at(x1)?;
        solves += e1.0.inner_solves;
        history.push(BalanceStep {
            x: x1,
            residual_hp: e1.1.residual_hp,
        });
    }
    let _ = e0;
    Ok(A1Balance {
        parameter,
        value: x1,
        iterations: history.len(),
        history,
        point: e1.0,
        metrics: e1.1,
        solves,
    })
}
