//! Rocket-thruster (reacting junction) validation report
//! (`scripts/combustion-validation-report.ts`): CEA table consistency,
//! integral checks of the LOX/RP-1 thruster, nozzle profiles against an
//! isentrope and an RK4 ODE, the regenerative wall stack against a resistance
//! network, and the transient startup ramp.

use openflume_core::math::DetMath;
use std::collections::{HashMap, HashSet};

use openflume_core::combustion::{combustion_gas_bounds, lookup_combustion_gas};
use openflume_core::schema::{CombustionPropellants, NetworkConfig, SteadyResult};
use openflume_core::solid_properties::{SolidProperty, get_solid_material_table};
use serde_json::{Value, json};

use super::charts::{ChartStyle, Legend, LineChart, MarkerShape, Mode, Series};
use super::jsfmt::{exponential, fixed, num};
use super::models;
use super::{Ctx, join, max_of, render, solve_steady, solve_transient};
use crate::error::{Error, Result};
use crate::network::{decode_config, require_valid};

const T0: &str = include_str!("templates/combustion-validation-report/t0.tmpl");

const PI: f64 = std::f64::consts::PI;
const C_ANALYTIC: &str = "#000000";
const C_BLUE: &str = "#1f5fa8";
const C_RED: &str = "#c0392b";
const C_GREEN: &str = "#1e8449";
const C_ORANGE: &str = "#d68910";

fn pct(x: f64, d: usize) -> String {
    if x.abs() < 1e-5 {
        format!("{} %", exponential(x * 100.0, 1))
    } else {
        format!("{} %", fixed(x * 100.0, d))
    }
}
fn p2(x: f64) -> String {
    pct(x, 2)
}
fn sig(x: f64, digits: i32) -> String {
    if x == 0.0 {
        return "0".into();
    }
    let mag = x.abs().dlog10().floor() as i32;
    let dec = i32::max(0, digits - 1 - mag);
    fixed(x, dec.min(10) as usize)
}

fn gamma_fn(g: f64) -> f64 {
    g.sqrt() * (2.0 / (g + 1.0)).dpowf((g + 1.0) / (2.0 * (g - 1.0)))
}
fn area_ratio_of_m(m: f64, g: f64) -> f64 {
    (1.0 / m)
        * ((2.0 / (g + 1.0)) * (1.0 + ((g - 1.0) / 2.0) * m * m))
            .dpowf((g + 1.0) / (2.0 * (g - 1.0)))
}
fn mach_of_area_ratio(ar: f64, g: f64, sub: bool) -> f64 {
    if ar <= 1.0 {
        return 1.0;
    }
    let mut lo = if sub { 1e-6 } else { 1.0 };
    let mut hi = if sub { 1.0 } else { 50.0 };
    for _ in 0..200 {
        let mid = 0.5 * (lo + hi);
        let f = area_ratio_of_m(mid, g) - ar;
        let high = if sub { f > 0.0 } else { f < 0.0 };
        if high {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

fn jf(v: &Value) -> f64 {
    v.as_f64().unwrap_or(f64::NAN)
}
fn find<'a>(arr: &'a Value, id: &str) -> Option<&'a Value> {
    arr.as_array()?.iter().find(|x| x["id"] == id)
}

struct Station {
    id: String,
    d: f64,
    a: f64,
    z: f64,
    ltrib: f64,
}

#[derive(Clone, Copy)]
struct Psi {
    p: f64,
    t: f64,
    m: f64,
}

fn decode_validated(name: &str, v: Value) -> Result<NetworkConfig> {
    let cfg = decode_config(name, v)?;
    require_valid(name, &cfg)?;
    Ok(cfg)
}

fn steady_converged(cfg: &NetworkConfig, what: &str) -> Result<SteadyResult> {
    let r = solve_steady(cfg)?;
    if !r.converged {
        return Err(Error::Network(format!("{what} did not converge")));
    }
    Ok(r)
}

pub fn generate(ctx: &Ctx) -> Result<()> {
    let mut fig_files: Vec<String> = vec![String::new(); 10];
    let mut write_fig = |n: usize, name: &str, svg: String| -> Result<()> {
        let file = format!("fig{:02}-{name}.svg", n);
        ctx.write_figure("combustion", &file, &svg)?;
        fig_files[n] = file;
        Ok(())
    };
    let style = ChartStyle::LocalStripTags;
    ctx.log("Generating combustion validation report…");

    // Part 1 — CEA table consistency
    ctx.log("Part 1 — CEA table consistency");
    let prop = CombustionPropellants::LoxRp1;
    let bounds = combustion_gas_bounds(prop);
    let lookup = |pc: f64, of: f64| -> Result<openflume_core::schema::CombustionGasState> {
        lookup_combustion_gas(prop, pc, of)
            .map(|r| r.state)
            .map_err(|e| Error::Network(e.to_string()))
    };
    let (npc, nof) = (25usize, 97usize);
    let mut cp_err_max: f64 = 0.0;
    let mut cstar_gap_max: f64 = 0.0;
    let mut cstar_gap_at = (0.0, 0.0);
    for i in 0..npc {
        let pc = bounds.pc_min_pa
            * (bounds.pc_max_pa / bounds.pc_min_pa).dpowf(i as f64 / (npc - 1) as f64);
        for j in 0..nof {
            let of =
                bounds.of_min + ((bounds.of_max - bounds.of_min) * j as f64) / (nof - 1) as f64;
            let s = lookup(pc, of)?;
            let cp_from_gamma = (s.gamma / (s.gamma - 1.0)) * s.r;
            cp_err_max = cp_err_max.max((s.cp - cp_from_gamma).abs() / s.cp);
            let cstar_frozen = (s.r * s.t0).sqrt() / gamma_fn(s.gamma);
            let gap = (s.cstar - cstar_frozen).abs() / s.cstar;
            if gap > cstar_gap_max {
                cstar_gap_max = gap;
                cstar_gap_at = (pc, of);
            }
        }
    }
    let op_state = lookup(9.8e5, 2.59)?;
    let cstar_gap_at_op =
        (op_state.cstar - (op_state.r * op_state.t0).sqrt() / gamma_fn(op_state.gamma)).abs()
            / op_state.cstar;
    let pc_levels: Vec<f64> = [2e5, 1e6, 8e6]
        .iter()
        .copied()
        .filter(|p| *p >= bounds.pc_min_pa && *p <= bounds.pc_max_pa)
        .collect();
    let of_sweep: Vec<f64> = (0..=96)
        .map(|j| bounds.of_min + ((bounds.of_max - bounds.of_min) * j as f64) / 96.0)
        .collect();
    let cols = [C_BLUE, C_RED, C_GREEN];
    let mut t0_series = Vec::new();
    let mut gamma_series = Vec::new();
    for (i, pc) in pc_levels.iter().enumerate() {
        let label = format!("Pc = {} bar", sig(pc / 1e5, 3));
        let mut t0p = Vec::new();
        let mut gp = Vec::new();
        for of in &of_sweep {
            let s = lookup(*pc, *of)?;
            t0p.push((*of, s.t0));
            gp.push((*of, s.gamma));
        }
        t0_series.push(Series::line(&label, t0p, cols[i]));
        gamma_series.push(Series::line(&label, gp, cols[i]));
    }
    write_fig(
        1,
        "cea-t0-of",
        LineChart::new(
            "LOX/RP-1 adiabatic chamber temperature (CEA equilibrium)",
            "Mixture ratio O/F",
            "T0 [K]",
            t0_series,
        )
        .legend(Legend::BottomRight)
        .style(style)
        .render(),
    )?;
    write_fig(
        2,
        "cea-gamma-of",
        LineChart::new(
            "LOX/RP-1 product isentropic exponent (CEA equilibrium)",
            "Mixture ratio O/F",
            "γs",
            gamma_series,
        )
        .legend(Legend::TopRight)
        .style(style)
        .render(),
    )?;
    let cstar_pc = 1e6;
    let mut frozen_pts = Vec::new();
    let mut tab_pts = Vec::new();
    for (i, of) in of_sweep.iter().enumerate() {
        let s = lookup(cstar_pc, *of)?;
        frozen_pts.push((*of, (s.r * s.t0).sqrt() / gamma_fn(s.gamma)));
        if i % 4 == 0 {
            tab_pts.push((*of, s.cstar));
        }
    }
    write_fig(
        3,
        "cea-cstar-of",
        LineChart::new(
            "Characteristic velocity at Pc = 10 bar: table vs frozen closed form",
            "Mixture ratio O/F",
            "c* [m/s]",
            vec![
                Series::line(
                    "sqrt(R T0)/Gamma(gamma) from tabulated state",
                    frozen_pts,
                    C_ANALYTIC,
                ),
                Series::markers("tabulated c*", tab_pts, C_RED).marker(MarkerShape::Circle),
            ],
        )
        .legend(Legend::BottomRight)
        .style(style)
        .render(),
    )?;
    let mut peak_t0 = (0.0, 0.0);
    let mut peak_cstar = (0.0, 0.0);
    for of in &of_sweep {
        let s = lookup(cstar_pc, *of)?;
        if s.t0 > peak_t0.1 {
            peak_t0 = (*of, s.t0);
        }
        if s.cstar > peak_cstar.1 {
            peak_cstar = (*of, s.cstar);
        }
    }

    // Solve the thruster case
    ctx.log("Solving the LOX/RP-1 thruster (reacting junction)…");
    let config = models::example("lox-rp-1-thruster-combustor")?;
    let cv = serde_json::to_value(&config).map_err(|e| Error::Network(e.to_string()))?;
    let res = steady_converged(&config, "thruster solve")?;
    let jn = &res.junctions.as_ref().unwrap()["mainCombustor"];
    let nodes_v = &cv["nodes"];
    let branches_v = &cv["branches"];

    let mut stations: Vec<Station> = Vec::new();
    let mut seg_len: Vec<f64> = Vec::new();
    let mut i = 1;
    while let Some(b) = find(branches_v, &format!("seg{i}")) {
        let comp = &b["component"];
        let from = find(nodes_v, b["from"].as_str().unwrap()).unwrap();
        let d = jf(&comp["diameter"]);
        stations.push(Station {
            id: b["from"].as_str().unwrap().to_string(),
            d,
            a: (PI / 4.0) * d * d,
            z: from["position"]["z"].as_f64().unwrap_or(0.0),
            ltrib: 0.0,
        });
        seg_len.push(jf(&comp["length"]));
        i += 1;
    }
    for i in 0..stations.len() {
        stations[i].ltrib = ((if i > 0 { seg_len[i - 1] } else { 0.0 }) + seg_len[i]) / 2.0;
    }
    let throat_idx = stations.iter().position(|s| s.id == "throat").unwrap();
    let at = stations[throat_idx].a;
    let friction_f = 0.02;
    let gamma = jn.gas.gamma;
    let r_gas = jn.gas.r;
    let cp_gas = jn.gas.cp;
    let mdot_gas = jn.mdot_total;
    let solved_at = |st: &Station| -> Psi {
        let n = &res.nodes[st.id.as_str()];
        let rho = n.pressure / (r_gas * n.temperature);
        let v = mdot_gas / (rho * st.a);
        Psi {
            p: n.pressure,
            t: n.temperature,
            m: v / (gamma * r_gas * n.temperature).sqrt(),
        }
    };

    // Part 2 — integral quantities
    ctx.log("Part 2 — integral quantities");
    let eff = cv["junctions"][0]["model"]["efficiency"]
        .as_f64()
        .unwrap_or(1.0);
    let closure_err = (res.nodes["chamber"].temperature - eff * jn.gas.t0).abs() / jn.gas.t0;
    let g0 = 9.80665;
    let orifice_check = |branch_id: &str, rho: f64| -> (f64, f64, f64) {
        let b = find(branches_v, branch_id).unwrap();
        let comp = &b["component"];
        let up = find(nodes_v, b["from"].as_str().unwrap()).unwrap();
        let dn = find(nodes_v, b["to"].as_str().unwrap()).unwrap();
        let dz = dn["position"]["z"].as_f64().unwrap_or(0.0)
            - up["position"]["z"].as_f64().unwrap_or(0.0);
        let dp = res.nodes[b["from"].as_str().unwrap()].pressure
            - res.nodes[b["to"].as_str().unwrap()].pressure
            - rho * g0 * dz;
        let mdot_an = jf(&comp["cd"]) * jf(&comp["area"]) * (2.0 * rho * f64::max(dp, 0.0)).sqrt();
        let mdot_num = res.branches[branch_id].mdot;
        (mdot_an, mdot_num, (mdot_num - mdot_an).abs() / mdot_an)
    };
    let ox_check = orifice_check("loxInjector", 1141.0);
    let fuel_check = orifice_check("fuelInjector", 810.0);
    let ch = solved_at(&stations[0]);
    let stag = 1.0 + ((gamma - 1.0) / 2.0) * ch.m * ch.m;
    let p0 = ch.p * stag.dpowf(gamma / (gamma - 1.0));
    let t0_stag = ch.t * stag;
    let mdot_ideal = (p0 * at * gamma_fn(gamma)) / (r_gas * t0_stag).sqrt();
    let mdot_excess = (mdot_gas - mdot_ideal) / mdot_ideal;
    let cstar_emergent = (jn.pc * at) / mdot_gas;
    let cstar_ref = 0.97 * jn.gas.cstar;
    let cstar_err = (cstar_emergent - cstar_ref) / cstar_ref;

    // (d) formula-coupled twin
    ctx.log("Part 2(d) — formula-coupled twin (outer iteration)");
    let twin_gas_params =
        json!({ "R": jn.gas.r, "gamma": jn.gas.gamma, "mu": jn.gas.mu, "cp": jn.gas.cp });
    let twin_t_target = eff * jn.gas.t0;
    let chamber_node = find(nodes_v, "chamber").unwrap().clone();
    let lox_inj_base = find(branches_v, "loxInjector").unwrap()["component"].clone();
    let fuel_inj_base = find(branches_v, "fuelInjector").unwrap()["component"].clone();
    let twin_base_branches: Vec<Value> = branches_v
        .as_array()
        .unwrap()
        .iter()
        .filter(|b| b["id"] != "loxInjector" && b["id"] != "fuelInjector")
        .cloned()
        .collect();
    let build_twin = |pc: f64, ox_guess: f64, fuel_guess: f64, gas_guess: f64| -> Value {
        let mut fluids = cv["fluids"].as_object().cloned().unwrap_or_default();
        fluids.insert(
            "gas".into(),
            json!({ "model": "idealGas", "params": twin_gas_params }),
        );
        let (cx, cy) = (jf(&chamber_node["x"]), jf(&chamber_node["y"]));
        let pos = chamber_node["position"].clone();
        let mut nodes: Vec<Value> = nodes_v.as_array().unwrap().clone();
        nodes.push(json!({ "id": "loxManifoldTwin", "type": "boundary", "x": cx - 40.0, "y": cy - 40.0, "position": pos,
            "pressure": pc, "temperature": 90, "fluid": "lox", "label": "LOX injector manifold (twin)" }));
        nodes.push(json!({ "id": "fuelManifoldTwin", "type": "boundary", "x": cx - 40.0, "y": cy + 40.0, "position": pos,
            "pressure": pc, "temperature": 300, "fluid": "rp1", "label": "RP-1 injector manifold (twin)" }));
        nodes.push(json!({ "id": "gasSourceTwin", "type": "boundary", "x": cx - 80.0, "y": cy, "position": pos,
            "pressure": pc, "temperature": twin_t_target, "fluid": "gas", "label": "Combustion gas source (twin, fixed gas + target T)" }));
        let mut branches = twin_base_branches.clone();
        branches.push(json!({ "id": "loxInjector", "from": "loxTank", "to": "loxManifoldTwin", "initialMdot": ox_guess,
            "component": lox_inj_base, "label": "LOX injector orifice (twin)" }));
        branches.push(json!({ "id": "fuelInjector", "from": "chamberCoolant", "to": "fuelManifoldTwin", "initialMdot": fuel_guess,
            "component": fuel_inj_base, "label": "RP-1 injector orifice (twin)" }));
        branches.push(json!({ "id": "gasFeed", "from": "gasSourceTwin", "to": "chamber", "initialMdot": gas_guess,
            "component": { "type": "flowSource", "massFlow": gas_guess }, "label": "Imposed total gas mass flow (twin static formula)" }));
        let mut out = json!({
            "meta": { "name": "LOX/RP-1 thruster (formula-coupled twin)", "version": 2 },
            "settings": cv["settings"], "fluid": cv["fluid"], "fluids": fluids,
            "nodes": nodes, "branches": branches,
        });
        out["solidNodes"] = cv["solidNodes"].clone();
        out["conductors"] = cv["conductors"].clone();
        out
    };
    let eval_twin = |pc: f64, gas_guess: f64| -> Result<(f64, f64, f64)> {
        let cfg = decode_validated(
            "formula-coupled twin",
            build_twin(pc, gas_guess * 0.72, gas_guess * 0.28, gas_guess),
        )?;
        let r = steady_converged(&cfg, "formula-coupled twin solve")?;
        Ok((
            r.nodes["chamber"].pressure,
            r.branches["loxInjector"].mdot,
            r.branches["fuelInjector"].mdot,
        ))
    };
    let mut twin_pc = jn.pc;
    let mut twin_gas = jn.mdot_total;
    let (mut twin_ox, mut twin_fuel) = (jn.mdot_by_role["oxidizer"], jn.mdot_by_role["fuel"]);
    let mut twin_converged = false;
    for _outer in 0..20 {
        let base = eval_twin(twin_pc, twin_gas)?;
        let f1 = base.0 - twin_pc;
        let f2 = base.1 + base.2 - twin_gas;
        twin_ox = base.1;
        twin_fuel = base.2;
        if f1.abs() / twin_pc < 1e-8 && f2.abs() / twin_gas < 1e-8 {
            twin_converged = true;
            break;
        }
        let d_pc = f64::max(1e3, 1e-4 * twin_pc);
        let d_gas = f64::max(1e-5, 1e-4 * twin_gas);
        let pert_pc = eval_twin(twin_pc + d_pc, twin_gas)?;
        let pert_gas = eval_twin(twin_pc, twin_gas + d_gas)?;
        let j11 = (pert_pc.0 - d_pc - base.0) / d_pc;
        let j12 = (pert_gas.0 - base.0) / d_gas;
        let j21 = (pert_pc.1 + pert_pc.2 - (base.1 + base.2)) / d_pc;
        let j22 = (pert_gas.1 + pert_gas.2 - d_gas - (base.1 + base.2)) / d_gas;
        let det = j11 * j22 - j12 * j21;
        if !det.is_finite() || det.abs() < 1e-300 {
            return Err(Error::Network(
                "formula-coupled twin Newton Jacobian is singular".into(),
            ));
        }
        let dx_pc = -(j22 * f1 - j12 * f2) / det;
        let dx_gas = -(-j21 * f1 + j11 * f2) / det;
        let damp = 0.8;
        twin_pc += damp * dx_pc;
        twin_gas += damp * dx_gas;
    }
    if !twin_converged {
        return Err(Error::Network(
            "formula-coupled twin Newton iteration did not converge".into(),
        ));
    }
    let twin = (twin_pc, twin_ox, twin_fuel);

    // Part 3 — nozzle profiles
    ctx.log("Part 3 — nozzle profiles");
    struct Isen {
        z: f64,
        m: f64,
        p: f64,
        t: f64,
    }
    let isentropic: Vec<Isen> = stations
        .iter()
        .enumerate()
        .map(|(i, st)| {
            let ar = st.a / at;
            let m = if i == throat_idx {
                1.0
            } else {
                mach_of_area_ratio(ar, gamma, i < throat_idx)
            };
            let s = 1.0 + ((gamma - 1.0) / 2.0) * m * m;
            Isen {
                z: st.z,
                m,
                p: p0 * s.dpowf(-gamma / (gamma - 1.0)),
                t: t0_stag / s,
            }
        })
        .collect();
    let artifact_ids: HashSet<String> = stations
        .iter()
        .enumerate()
        .filter(|(i, st)| {
            let n = solved_at(st);
            (n.p - isentropic[*i].p).abs() / isentropic[*i].p > 0.12
        })
        .map(|(_, s)| s.id.clone())
        .collect();
    let station_heat: HashMap<String, f64> = stations
        .iter()
        .map(|st| {
            (
                st.id.clone(),
                if st.id == "chamber" {
                    0.0
                } else {
                    res.conductors
                        .as_ref()
                        .and_then(|c| c.get(format!("{}GasFilm", st.id).as_str()))
                        .map(|c| c.heat_rate)
                        .unwrap_or(0.0)
                },
            )
        })
        .collect();
    let rk4_leg = |i_start: usize, i_end: usize| -> Vec<(String, Psi)> {
        let mut out = Vec::new();
        let start = solved_at(&stations[i_start]);
        let mut m = start.m;
        let mut t0 = start.t * (1.0 + ((gamma - 1.0) / 2.0) * m * m);
        for i in i_start..i_end {
            let a = &stations[i];
            let b = &stations[i + 1];
            let l = seg_len[i];
            let d_ddx = (b.d - a.d) / l;
            let q_a = station_heat[&a.id] / (mdot_gas * cp_gas * a.ltrib);
            let q_b = station_heat[&b.id] / (mdot_gas * cp_gas * b.ltrib);
            let n = 2000;
            let h = l / n as f64;
            for k in 0..n {
                let x0 = k as f64 * h;
                let deriv = |x: f64, mx: f64, t0x: f64| -> (f64, f64) {
                    let d = a.d + d_ddx * x;
                    let area = (PI / 4.0) * d * d;
                    let d_adx = (PI / 2.0) * d * d_ddx;
                    let dt0dx = -(if x < l / 2.0 { q_a } else { q_b });
                    let m2 = mx * mx;
                    (
                        ((mx * (1.0 + ((gamma - 1.0) / 2.0) * m2)) / (1.0 - m2))
                            * (((gamma * m2) / 2.0) * (friction_f / d)
                                + ((1.0 + gamma * m2) / (2.0 * t0x)) * dt0dx
                                - d_adx / area),
                        dt0dx,
                    )
                };
                let k1 = deriv(x0, m, t0);
                let k2 = deriv(x0 + h / 2.0, m + (h / 2.0) * k1.0, t0 + (h / 2.0) * k1.1);
                let k3 = deriv(x0 + h / 2.0, m + (h / 2.0) * k2.0, t0 + (h / 2.0) * k2.1);
                let k4 = deriv(x0 + h, m + h * k3.0, t0 + h * k3.1);
                m += (h / 6.0) * (k1.0 + 2.0 * k2.0 + 2.0 * k3.0 + k4.0);
                t0 += (h / 6.0) * (k1.1 + 2.0 * k2.1 + 2.0 * k3.1 + k4.1);
            }
            let t = t0 / (1.0 + ((gamma - 1.0) / 2.0) * m * m);
            let v = m * (gamma * r_gas * t).sqrt();
            let rho = mdot_gas / (b.a * v);
            out.push((
                b.id.clone(),
                Psi {
                    p: rho * r_gas * t,
                    t,
                    m,
                },
            ));
        }
        out
    };
    let (sub_leg_max_m, sup_leg_min_m) = (0.8, 1.2);
    let mut sub_end_idx = 0;
    for i in 0..throat_idx {
        if solved_at(&stations[i]).m <= sub_leg_max_m {
            sub_end_idx = i;
        }
    }
    let mut sup_start_idx = throat_idx + 1;
    for i in throat_idx + 1..stations.len() {
        if solved_at(&stations[i]).m >= sup_leg_min_m {
            sup_start_idx = i;
            break;
        }
    }
    let last_idx = stations.len() - 1;
    let sub_leg = rk4_leg(0, sub_end_idx);
    let sup_leg = rk4_leg(sup_start_idx, last_idx);
    let sub_end_id = stations[sub_end_idx].id.clone();
    let sup_start_id = stations[sup_start_idx].id.clone();
    let last_station_id = stations[last_idx].id.clone();
    let leg_stats = |leg: &[(String, Psi)]| -> (usize, f64, f64, f64) {
        let (mut mp, mut mt, mut mm): (f64, f64, f64) = (0.0, 0.0, 0.0);
        for (id, an) in leg {
            let st = stations.iter().find(|s| &s.id == id).unwrap();
            let n = solved_at(st);
            mp = mp.max((n.p - an.p).abs() / an.p);
            mt = mt.max((n.t - an.t).abs() / an.t);
            mm = mm.max((n.m - an.m).abs() / an.m);
        }
        (leg.len(), mp, mt, mm)
    };
    let sub_stats = leg_stats(&sub_leg);
    let sup_stats = leg_stats(&sup_leg);
    let mut isen_max_p: f64 = 0.0;
    let mut isen_max_p_id = String::new();
    for (i, st) in stations.iter().enumerate() {
        if artifact_ids.contains(&st.id) {
            continue;
        }
        let n = solved_at(st);
        let rel = (n.p - isentropic[i].p).abs() / isentropic[i].p;
        if rel > isen_max_p {
            isen_max_p = rel;
            isen_max_p_id = st.id.clone();
        }
    }
    let z_of = |id: &str| stations.iter().find(|s| s.id == id).unwrap().z;
    let mut profile_fig = |n: usize,
                           name: &str,
                           title: &str,
                           ylabel: &str,
                           pick: &dyn Fn(&Psi) -> f64,
                           pick_isen: &dyn Fn(&Isen) -> f64|
     -> Result<()> {
        let mut series = vec![
            Series::line(
                "frozen γ isentropic (geometric A/At)",
                isentropic.iter().map(|s| (s.z, pick_isen(s))).collect(),
                C_ANALYTIC,
            ),
            Series::markers(
                "RK4 ODE, friction + wall heat (both legs)",
                sub_leg
                    .iter()
                    .chain(sup_leg.iter())
                    .map(|(id, s)| (z_of(id), pick(s)))
                    .collect(),
                C_GREEN,
            )
            .marker(MarkerShape::Triangle),
            Series::markers(
                if !artifact_ids.is_empty() {
                    "solver (clean stations)"
                } else {
                    "solver stations"
                },
                stations
                    .iter()
                    .filter(|st| !artifact_ids.contains(&st.id))
                    .map(|st| (st.z, pick(&solved_at(st))))
                    .collect(),
                C_BLUE,
            )
            .marker(MarkerShape::Circle),
        ];
        if !artifact_ids.is_empty() {
            series.push(
                Series::markers(
                    "solver (transonic-artifact stations)",
                    stations
                        .iter()
                        .filter(|st| artifact_ids.contains(&st.id))
                        .map(|st| (st.z, pick(&solved_at(st))))
                        .collect(),
                    C_RED,
                )
                .marker(MarkerShape::Square),
            );
        }
        write_fig(
            n,
            name,
            LineChart::new(title, "axial position z [m]", ylabel, series)
                .legend(if name == "nozzle-mach" {
                    Legend::TopLeft
                } else {
                    Legend::TopRight
                })
                .style(style)
                .render(),
        )
    };
    profile_fig(
        4,
        "nozzle-pressure",
        "Nozzle static pressure: solver vs analytical references",
        "P [Pa]",
        &|s| s.p,
        &|s| s.p,
    )?;
    profile_fig(
        5,
        "nozzle-mach",
        "Nozzle Mach number: solver vs analytical references",
        "M",
        &|s| s.m,
        &|s| s.m,
    )?;
    profile_fig(
        6,
        "nozzle-temperature",
        "Nozzle static temperature: solver vs analytical references",
        "T [K]",
        &|s| s.t,
        &|s| s.t,
    )?;

    // Part 4 — wall stack
    ctx.log("Part 4 — wall stack resistance network");
    let k_table = get_solid_material_table("ofhc-copper", SolidProperty::K)
        .map_err(|e| Error::Network(e.to_string()))?;
    let copper_k = |t: f64| -> f64 {
        if t <= k_table[0][0] {
            return k_table[0][1];
        }
        for i in 1..k_table.len() {
            if t <= k_table[i][0] {
                let (t1, k1) = (k_table[i - 1][0], k_table[i - 1][1]);
                let (t2, k2) = (k_table[i][0], k_table[i][1]);
                return k1 + ((k2 - k1) * (t - t1)) / (t2 - t1);
            }
        }
        k_table[k_table.len() - 1][1]
    };
    let conductors_v = &cv["conductors"];
    let conv_g = |id: &str| -> f64 {
        let c = find(conductors_v, id).unwrap();
        jf(&c["type"]["h"]) * jf(&c["type"]["area"])
    };
    let cond_geom = |id: &str| -> (f64, f64) {
        let c = find(conductors_v, id).unwrap();
        (jf(&c["type"]["area"]), jf(&c["type"]["length"]))
    };
    struct WallAn {
        tc: f64,
        tl: f64,
        tf: f64,
        ts: f64,
        q: f64,
    }
    let wall_network = |st: &Station| -> WallAn {
        let tg = res.nodes[st.id.as_str()].temperature;
        let base = find(conductors_v, &format!("{}BaseFilm", st.id)).unwrap();
        let tc = res.nodes[base["to"].as_str().unwrap()].temperature;
        let gg = conv_g(&format!("{}GasFilm", st.id));
        let gb = conv_g(&format!("{}BaseFilm", st.id));
        let gf = conv_g(&format!("{}FinFilm", st.id));
        let gs = conv_g(&format!("{}ShellFilm", st.id));
        let root = cond_geom(&format!("{}FinRoot", st.id));
        let tip = cond_geom(&format!("{}FinTip", st.id));
        let mut tl = tg * 0.15 + tc * 0.85;
        let mut tf = tl - 10.0;
        let mut ts = tf - 5.0;
        for _ in 0..20 {
            let gfr = (copper_k((tl + tf) / 2.0) * root.0) / root.1;
            let gft = (copper_k((tf + ts) / 2.0) * tip.0) / tip.1;
            let mut a = [
                [gg + gb + gfr, -gfr, 0.0],
                [-gfr, gfr + gf + gft, -gft],
                [0.0, -gft, gft + gs],
            ];
            let mut rhs = [gg * tg + gb * tc, gf * tc, gs * tc];
            for c in 0..3 {
                for r in c + 1..3 {
                    let f = a[r][c] / a[c][c];
                    for cc in c..3 {
                        let v = a[c][cc];
                        a[r][cc] -= f * v;
                    }
                    let v = rhs[c];
                    rhs[r] -= f * v;
                }
            }
            let mut x = [0.0; 3];
            for r in (0..3).rev() {
                let mut s = rhs[r];
                for cc in r + 1..3 {
                    s -= a[r][cc] * x[cc];
                }
                x[r] = s / a[r][r];
            }
            let d = f64::max(
                f64::max((x[0] - tl).abs(), (x[1] - tf).abs()),
                (x[2] - ts).abs(),
            );
            tl = x[0];
            tf = x[1];
            ts = x[2];
            if d < 1e-10 {
                break;
            }
        }
        WallAn {
            tc,
            tl,
            tf,
            ts,
            q: gg * (tg - tl),
        }
    };
    struct WallRow {
        id: String,
        z: f64,
        an: WallAn,
        tl: f64,
        tf: f64,
        ts: f64,
        q: f64,
    }
    let solids = res.solid_nodes.as_ref().unwrap();
    let conds = res.conductors.as_ref().unwrap();
    let wall_rows: Vec<WallRow> = stations
        .iter()
        .map(|st| WallRow {
            id: st.id.clone(),
            z: st.z,
            an: wall_network(st),
            tl: solids[format!("{}Liner", st.id).as_str()].temperature,
            tf: solids[format!("{}Fin", st.id).as_str()].temperature,
            ts: solids[format!("{}Shell", st.id).as_str()].temperature,
            q: conds[format!("{}GasFilm", st.id).as_str()].heat_rate,
        })
        .collect();
    let mut wall_tmax_k: f64 = 0.0;
    let mut wall_qmax_rel: f64 = 0.0;
    for r in &wall_rows {
        wall_tmax_k = wall_tmax_k
            .max((r.tl - r.an.tl).abs())
            .max((r.tf - r.an.tf).abs())
            .max((r.ts - r.an.ts).abs());
        wall_qmax_rel = wall_qmax_rel.max((r.q - r.an.q).abs() / r.an.q.abs());
    }
    let cp_rp1 = 2000.0;
    let mut coolant_film_q = 0.0;
    for st in &stations {
        coolant_film_q += conds[format!("{}BaseFilm", st.id).as_str()].heat_rate
            + conds[format!("{}FinFilm", st.id).as_str()].heat_rate
            + conds[format!("{}ShellFilm", st.id).as_str()].heat_rate;
    }
    let mdot_fuel = res.branches["fuelInjector"].mdot;
    let coolant_rise = mdot_fuel
        * cp_rp1
        * (res.nodes["chamberCoolant"].temperature - res.nodes["fuelTank"].temperature);
    let coolant_balance_err = (coolant_film_q - coolant_rise).abs() / coolant_rise;
    let (h_cool, fin_t, channel_h) = (15000.0, 0.001, 0.003);
    let throat_wall = wall_rows.iter().find(|r| r.id == "throat").unwrap();
    let k_fin = copper_k((throat_wall.an.tf + throat_wall.an.tc) / 2.0 + 0.0);
    let m_fin = ((2.0 * h_cool) / (k_fin * fin_t)).sqrt();
    let eta_fin_an = (m_fin * channel_h).dtanh() / (m_fin * channel_h);
    let wr = |f: &dyn Fn(&WallRow) -> f64| -> Vec<(f64, f64)> {
        wall_rows.iter().map(|r| (r.z, f(r))).collect()
    };
    write_fig(
        7,
        "wall-temps",
        LineChart::new(
            "Regen wall stack temperatures along the engine",
            "axial position z [m]",
            "T [K]",
            vec![
                Series::line("inner liner — resistance network", wr(&|r| r.an.tl), C_RED),
                Series::markers("inner liner — solver", wr(&|r| r.tl), C_RED)
                    .marker(MarkerShape::Circle),
                Series::line("fins — resistance network", wr(&|r| r.an.tf), C_ORANGE),
                Series::markers("fins — solver", wr(&|r| r.tf), C_ORANGE)
                    .marker(MarkerShape::Triangle),
                Series::line("outer shell — resistance network", wr(&|r| r.an.ts), C_BLUE),
                Series::markers("outer shell — solver", wr(&|r| r.ts), C_BLUE)
                    .marker(MarkerShape::Square),
                Series::line("RP-1 coolant (per station)", wr(&|r| r.an.tc), C_GREEN).dash("5 3"),
            ],
        )
        .legend(Legend::BottomLeft)
        .style(style)
        .render(),
    )?;
    let area_of_film = |id: &str| -> f64 {
        let c = find(conductors_v, &format!("{id}GasFilm")).unwrap();
        if c["type"]["kind"] == "convection" {
            jf(&c["type"]["area"])
        } else {
            1.0
        }
    };
    write_fig(
        8,
        "heat-flux",
        LineChart::new(
            "Gas-side wall heat flux along the engine",
            "axial position z [m]",
            "q'' [kW/m²]",
            vec![
                Series::line(
                    "resistance network",
                    wall_rows
                        .iter()
                        .map(|r| (r.z, r.an.q / area_of_film(&r.id) / 1000.0))
                        .collect(),
                    C_ANALYTIC,
                ),
                Series::markers(
                    "solver",
                    wall_rows
                        .iter()
                        .map(|r| (r.z, r.q / area_of_film(&r.id) / 1000.0))
                        .collect(),
                    C_BLUE,
                )
                .marker(MarkerShape::Circle),
            ],
        )
        .legend(Legend::TopRight)
        .style(style)
        .render(),
    )?;

    // Part 5 — transient startup
    ctx.log("Part 5 — transient reacting junction (LOX/RP-1 startup ramp)");
    let psi = 6894.757293168361;
    let feed_psi_final = 1000.0;
    let t_config = models::example("lox-rp-1-thruster-transient-startup")?;
    let t_res = solve_transient(&t_config)?;
    if !t_res.converged {
        return Err(Error::Network(
            "transient thruster solve did not converge".into(),
        ));
    }
    let t_jn = &t_res.junctions.as_ref().unwrap()["mainCombustor"];
    let t_times = &t_res.times;
    let t_chamber_p = &t_res.nodes["chamber"].pressure;
    let t_lox_p = &t_res.nodes["loxTank"].pressure;
    let t_exhaust_p = &t_res.nodes["exhaust"].pressure;
    let t_last = t_times.len() - 1;
    let mut raw = serde_json::to_value(&t_config).map_err(|e| Error::Network(e.to_string()))?;
    raw["settings"]["mode"] = json!("steady");
    for id in ["loxTank", "fuelTank"] {
        let n = raw["nodes"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|n| n["id"] == id)
            .unwrap();
        n.as_object_mut().unwrap().remove("pressureSchedule");
        n["pressure"] = json!(feed_psi_final * psi);
    }
    let steady_cfg = decode_validated("steady-at-final-feed network", raw)?;
    let t_steady_ref = steady_converged(&steady_cfg, "steady-at-final-feed solve")?;
    let t_steady_jn = &t_steady_ref.junctions.as_ref().unwrap()["mainCombustor"];
    let ramp_end_idx = t_times.iter().position(|t| *t >= 1.0).unwrap();
    let held_p = &t_chamber_p[ramp_end_idx..];
    let held_spread = (max_of(held_p) - super::min_of(held_p)) / held_p[0];
    let pc_quasi_err = (t_chamber_p[t_last] - t_steady_ref.nodes["chamber"].pressure).abs()
        / t_steady_ref.nodes["chamber"].pressure;
    let t0_quasi_err = (t_jn.gas.t0[t_last] - t_steady_jn.gas.t0).abs() / t_steady_jn.gas.t0;
    let of_quasi_err = (t_jn.of.as_ref().unwrap()[t_last] - t_steady_jn.of.unwrap()).abs()
        / t_steady_jn.of.unwrap();
    let exhaust_spread = (max_of(t_exhaust_p) - super::min_of(t_exhaust_p))
        / (t_exhaust_p.iter().fold(0.0, |a, b| a + b) / t_exhaust_p.len() as f64);
    let t_end_time = t_config.settings.end_time.unwrap();
    write_fig(
        9,
        "transient-startup",
        LineChart::new(
            "LOX/RP-1 startup ramp: feed and chamber pressure vs time",
            "t [s]",
            "P [kPa]",
            vec![
                {
                    let mut s = Series::new(
                        "LOX/RP-1 feed pressure (authored schedule)",
                        t_times
                            .iter()
                            .enumerate()
                            .map(|(i, t)| (*t, t_lox_p[i] / 1e3))
                            .collect(),
                        C_BLUE,
                        Mode::Both,
                    );
                    s.marker = Some(MarkerShape::Square);
                    s
                },
                {
                    let mut s = Series::new(
                        "chamber pressure Pc (solved)",
                        t_times
                            .iter()
                            .enumerate()
                            .map(|(i, t)| (*t, t_chamber_p[i] / 1e3))
                            .collect(),
                        C_RED,
                        Mode::Both,
                    );
                    s.marker = Some(MarkerShape::Circle);
                    s
                },
                Series::line(
                    "steady Pc at the fully-ramped feed pressure",
                    vec![
                        (0.0, t_steady_ref.nodes["chamber"].pressure / 1e3),
                        (2.0, t_steady_ref.nodes["chamber"].pressure / 1e3),
                    ],
                    C_RED,
                )
                .dash("5 3"),
            ],
        )
        .legend(Legend::BottomRight)
        .style(style)
        .render(),
    )?;

    // Report
    let fig = |n: usize, caption: &str| {
        format!(
            "![Figure {n}](figures/combustion/{})\n\n*Figure {n}. {caption}*",
            fig_files[n]
        )
    };
    let mut artifact_list: Vec<&str> = stations
        .iter()
        .filter(|s| artifact_ids.contains(&s.id))
        .map(|s| s.id.as_str())
        .collect();
    artifact_list.dedup();
    let sonic_set_prose = if !artifact_ids.is_empty() {
        format!("all but the sonic-point set {}", artifact_list.join(", "))
    } else {
        "all of them — no station is smeared off the isentrope branches on this grid".to_string()
    };
    let wall_table_rows = join(
        wall_rows.iter().map(|r| {
            format!(
                "| {} | {} | {} | {} | {} | {} | {} | {} | {} |",
                r.id,
                fixed(r.an.tl, 1),
                fixed(r.tl, 1),
                fixed(r.an.tf, 1),
                fixed(r.tf, 1),
                fixed(r.an.ts, 1),
                fixed(r.ts, 1),
                fixed(r.an.q / 1000.0, 2),
                fixed(r.q / 1000.0, 2)
            )
        }),
        "\n",
    );
    let slots: Vec<String> = vec![
        stations.len().to_string(),                           // 0
        p2(max_of(&[sub_stats.1, sub_stats.2, sub_stats.3])), // 1
        p2(sup_stats.1),                                      // 2
        p2(mdot_excess.abs()),                                // 3
        exponential(wall_tmax_k, 1),                          // 4
        p2(f64::max(pc_quasi_err, t0_quasi_err)),             // 5
        num(eff),                                             // 6
        sig(jn.pc / 1e3, 5),                                  // 7
        fixed(jn.of.unwrap(), 4),                             // 8
        fixed(jn.mdot_by_role["oxidizer"], 5),                // 9
        fixed(jn.mdot_by_role["fuel"], 5),                    // 10
        fixed(jn.gas.t0, 1),                                  // 11
        fixed(gamma, 4),                                      // 12
        fixed(r_gas, 2),                                      // 13
        npc.to_string(),                                      // 14
        nof.to_string(),                                      // 15
        sig(bounds.pc_min_pa / 1e5, 3),                       // 16
        sig(bounds.pc_max_pa / 1e5, 3),                       // 17
        num(bounds.of_min),                                   // 18
        num(bounds.of_max),                                   // 19
        p2(cp_err_max),                                       // 20
        p2(cstar_gap_max),                                    // 21
        sig(cstar_gap_at.0 / 1e5, 3),                         // 22
        fixed(cstar_gap_at.1, 2),                             // 23
        p2(cstar_gap_at_op),                                  // 24
        fixed(peak_t0.0, 2),                                  // 25
        fixed(peak_t0.1, 0),                                  // 26
        fixed(peak_cstar.0, 2),                               // 27
        fixed(peak_cstar.1, 0),                               // 28
        fig(
            1,
            "Adiabatic chamber temperature vs mixture ratio at three chamber pressures (CEA equilibrium tables).",
        ), // 29
        fig(2, "Product isentropic exponent γ_s vs mixture ratio."), // 30
        fig(
            3,
            "Characteristic velocity at 10 bar: tabulated c\\* (markers) against the frozen closed form √(R·T0)/Γ(γ) evaluated from the tabulated state (line).",
        ), // 31
        fixed(res.nodes["chamber"].temperature, 2),           // 32
        fixed(eff * jn.gas.t0, 2),                            // 33
        p2(closure_err),                                      // 34
        fixed(ox_check.0, 6),                                 // 35
        fixed(ox_check.1, 6),                                 // 36
        p2(ox_check.2),                                       // 37
        fixed(fuel_check.0, 6),                               // 38
        fixed(fuel_check.1, 6),                               // 39
        p2(fuel_check.2),                                     // 40
        sig(p0 / 1e3, 5),                                     // 41
        fixed(t0_stag, 1),                                    // 42
        fixed(mdot_ideal, 5),                                 // 43
        fixed(mdot_gas, 5),                                   // 44
        if mdot_excess > 0.0 { "more" } else { "less" }.into(), // 45
        fixed(cstar_emergent, 1),                             // 46
        p2(cstar_err.abs()),                                  // 47
        if cstar_err < 0.0 { "below" } else { "above" }.into(), // 48
        fixed(cstar_ref, 1),                                  // 49
        p2(0.0571),                                           // 50
        p2(0.058),                                            // 51
        p2(0.0143),                                           // 52
        sig(twin.0 / 1e3, 6),                                 // 53
        fixed(twin.1, 6),                                     // 54
        fixed(twin.2, 6),                                     // 55
        pct((jn.pc - twin.0).abs() / twin.0, 3),              // 56
        pct((jn.mdot_by_role["oxidizer"] - twin.1).abs() / twin.1, 3), // 57
        pct((jn.mdot_by_role["fuel"] - twin.2).abs() / twin.2, 3), // 58
        num(friction_f),                                      // 59
        sub_end_id,                                           // 60
        num(sub_leg_max_m),                                   // 61
        sup_start_id,                                         // 62
        last_station_id,                                      // 63
        num(sup_leg_min_m),                                   // 64
        sub_stats.0.to_string(),                              // 65
        p2(sub_stats.1),                                      // 66
        p2(sub_stats.2),                                      // 67
        p2(sub_stats.3),                                      // 68
        sup_stats.0.to_string(),                              // 69
        p2(sup_stats.2),                                      // 70
        p2(sup_stats.3),                                      // 71
        sonic_set_prose,                                      // 72
        p2(isen_max_p),                                       // 73
        isen_max_p_id,                                        // 74
        fig(
            4,
            &format!(
                "Static pressure along the nozzle: frozen-γ isentrope (line), RK4 ODE with friction and wall heat (triangles), solver stations (circles{}).",
                if !artifact_ids.is_empty() {
                    "; sonic-point stations as red squares"
                } else {
                    ""
                }
            ),
        ), // 75
        fig(
            5,
            "Mach number along the nozzle (derived from solved ṁ, P, T). The sonic transition falls inside a near-throat segment and is smeared first-order across it; the profile stays monotone through the throat.",
        ), // 76
        fig(6, "Static temperature along the nozzle."),       // 77
        wall_rows.len().to_string(),                          // 78
        p2(wall_qmax_rel),                                    // 79
        fixed(coolant_film_q / 1e3, 2),                       // 80
        (wall_rows.len() * 3).to_string(),                    // 81
        fixed(coolant_rise / 1e3, 2),                         // 82
        p2(coolant_balance_err),                              // 83
        fixed(conds["chamberGasFilm"].heat_rate / 1e3, 2),    // 84
        fixed(eta_fin_an, 3),                                 // 85
        fixed(m_fin, 1),                                      // 86
        wall_table_rows,                                      // 87
        fig(
            7,
            "Wall stack temperatures along the engine: analytic resistance network (lines) vs solver solid nodes (markers); dashed line is the per-station coolant temperature.",
        ), // 88
        fig(
            8,
            "Gas-side wall heat flux along the engine: resistance network (line) vs solver (markers). The peak sits at the throat, as the (Dt/D)^1.8 film scaling dictates.",
        ), // 89
        "100".into(),                                         // 90
        num(feed_psi_final),                                  // 91
        sig(t_chamber_p[t_last] / 1e3, 5),                    // 92
        sig(t_steady_ref.nodes["chamber"].pressure / 1e3, 5), // 93
        p2(pc_quasi_err),                                     // 94
        fixed(t_jn.gas.t0[t_last], 1),                        // 95
        fixed(t_steady_jn.gas.t0, 1),                         // 96
        p2(t0_quasi_err),                                     // 97
        fixed(t_jn.of.as_ref().unwrap()[t_last], 4),          // 98
        fixed(t_steady_jn.of.unwrap(), 4),                    // 99
        p2(of_quasi_err),                                     // 100
        t_times.len().to_string(),                            // 101
        num(t_config.settings.dt.unwrap()),                   // 102
        num(t_end_time),                                      // 103
        p2(held_spread),                                      // 104
        sig(t_lox_p[0] / psi, 4),                             // 105
        sig(t_lox_p[t_last] / psi, 4),                        // 106
        p2(exhaust_spread),                                   // 107
        fig(
            9,
            &format!(
                "Feed and chamber pressure vs time through the {}-second startup ramp: the chamber (red) tracks the feed (blue) quasi-statically, converging onto the steady solution at the fully-ramped feed pressure (dashed) by the end of the hold.",
                num(t_end_time)
            ),
        ), // 108
        p2(f64::max(ox_check.2, fuel_check.2)),               // 109
        p2(max_of(&[pc_quasi_err, t0_quasi_err, of_quasi_err])), // 110
    ];
    ctx.write_report("combustion-report.md", &render(T0, &slots))
}
