//! 1973 Shuttle Modular Radiator System (MRS) thermal-vacuum case: network
//! builder, registry/outlet readers and metrics.  Shared by the CI gates and
//! the validation report.  The protocol (comparison set, exclusions, modelling
//! choices, metrics) is fixed in docs/validation/mrs-protocol.md and the data
//! and provenance are in validation/data/digitized/mrs/README.md.
//!
//! Physics.  Eleven main tubes per panel (lengths 3, 5, ... 23 ft, ID 0.125 in,
//! wall 0.033 in) welded to 0.020 in aluminium sheet on 6.0 in centres.  Each
//! tube owns a fin strip one pitch wide.  The flow is imposed (a flowSource on
//! every branch, equal split over the tubes).  Each tube is a chain of
//! segments.  A segment has one fluid node (the cell outlet state), an inner
//! and an outer tube wall node, and `fin_nodes` fin nodes across the half pitch.
//! Fin conduction acts across the half pitch and along the tube, the exposed
//! tube crown and the fin radiate to a -280 F sink node, and the absorbed
//! flux enters as node heat input.  The tubes of a panel discharge into a mixing
//! node.  Panels of a leg are solved one network each and chained in series
//! (the mixed outlet state of one panel is the inlet of the next).
//!
//! Pressure.  A network whose branches are all flowSources leaves the node
//! pressures undetermined, and the solver then lets them drift (by hundreds of
//! kPa).  The R21 enthalpy depends on pressure, so temperatures would shift by
//! about 0.1 K.  Only the first branch of each tube is a flowSource.  Every
//! other branch is a viscosity-free K resistance, so the pressures follow from
//! the outlet boundary and stay within a few hundred pascal of the loop
//! pressure.
//!
//! Fluid.  R21 (Freon-21): density, specific heat and enthalpy come from the
//! CoolProp R21 equation of state.  Viscosity and conductivity are not in the
//! CoolProp build, so the wall-fluid heat transfer coefficient is a custom
//! convection expression that carries its own mu(T) and k(T) (fits of the
//! committed transport table, see MRS_R21_TRANSPORT).  The fluid is declared
//! with `params.transport = "external"`, which tells validation that no
//! built-in correlation or pipe friction may be attached to it.

use openflume_core::math::DetMath;
use std::time::Instant;

use serde_json::{Map, Value, json};

use crate::SteadySolver;
use crate::error::{Error, Result};
use crate::network::{decode_config, require_valid};
use crate::real_fluid::{DEFAULT_REAL_FLUID_BACKEND, PropertyBackend, real_fluid};
use openflume_core::fluids::FluidModelExt;
use openflume_core::js_compat::{js_max_all, js_pow};
use openflume_core::schema::{ConductorType, NetworkConfig, SteadyResult};

/* ------------------------------------------------------------------ */
/* Units and constants                                                 */
/* ------------------------------------------------------------------ */

pub const FT: f64 = 0.3048;
pub const IN: f64 = 0.0254;
pub const BTUHR_FT2_TO_W_M2: f64 = 3.15459075;
pub const LBHR_TO_KGS: f64 = 0.45359237 / 3600.0;
pub const W_TO_BTUHR: f64 = 3.412141633;
pub fn f2k(f: f64) -> f64 {
    (f - 32.0) / 1.8 + 273.15
}
pub fn k2f(k: f64) -> f64 {
    (k - 273.15) * 1.8 + 32.0
}

/// Loop pressure \[Pa\].  Not published, see the protocol.
pub const MRS_PRESSURE: f64 = 1.5e6;

/// Geometry of one panel (Vol III Table 1, Vol II section 3.1, Vol VIII Fig. 2).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MrsGeometry {
    pub tube_lengths_ft: [f64; 11],
    /// Inside diameter \[m\].
    pub id: f64,
    /// Outside diameter \[m\].
    pub od: f64,
    /// Tube pitch \[m\].
    pub pitch: f64,
    /// Sheet thickness \[m\].
    pub sheet: f64,
}

pub const MRS_GEOMETRY: MrsGeometry = MrsGeometry {
    tube_lengths_ft: [3.0, 5.0, 7.0, 9.0, 11.0, 13.0, 15.0, 17.0, 19.0, 21.0, 23.0],
    id: 0.125 * IN,
    od: (0.125 + 2.0 * 0.033) * IN,
    pitch: 6.0 * IN,
    sheet: 0.02 * IN,
};

/// Modelling choices fixed in the protocol.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MrsChoices {
    /// Aluminium conductivity \[W/m-K\]: NIST 6063-T5 fit at 295 K, held constant.
    pub k_al: f64,
    pub emissivity: f64,
    pub sink_f: f64,
    /// Effective area of the cavity side of a two-sided panel, over the panel area.
    pub two_sided_extra: f64,
    /// Laminar Nusselt number (constant wall temperature).
    pub nu_laminar: f64,
}

pub const MRS_CHOICES: MrsChoices = MrsChoices {
    k_al: 201.0,
    emissivity: 0.9,
    sink_f: -280.0,
    two_sided_extra: 0.67,
    nu_laminar: 3.66,
};

/// Fits of the committed R21 transport table (`mrs_r21_transport_table.csv`,
/// -95 to 220 F, 1.5 MPa) in `x = (T[K] - 280)/100`.
///
/// ```text
/// ln(mu [Pa s]) = c0 + c1 x + c2 x^2 + c3 x^3 + c4 x^4   (max error 0.28 %)
/// k [W/m-K]     = d0 + d1 x + d2 x^2 + d3 x^3             (max error 0.15 %)
/// ```
///
/// The table is the CoolProp ECS evaluation of the REFPROP R21.FLD transport
/// block (see the data README).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MrsR21Transport {
    pub c: [f64; 5],
    pub d: [f64; 4],
}

pub const MRS_R21_TRANSPORT: MrsR21Transport = MrsR21Transport {
    c: [
        -7.8828676,
        -0.88487304,
        0.31984185,
        -0.20753926,
        0.048304591,
    ],
    d: [0.10699949, -0.035281473, 0.0028614205, -0.0018107556],
};

/* ------------------------------------------------------------------ */
/* Convection expression                                               */
/* ------------------------------------------------------------------ */

/// Custom h expression of the wall-fluid conductor.  Local Re = G D / mu(Tf)
/// from the local mass flux, mu and k from the R21 fits, cp from CoolProp.
/// Nusselt number: laminar value to Re 2300, Gnielinski (Petukhov friction
/// factor) from Re 4000, linear blend in Re between.  Parameters read from
/// `params`: c0..c4, d0..d3, muScale, kScale, nuLam, hScale.
pub fn mrs_convection_expression() -> String {
    let x = "((Tf-280)/100)";
    let mu = format!(
        "(params.muScale*exp(params.c0+{x}*(params.c1+{x}*(params.c2+{x}*(params.c3+{x}*params.c4)))))"
    );
    let k = format!("(params.kScale*(params.d0+{x}*(params.d1+{x}*(params.d2+{x}*params.d3))))");
    let re = format!("(G*D/{mu})");
    let pr = format!("(cp*{mu}/{k})");
    let gn = |r: &str| -> String {
        let f = format!("((0.79*log({r})-1.64)^(-2))");
        format!("({f}/8*({r}-1000)*{pr}/(1+12.7*sqrt({f}/8)*({pr}^(2/3)-1)))")
    };
    let w = format!("(({re}-2300)/1700)");
    let nu = format!(
        "({re}<=2300 ? params.nuLam : ({re}>=4000 ? {} : ((1-{w})*params.nuLam+{w}*{})))",
        gn(&re),
        gn("4000")
    );
    format!("params.hScale*{nu}*{k}/D")
}

/* ------------------------------------------------------------------ */
/* Options and network builder                                         */
/* ------------------------------------------------------------------ */

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MrsOptions {
    /// Axial segments per tube.  Default 8.
    pub segments: usize,
    /// Fin nodes across the half pitch.  Default 5.
    pub fin_nodes: usize,
    pub emissivity: f64,
    /// Fin and tube conductivity \[W/m-K\].
    pub k_al: f64,
    pub flux_scale: f64,
    pub mu_scale: f64,
    pub k_scale: f64,
    pub h_scale: f64,
    pub nu_laminar: f64,
    /// Tube flow weight is `L^p`, 0 means equal split.
    pub split_exponent: f64,
    /// Cavity-side effective area factor of a two-sided panel.
    pub two_sided_extra: f64,
    /// Include radial and axial tube wall conduction.  Default true.
    pub wall_conduction: bool,
    pub tolerance: f64,
    pub max_iterations: u32,
    /// Real-fluid backend of R21 in the network and in the closure
    /// bookkeeping of its solved states (`crate::real_fluid`).
    pub backend: PropertyBackend,
}

/// Defaults.  `tolerance`: solver tolerance.  The pressure-anchoring rows put
/// a round-off floor of about 1.5e-10 under the raw residual (pressures are
/// 1.5e6 Pa), so 1e-11 does not converge.  The tolerance is judged by the
/// panel heat balance instead.  On TP1A panel 1 (4 and 8 segments) 1e-10
/// closes the balance to 5e-5 and 2e-4 of the panel heat (0.07 and 0.3 W of
/// 1420 W) and 1e-9 closes it to 1e-4 and 1e-3.  A panel heat error of 1e-3
/// is 0.04 F of outlet temperature, so a solve is accepted when it has
/// converged and the balance is under 1e-3 ([`MRS_CLOSURE_LIMIT`]), trying
/// 1e-10, 3e-10 and 1e-9 in turn.
pub const MRS_DEFAULTS: MrsOptions = MrsOptions {
    segments: 8,
    fin_nodes: 5,
    emissivity: MRS_CHOICES.emissivity,
    k_al: MRS_CHOICES.k_al,
    flux_scale: 1.0,
    mu_scale: 1.0,
    k_scale: 1.0,
    h_scale: 1.0,
    nu_laminar: MRS_CHOICES.nu_laminar,
    split_exponent: 0.0,
    two_sided_extra: MRS_CHOICES.two_sided_extra,
    wall_conduction: true,
    tolerance: 1e-10,
    max_iterations: 300,
    backend: DEFAULT_REAL_FLUID_BACKEND,
};

/// `Partial<MrsOptions>`: the fields a caller overrides.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MrsOptionsPartial {
    pub segments: Option<usize>,
    pub fin_nodes: Option<usize>,
    pub emissivity: Option<f64>,
    pub k_al: Option<f64>,
    pub flux_scale: Option<f64>,
    pub mu_scale: Option<f64>,
    pub k_scale: Option<f64>,
    pub h_scale: Option<f64>,
    pub nu_laminar: Option<f64>,
    pub split_exponent: Option<f64>,
    pub two_sided_extra: Option<f64>,
    pub wall_conduction: Option<bool>,
    pub tolerance: Option<f64>,
    pub max_iterations: Option<u32>,
    pub backend: Option<PropertyBackend>,
}

impl MrsOptionsPartial {
    /// `{ ...MRS_DEFAULTS, ...partial }`.
    pub fn resolve(&self) -> MrsOptions {
        let d = MRS_DEFAULTS;
        MrsOptions {
            segments: self.segments.unwrap_or(d.segments),
            fin_nodes: self.fin_nodes.unwrap_or(d.fin_nodes),
            emissivity: self.emissivity.unwrap_or(d.emissivity),
            k_al: self.k_al.unwrap_or(d.k_al),
            flux_scale: self.flux_scale.unwrap_or(d.flux_scale),
            mu_scale: self.mu_scale.unwrap_or(d.mu_scale),
            k_scale: self.k_scale.unwrap_or(d.k_scale),
            h_scale: self.h_scale.unwrap_or(d.h_scale),
            nu_laminar: self.nu_laminar.unwrap_or(d.nu_laminar),
            split_exponent: self.split_exponent.unwrap_or(d.split_exponent),
            two_sided_extra: self.two_sided_extra.unwrap_or(d.two_sided_extra),
            wall_conduction: self.wall_conduction.unwrap_or(d.wall_conduction),
            tolerance: self.tolerance.unwrap_or(d.tolerance),
            max_iterations: self.max_iterations.unwrap_or(d.max_iterations),
            backend: self.backend.unwrap_or(d.backend),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MrsLegSpec {
    /// Panel numbers in the order of flow.
    pub panels: Vec<u32>,
    /// Leg flow \[kg/s\].
    pub mdot: f64,
    /// Inlet temperature \[F\].
    pub tin_f: f64,
    /// Absorbed flux per panel number \[Btu/hr-ft2\].
    pub flux: std::collections::BTreeMap<u32, f64>,
    /// 1 or 2 radiating sides.
    pub sides: u8,
    /// Subset of tube indices (0 based).  Default all eleven.
    pub tubes: Option<Vec<usize>>,
}

/// One panel of a leg.
#[derive(Debug, Clone, PartialEq)]
pub struct MrsPanelSpec {
    pub panel: u32,
    /// Panel (leg) flow \[kg/s\].
    pub mdot: f64,
    /// Inlet temperature \[F\].
    pub tin_f: f64,
    /// Absorbed flux \[Btu/hr-ft2\].
    pub flux: f64,
    /// 1 or 2 radiating sides.
    pub sides: u8,
    /// Subset of tube indices (0 based).  Default all eleven.
    pub tubes: Option<Vec<usize>>,
}

/// Largest accepted relative panel heat imbalance (see [`MRS_DEFAULTS`]).
pub const MRS_CLOSURE_LIMIT: f64 = 1e-3;

/// Loss factor of the pressure-anchoring resistances (no physical meaning, a
/// few tens of pascal per segment).
pub const MRS_ANCHOR_K: f64 = 0.01;

#[derive(Debug, Clone, PartialEq)]
pub struct MrsNetworkIndex {
    /// Panel mixing (outlet) node id.
    pub mix: String,
    /// Per-tube mass flow \[kg/s\] by tube index.
    pub tube_flow: std::collections::BTreeMap<usize, f64>,
    /// Number of solid unknowns (excluding the sink).
    pub n_solid: usize,
    pub n_fluid: usize,
}

/// Equal (p = 0) or length-weighted tube flow fractions over the eleven tubes.
pub fn tube_fractions(p: f64, tubes: Option<&[usize]>) -> Vec<f64> {
    let all: Vec<f64> = MRS_GEOMETRY
        .tube_lengths_ft
        .iter()
        .map(|l| js_pow(*l, p))
        .collect();
    let idx: Vec<usize> = tubes.map_or_else(|| (0..all.len()).collect(), <[usize]>::to_vec);
    let sum = idx.iter().fold(0.0, |s, i| s + all[*i]);
    idx.iter().map(|i| all[*i] / sum).collect()
}

/// Build the OpenFLUME network of one panel of the MRS.
pub fn build_mrs_panel_network(
    spec: &MrsPanelSpec,
    partial: &MrsOptionsPartial,
) -> Result<(NetworkConfig, MrsNetworkIndex)> {
    let o = partial.resolve();
    let g = MRS_GEOMETRY;
    let MrsR21Transport { c, d } = MRS_R21_TRANSPORT;
    let n = o.segments;
    let nf = o.fin_nodes;
    let tubes: Vec<usize> = spec
        .tubes
        .clone()
        .unwrap_or_else(|| (0..g.tube_lengths_ft.len()).collect());
    let frac = tube_fractions(o.split_exponent, spec.tubes.as_deref());
    let sides = if spec.sides == 2 {
        1.0 + o.two_sided_extra
    } else {
        1.0
    };
    let t_in = f2k(spec.tin_f);
    let t_sink = f2k(MRS_CHOICES.sink_f);
    let p0 = MRS_PRESSURE;
    let ro = g.od / 2.0;
    let ri = g.id / 2.0;
    let b_fin = g.pitch / 2.0 - ro;
    let d_fin = b_fin / nf as f64;
    let pi = std::f64::consts::PI;
    let flow_area = (pi / 4.0) * g.id * g.id;
    let wall_area = pi * (ro * ro - ri * ri);
    let k_al = o.k_al;
    let qabs = spec.flux * BTUHR_FT2_TO_W_M2 * o.flux_scale;

    let mut nodes: Vec<Value> = Vec::new();
    let mut solid_nodes: Vec<Value> = Vec::new();
    let mut conductors: Vec<Value> = Vec::new();
    let mut branches: Vec<Value> = Vec::new();
    let mut index = MrsNetworkIndex {
        mix: "mix".to_string(),
        tube_flow: Default::default(),
        n_solid: 0,
        n_fluid: 0,
    };

    nodes.push(json!({ "id": "in", "type": "boundary", "x": 0, "y": 0, "pressure": p0, "temperature": t_in }));
    solid_nodes
        .push(json!({ "id": "sink", "type": "ambient", "x": 0, "y": 400, "temperature": t_sink }));
    nodes.push(json!({
        "id": "mix", "type": "internal", "x": 1000, "y": 0, "pressure": p0, "temperature": t_in,
        "volume": 1e-6,
    }));
    index.n_fluid += 1;

    let mut params = Map::new();
    params.insert("muScale".into(), json!(o.mu_scale));
    params.insert("kScale".into(), json!(o.k_scale));
    params.insert("nuLam".into(), json!(o.nu_laminar));
    params.insert("hScale".into(), json!(o.h_scale));
    for (i, v) in c.iter().enumerate() {
        params.insert(format!("c{i}"), json!(v));
    }
    for (i, v) in d.iter().enumerate() {
        params.insert(format!("d{i}"), json!(v));
    }
    let expression = mrs_convection_expression();
    let resistance = |area: f64| json!({ "type": "resistance", "k": MRS_ANCHOR_K, "area": area });

    for (it, &ti) in tubes.iter().enumerate() {
        let m_tube = spec.mdot * frac[it];
        index.tube_flow.insert(ti, m_tube);
        let l = g.tube_lengths_ft[ti] * FT;
        let ls = l / n as f64;
        let mut prev_f = "in".to_string();
        for j in 0..n {
            let id = format!("t{ti}s{j}");
            let f_n = format!("F_{id}");
            let wi = format!("Wi_{id}");
            let wo = format!("Wo_{id}");
            nodes.push(json!({
                "id": f_n, "type": "internal", "x": 50 + j * 10, "y": 40 + ti * 30,
                "pressure": p0, "temperature": t_in, "volume": flow_area * ls,
            }));
            index.n_fluid += 1;
            // The inlet branch of a tube imposes its flow.  The others are
            // viscosity-free resistances that fix the pressure level.
            branches.push(json!({
                "id": format!("b_{id}"), "from": prev_f, "to": f_n,
                "component": if j == 0 {
                    json!({ "type": "flowSource", "massFlow": m_tube })
                } else {
                    resistance(flow_area)
                },
            }));
            prev_f = f_n.clone();
            let t_wall0 = t_in - 20.0;
            solid_nodes.push(json!({
                "id": wi, "type": "solid", "x": 0, "y": 0, "temperature": t_wall0, "mass": 1, "cp": 900,
            }));
            solid_nodes.push(json!({
                "id": wo, "type": "solid", "x": 0, "y": 0, "temperature": t_wall0, "mass": 1, "cp": 900,
                // Absorbed flux on the exposed tube crown (width OD).
                "heatInput": qabs * g.od * ls,
            }));
            index.n_solid += 2;
            conductors.push(json!({
                "id": format!("cv_{id}"), "from": f_n, "to": wi,
                "type": {
                    "kind": "convection",
                    "area": pi * g.id * ls,
                    "correlation": {
                        "model": "custom", "diameter": g.id, "flowArea": flow_area,
                        "expression": expression, "params": params,
                    },
                },
            }));
            // Radial conduction through the tube wall (log-mean area).  With
            // wallConduction off the wall is made effectively isothermal.
            let a_lm = (2.0 * pi * ls * (ro - ri)) / (ro / ri).dln();
            conductors.push(json!({
                "id": format!("cw_{id}"), "from": wi, "to": wo,
                "type": {
                    "kind": "conduction",
                    "k": if o.wall_conduction { k_al } else { 1e6 },
                    "area": a_lm, "length": ro - ri,
                },
            }));
            conductors.push(json!({
                "id": format!("rc_{id}"), "from": wo, "to": "sink",
                "type": { "kind": "radiation", "emissivity": o.emissivity, "area": g.od * ls * sides, "viewFactor": 1 },
            }));
            if j > 0 && o.wall_conduction {
                conductors.push(json!({
                    "id": format!("ca_{id}"), "from": format!("Wo_t{ti}s{}", j - 1), "to": wo,
                    "type": { "kind": "conduction", "k": k_al, "area": wall_area, "length": ls },
                }));
            }
            // Fin strip (both fins of the tube lumped: conduction and radiation x 2).
            for m in 0..nf {
                let fid = format!("Fn_{id}_{m}");
                solid_nodes.push(json!({
                    "id": fid, "type": "solid", "x": 0, "y": 0, "temperature": t_wall0,
                    "mass": 1, "cp": 900, "heatInput": qabs * 2.0 * d_fin * ls,
                }));
                index.n_solid += 1;
                let prev_n = if m == 0 {
                    wo.clone()
                } else {
                    format!("Fn_{id}_{}", m - 1)
                };
                let len_c = if m == 0 { d_fin / 2.0 } else { d_fin };
                conductors.push(json!({
                    "id": format!("fc_{id}_{m}"), "from": prev_n, "to": fid,
                    "type": { "kind": "conduction", "k": k_al, "area": 2.0 * g.sheet * ls, "length": len_c },
                }));
                conductors.push(json!({
                    "id": format!("fr_{id}_{m}"), "from": fid, "to": "sink",
                    "type": {
                        "kind": "radiation", "emissivity": o.emissivity,
                        "area": 2.0 * d_fin * ls * sides, "viewFactor": 1,
                    },
                }));
                if j > 0 {
                    conductors.push(json!({
                        "id": format!("fa_{id}_{m}"), "from": format!("Fn_t{ti}s{}_{m}", j - 1), "to": fid,
                        "type": { "kind": "conduction", "k": k_al, "area": 2.0 * g.sheet * d_fin, "length": ls },
                    }));
                }
            }
        }
        branches.push(json!({
            "id": format!("bm_t{ti}"), "from": prev_f, "to": "mix", "component": resistance(flow_area),
        }));
    }
    nodes.push(json!({
        "id": "out", "type": "boundary", "x": 2000, "y": 0, "pressure": p0, "temperature": t_in,
    }));
    branches.push(json!({
        "id": "b_out", "from": "mix", "to": "out", "component": resistance(tubes.len() as f64 * flow_area),
    }));

    // `params.backend` only when the caller names one: an absent key is the
    // default backend, which `resolve` also falls back to, so the TypeScript
    // golden configs stay as they were.
    let mut fluid =
        json!({ "model": "realFluid", "params": { "fluidName": "R21", "transport": "external" } });
    if let Some(b) = partial.backend {
        fluid["params"]["backend"] = json!(b.as_str());
    }
    let config = decode_config(
        "MRS panel",
        json!({
            "meta": { "name": format!("MRS panel {} N={n} nf={nf}", spec.panel), "version": 2 },
            "settings": {
                "mode": "steady", "tolerance": o.tolerance, "maxIterations": o.max_iterations,
                "relaxation": 0.9,
            },
            "fluid": fluid,
            "nodes": nodes,
            "solidNodes": solid_nodes,
            "conductors": conductors,
            "branches": branches,
        }),
    )?;
    Ok((config, index))
}

/* ------------------------------------------------------------------ */
/* Series chaining and energy / mass closure                           */
/* ------------------------------------------------------------------ */

#[derive(Debug, Clone, PartialEq)]
pub struct MrsPanelRun {
    pub panel: u32,
    pub tin_f: f64,
    pub tout_f: f64,
    pub converged: bool,
    pub wall_seconds: f64,
    /// Heat to the sink minus absorbed flux, from the conductor heat rates \[W\].
    pub q_rejected: f64,
    /// Fluid enthalpy drop `mdot (h_in - h_out)` \[W\].
    pub q_fluid: f64,
    /// Relative closure `|qRejected - qFluid| / |qFluid|`.
    pub energy_closure: f64,
    /// Relative mass imbalance between the leg flow and the flow into the outlet.
    pub mass_closure: f64,
    /// Largest deviation of any fluid node pressure from the loop pressure \[Pa\].
    pub max_pressure_offset: f64,
    /// Solver tolerance of the accepted solve.
    pub tolerance: f64,
    pub n_solid: usize,
    pub n_fluid: usize,
}

/// The post-processing half of the single-tolerance panel solve: closure
/// bookkeeping of a steady solve of [`build_mrs_panel_network`].
pub fn mrs_panel_run_from_result(
    spec: &MrsPanelSpec,
    partial: &MrsOptionsPartial,
    config: &NetworkConfig,
    index: &MrsNetworkIndex,
    res: &SteadyResult,
    wall_seconds: f64,
) -> Result<MrsPanelRun> {
    let mix = res
        .nodes
        .get(index.mix.as_str())
        .ok_or_else(|| Error::Network("MRS result has no mixing node".into()))?;
    // The closure is a property of the solve, so its enthalpies come from the
    // backend the network ran on.
    let fluid = real_fluid("R21", partial.resolve().backend)?;
    let in_node = res
        .nodes
        .get("in")
        .ok_or_else(|| Error::Network("MRS result has no inlet node".into()))?;
    let h_in = fluid.enthalpy_pt(in_node.pressure, f2k(spec.tin_f))?;
    // An unconverged state can sit inside the dome: leave the closure infinite.
    let h_out = fluid
        .enthalpy_pt(mix.pressure, mix.temperature)
        .unwrap_or(f64::NAN);
    let q_fluid = spec.mdot * (h_in - h_out);
    let mut q_rad = 0.0;
    for c in config.conductors.as_deref().unwrap_or_default() {
        if matches!(c.spec, ConductorType::Radiation { .. }) {
            q_rad += res
                .conductors
                .as_ref()
                .and_then(|r| r.get(&c.id))
                .map_or(0.0, |r| r.heat_rate);
        }
    }
    let mut q_abs = 0.0;
    for s in config.solid_nodes.as_deref().unwrap_or_default() {
        q_abs += s.heat_input.as_ref().and_then(|h| h.value()).unwrap_or(0.0);
    }
    let q_rejected = q_rad - q_abs;
    let m_out = res.branches.get("b_out").map_or(f64::NAN, |b| b.mdot);
    let max_pressure_offset = js_max_all(
        res.nodes
            .values()
            .map(|n| (n.pressure - MRS_PRESSURE).abs()),
    );
    Ok(MrsPanelRun {
        panel: spec.panel,
        tin_f: spec.tin_f,
        tout_f: k2f(mix.temperature),
        converged: res.converged,
        wall_seconds,
        q_rejected,
        q_fluid,
        energy_closure: if q_fluid.is_finite() {
            (q_rejected - q_fluid).abs() / q_fluid.abs()
        } else {
            f64::INFINITY
        },
        mass_closure: (m_out - spec.mdot).abs() / spec.mdot,
        max_pressure_offset,
        tolerance: partial.tolerance.unwrap_or(MRS_DEFAULTS.tolerance),
        n_solid: index.n_solid,
        n_fluid: index.n_fluid,
    })
}

fn solve_mrs_panel_once(
    solve: SteadySolver<'_>,
    spec: &MrsPanelSpec,
    partial: &MrsOptionsPartial,
) -> Result<MrsPanelRun> {
    let (config, index) = build_mrs_panel_network(spec, partial)?;
    require_valid("MRS network is invalid", &config)?;
    let t0 = Instant::now();
    let res = solve(&config)?;
    let wall_seconds = t0.elapsed().as_secs_f64();
    mrs_panel_run_from_result(spec, partial, &config, &index, &res, wall_seconds)
}

/// Solve one panel (`solve` is the steady solver).  The tolerance ladder
/// tries `tol0`, `3·tol0` and `10·tol0` and returns the first converged run
/// whose closure is under [`MRS_CLOSURE_LIMIT`], else the best of the three.
pub fn solve_mrs_panel(
    solve: SteadySolver<'_>,
    spec: &MrsPanelSpec,
    partial: &MrsOptionsPartial,
) -> Result<MrsPanelRun> {
    let tol0 = partial.tolerance.unwrap_or(MRS_DEFAULTS.tolerance);
    let mut best: Option<MrsPanelRun> = None;
    for tolerance in [tol0, 3.0 * tol0, 10.0 * tol0] {
        let run = solve_mrs_panel_once(
            solve,
            spec,
            &MrsOptionsPartial {
                tolerance: Some(tolerance),
                ..*partial
            },
        )?;
        let accept = run.converged && run.energy_closure < MRS_CLOSURE_LIMIT;
        let better = match &best {
            None => true,
            Some(b) => {
                (run.converged && !b.converged)
                    || (run.converged == b.converged && run.energy_closure < b.energy_closure)
            }
        };
        if accept {
            return Ok(run);
        }
        if better {
            best = Some(run);
        }
    }
    best.ok_or_else(|| Error::Network("MRS panel: no solve ran".into()))
}

/// Solve a leg panel by panel.  The flow is imposed and nothing flows
/// upstream, so the mixed outlet state of a panel is exactly the inlet state of
/// the next one.  One network per panel keeps the dense solid solve at about
/// 600 unknowns instead of several thousand, and anchors the pressure of every
/// panel at its own outlet.
pub fn solve_mrs_leg_chained(
    solve: SteadySolver<'_>,
    leg: &MrsLegSpec,
    partial: &MrsOptionsPartial,
) -> Result<Vec<MrsPanelRun>> {
    let mut out = Vec::new();
    let mut tin = leg.tin_f;
    for &panel in &leg.panels {
        let run = solve_mrs_panel(
            solve,
            &MrsPanelSpec {
                panel,
                mdot: leg.mdot,
                tin_f: tin,
                flux: leg.flux.get(&panel).copied().unwrap_or(f64::NAN),
                sides: leg.sides,
                tubes: leg.tubes.clone(),
            },
            partial,
        )?;
        tin = run.tout_f;
        out.push(run);
    }
    Ok(out)
}

/* ------------------------------------------------------------------ */
/* Variants (protocol sensitivities)                                   */
/* ------------------------------------------------------------------ */

#[derive(Debug, Clone, PartialEq)]
pub struct MrsVariant {
    pub options: MrsOptionsPartial,
    /// Override of the number of radiating sides for named test points.
    pub sides_override: Option<Vec<(&'static str, u8)>>,
    pub description: &'static str,
}

/// The baseline and the sensitivities listed in `docs/validation/mrs-protocol.md`,
/// in the protocol's order.
pub fn mrs_variants() -> Vec<(&'static str, MrsVariant)> {
    let v = |options: MrsOptionsPartial, description: &'static str| MrsVariant {
        options,
        sides_override: None,
        description,
    };
    let none = MrsOptionsPartial::default;
    vec![
        ("base", v(none(), "baseline, 8 segments, 5 fin nodes")),
        (
            "seg4",
            v(
                MrsOptionsPartial {
                    segments: Some(4),
                    ..none()
                },
                "4 segments per tube",
            ),
        ),
        (
            "seg16",
            v(
                MrsOptionsPartial {
                    segments: Some(16),
                    ..none()
                },
                "16 segments per tube",
            ),
        ),
        (
            "fin3",
            v(
                MrsOptionsPartial {
                    fin_nodes: Some(3),
                    ..none()
                },
                "3 fin nodes",
            ),
        ),
        (
            "fin8",
            v(
                MrsOptionsPartial {
                    fin_nodes: Some(8),
                    ..none()
                },
                "8 fin nodes",
            ),
        ),
        (
            "muPlus",
            v(
                MrsOptionsPartial {
                    mu_scale: Some(1.25),
                    ..none()
                },
                "viscosity +25 %",
            ),
        ),
        (
            "muMinus",
            v(
                MrsOptionsPartial {
                    mu_scale: Some(0.75),
                    ..none()
                },
                "viscosity -25 %",
            ),
        ),
        (
            "kPlus",
            v(
                MrsOptionsPartial {
                    k_scale: Some(1.15),
                    ..none()
                },
                "fluid conductivity +15 %",
            ),
        ),
        (
            "kMinus",
            v(
                MrsOptionsPartial {
                    k_scale: Some(0.85),
                    ..none()
                },
                "fluid conductivity -15 %",
            ),
        ),
        (
            "fluxPlus",
            v(
                MrsOptionsPartial {
                    flux_scale: Some(1.05),
                    ..none()
                },
                "absorbed flux +5 %",
            ),
        ),
        (
            "fluxMinus",
            v(
                MrsOptionsPartial {
                    flux_scale: Some(0.95),
                    ..none()
                },
                "absorbed flux -5 %",
            ),
        ),
        (
            "epsPlus",
            v(
                MrsOptionsPartial {
                    emissivity: Some(0.92),
                    ..none()
                },
                "emissivity 0.92",
            ),
        ),
        (
            "epsMinus",
            v(
                MrsOptionsPartial {
                    emissivity: Some(0.88),
                    ..none()
                },
                "emissivity 0.88",
            ),
        ),
        (
            "kFinPlus",
            v(
                MrsOptionsPartial {
                    k_al: Some(MRS_CHOICES.k_al * 1.15),
                    ..none()
                },
                "fin conductivity +15 %",
            ),
        ),
        (
            "kFinMinus",
            v(
                MrsOptionsPartial {
                    k_al: Some(MRS_CHOICES.k_al * 0.85),
                    ..none()
                },
                "fin conductivity -15 %",
            ),
        ),
        (
            "splitLength",
            v(
                MrsOptionsPartial {
                    split_exponent: Some(1.0),
                    ..none()
                },
                "tube flow proportional to tube length",
            ),
        ),
        (
            "nuLam436",
            v(
                MrsOptionsPartial {
                    nu_laminar: Some(4.36),
                    ..none()
                },
                "laminar Nusselt number 4.36",
            ),
        ),
        (
            "two15",
            v(
                MrsOptionsPartial {
                    two_sided_extra: Some(0.5),
                    ..none()
                },
                "two-sided area factor 1.5",
            ),
        ),
        (
            "two18",
            v(
                MrsOptionsPartial {
                    two_sided_extra: Some(0.8),
                    ..none()
                },
                "two-sided area factor 1.8",
            ),
        ),
        (
            "tp51OneSide",
            MrsVariant {
                options: none(),
                sides_override: Some(vec![("51", 1)]),
                description: "TP51 as printed (one side)",
            },
        ),
        (
            "wallIso",
            v(
                MrsOptionsPartial {
                    wall_conduction: Some(false),
                    ..none()
                },
                "isothermal tube wall, no axial wall conduction",
            ),
        ),
    ]
}
