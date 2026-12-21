//! Critical (choked) flow of cryogens through nozzles and a sharp-edged
//! orifice — NASA Lewis measurements against OpenFLUME's restriction
//! closures.
//!
//! Data (validation/data/digitized/choked_flow_cavitation/):
//!   - Simoneau & Hendricks, NASA TP-1484 (1979): maximum mass flux of
//!     nitrogen through four converging–diverging nozzles (7° and 3.5°
//!     conical, elliptical, two-dimensional) and of methane through the
//!     elliptical nozzle, from subcooled liquid to supercritical and gaseous
//!     stagnation states.
//!   - Simoneau, NASA TM X-71760 (1975): maximum flow of subcooled nitrogen
//!     through a 0.318 cm sharp-edged orifice.
//! Each data point gives the stagnation state (P0, T0) and the measured
//! maximum mass flux G = ṁ/A at the throat (orifice: bore).
//!
//! Models (OpenFLUME networks: boundary(P0, T0) → one branch → boundary):
//!   - `cavitating_venturi` on its choked branch for liquid inlets
//!     (T0 < T_c): G = C_d √(2 ρ0 (P0 − P_v(T0))), the single-phase liquid
//!     choked at the vapor pressure.  The downstream boundary is placed at
//!     half the vapor pressure so the closure is evaluated choked, the state
//!     the experiments were run in.
//!   - `orifice` with the real-fluid isentropic exponent κ = c_s²ρ/P and
//!     choking at r* for supercritical and gaseous inlets (T0 ≥ T_c), with
//!     the downstream boundary below r*·P0 (choked).
//!   - For the sharp-edged orifice data, additionally the `orifice` closure
//!     at the measured back pressure — the model a user would build for a
//!     sharp-edged restriction.
//! C_d = 1 for the nozzles (the papers compare their data with ideal
//! isentropic flow at the measured throat area) and C_d = 0.61 for the
//! sharp-edged orifice (the standard high-Reynolds-number value; White,
//! Fluid Mechanics).  Nothing is fitted.
//!
//! Reference model (not an OpenFLUME closure): the isentropic homogeneous
//! equilibrium model (HEM), G* = max_P ρ(P, s0) √(2 (h0 − h(P, s0))),
//! evaluated directly with CoolProp.  It shows how much of each
//! disagreement is the closure's idealization and how much is the
//! non-equilibrium physics that no equilibrium model contains.
//!
//! Quality control is transcription QC only, independent of every model:
//! the fields a prediction needs (T0, P0, G; Pb for the orifice) must be
//! present and not flagged as OCR-uncertain, fused, unparsed, ditto, or
//! missing by the digitizer, and where the paper tabulates the saturation
//! pressure at T0, CoolProp's value must agree within 5 % — a check on the
//! transcribed temperature.  For the orifice data, whose table has column
//! shifts, the back temperature must also match the saturation temperature
//! at the back pressure within 1.5 K (the jet discharges two-phase), and the
//! tabulated discharge coefficient must agree within 3 % with
//! G/√(2ρ0(P0 − Pb)) recomputed from the transcribed values (the paper's
//! definition), which catches a mis-read G.  The last check makes the
//! orifice comparison at the measured back pressure equivalent to comparing
//! C_d = 0.61 (times the expansibility factor) with the tabulated discharge
//! coefficients; it is reported that way.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use openflume_heos::{HeosState, InputPair};
use serde_json::{Value, json};

use crate::SteadySolver;
use crate::data::{
    Cell, ExperimentalTable, simoneau1975_n2_orifice, simoneau1979_ch4_elliptical,
    simoneau1979_n2_2d, simoneau1979_n2_3p5deg_conical, simoneau1979_n2_7deg_conical,
    simoneau1979_n2_elliptical,
};
use crate::error::{Error, Result};
use crate::network::{decode_config, require_valid};
use crate::real_fluid::{REFERENCE_BACKEND, real_fluid};
use openflume_core::components::isentrope::hem_mass_flux;
use openflume_core::fluids::real_fluid::js_to_fixed;
use openflume_core::fluids::{FluidModel, FluidModelExt};
use openflume_core::js_compat::{js_max, js_min, js_number_to_string};
use openflume_core::schema::{NetworkConfig, SteadyResult};

/// 1 N/cm² = 10⁴ Pa; 1 g/(cm²·s) = 10 kg/(m²·s).
const N_CM2: f64 = 1e4;
const G_CM2_S: f64 = 10.0;

/// Nozzle discharge coefficient (ideal), and the sharp-edged orifice value.
pub const CD_NOZZLE: f64 = 1.0;
pub const CD_SHARP_ORIFICE: f64 = 0.61;

/// Branch area used for every solve; `G = ṁ/A` is independent of it.
const AREA: f64 = 1e-4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Geometry {
    Conical7Deg,
    Conical3p5Deg,
    Elliptical,
    TwoD,
    SharpEdgedOrifice,
}

impl Geometry {
    pub fn as_str(self) -> &'static str {
        match self {
            Geometry::Conical7Deg => "7° conical nozzle",
            Geometry::Conical3p5Deg => "3.5° conical nozzle",
            Geometry::Elliptical => "elliptical nozzle",
            Geometry::TwoD => "2-D nozzle",
            Geometry::SharpEdgedOrifice => "sharp-edged orifice",
        }
    }
}

/// Inlet regimes.  Liquid inlets (T0 < T_c) are split by subcooling, the
/// ratio of stagnation pressure to the vapor pressure at T0: the choked
/// liquid closure drives the flow with P0 − P_v, so the nearer the inlet is
/// to saturation the more the result depends on where the liquid actually
/// flashes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InletRegime {
    SubcooledLiquid,
    NearSaturatedLiquid,
    Supercritical,
    Gas,
}

impl InletRegime {
    pub fn as_str(self) -> &'static str {
        match self {
            InletRegime::SubcooledLiquid => "subcooled liquid, P0/Pv ≥ 2",
            InletRegime::NearSaturatedLiquid => "near-saturated liquid, P0/Pv < 2",
            InletRegime::Supercritical => "supercritical, 1 ≤ T0/Tc < 1.5",
            InletRegime::Gas => "gas, T0/Tc ≥ 1.5",
        }
    }
}

pub const INLET_REGIMES: [InletRegime; 4] = [
    InletRegime::SubcooledLiquid,
    InletRegime::NearSaturatedLiquid,
    InletRegime::Supercritical,
    InletRegime::Gas,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChokedFluid {
    Nitrogen,
    Methane,
}

impl ChokedFluid {
    /// CoolProp fluid name.
    pub fn name(self) -> &'static str {
        match self {
            ChokedFluid::Nitrogen => "Nitrogen",
            ChokedFluid::Methane => "Methane",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChokedFlowPoint {
    pub source: &'static str,
    pub geometry: Geometry,
    pub fluid: ChokedFluid,
    pub reading: String,
    pub t0: f64,
    pub p0: f64,
    /// Measured back pressure \[Pa\] (`None` where blank).
    pub pb: Option<f64>,
    /// Measured maximum mass flux \[kg/(m²·s)\].
    pub g: f64,
    /// Tabulated saturation pressure at T0 \[Pa\] (`None` where not tabulated).
    pub psat_t0: Option<f64>,
    /// Tabulated back temperature \[K\] (orifice table).
    pub tb: Option<f64>,
    /// Usable after transcription QC.
    pub usable: bool,
    /// Why a row was excluded (empty when usable).
    pub excluded: Vec<String>,
}

struct TableSpec {
    table: &'static ExperimentalTable,
    source: &'static str,
    geometry: Geometry,
    fluid: ChokedFluid,
}

fn nozzle_tables() -> [TableSpec; 5] {
    [
        TableSpec {
            table: simoneau1979_n2_7deg_conical(),
            source: "Simoneau & Hendricks 1979, Table VI",
            geometry: Geometry::Conical7Deg,
            fluid: ChokedFluid::Nitrogen,
        },
        TableSpec {
            table: simoneau1979_n2_3p5deg_conical(),
            source: "Simoneau & Hendricks 1979, Table VII",
            geometry: Geometry::Conical3p5Deg,
            fluid: ChokedFluid::Nitrogen,
        },
        TableSpec {
            table: simoneau1979_n2_2d(),
            source: "Simoneau & Hendricks 1979, Table VIII",
            geometry: Geometry::TwoD,
            fluid: ChokedFluid::Nitrogen,
        },
        TableSpec {
            table: simoneau1979_n2_elliptical(),
            source: "Simoneau & Hendricks 1979, Table IX",
            geometry: Geometry::Elliptical,
            fluid: ChokedFluid::Nitrogen,
        },
        TableSpec {
            table: simoneau1979_ch4_elliptical(),
            source: "Simoneau & Hendricks 1979, Table X",
            geometry: Geometry::Elliptical,
            fluid: ChokedFluid::Methane,
        },
    ]
}

fn num(c: &Cell) -> Option<f64> {
    c.num()
}

/// Digitizer cell flags that make a value unusable
/// (`/^(ocr|fused|unparsed|ditto|ditto_arrow|missing|dash)$/`).  An absent kind
/// never matches.
fn bad_flag(kind: Option<&str>) -> bool {
    matches!(
        kind,
        Some("ocr" | "fused" | "unparsed" | "ditto" | "ditto_arrow" | "missing" | "dash")
    )
}

/// The EOS of the transcription QC, the inlet-regime split and the
/// experiment-derived solve inputs (vapour pressure, density and flow guess
/// at the stated P₀, T₀): [`REFERENCE_BACKEND`], whatever backend solves the
/// network (see `crate::real_fluid`).
fn fluid_of(name: &str) -> Result<Arc<dyn FluidModel>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Arc<dyn FluidModel>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(f) = guard.get(name) {
        return Ok(f.clone());
    }
    let f = real_fluid(name, REFERENCE_BACKEND)?;
    guard.insert(name.to_string(), f.clone());
    Ok(f)
}

fn psat_check(
    fluid: &dyn FluidModel,
    t0: f64,
    psat_tab: Option<f64>,
    excluded: &mut Vec<String>,
) -> Result<()> {
    let Some(psat_tab) = psat_tab else {
        return Ok(());
    };
    if t0 >= fluid.critical_temperature() {
        return Ok(());
    }
    let ps = fluid.saturation_pressure(t0)?;
    if (ps - psat_tab).abs() / ps > 0.05 {
        excluded.push(format!(
            "tabulated Psat(T0) {} kPa vs CoolProp {} kPa",
            js_to_fixed(psat_tab / 1e3, 0),
            js_to_fixed(ps / 1e3, 0)
        ));
    }
    Ok(())
}

/// Parse the nozzle tables (TP-1484) with transcription QC.
pub fn nozzle_points() -> Result<Vec<ChokedFlowPoint>> {
    let mut out = Vec::new();
    for spec in nozzle_tables() {
        let t = spec.table;
        let fluid = fluid_of(spec.fluid.name())?;
        for row in &t.rows {
            let mut excluded: Vec<String> = Vec::new();
            let flags_text = t.cell(row, "flags")?.js_string_or_empty();
            let flags: Vec<&str> = flags_text.split(';').filter(|f| !f.is_empty()).collect();
            for f in &flags {
                let mut parts = f.split(':');
                let field = parts.next().unwrap_or("");
                let kind = parts.next();
                if ["T0", "P0", "G"].contains(&field) && bad_flag(kind) {
                    excluded.push(format!("{field} flagged {}", kind.unwrap_or("undefined")));
                }
            }
            let t0 = num(t.cell(row, "T0_K")?);
            let p0c = num(t.cell(row, "P0_N_cm2")?);
            let gc = num(t.cell(row, "Gmax_g_cm2_s")?);
            let pbc = num(t.cell(row, "Pb_N_cm2")?);
            let psc = num(t.cell(row, "Psat_T0_N_cm2")?);
            if t0.is_none() {
                excluded.push("T0 blank".into());
            }
            if p0c.is_none() {
                excluded.push("P0 blank".into());
            }
            if gc.is_none() {
                excluded.push("G blank".into());
            }
            let psat_flag = flags.iter().find(|f| f.starts_with("PsatT0:"));
            let psat_flag_bad = psat_flag.is_some_and(|f| bad_flag(f.split(':').nth(1)));
            let psat_tab = match psc {
                Some(v) if !psat_flag_bad => Some(v * N_CM2),
                _ => None,
            };
            if let Some(t0) = t0 {
                psat_check(fluid.as_ref(), t0, psat_tab, &mut excluded)?;
            }
            out.push(ChokedFlowPoint {
                source: spec.source,
                geometry: spec.geometry,
                fluid: spec.fluid,
                reading: t.cell(row, "reading")?.js_string_or_empty(),
                t0: t0.unwrap_or(f64::NAN),
                p0: p0c.unwrap_or(f64::NAN) * N_CM2,
                pb: pbc.map(|v| v * N_CM2),
                g: gc.unwrap_or(f64::NAN) * G_CM2_S,
                psat_t0: psat_tab,
                tb: num(t.cell(row, "Tb_K")?),
                usable: excluded.is_empty(),
                excluded,
            });
        }
    }
    Ok(out)
}

/// Parse the sharp-edged orifice table (TM X-71760) with transcription QC.
pub fn orifice_points() -> Result<Vec<ChokedFlowPoint>> {
    let t = simoneau1975_n2_orifice();
    let fluid = fluid_of("Nitrogen")?;
    let mut out = Vec::with_capacity(t.rows.len());
    for row in &t.rows {
        let mut excluded: Vec<String> = Vec::new();
        let flags = t.cell(row, "flags")?.js_string_or_empty();
        if !flags.is_empty() {
            excluded.push(format!("row flagged {flags}"));
        }
        let t0 = num(t.cell(row, "T0_K")?);
        let p0c = num(t.cell(row, "P0_N_cm2")?);
        let pbc = num(t.cell(row, "Pb_N_cm2")?);
        let gc = num(t.cell(row, "Gmax_g_cm2_s")?);
        let tb = num(t.cell(row, "Tb_K")?);
        let psc = num(t.cell(row, "Psat_T0_N_cm2")?);
        let all_present =
            t0.is_some() && p0c.is_some() && pbc.is_some() && gc.is_some() && tb.is_some();
        if !all_present {
            excluded.push("required field blank".into());
        }
        if let (Some(t0), true) = (t0, excluded.is_empty()) {
            // All five are present here (a blank would have excluded the row).
            let (p0c, pbc, gc, tb) = (
                p0c.unwrap_or(f64::NAN),
                pbc.unwrap_or(f64::NAN),
                gc.unwrap_or(f64::NAN),
                tb.unwrap_or(f64::NAN),
            );
            psat_check(fluid.as_ref(), t0, psc.map(|v| v * N_CM2), &mut excluded)?;
            if psc.is_none() && t0 < fluid.critical_temperature() {
                excluded.push("Psat(T0) not tabulated".into());
            }
            // The table's discharge coefficient is G/√(2ρ0(P0 − Pb)); recomputing
            // it from the transcribed G, P0, Pb, T0 catches a mis-read G.
            let cd_tab = num(t.cell(row, "Cd")?);
            let rho0 = fluid.density(p0c * N_CM2, t0)?;
            let cd_calc = (gc * G_CM2_S) / (2.0 * rho0 * (p0c - pbc) * N_CM2).sqrt();
            if cd_tab.is_none_or(|c| (cd_calc - c).abs() / c > 0.03) {
                excluded.push(format!(
                    "tabulated Cd {} vs {} from G, P0, Pb, T0",
                    cd_tab.map_or("null".to_string(), js_number_to_string),
                    js_to_fixed(cd_calc, 3)
                ));
            }
            let tsat_b = fluid.saturation_temperature(pbc * N_CM2)?;
            if (tsat_b - tb).abs() > 1.5 {
                excluded.push(format!(
                    "Tb {} K vs Tsat(Pb) {} K (column shift)",
                    js_number_to_string(tb),
                    js_to_fixed(tsat_b, 1)
                ));
            }
        }
        out.push(ChokedFlowPoint {
            source: "Simoneau 1975, Table I",
            geometry: Geometry::SharpEdgedOrifice,
            fluid: ChokedFluid::Nitrogen,
            reading: t.cell(row, "rdg")?.js_string_or_empty(),
            t0: t0.unwrap_or(f64::NAN),
            p0: p0c.unwrap_or(f64::NAN) * N_CM2,
            pb: pbc.map(|v| v * N_CM2),
            g: gc.unwrap_or(f64::NAN) * G_CM2_S,
            psat_t0: psc.map(|v| v * N_CM2),
            tb,
            usable: excluded.is_empty(),
            excluded,
        });
    }
    Ok(out)
}

pub fn inlet_regime(p: &ChokedFlowPoint) -> Result<InletRegime> {
    let fluid = fluid_of(p.fluid.name())?;
    let tr = p.t0 / fluid.critical_temperature();
    if tr < 1.0 {
        return Ok(if p.p0 / fluid.saturation_pressure(p.t0)? >= 2.0 {
            INLET_REGIMES[0]
        } else {
            INLET_REGIMES[1]
        });
    }
    if tr < 1.5 {
        return Ok(INLET_REGIMES[2]);
    }
    Ok(INLET_REGIMES[3])
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HemFlux {
    pub g: f64,
    pub pstar: f64,
}

/// Isentropic homogeneous-equilibrium critical mass flux from (P0, T0):
/// `max over P of ρ(P, s0)·√(2(h0 − h(P, s0)))`, by a fine scan in P followed
/// by golden-section refinement.  Returns G* and the critical pressure.
///
/// A reference solution, evaluated on HEOS directly whatever backend solves
/// the networks (`crate::real_fluid`; `PSmass` is not a tabulated input pair
/// either).
pub fn hem_critical_flux(fluid_name: &str, p0: f64, t0: f64) -> Result<HemFlux> {
    let mut st = HeosState::by_name(fluid_name)?;
    st.update(InputPair::PT, p0, t0)?;
    let s0 = st.smass()?;
    let h0 = st.hmass()?;
    let mut g_at = |p: f64| -> f64 {
        if st.update(InputPair::PSmass, p, s0).is_err() {
            return 0.0;
        }
        match st.hmass() {
            Ok(h) => {
                let dh = h0 - h;
                if dh > 0.0 {
                    st.rhomass() * (2.0 * dh).sqrt()
                } else {
                    0.0
                }
            }
            Err(_) => 0.0,
        }
    };
    let n = 400.0;
    let mut best = 0.0;
    let mut i_best = 1.0;
    for i in 1..400 {
        let i = f64::from(i);
        let g = g_at((p0 * i) / n);
        if g > best {
            best = g;
            i_best = i;
        }
    }
    let mut lo = (p0 * js_max(i_best - 1.0, 0.5)) / n;
    let mut hi = (p0 * js_min(i_best + 1.0, n - 0.5)) / n;
    let phi = (5.0_f64.sqrt() - 1.0) / 2.0;
    for _ in 0..60 {
        let a = hi - phi * (hi - lo);
        let b = lo + phi * (hi - lo);
        if g_at(a) > g_at(b) {
            hi = b;
        } else {
            lo = a;
        }
    }
    let pstar = 0.5 * (lo + hi);
    Ok(HemFlux {
        g: js_max(best, g_at(pstar)),
        pstar,
    })
}

/// The critical mass flux \[kg/(m²·s)\] of OpenFLUME's homogeneous-equilibrium
/// law, the closure of an `orifice` or `valve` fed by a two-phase node
/// (`openflume_core::components::isentrope::hem_mass_flux`), from the
/// stagnation state (P0, T0) into a back pressure of 0.01 P0 (raised to the
/// triple point), far below every critical pressure.  On [`REFERENCE_BACKEND`]
/// like [`hem_critical_flux`], so the two differ only in their search.
pub fn hem_closure_flux(fluid_name: &str, p0: f64, t0: f64) -> Result<f64> {
    let fluid = fluid_of(fluid_name)?;
    let h0 = fluid.state_pt(p0, t0)?.h;
    Ok(hem_mass_flux(fluid.as_ref(), p0, h0, 0.01 * p0)?)
}

/// One-branch network: boundary (P0, T0) → component → boundary Pdown.
pub fn choked_branch_config(
    fluid_name: &str,
    p0: f64,
    t0: f64,
    p_down: f64,
    component: Value,
    mdot_guess: f64,
) -> Result<NetworkConfig> {
    let cfg = decode_config(
        "choked-flow validation",
        json!({
            "meta": { "name": "choked-flow validation", "version": 2 },
            "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 200 },
            "fluid": { "model": "realFluid", "params": { "fluidName": fluid_name } },
            "nodes": [
                { "id": "up", "type": "boundary", "x": 0, "y": 0, "pressure": p0, "temperature": t0 },
                { "id": "dn", "type": "boundary", "x": 100, "y": 0, "pressure": p_down, "temperature": t0 },
            ],
            "branches": [{
                "id": "r", "from": "up", "to": "dn", "component": component, "initialMdot": mdot_guess,
            }],
        }),
    )?;
    require_valid("choked-flow validation", &cfg)?;
    Ok(cfg)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClosureName {
    CavitatingVenturiChoked,
    OrificeKappaChoked,
    OrificeAtMeasuredPb,
}

impl ClosureName {
    pub fn as_str(self) -> &'static str {
        match self {
            ClosureName::CavitatingVenturiChoked => "cavitatingVenturi (choked)",
            ClosureName::OrificeKappaChoked => "orifice (κ = c²ρ/P, choked)",
            ClosureName::OrificeAtMeasuredPb => "orifice at measured Pb",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChokedFlowResult {
    pub point: ChokedFlowPoint,
    pub regime: InletRegime,
    pub closure: ClosureName,
    pub cd: f64,
    /// OpenFLUME prediction \[kg/(m²·s)\].
    pub g_model: f64,
    pub converged: bool,
    /// HEM reference times the same C_d \[kg/(m²·s)\].
    pub g_hem: f64,
    /// The HEM critical pressure ratio.
    pub hem_pressure_ratio: f64,
}

/// The closure and branch network of one point (the solve-free half of
/// [`predict`]).
pub fn predict_config(
    p: &ChokedFlowPoint,
    closure: Option<ClosureName>,
) -> Result<(NetworkConfig, ClosureName, f64)> {
    let fluid = fluid_of(p.fluid.name())?;
    let liquid = p.t0 < fluid.critical_temperature();
    let cd = if p.geometry == Geometry::SharpEdgedOrifice {
        CD_SHARP_ORIFICE
    } else {
        CD_NOZZLE
    };
    let which = closure.unwrap_or(if liquid {
        ClosureName::CavitatingVenturiChoked
    } else {
        ClosureName::OrificeKappaChoked
    });
    let rho0 = fluid.density(p.p0, p.t0)?;
    let guess = cd * AREA * (2.0 * rho0 * 0.5 * p.p0).sqrt();
    let fluid_name = p.fluid.name();
    let cfg = match which {
        ClosureName::CavitatingVenturiChoked => {
            let pv = fluid.saturation_pressure(p.t0)?;
            choked_branch_config(
                fluid_name,
                p.p0,
                p.t0,
                0.5 * pv,
                json!({ "type": "cavitatingVenturi", "throatArea": AREA, "cd": cd, "recoveryFactor": 0 }),
                guess,
            )?
        }
        ClosureName::OrificeKappaChoked => choked_branch_config(
            fluid_name,
            p.p0,
            p.t0,
            0.05 * p.p0,
            json!({ "type": "orifice", "area": AREA, "cd": cd }),
            guess,
        )?,
        ClosureName::OrificeAtMeasuredPb => {
            let Some(pb) = p.pb else {
                return Err(Error::Invalid(format!("{}: no back pressure", p.reading)));
            };
            choked_branch_config(
                fluid_name,
                p.p0,
                p.t0,
                pb,
                json!({ "type": "orifice", "area": AREA, "cd": cd }),
                guess,
            )?
        }
    };
    Ok((cfg, which, cd))
}

/// Combine a solve of [`predict_config`] with the HEM reference.
pub fn predict_from_result(
    p: &ChokedFlowPoint,
    which: ClosureName,
    cd: f64,
    res: &SteadyResult,
) -> Result<ChokedFlowResult> {
    let r = res
        .branches
        .get("r")
        .ok_or_else(|| Error::Network("choked-flow result has no branch r".into()))?;
    let hem = hem_critical_flux(p.fluid.name(), p.p0, p.t0)?;
    Ok(ChokedFlowResult {
        point: p.clone(),
        regime: inlet_regime(p)?,
        closure: which,
        cd,
        g_model: r.mdot / AREA,
        converged: res.converged,
        g_hem: cd * hem.g,
        hem_pressure_ratio: hem.pstar / p.p0,
    })
}

/// Solve the primary closure for one usable point (see module header).
pub fn predict(
    solve: SteadySolver<'_>,
    p: &ChokedFlowPoint,
    closure: Option<ClosureName>,
) -> Result<ChokedFlowResult> {
    let (cfg, which, cd) = predict_config(p, closure)?;
    let res = solve(&cfg)?;
    predict_from_result(p, which, cd, &res)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RegimeStats {
    pub n: usize,
    /// Median and range of G_model/G_measured.
    pub median: f64,
    pub min: f64,
    pub max: f64,
    /// Mean absolute deviation `|G_model/G_meas − 1|`.
    pub mean_abs_dev: f64,
}

pub fn ratio_stats(ratios: &[f64]) -> Option<RegimeStats> {
    if ratios.is_empty() {
        return None;
    }
    let mut s = ratios.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let m = s.len();
    let median = if m % 2 == 1 {
        s[(m - 1) / 2]
    } else {
        0.5 * (s[m / 2 - 1] + s[m / 2])
    };
    Some(RegimeStats {
        n: m,
        median,
        min: s[0],
        max: s[m - 1],
        mean_abs_dev: s.iter().fold(0.0, |a, r| a + (r - 1.0).abs()) / m as f64,
    })
}
