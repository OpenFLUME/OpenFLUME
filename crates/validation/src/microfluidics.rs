//! Published microfluidic network cases, rebuilt in OpenFLUME.
//!
//! Each case returns the solver's numbers, the published numbers (with where
//! in the paper they are stated) and, where one exists, an independent
//! reference computed here.  The scientific test suite
//! (src/validation/__tests__/microfluidics.test.ts) gates on these and the
//! report (scripts/microfluidics-validation-report.ts →
//! docs/validation/microfluidics-report.md) renders them — one definition of
//! every network, so the CI gate and the report can never drift apart.
//!
//! Only parameters stated in the papers' open-access full text are used; the
//! few modelling assumptions are named in each case.
//!
//! # Rust port
//!
//! Every case that solves a network is split in the same way: `*_config`
//! builds the [`NetworkConfig`] exactly as the TypeScript did, `*_from_result`
//! post-processes a solved result, and the plain case function takes the
//! solver as a closure (`SteadySolver` / `TransientSolver`), so the solver port
//! only has to supply `solve_steady` / `solve_transient`.  Independent
//! references (the nodal ladder solve, the RK4 bubble ODE, Hagen–Poiseuille,
//! Young–Laplace) are pure and tested without a solver.

use serde_json::{Map, Value, json};

use crate::error::{Error, Result};
use crate::network::{decode_config, require_valid};
use crate::{SteadySolver, TransientSolver};
use openflume_core::components::{rect_capillary_pressure, rect_laminar_resistance};
use openflume_core::js_compat::{js_max_all, js_min_all, js_number_to_string, js_pow};
use openflume_core::schema::{NetworkConfig, SteadyResult, TransientResult};

const P0: f64 = 101325.0;
const RHO: f64 = 998.0; // water preset
const MU: f64 = 1e-3; // water preset
const UL_MIN: f64 = 1e-9 / 60.0; // 1 µL/min in m³/s

/// A branch component literal.
type Comp = Value;

struct NodeSpec {
    id: String,
    internal: bool,
    p: Option<f64>,
    extra: Option<Value>,
}

fn nd(id: &str) -> NodeSpec {
    NodeSpec {
        id: id.to_string(),
        internal: false,
        p: None,
        extra: None,
    }
}

fn nd_int(id: &str) -> NodeSpec {
    NodeSpec {
        id: id.to_string(),
        internal: true,
        p: None,
        extra: None,
    }
}

fn nd_p(id: &str, p: f64) -> NodeSpec {
    NodeSpec {
        id: id.to_string(),
        internal: false,
        p: Some(p),
        extra: None,
    }
}

fn node(n: &NodeSpec) -> Value {
    let mut m = Map::new();
    m.insert("id".into(), json!(n.id));
    m.insert(
        "type".into(),
        json!(if n.internal { "internal" } else { "boundary" }),
    );
    m.insert("x".into(), json!(0));
    m.insert("y".into(), json!(0));
    m.insert("pressure".into(), json!(n.p.unwrap_or(P0)));
    m.insert("temperature".into(), json!(293));
    if n.internal {
        m.insert("volume".into(), json!(1e-12));
    }
    if let Some(Value::Object(extra)) = &n.extra {
        for (k, v) in extra {
            m.insert(k.clone(), v.clone());
        }
    }
    Value::Object(m)
}

fn rect(w: f64, h: f64, l: f64) -> Comp {
    json!({ "type": "rectChannel", "width": w, "height": h, "length": l })
}

struct BranchSpec {
    id: String,
    from: String,
    to: String,
    c: Comp,
    /// Initial ṁ \[kg/s\]: the true operating point for transients.
    m0: Option<f64>,
}

fn br(id: &str, from: &str, to: &str, c: Comp) -> BranchSpec {
    BranchSpec {
        id: id.to_string(),
        from: from.to_string(),
        to: to.to_string(),
        c,
        m0: None,
    }
}

/// `network(name, nodes, branches, extra)`: `extra` (an object) replaces the
/// top-level keys of the default steady incompressible-water network.
fn network(
    name: &str,
    nodes: &[NodeSpec],
    branches: &[BranchSpec],
    extra: Option<Value>,
) -> Result<NetworkConfig> {
    let mut m = Map::new();
    m.insert("meta".into(), json!({ "name": name, "version": 2 }));
    m.insert(
        "settings".into(),
        json!({ "mode": "steady", "tolerance": 1e-9, "maxIterations": 200 }),
    );
    m.insert(
        "fluid".into(),
        json!({ "model": "incompressible", "preset": "water" }),
    );
    m.insert(
        "nodes".into(),
        Value::Array(nodes.iter().map(node).collect()),
    );
    m.insert(
        "branches".into(),
        Value::Array(
            branches
                .iter()
                .map(|b| {
                    let mut o = Map::new();
                    o.insert("id".into(), json!(b.id));
                    o.insert("from".into(), json!(b.from));
                    o.insert("to".into(), json!(b.to));
                    o.insert("component".into(), b.c.clone());
                    if let Some(m0) = b.m0 {
                        o.insert("initialMdot".into(), json!(m0));
                    }
                    Value::Object(o)
                })
                .collect(),
        ),
    );
    if let Some(Value::Object(extra)) = extra {
        for (k, v) in extra {
            m.insert(k, v);
        }
    }
    decode_config(name, Value::Object(m))
}

fn steady(solve: SteadySolver<'_>, cfg: &NetworkConfig) -> Result<SteadyResult> {
    require_valid(&cfg.meta.name, cfg)?;
    let r = solve(cfg)?;
    if !r.converged {
        return Err(Error::Network(format!(
            "{}: did not converge",
            cfg.meta.name
        )));
    }
    Ok(r)
}

fn transient(solve: TransientSolver<'_>, cfg: &NetworkConfig) -> Result<TransientResult> {
    require_valid(&cfg.meta.name, cfg)?;
    let r = solve(cfg)?;
    if !r.converged {
        return Err(Error::Network(format!(
            "{}: did not converge",
            cfg.meta.name
        )));
    }
    Ok(r)
}

fn mdot(r: &SteadyResult, id: &str) -> Result<f64> {
    r.branches
        .get(id)
        .map(|b| b.mdot)
        .ok_or_else(|| Error::Network(format!("result has no branch {id}")))
}

fn q(r: &SteadyResult, id: &str, rho: f64) -> Result<f64> {
    Ok(mdot(r, id)? / rho)
}

fn node_pressure(r: &SteadyResult, id: &str) -> Result<f64> {
    r.nodes
        .get(id)
        .map(|n| n.pressure)
        .ok_or_else(|| Error::Network(format!("result has no node {id}")))
}

/* ------------------------------------------------------------------ */
/* 1. Vasilakis et al. 2019 — serial-dilution unit cell                */
/* ------------------------------------------------------------------ */

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VasilakisChannel {
    pub id: &'static str,
    pub from: &'static str,
    pub to: &'static str,
    pub w: f64,
    pub l: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RatioMeasurement {
    /// Inlet flow \[µL/min\].
    pub flow: f64,
    pub mean: f64,
    pub sd: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VasilakisPublished {
    /// COMSOL inlet pressure at 0.4 µL/min, both inlets (§3.1.2).
    pub inlet_pressure_comsol: f64,
    /// Design dilution ratio DR = 2:3.
    pub ratio_design: f64,
    /// Measured 1st-stage DR of the PCB two-stage device (§3.2, Fig. 8c):
    /// 0.65 ± 0.02 at 0.2 µL/min and 0.70 ± 0.01 at 0.4 µL/min, judged
    /// against the glucose meter's ±10 % accuracy.
    pub ratio_measured: [RatioMeasurement; 2],
}

#[derive(Debug, Clone, PartialEq)]
pub struct Vasilakis2019Data {
    pub citation: &'static str,
    pub doi: &'static str,
    /// Channel height (photoresist thickness), Methods.
    pub height: f64,
    /// Inlet flow per inlet, Fig. 1 caption.
    pub inlet_flow: f64,
    /// Fabricated widths / lengths, Table 1 ("COMSOL optimisation").
    pub channels: [VasilakisChannel; 5],
    pub published: VasilakisPublished,
}

pub fn vasilakis_2019_data() -> Vasilakis2019Data {
    Vasilakis2019Data {
        citation: "Vasilakis, N., Papadimitriou, K. I., Morgan, H., Prodromakis, T. (2019). Modular pressure and flow rate-balanced microfluidic serial dilution networks for miniaturised point-of-care diagnostic platforms. Sensors 19(4):911",
        doi: "10.3390/s19040911",
        height: 64e-6,
        inlet_flow: 0.4 * UL_MIN,
        channels: [
            VasilakisChannel {
                id: "c12",
                from: "A",
                to: "n2",
                w: 300e-6,
                l: 3.7e-3,
            },
            VasilakisChannel {
                id: "c43",
                from: "B",
                to: "n3",
                w: 263e-6,
                l: 5.4e-3,
            },
            VasilakisChannel {
                id: "c23",
                from: "n2",
                to: "n3",
                w: 160e-6,
                l: 2.5e-3,
            },
            VasilakisChannel {
                id: "c26",
                from: "n2",
                to: "D",
                w: 170e-6,
                l: 67.5e-3,
            },
            VasilakisChannel {
                id: "c35",
                from: "n3",
                to: "C",
                w: 380e-6,
                l: 57.9e-3,
            },
        ],
        published: VasilakisPublished {
            inlet_pressure_comsol: 85.2,
            ratio_design: 2.0 / 3.0,
            ratio_measured: [
                RatioMeasurement {
                    flow: 0.2,
                    mean: 0.65,
                    sd: 0.02,
                },
                RatioMeasurement {
                    flow: 0.4,
                    mean: 0.7,
                    sd: 0.01,
                },
            ],
        },
    }
}

pub fn vasilakis_2019_config() -> Result<NetworkConfig> {
    let c = vasilakis_2019_data();
    let qm = c.inlet_flow * RHO;
    let mut branches = vec![
        br(
            "pumpA",
            "srcA",
            "A",
            json!({ "type": "flowSource", "massFlow": qm }),
        ),
        br(
            "pumpB",
            "srcB",
            "B",
            json!({ "type": "flowSource", "massFlow": qm }),
        ),
    ];
    for ch in &c.channels {
        branches.push(br(ch.id, ch.from, ch.to, rect(ch.w, c.height, ch.l)));
    }
    network(
        "Vasilakis 2019 dilution cell",
        &[
            nd("srcA"),
            nd("srcB"),
            nd_int("A"),
            nd_int("B"),
            nd_int("n2"),
            nd_int("n3"),
            nd("C"),
            nd("D"),
        ],
        &branches,
        None,
    )
}

#[derive(Debug, Clone, PartialEq)]
pub struct Vasilakis2019Result {
    pub config: NetworkConfig,
    pub inlet_pressure_a: f64,
    pub inlet_pressure_b: f64,
    /// Fraction of the mixed stream that is diluent B.
    pub ratio: f64,
}

pub fn vasilakis_2019_from_result(
    config: NetworkConfig,
    r: &SteadyResult,
) -> Result<Vasilakis2019Result> {
    let q_b = q(r, "c43", RHO)?;
    let q23 = q(r, "c23", RHO)?;
    Ok(Vasilakis2019Result {
        config,
        inlet_pressure_a: node_pressure(r, "A")? - P0,
        inlet_pressure_b: node_pressure(r, "B")? - P0,
        ratio: q_b / (q_b + q23),
    })
}

pub fn vasilakis_2019(solve: SteadySolver<'_>) -> Result<Vasilakis2019Result> {
    let cfg = vasilakis_2019_config()?;
    let r = steady(solve, &cfg)?;
    vasilakis_2019_from_result(cfg, &r)
}

/* ------------------------------------------------------------------ */
/* 2. Tan & Takeuchi 2007 — hydrodynamic trap                          */
/* ------------------------------------------------------------------ */

/// Table 1.  Path 1 = trap constriction, path 2 = loop.  Lengths in µm.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TanTakeuchiDevice {
    pub id: &'static str,
    pub w1: f64,
    pub l1: f64,
    pub w2: f64,
    pub l2: f64,
    pub h: f64,
    pub ratio_paper: f64,
    pub trapped: bool,
}

pub const TAN_TAKEUCHI_2007_CITATION: &str = "Tan, W.-H., Takeuchi, S. (2007). A trap-and-release integrated microfluidic system for dynamic microarray applications. PNAS 104(4):1146–1151";
pub const TAN_TAKEUCHI_2007_DOI: &str = "10.1073/pnas.0606625104";

pub const TAN_TAKEUCHI_2007_DEVICES: [TanTakeuchiDevice; 2] = [
    TanTakeuchiDevice {
        id: "A",
        w1: 6.0,
        l1: 5.5,
        w2: 25.0,
        l2: 163.0,
        h: 28.0,
        ratio_paper: 0.76,
        trapped: false,
    },
    TanTakeuchiDevice {
        id: "B",
        w1: 7.5,
        l1: 4.5,
        w2: 20.0,
        l2: 172.5,
        h: 18.0,
        ratio_paper: 3.95,
        trapped: true,
    },
];

pub fn tan_takeuchi_2007_config(d: &TanTakeuchiDevice) -> Result<NetworkConfig> {
    let um = 1e-6;
    network(
        &format!("Tan & Takeuchi device {}", d.id),
        &[nd_p("in", P0 + 100.0), nd("out")],
        &[
            br("trap", "in", "out", rect(d.w1 * um, d.h * um, d.l1 * um)),
            br("loop", "in", "out", rect(d.w2 * um, d.h * um, d.l2 * um)),
        ],
        None,
    )
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TanTakeuchiResult {
    pub device: TanTakeuchiDevice,
    pub ratio: f64,
    pub predicts_trapping: bool,
}

pub fn tan_takeuchi_2007(solve: SteadySolver<'_>) -> Result<Vec<TanTakeuchiResult>> {
    TAN_TAKEUCHI_2007_DEVICES
        .iter()
        .map(|d| {
            let r = steady(solve, &tan_takeuchi_2007_config(d)?)?;
            let ratio = q(&r, "trap", RHO)? / q(&r, "loop", RHO)?;
            Ok(TanTakeuchiResult {
                device: *d,
                ratio,
                predicts_trapping: ratio > 1.0,
            })
        })
        .collect()
}

/* ------------------------------------------------------------------ */
/* 3. Guermonprez, Michelin & Baroud 2015 — ladder manifold            */
/* ------------------------------------------------------------------ */

pub const GUERMONPREZ_2015_CITATION: &str = "Guermonprez, C., Michelin, S., Baroud, C. N. (2015). Flow distribution in parallel microfluidic networks and its effect on concentration gradient. Biomicrofluidics 9(5):054119";
pub const GUERMONPREZ_2015_DOI: &str = "10.1063/1.4932305";

/// Branch count of the Fig. 4(a) simulations (x-axis 1–20); inlet top-left,
/// outlet bottom-right (Z layout, Fig. 1(a) caption).
pub const GUERMONPREZ_2015_BRANCHES: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GuermonprezCase {
    pub ratio: f64,
    pub end_share: Option<f64>,
    pub max_spread: Option<f64>,
}

/// R/R_b and the paper's statement for each (§IV A).
pub const GUERMONPREZ_2015_CASES: [GuermonprezCase; 3] = [
    GuermonprezCase {
        ratio: 0.43,
        end_share: Some(0.85),
        max_spread: None,
    },
    GuermonprezCase {
        ratio: 0.043,
        end_share: Some(0.46),
        max_spread: None,
    },
    GuermonprezCase {
        ratio: 0.0043,
        end_share: None,
        max_spread: Some(0.02),
    },
];

/// The ladder network: N identical rungs (resistance R_b) between a
/// distribution and a collection channel (resistance R per segment); inlet at
/// the first distribution node, outlet after the last collection node.
/// Returns the config and the `(id, from, to)` of every branch (the reference
/// solve stamps the same topology).
/// `(id, from, to)` of every ladder branch.
type Topology = Vec<(String, String, String)>;

fn guermonprez_ladder_network(n: usize, ratio: f64) -> Result<(NetworkConfig, Topology)> {
    let w = 50e-6;
    let h = 50e-6;
    let lb = 10e-3;
    let lr = ratio * lb;
    let mut nodes: Vec<NodeSpec> = vec![nd_p("in", P0 + 1000.0), nd("out")];
    let mut brs: Vec<BranchSpec> = Vec::new();
    for i in 0..n {
        nodes.push(nd_int(&format!("d{i}")));
        nodes.push(nd_int(&format!("c{i}")));
    }
    brs.push(br("feed", "in", "d0", rect(w, h, lr)));
    brs.push(br("drain", &format!("c{}", n - 1), "out", rect(w, h, lr)));
    for i in 0..n {
        brs.push(br(
            &format!("b{i}"),
            &format!("d{i}"),
            &format!("c{i}"),
            rect(w, h, lb),
        ));
    }
    for i in 0..n - 1 {
        brs.push(br(
            &format!("dd{i}"),
            &format!("d{i}"),
            &format!("d{}", i + 1),
            rect(w, h, lr),
        ));
        brs.push(br(
            &format!("cc{i}"),
            &format!("c{i}"),
            &format!("c{}", i + 1),
            rect(w, h, lr),
        ));
    }
    let topology = brs
        .iter()
        .map(|b| (b.id.clone(), b.from.clone(), b.to.clone()))
        .collect();
    let cfg = network(
        &format!("Ladder N={n} R/Rb={}", js_number_to_string(ratio)),
        &nodes,
        &brs,
        None,
    )?;
    Ok((cfg, topology))
}

pub fn guermonprez_ladder_config(n: usize, ratio: f64) -> Result<NetworkConfig> {
    Ok(guermonprez_ladder_network(n, ratio)?.0)
}

/// Independent reference of the ladder: a dense nodal conductance solve with
/// unit R_b, as branch-flow fractions.
pub fn guermonprez_reference(n: usize, ratio: f64) -> Result<Vec<f64>> {
    let (_, topology) = guermonprez_ladder_network(n, ratio)?;
    let ids: Vec<String> = (0..n)
        .flat_map(|i| [format!("d{i}"), format!("c{i}")])
        .collect();
    let idx: std::collections::HashMap<&str, usize> = ids
        .iter()
        .enumerate()
        .map(|(k, id)| (id.as_str(), k))
        .collect();
    let m = ids.len();
    let mut a = vec![vec![0.0; m]; m];
    let mut b = vec![0.0; m];
    let fixed = |id: &str| if id == "in" { 1.0 } else { 0.0 };
    let mut stamp = |u: &str, v: &str, g: f64| {
        for (p, c) in [(u, v), (v, u)] {
            let Some(&ia) = idx.get(p) else {
                continue;
            };
            a[ia][ia] += g;
            match idx.get(c) {
                Some(&ic) => a[ia][ic] -= g,
                None => b[ia] += g * fixed(c),
            }
        }
    };
    for (id, from, to) in &topology {
        stamp(
            from,
            to,
            if id.starts_with('b') {
                1.0
            } else {
                1.0 / ratio
            },
        );
    }
    let x = gauss(&a, &b);
    let ref_flows: Vec<f64> = (0..n).map(|i| x[2 * i] - x[2 * i + 1]).collect();
    let ref_total = ref_flows.iter().fold(0.0, |a, c| a + c);
    Ok(ref_flows.iter().map(|f| f / ref_total).collect())
}

#[derive(Debug, Clone, PartialEq)]
pub struct GuermonprezLadder {
    /// Branch-flow fractions from the solver.
    pub fractions: Vec<f64>,
    /// Branch-flow fractions of the independent nodal solve.
    pub reference: Vec<f64>,
    pub end_share: f64,
    pub spread: f64,
}

pub fn guermonprez_ladder_from_result(
    n: usize,
    ratio: f64,
    r: &SteadyResult,
) -> Result<GuermonprezLadder> {
    let flows: Vec<f64> = (0..n)
        .map(|i| q(r, &format!("b{i}"), RHO))
        .collect::<Result<_>>()?;
    let total = flows.iter().fold(0.0, |a, b| a + b);
    let fractions: Vec<f64> = flows.iter().map(|f| f / total).collect();
    let reference = guermonprez_reference(n, ratio)?;
    Ok(GuermonprezLadder {
        end_share: fractions[0] + fractions[1] + fractions[n - 2] + fractions[n - 1],
        spread: js_max_all(fractions.iter().copied()) - js_min_all(fractions.iter().copied()),
        fractions,
        reference,
    })
}

pub fn guermonprez_ladder(
    solve: SteadySolver<'_>,
    n: usize,
    ratio: f64,
) -> Result<GuermonprezLadder> {
    let r = steady(solve, &guermonprez_ladder_config(n, ratio)?)?;
    guermonprez_ladder_from_result(n, ratio, &r)
}

/* ------------------------------------------------------------------ */
/* 4. Reis et al. 2021 — gravity-driven microcapillary siphon           */
/* ------------------------------------------------------------------ */

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReisMeasured {
    pub h_over_l: f64,
    pub flow: f64,
    pub sd: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReisFig2 {
    pub h: f64,
    pub l: f64,
    pub flow: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reis2021Data {
    pub bores: usize,
    /// Mean hydraulic diameter ± SD (Experimental).
    pub diameter: f64,
    pub diameter_sd: f64,
    pub rho: f64,
    pub mu: f64,
    /// Measured 3.63 ± 0.07 µL/s at H/L = 0.69 (text).
    pub measured: ReisMeasured,
    /// "≈2.5 µL/s" for the Fig. 2 devices, H = 40 mm, L = 70 mm (text).
    pub fig2: ReisFig2,
}

pub const REIS_2021_CITATION: &str = "Reis, N. M. et al. (2021). Gravity-driven microfluidic siphons: fluidic characterization and application to quantitative immunoassays. ACS Sensors 6(12):4338–4348";
pub const REIS_2021_DOI: &str = "10.1021/acssensors.1c01524";

pub const REIS_2021: Reis2021Data = Reis2021Data {
    bores: 10,
    diameter: 204e-6,
    diameter_sd: 13.8e-6,
    rho: 998.2,
    mu: 0.001002,
    measured: ReisMeasured {
        h_over_l: 0.69,
        flow: 3.63e-9,
        sd: 0.07e-9,
    },
    fig2: ReisFig2 {
        h: 0.04,
        l: 0.07,
        flow: 2.5e-9,
    },
};

const REIS_L: f64 = 0.07;

pub fn reis_2021_config(h_over_l: f64, diameter: f64) -> Result<NetworkConfig> {
    let c = REIS_2021;
    let h = h_over_l * REIS_L;
    let brs: Vec<BranchSpec> = (0..c.bores)
        .map(|i| {
            br(
                &format!("bore{i}"),
                "top",
                "bottom",
                json!({
                    "type": "pipe", "length": REIS_L, "diameter": diameter,
                    "roughness": 0, "elevationChange": -h,
                }),
            )
        })
        .collect();
    network(
        "Reis 2021 siphon",
        &[nd("top"), nd("bottom")],
        &brs,
        Some(
            json!({ "fluid": { "model": "incompressible", "params": { "rho": c.rho, "mu": c.mu, "cp": 4182 } } }),
        ),
    )
}

/// The Hagen–Poiseuille flow of the bores under the hydrostatic head
/// \[m³/s\] — the exact reference of the siphon.
pub fn reis_2021_hagen_poiseuille(h_over_l: f64, diameter: f64) -> f64 {
    let c = REIS_2021;
    let h = h_over_l * REIS_L;
    (c.bores as f64 * std::f64::consts::PI * js_pow(diameter, 4.0) * c.rho * 9.80665 * h)
        / (128.0 * c.mu * REIS_L)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReisFlow {
    pub solved: f64,
    pub hagen_poiseuille: f64,
}

pub fn reis_2021_flow_from_result(
    h_over_l: f64,
    diameter: f64,
    r: &SteadyResult,
) -> Result<ReisFlow> {
    let c = REIS_2021;
    let mut solved = 0.0;
    for i in 0..c.bores {
        solved += q(r, &format!("bore{i}"), c.rho)?;
    }
    Ok(ReisFlow {
        solved,
        hagen_poiseuille: reis_2021_hagen_poiseuille(h_over_l, diameter),
    })
}

/// `reis2021Flow(hOverL, diameter = REIS_2021.diameter)`.
pub fn reis_2021_flow(
    solve: SteadySolver<'_>,
    h_over_l: f64,
    diameter: Option<f64>,
) -> Result<ReisFlow> {
    let diameter = diameter.unwrap_or(REIS_2021.diameter);
    let r = steady(solve, &reis_2021_config(h_over_l, diameter)?)?;
    reis_2021_flow_from_result(h_over_l, diameter, &r)
}

/* ------------------------------------------------------------------ */
/* 5. Olanrewaju et al. 2016 — capillaric circuit valve pressures       */
/* ------------------------------------------------------------------ */

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RbvEntry {
    pub w: f64,
    pub h: f64,
    pub p: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Olanrewaju2016Data {
    /// Printed "72 N m⁻¹" \[sic\]; 72 mN/m.
    pub surface_tension: f64,
    /// Receding angles, walls and floor 31°.  The cover angle is stated as 95°
    /// for the RBV calculation (RBV section) and 89° in the Conclusions;
    /// Table 1 is reproduced by 89° (see the report).
    pub receding_cover: f64,
    pub receding_cover_rbv_text: f64,
    pub receding_walls: f64,
    /// Advancing angles: cover 114°, walls and floor 45° (Conclusions).
    pub advancing_cover: f64,
    pub advancing_walls: f64,
    /// Table 1 retention burst valves: width, height \[µm\], P_i \[Pa\].
    pub rbv: [RbvEntry; 4],
    /// Capillary pump channels 200 × 100 µm², quoted −736 Pa.
    pub pump: RbvEntry,
}

pub const OLANREWAJU_2016_CITATION: &str = "Olanrewaju, A. O., Robillard, A., Dagher, M., Juncker, D. (2016). Autonomous microfluidic capillaric circuits replicated from 3D-printed molds. Lab Chip 16:3804–3814";
pub const OLANREWAJU_2016_DOI: &str = "10.1039/c6lc00764c";

pub const OLANREWAJU_2016: Olanrewaju2016Data = Olanrewaju2016Data {
    surface_tension: 0.072,
    receding_cover: 89.0,
    receding_cover_rbv_text: 95.0,
    receding_walls: 31.0,
    advancing_cover: 114.0,
    advancing_walls: 45.0,
    rbv: [
        RbvEntry {
            w: 960.0,
            h: 1000.0,
            p: -194.0,
        },
        RbvEntry {
            w: 670.0,
            h: 750.0,
            p: -271.0,
        },
        RbvEntry {
            w: 480.0,
            h: 650.0,
            p: -358.0,
        },
        RbvEntry {
            w: 380.0,
            h: 550.0,
            p: -441.0,
        },
    ],
    pump: RbvEntry {
        w: 200.0,
        h: 100.0,
        p: -736.0,
    },
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OlanrewajuRbv {
    pub entry: RbvEntry,
    pub solved: f64,
    pub solved_rbv_text_angle: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OlanrewajuPump {
    pub entry: RbvEntry,
    pub solved: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Olanrewaju2016Result {
    pub rbv: Vec<OlanrewajuRbv>,
    pub pump: OlanrewajuPump,
}

pub fn olanrewaju_2016() -> Olanrewaju2016Result {
    let c = OLANREWAJU_2016;
    let um = 1e-6;
    let meniscus = |w: f64, h: f64, cover: f64, walls: f64| {
        -rect_capillary_pressure(w * um, h * um, c.surface_tension, cover, walls, walls)
    };
    Olanrewaju2016Result {
        rbv: c
            .rbv
            .iter()
            .map(|v| OlanrewajuRbv {
                entry: *v,
                solved: meniscus(v.w, v.h, c.receding_cover, c.receding_walls),
                solved_rbv_text_angle: meniscus(
                    v.w,
                    v.h,
                    c.receding_cover_rbv_text,
                    c.receding_walls,
                ),
            })
            .collect(),
        pump: OlanrewajuPump {
            entry: c.pump,
            solved: meniscus(c.pump.w, c.pump.h, c.advancing_cover, c.advancing_walls),
        },
    }
}

/* ------------------------------------------------------------------ */
/* 6. Lee, Rahman, Laoui & Karnik 2012 — bubble-damped syringe network  */
/* ------------------------------------------------------------------ */

pub const LEE_2012_CITATION: &str = "Lee, J., Rahman, F., Laoui, T., Karnik, R. (2012). Bubble-induced damping in displacement-driven microfluidic flows. Phys. Rev. E 86:026301";
pub const LEE_2012_DOI: &str = "10.1103/PhysRevE.86.026301";

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lee2012Data {
    /// Channel resistances \[psi·min/µL\], Sec. II.
    pub r1_psi_min_per_ul: f64,
    pub r2_psi_min_per_ul: f64,
    pub r3_psi_min_per_ul: f64,
    /// Bubble volumes at 1 atm \[µL\], in 50 µL gastight syringes.
    pub bubbles: [f64; 3],
    pub syringe_volume: f64,
    /// Q_s1 = 1 µL/min; Q_s2 steps 1 → 2.5 µL/min (Sec. IV).
    pub q1: f64,
    pub q2_before: f64,
    pub q2_after: f64,
}

pub const LEE_2012: Lee2012Data = Lee2012Data {
    r1_psi_min_per_ul: 0.14,
    r2_psi_min_per_ul: 0.2,
    r3_psi_min_per_ul: 0.25,
    bubbles: [2.0, 5.0, 10.0],
    syringe_volume: 50e-9,
    q1: UL_MIN,
    q2_before: UL_MIN,
    q2_after: 2.5 * UL_MIN,
};

/// `psi·min/µL` → Pa·s/m³.
const PSI_MIN_PER_UL: f64 = (6894.757 * 60.0) / 1e-9;

/// Everything of a [`lee_2012_config`] a post-processor needs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lee2012Setup {
    pub t0: f64,
    pub t_step: f64,
    pub dt: f64,
    pub t_end: f64,
    pub r1: f64,
    pub r2: f64,
    pub r3: f64,
    /// Initial gauge-referenced pressures of the two syringe nodes (absolute).
    pub pa: f64,
    pub pb: f64,
    pub v0: f64,
}

pub fn lee_2012_setup(bubble_ul: f64, steps_per_t0: f64) -> Lee2012Setup {
    let c = LEE_2012;
    let r1 = c.r1_psi_min_per_ul * PSI_MIN_PER_UL;
    let r2 = c.r2_psi_min_per_ul * PSI_MIN_PER_UL;
    let r3 = c.r3_psi_min_per_ul * PSI_MIN_PER_UL;
    let v0 = bubble_ul * 1e-9;
    let t0 = (v0 * r3) / P0;
    let dt = t0 / steps_per_t0;
    let t_step = 40.0 * dt; // on a step boundary: backward Euler sees it exactly
    let t_end = t_step + 8.0 * t0;
    // Initial state: the steady operating point before the step.
    let p_j = P0 + r3 * (c.q1 + c.q2_before);
    let pa = p_j + r1 * c.q1;
    let pb = p_j + r2 * c.q2_before;
    Lee2012Setup {
        t0,
        t_step,
        dt,
        t_end,
        r1,
        r2,
        r3,
        pa,
        pb,
        v0,
    }
}

/// Step-response network of the bubble-damped Y-junction.  Defaults of the
/// TypeScript signature: `tolerance = 1e-9`, `steps_per_t0 = 200`.
pub fn lee_2012_config(bubble_ul: f64, tolerance: f64, steps_per_t0: f64) -> Result<NetworkConfig> {
    let c = LEE_2012;
    let s = lee_2012_setup(bubble_ul, steps_per_t0);
    let per_m = rect_laminar_resistance(200e-6, 20e-6, 1.0, MU);
    let res = |r: f64| rect(200e-6, 20e-6, r / per_m);
    let p_j = P0 + s.r3 * (c.q1 + c.q2_before);
    let cushion = |p: f64| {
        json!({
            "pressure": p, "volume": c.syringe_volume,
            "gasCushion": { "initialGasVolume": s.v0, "polytropicIndex": 1 },
        })
    };
    let node_with = |id: &str, p: f64| NodeSpec {
        id: id.to_string(),
        internal: true,
        p: None,
        extra: Some(cushion(p)),
    };
    let mut pump1 = br(
        "pump1",
        "s1",
        "a",
        json!({ "type": "flowSource", "massFlow": c.q1 * RHO }),
    );
    pump1.m0 = Some(c.q1 * RHO);
    let mut pump2 = br(
        "pump2",
        "s2",
        "b",
        json!({
            "type": "flowSource",
            "massFlow": c.q2_before * RHO,
            "massFlowSchedule": [
                [0, c.q2_before * RHO],
                [s.t_step, c.q2_before * RHO],
                [s.t_step + s.dt * 1e-6, c.q2_after * RHO],
            ],
        }),
    );
    pump2.m0 = Some(c.q2_before * RHO);
    let mut r1 = br("R1", "a", "J", res(s.r1));
    r1.m0 = Some(c.q1 * RHO);
    let mut r2 = br("R2", "b", "J", res(s.r2));
    r2.m0 = Some(c.q2_before * RHO);
    let mut r3 = br("R3", "J", "out", res(s.r3));
    r3.m0 = Some((c.q1 + c.q2_before) * RHO);
    network(
        &format!("Lee 2012 bubble {} µL", js_number_to_string(bubble_ul)),
        &[
            nd("s1"),
            nd("s2"),
            node_with("a", s.pa),
            node_with("b", s.pb),
            NodeSpec {
                id: "J".into(),
                internal: true,
                p: Some(p_j),
                extra: None,
            },
            nd("out"),
        ],
        &[pump1, pump2, r1, r2, r3],
        Some(json!({
            "settings": {
                "mode": "transient", "tolerance": tolerance, "maxIterations": 200,
                "dt": s.dt, "endTime": s.t_end,
            },
        })),
    )
}

#[derive(Debug, Clone, PartialEq)]
pub struct Lee2012Result {
    pub t0: f64,
    pub t_step: f64,
    pub times: Vec<f64>,
    /// Time scaled by the paper's `t0 = V0·R3/P0`, from the step.
    pub scaled_time: Vec<f64>,
    /// Solved flow in branch R1 \[m³/s\].
    pub q1: Vec<f64>,
    /// The same quantity from an independent RK4 integration of the network's
    /// exact ODE.
    pub reference: Vec<f64>,
}

/// The solved flow in branch R1 and the same quantity from an independent RK4
/// integration of the network's exact ODE (isothermal bubbles `P·V = const`,
/// laminar resistors), sampled at the solver's own times.
pub fn lee_2012_from_result(
    bubble_ul: f64,
    steps_per_t0: f64,
    r: &TransientResult,
) -> Result<Lee2012Result> {
    let c = LEE_2012;
    let s = lee_2012_setup(bubble_ul, steps_per_t0);
    let (r1, r2, r3) = (s.r1, s.r2, s.r3);

    // Exact ODE of the same network, gauge pressures p = P − P0.
    let ka = s.pa * s.v0;
    let kb = s.pb * s.v0;
    let g = 1.0 / r1 + 1.0 / r2 + 1.0 / r3;
    let rhs = |p: [f64; 2], qs2: f64| -> [f64; 2] {
        let pj = (p[0] / r1 + p[1] / r2) / g;
        let a0 = p[0] + P0;
        let b0 = p[1] + P0;
        [
            ((a0 * a0) / ka) * (c.q1 - (p[0] - pj) / r1),
            ((b0 * b0) / kb) * (qs2 - (p[1] - pj) / r2),
        ]
    };
    let q1_of = |p: [f64; 2]| (p[0] - (p[0] / r1 + p[1] / r2) / g) / r1;
    let mut p = [s.pa - P0, s.pb - P0];
    let mut t = 0.0;
    let mut reference = vec![q1_of(p)];
    for i in 1..r.times.len() {
        let sub = 20;
        let h = (r.times[i] - t) / f64::from(sub);
        // The step's whole interval sees the flow in force at its END (the
        // backward-Euler convention for schedules), which for a step at a step
        // boundary is the physical flow over that interval.
        let qs2 = if r.times[i] > s.t_step + 1e-12 {
            c.q2_after
        } else {
            c.q2_before
        };
        for _ in 0..sub {
            let k1 = rhs(p, qs2);
            let k2 = rhs([p[0] + (h / 2.0) * k1[0], p[1] + (h / 2.0) * k1[1]], qs2);
            let k3 = rhs([p[0] + (h / 2.0) * k2[0], p[1] + (h / 2.0) * k2[1]], qs2);
            let k4 = rhs([p[0] + h * k3[0], p[1] + h * k3[1]], qs2);
            p = [
                p[0] + (h / 6.0) * (k1[0] + 2.0 * k2[0] + 2.0 * k3[0] + k4[0]),
                p[1] + (h / 6.0) * (k1[1] + 2.0 * k2[1] + 2.0 * k3[1] + k4[1]),
            ];
        }
        t = r.times[i];
        reference.push(q1_of(p));
    }
    let r1_flow = r
        .branches
        .get("R1")
        .ok_or_else(|| Error::Network("Lee 2012 result has no branch R1".into()))?;
    Ok(Lee2012Result {
        t0: s.t0,
        t_step: s.t_step,
        times: r.times.clone(),
        scaled_time: r.times.iter().map(|ti| (ti - s.t_step) / s.t0).collect(),
        q1: r1_flow.mdot.iter().map(|m| m / RHO).collect(),
        reference,
    })
}

/// Step response of the bubble-damped Y-junction (`tolerance` and
/// `steps_per_t0` default to 1e-9 and 200 in the TypeScript signature).
pub fn lee_2012(
    solve: TransientSolver<'_>,
    bubble_ul: f64,
    tolerance: f64,
    steps_per_t0: f64,
) -> Result<Lee2012Result> {
    let cfg = lee_2012_config(bubble_ul, tolerance, steps_per_t0)?;
    let r = transient(solve, &cfg)?;
    lee_2012_from_result(bubble_ul, steps_per_t0, &r)
}

/* ------------------------------------------------------------------ */
/* helpers                                                             */
/* ------------------------------------------------------------------ */

/// Dense Gaussian elimination with partial pivoting (the independent
/// reference of the ladder solve — deliberately not the core linear algebra).
fn gauss(a: &[Vec<f64>], b: &[f64]) -> Vec<f64> {
    let n = b.len();
    let mut m: Vec<Vec<f64>> = a
        .iter()
        .enumerate()
        .map(|(i, row)| {
            let mut r = row.clone();
            r.push(b[i]);
            r
        })
        .collect();
    for i in 0..n {
        let mut piv = i;
        for k in (i + 1)..n {
            if m[k][i].abs() > m[piv][i].abs() {
                piv = k;
            }
        }
        m.swap(i, piv);
        for k in (i + 1)..n {
            let f = m[k][i] / m[i][i];
            for j in i..=n {
                let v = m[i][j];
                m[k][j] -= f * v;
            }
        }
    }
    let mut x = vec![0.0; n];
    for i in (0..n).rev() {
        let mut s = m[i][n];
        for j in (i + 1)..n {
            s -= m[i][j] * x[j];
        }
        x[i] = s / m[i][i];
    }
    x
}
