//! Isolated, parallel NBS 9264 chilldown solves for the validation report
//! (`scripts/lib/chilldown-solves.ts`).
//!
//! Every solve is one [`SolveSpec`]: the network of the spec is built with
//! [`build_chilldown_two_phase`] and the NBS wall / flow model, solved, and
//! reduced to the model's wall and pressure histories and, on request, the
//! diagnostics that explain a result ([`SolveDiag`]).  The report computes
//! every metric from the histories, so a definition change never needs a
//! re-solve.  The TypeScript version ran each solve in a child process with a
//! timeout because a CoolProp-wasm abort poisoned the process; here a solve
//! is a thread, a wall-time limit stops it cooperatively (`should_abort`) and
//! returns the partial histories, and a panic or solver error is reported as
//! `failed`, never dropped.

use openflume_core::math::DetMath;
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Instant;

use openflume_core::schema::{NetworkConfig, TransientResult};
use openflume_core::solid_properties::nist_ofhc_copper_cp_fit;
use openflume_core::transient::{TransientOptions, solve_transient};
use serde_json::Value;

use crate::chilldown_two_phase::{ChilldownOptions, build_chilldown_two_phase};
use crate::data::{LiquidState, RunFluid};
use crate::error::{Error, Result};
use crate::nbs_chilldown::*;
use crate::nbs_trace_corpus::get_trace_run;
use crate::real_fluid::{DEFAULT_REAL_FLUID_BACKEND, PropertyBackend};
use openflume_core::fluid_assignment::set_real_fluid_backend;

#[derive(Clone, Debug, Default)]
pub struct SolveSpec {
    /// Table-6 row id (`satLN2-P74.97`) or digitized run id (`nbs9264-fig12`).
    pub id: String,
    pub n: usize,
    pub dt_s: f64,
    /// Uniform initial wall/fluid temperature (K); `None` = the builder's 300 K.
    pub initial_k: Option<f64>,
    /// CoolProp fluid override (default Nitrogen / ParaHydrogen by the row).
    pub fluid_name: Option<String>,
    pub end_time_s: f64,
    /// The pre-GFSSP-layout coupling (`layout: "legacy"`).
    pub legacy: bool,
    pub correlation: Option<&'static str>,
    /// Longitudinal inertia; default [`NBS_LINE_FLOW_MODEL`]'s.
    pub inertia: Option<bool>,
    /// Inlet restriction K: `None` = default, `Some(None)` = no restriction
    /// (TypeScript `null`), `Some(Some(k))` = K.
    pub inlet_k: Option<Option<f64>>,
    /// Outlet pressure \[Pa\]; default [`NBS_OUTLET_PRESSURE_PA`].
    pub outlet_pa: Option<f64>,
    pub diag: bool,
    /// Real-fluid backend of the network; `None` = the default
    /// ([`DEFAULT_REAL_FLUID_BACKEND`]).  Written into the config either way.
    pub backend: Option<PropertyBackend>,
}

impl SolveSpec {
    pub fn new(id: &str, n: usize, dt_s: f64, end_time_s: f64) -> Self {
        SolveSpec {
            id: id.to_string(),
            n,
            dt_s,
            end_time_s,
            ..Default::default()
        }
    }
}

#[derive(Clone, Debug)]
pub struct EndNode {
    pub id: String,
    pub x_m: f64,
    pub temperature_k: Vec<f64>,
    pub quality: Vec<Option<f64>>,
    pub phase: Vec<String>,
    pub pressure_pa: Vec<f64>,
    pub h_w_m_k: Vec<f64>,
    pub wall_temperature_k: Vec<f64>,
    pub heat_rate_w: Vec<f64>,
}

#[derive(Clone, Debug)]
pub struct SolveDiag {
    /// Wall heat released to the fluid \[J\], by the phase of the fluid node
    /// the conductor sat on at that step.
    pub wall_heat_by_phase_j: BTreeMap<String, f64>,
    pub wall_energy_removed_j: f64,
    /// Fluid-side energy gain \[J\] — equals the wall heat if the energy closes.
    pub fluid_enthalpy_gain_j: f64,
    pub mass_in_kg: f64,
    pub mass_out_kg: f64,
    pub mdot_in_kg_s: Vec<f64>,
    pub mdot_out_kg_s: Vec<f64>,
    pub end_node: EndNode,
}

#[derive(Clone, Debug)]
pub struct SolveOut {
    pub spec: SolveSpec,
    pub converged: bool,
    /// Indices of steps with a scaled residual above 0.01 (stalled).
    pub stalled_steps: Vec<usize>,
    pub wall_s: f64,
    pub failed: Option<String>,
    /// The solve was stopped at its wall-time limit; the histories end at
    /// this simulated time \[s\] (partial, never counted as converged).
    pub stopped_at_s: Option<f64>,
    pub times_s: Vec<f64>,
    pub wall_x_m: Vec<f64>,
    pub wall_traces_k: Vec<Vec<f64>>,
    pub fluid_x_m: Vec<f64>,
    pub pressure_traces_pa: Vec<Vec<f64>>,
    pub diag: Option<SolveDiag>,
}

const PARA_H2: &str = "ParaHydrogen";

fn is_table6(id: &str) -> bool {
    nbs_chilldown_data().iter().any(|p| p.id == id)
}

/// Driving pressure, inlet state and default fluid of a spec.
pub struct Conditions {
    pub driving_pressure_pa: f64,
    pub inlet_temperature_k: Option<f64>,
    pub fluid_name: &'static str,
}

pub fn spec_conditions(spec: &SolveSpec) -> Result<Conditions> {
    if is_table6(&spec.id) {
        let p = nbs_chilldown_data()
            .iter()
            .find(|x| x.id == spec.id)
            .unwrap();
        return Ok(Conditions {
            driving_pressure_pa: p.driving_pressure.pa,
            inlet_temperature_k: if p.inlet_condition == InletCondition::Subcooled {
                p.subcooled_at_temperature.as_ref().map(|t| t.k)
            } else {
                None
            },
            fluid_name: if p.fluid == ChilldownFluid::Lh2 {
                PARA_H2
            } else {
                "Nitrogen"
            },
        });
    }
    let run = get_trace_run(&spec.id)?;
    Ok(Conditions {
        driving_pressure_pa: run.driving_pressure.pa,
        inlet_temperature_k: if run.inlet_condition == LiquidState::Subcooled {
            Some(run.inlet_liquid_temp_k)
        } else {
            None
        },
        fluid_name: if run.fluid == RunFluid::Lh2 {
            PARA_H2
        } else {
            "Nitrogen"
        },
    })
}

pub fn build_spec_config(spec: &SolveSpec) -> Result<NetworkConfig> {
    let c = spec_conditions(spec)?;
    let inlet_k = match spec.inlet_k {
        None => Some(NBS_LINE_FLOW_MODEL.inlet_restriction_k),
        Some(k) => k,
    };
    let mut o = ChilldownOptions {
        segments: Some(spec.n),
        length: Some(NBS_CHILLDOWN_RIG.length_m),
        driving_pressure: Some(c.driving_pressure_pa),
        outlet_pressure: Some(spec.outlet_pa.unwrap_or(NBS_OUTLET_PRESSURE_PA)),
        longitudinal_inertia: Some(
            spec.inertia
                .unwrap_or(NBS_LINE_FLOW_MODEL.longitudinal_inertia),
        ),
        fluid_name: Some(
            spec.fluid_name
                .clone()
                .unwrap_or_else(|| c.fluid_name.to_string()),
        ),
        inlet_temperature: c.inlet_temperature_k,
        initial_temperature: spec.initial_k,
        correlation_model: spec.correlation,
        dt: Some(spec.dt_s),
        end_time: Some(spec.end_time_s),
        time_stepping: Some("fixed"),
        ..Default::default()
    };
    if spec.legacy {
        let w = NBS_LINE_WALL_MODEL_LEGACY;
        o.end_node_layout = Some(w.end_node_layout);
        o.inlet_wall_coupling = Some(w.inlet_wall_coupling);
        o.outlet_wall_coupling = Some(w.outlet_wall_coupling);
        o.end_wall_lumping = Some(w.end_wall_lumping);
        o.wall_material = Some(w.wall_material);
    } else {
        let w = NBS_LINE_WALL_MODEL;
        o.end_node_layout = Some(w.end_node_layout);
        o.end_wall_lumping = Some(w.end_wall_lumping);
        o.wall_material = Some(w.wall_material);
        o.inlet_restriction_k = inlet_k;
    }
    let mut cfg = build_chilldown_two_phase(&o)?;
    set_real_fluid_backend(&mut cfg, spec.backend.unwrap_or(DEFAULT_REAL_FLUID_BACKEND));
    Ok(cfg)
}

/// m ∫_{T1}^{T0} cp(T) dT, trapezoid on 400 panels (OFHC copper, NIST fit).
fn copper_energy_j(mass: f64, t1: f64, t0: f64) -> f64 {
    let n = 400;
    let mut e = 0.0;
    for i in 0..n {
        let a = t1 + ((t0 - t1) * i as f64) / n as f64;
        let b = t1 + ((t0 - t1) * (i + 1) as f64) / n as f64;
        e += 0.5 * (nist_ofhc_copper_cp_fit(a) + nist_ofhc_copper_cp_fit(b)) * (b - a);
    }
    mass * e
}

fn find<'a>(arr: &'a Value, id: &str) -> Option<&'a Value> {
    arr.as_array()?.iter().find(|x| x["id"] == id)
}

fn diagnose(cfg: &NetworkConfig, res: &TransientResult) -> Result<SolveDiag> {
    let cv = serde_json::to_value(cfg).map_err(|e| Error::Network(e.to_string()))?;
    let t = &res.times;
    let n = t.len();
    let conds_res = res
        .conductors
        .as_ref()
        .ok_or_else(|| Error::Network("no conductor results".into()))?;
    let solids_res = res
        .solid_nodes
        .as_ref()
        .ok_or_else(|| Error::Network("no solid results".into()))?;
    let nodes_v = &cv["nodes"];
    let convs: Vec<&Value> = cv["conductors"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["id"].as_str().unwrap().starts_with("conv"))
        .collect();
    let mut by_phase: BTreeMap<String, f64> = BTreeMap::new();
    for c in &convs {
        let hr = &conds_res[c["id"].as_str().unwrap()].heat_rate;
        let from = c["from"].as_str().unwrap();
        let fluid_id = if find(nodes_v, from).is_some() {
            from
        } else {
            c["to"].as_str().unwrap()
        };
        let phases = res.nodes[fluid_id].phase.as_ref();
        let boundary = find(nodes_v, fluid_id).unwrap()["type"] == "boundary";
        for k in 1..n {
            let cls = if boundary {
                "boundary".to_string()
            } else {
                phases
                    .and_then(|p| p.get(k))
                    .and_then(|p| p.clone())
                    .unwrap_or_else(|| "unknown".into())
            };
            *by_phase.entry(cls).or_insert(0.0) -= hr[k] * (t[k] - t[k - 1]);
        }
    }
    let walls = cv["solidNodes"].as_array().unwrap();
    let mut wall_energy = 0.0;
    for w in walls {
        let tr = &solids_res[w["id"].as_str().unwrap()].temperature;
        wall_energy += copper_energy_j(w["mass"].as_f64().unwrap_or(0.0), tr[n - 1], tr[0]);
    }
    let branches = cv["branches"].as_array().unwrap();
    let in_b = &branches[0];
    let out_b = &branches[branches.len() - 1];
    let m_in = res.branches[in_b["id"].as_str().unwrap()].mdot.clone();
    let m_out = res.branches[out_b["id"].as_str().unwrap()].mdot.clone();
    let kinetic = cv["settings"]["kineticEnergy"].as_bool().unwrap_or(false);
    let flow_area = |b: &Value| -> f64 {
        let c = &b["component"];
        if c["type"] == "pipe" {
            (std::f64::consts::PI / 4.0) * c["diameter"].as_f64().unwrap_or(f64::NAN).dpowi(2)
        } else {
            c["area"].as_f64().unwrap_or(f64::NAN)
        }
    };
    let stagnation = |b: &Value, m: &[f64]| -> Vec<f64> {
        let nd = &res.nodes[b["from"].as_str().unwrap()];
        let h = nd.properties.enthalpy.clone().unwrap_or_default();
        if !kinetic {
            return h;
        }
        let a = flow_area(b);
        h.iter()
            .enumerate()
            .map(|(k, h)| {
                let v = m[k] / (nd.density[k] * a);
                h + 0.5 * v * v
            })
            .collect()
    };
    let h_in = stagnation(in_b, &m_in);
    let h_out = stagnation(out_b, &m_out);
    let (mut mass_in, mut mass_out, mut enthalpy_net) = (0.0, 0.0, 0.0);
    for k in 1..n {
        let dt = t[k] - t[k - 1];
        mass_in += m_in[k] * dt;
        mass_out += m_out[k] * dt;
        enthalpy_net += (m_out[k] * h_out[k] - m_in[k] * h_in[k]) * dt;
    }
    let mut d_u = 0.0;
    for nd in nodes_v.as_array().unwrap() {
        if nd["type"] != "internal" {
            continue;
        }
        let h = &res.nodes[nd["id"].as_str().unwrap()];
        let u = h
            .properties
            .internal_energy
            .as_ref()
            .ok_or_else(|| Error::Network("no internal energy".into()))?;
        let vol = nd["volume"].as_f64().unwrap();
        let uk = |k: usize| h.density[k] * u[k] * vol;
        d_u += uk(n - 1) - uk(0);
    }
    let last_wall = &walls[walls.len() - 1];
    let last_conv = convs.iter().find(|c| c["to"] == last_wall["id"]).unwrap();
    let from = last_conv["from"].as_str().unwrap();
    let end_id = if find(nodes_v, from).is_some() {
        from
    } else {
        last_conv["to"].as_str().unwrap()
    };
    let nd = &res.nodes[end_id];
    let x = find(nodes_v, end_id).unwrap()["position"]["x"]
        .as_f64()
        .unwrap_or(f64::NAN);
    let lc = &conds_res[last_conv["id"].as_str().unwrap()];
    Ok(SolveDiag {
        wall_heat_by_phase_j: by_phase,
        wall_energy_removed_j: wall_energy,
        fluid_enthalpy_gain_j: enthalpy_net + d_u,
        mass_in_kg: mass_in,
        mass_out_kg: mass_out,
        mdot_in_kg_s: m_in,
        mdot_out_kg_s: m_out,
        end_node: EndNode {
            id: end_id.to_string(),
            x_m: x,
            temperature_k: nd.temperature.clone(),
            quality: nd
                .quality
                .clone()
                .map(|q| {
                    q.into_iter()
                        .map(|v| if v.is_finite() { Some(v) } else { None })
                        .collect()
                })
                .unwrap_or_else(|| vec![None; n]),
            phase: nd
                .phase
                .clone()
                .map(|p| {
                    p.into_iter()
                        .map(|s| s.unwrap_or_else(|| "unknown".into()))
                        .collect()
                })
                .unwrap_or_else(|| vec!["unknown".into(); n]),
            pressure_pa: nd.pressure.clone(),
            h_w_m_k: lc.heat_transfer_coeff.clone().unwrap_or_default(),
            wall_temperature_k: solids_res[last_wall["id"].as_str().unwrap()]
                .temperature
                .clone(),
            heat_rate_w: lc.heat_rate.clone(),
        },
    })
}

fn failed_out(spec: &SolveSpec, wall_s: f64, why: String) -> SolveOut {
    SolveOut {
        spec: spec.clone(),
        converged: false,
        stalled_steps: vec![],
        wall_s,
        failed: Some(why),
        stopped_at_s: None,
        times_s: vec![],
        wall_x_m: vec![],
        wall_traces_k: vec![],
        fluid_x_m: vec![],
        pressure_traces_pa: vec![],
        diag: None,
    }
}

fn pos_x(v: &Value) -> Option<f64> {
    v["position"]["x"].as_f64()
}

/// Solve one spec; with a wall-time limit the solve stops there and returns
/// its partial histories.
pub fn run_solve(spec: &SolveSpec, limit_s: Option<f64>) -> SolveOut {
    let t0 = Instant::now();
    let go = || -> Result<SolveOut> {
        let cfg = build_spec_config(spec)?;
        let cv = serde_json::to_value(&cfg).map_err(|e| Error::Network(e.to_string()))?;
        let res = solve_transient(
            &cfg,
            TransientOptions {
                should_abort: limit_s.map(|l| {
                    Box::new(move || t0.elapsed().as_secs_f64() > l) as Box<dyn Fn() -> bool>
                }),
                ..Default::default()
            },
        )
        .map_err(|e| Error::Network(e.to_string()))?;
        let aborted = res.aborted.unwrap_or(false);
        let sr = res.step_residuals_scaled.clone().unwrap_or_default();
        let solids = res.solid_nodes.as_ref().unwrap();
        let wall_ids: Vec<&Value> = cv["solidNodes"].as_array().unwrap().iter().collect();
        let node_ids: Vec<&Value> = cv["nodes"].as_array().unwrap().iter().collect();
        Ok(SolveOut {
            spec: spec.clone(),
            converged: res.converged && !aborted,
            stopped_at_s: if aborted {
                res.times.last().copied()
            } else {
                None
            },
            stalled_steps: sr
                .iter()
                .enumerate()
                .filter(|(_, x)| **x > 0.01)
                .map(|(i, _)| i)
                .collect(),
            wall_s: t0.elapsed().as_secs_f64(),
            failed: None,
            times_s: res.times.clone(),
            wall_x_m: wall_ids
                .iter()
                .map(|s| pos_x(s).unwrap_or_else(|| s["x"].as_f64().unwrap()))
                .collect(),
            wall_traces_k: wall_ids
                .iter()
                .map(|s| solids[s["id"].as_str().unwrap()].temperature.clone())
                .collect(),
            fluid_x_m: node_ids
                .iter()
                .map(|n| pos_x(n).unwrap_or_else(|| n["x"].as_f64().unwrap()))
                .collect(),
            pressure_traces_pa: node_ids
                .iter()
                .map(|n| res.nodes[n["id"].as_str().unwrap()].pressure.clone())
                .collect(),
            diag: if spec.diag {
                Some(diagnose(&cfg, &res)?)
            } else {
                None
            },
        })
    };
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(go)) {
        Ok(Ok(o)) => o,
        Ok(Err(e)) => failed_out(spec, t0.elapsed().as_secs_f64(), e.to_string()),
        Err(_) => failed_out(spec, t0.elapsed().as_secs_f64(), "solver panic".into()),
    }
}

#[derive(Clone, Debug)]
pub struct SolveJob {
    pub key: String,
    pub spec: SolveSpec,
}

/// Run the jobs through a pool of `concurrency` threads, longest first.  A
/// job that exceeds the time limit returns its partial histories
/// (`stopped_at_s`); one that errors or panics returns `failed`.
pub fn run_solve_jobs(
    jobs: &[SolveJob],
    timeout_s: f64,
    concurrency: usize,
    log: &(dyn Fn(&str) + Sync),
) -> BTreeMap<String, SolveOut> {
    let weight = |s: &SolveSpec| {
        (s.end_time_s / s.dt_s)
            * ((s.n + 1) as f64).dpowf(1.5)
            * if s.id.contains("LN2")
                || ["fig10", "fig11", "fig12", "fig13", "fig14"]
                    .iter()
                    .any(|f| s.id.contains(f))
            {
                1.5
            } else {
                1.0
            }
    };
    let mut order: Vec<&SolveJob> = jobs.iter().collect();
    order.sort_by(|a, b| {
        weight(&b.spec)
            .partial_cmp(&weight(&a.spec))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let queue = Mutex::new(order.into_iter().rev().collect::<Vec<_>>());
    let results = Mutex::new(BTreeMap::new());
    std::thread::scope(|s| {
        for _ in 0..concurrency.max(1) {
            s.spawn(|| {
                loop {
                    let next = queue.lock().unwrap().pop();
                    let Some(job) = next else { break };
                    let out = run_solve(&job.spec, Some((timeout_s - 30.0).max(1.0)));
                    log(&format!(
                        "  {}: {} ({:.0} s)",
                        job.key,
                        out.failed
                            .clone()
                            .unwrap_or_else(|| match out.stopped_at_s {
                                Some(t) => format!("stopped at t = {t:.1} s"),
                                None if out.converged => "ok".into(),
                                None => "not converged".into(),
                            }),
                        out.wall_s
                    ));
                    results.lock().unwrap().insert(job.key.clone(), out);
                }
            });
        }
    });
    results.into_inner().unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_conditions_follow_the_row_or_the_run() {
        let c = spec_conditions(&SolveSpec::new("subLN2-P61.74", 3, 5.0, 60.0)).unwrap();
        assert_eq!(c.fluid_name, "Nitrogen");
        assert!(c.inlet_temperature_k.is_some());
        let c = spec_conditions(&SolveSpec::new("satLH2-P74.97", 3, 1.25, 60.0)).unwrap();
        assert_eq!(c.fluid_name, "ParaHydrogen");
        assert!(c.inlet_temperature_k.is_none());
        assert!(spec_conditions(&SolveSpec::new("no-such-id", 3, 1.0, 1.0)).is_err());
    }

    #[test]
    fn a_short_solve_returns_histories_and_diagnostics() {
        let mut spec = SolveSpec::new("satLN2-P86.73", 3, 5.0, 20.0);
        spec.diag = true;
        let o = run_solve(&spec, None);
        assert!(o.failed.is_none(), "{:?}", o.failed);
        assert_eq!(o.times_s.len(), 5);
        assert_eq!(o.wall_traces_k.len(), 4);
        assert_eq!(o.fluid_x_m.len(), 6);
        let d = o.diag.unwrap();
        assert!(d.wall_energy_removed_j > 0.0 && d.mass_in_kg > 0.0);
    }

    #[test]
    fn the_time_limit_returns_a_partial_result() {
        let spec = SolveSpec::new("satLN2-P86.73", 3, 5.0, 100.0);
        let o = run_solve(&spec, Some(0.0));
        assert!(o.stopped_at_s.is_some() || o.failed.is_some());
        assert!(!o.converged);
    }
}
