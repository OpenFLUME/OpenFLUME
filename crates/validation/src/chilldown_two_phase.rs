//! `buildChilldownTwoPhase` (`src/ui/examples.ts`): the two-phase cryogenic
//! line chilldown of the NBS 9264 / GFSSP Fig. 14 validation (copper line,
//! 5/8 in ID, real-fluid nitrogen or para-hydrogen).
//!
//! The option names and defaults are the TypeScript ones; the builder is
//! checked against the configurations the TypeScript builder produced
//! (`crates/core/tests/golden/builders/chilldown2p-*.fn`).

use openflume_core::schema::NetworkConfig;
use serde_json::{Value, json};

use crate::error::{Error, Result};
use crate::network::{decode_config, pos_x};

#[derive(Clone, Debug, Default)]
pub struct ChilldownOptions {
    pub segments: Option<usize>,
    pub length: Option<f64>,
    pub driving_pressure: Option<f64>,
    pub outlet_pressure: Option<f64>,
    pub outlet_temperature: Option<f64>,
    pub fluid_name: Option<String>,
    pub inlet_temperature: Option<f64>,
    /// `"boundary"` (default) | `"upwind"`.
    pub outlet_wall_coupling: Option<&'static str>,
    /// `"boundary"` (default) | `"downwind"`.
    pub inlet_wall_coupling: Option<&'static str>,
    /// `"fullSegment"` (default) | `"halfSegment"`.
    pub end_wall_lumping: Option<&'static str>,
    pub initial_temperature: Option<f64>,
    /// `"miropolskii"` (default) | `"darrHartwig"` | `"ttWf"`.
    pub correlation_model: Option<&'static str>,
    pub fluid_front: Option<bool>,
    /// `"constant"` (default) | `"ofhc-copper"`.
    pub wall_material: Option<&'static str>,
    /// `"boundary"` (default) | `"internal"`.
    pub end_node_layout: Option<&'static str>,
    pub end_branch_length: Option<f64>,
    pub longitudinal_inertia: Option<bool>,
    pub inlet_restriction_k: Option<f64>,
    pub dt: Option<f64>,
    pub end_time: Option<f64>,
    /// `"fixed"` (default) | `"adaptive"`.
    pub time_stepping: Option<&'static str>,
}

const D: f64 = 0.015875;
const OD: f64 = 0.01905;
const ROUGHNESS: f64 = 1.5e-6;
const RHO_CU: f64 = 8960.0;

/// Build the network (`buildChilldownTwoPhase(options)`).
pub fn build_chilldown_two_phase(o: &ChilldownOptions) -> Result<NetworkConfig> {
    let n = o.segments.unwrap_or(3);
    let l = o.length.unwrap_or(6.0);
    let p_in = o.driving_pressure.unwrap_or(0.5169e6);
    let p_out = o.outlet_pressure.unwrap_or(101325.0);
    let t_out = o.outlet_temperature.unwrap_or(300.0);
    let t_inlet = o.inlet_temperature;
    let outlet_wall_coupling = o.outlet_wall_coupling.unwrap_or("boundary");
    let inlet_wall_coupling = o.inlet_wall_coupling.unwrap_or("boundary");
    if inlet_wall_coupling == "downwind" && n < 2 {
        return Err(Error::Invalid(
            "buildChilldownTwoPhase: inletWallCoupling 'downwind' needs at least 2 segments (an internal fluid node f1)".into(),
        ));
    }
    let end_wall_fraction = if o.end_wall_lumping.unwrap_or("fullSegment") == "halfSegment" {
        0.5
    } else {
        1.0
    };
    let t_init = o.initial_temperature.unwrap_or(t_out);
    let dt = o.dt.unwrap_or(0.5);
    let end_time = o.end_time.unwrap_or(100.0);
    let time_stepping = o.time_stepping.unwrap_or("fixed");
    let fluid_name = o.fluid_name.clone().unwrap_or_else(|| "Nitrogen".into());
    let correlation_model = o.correlation_model.unwrap_or("miropolskii");
    let fluid_front = o.fluid_front.unwrap_or(false);
    if fluid_front && correlation_model != "ttWf" {
        return Err(Error::Invalid(format!(
            "buildChilldownTwoPhase: fluidFront: true requires correlationModel 'ttWf' (the gate is implemented on the TT-WF dry side only — docs/fluid-front-transport.md); got '{correlation_model}'"
        )));
    }
    let ofhc = o.wall_material == Some("ofhc-copper");
    let cp_cu: Value = if ofhc {
        json!({ "material": "ofhc-copper" })
    } else {
        json!(385)
    };
    let k_cu: Value = if ofhc {
        json!({ "material": "ofhc-copper" })
    } else {
        json!(400)
    };
    let seg_l = l / n as f64;
    let a_fluid = (std::f64::consts::PI / 4.0) * D * D;
    let a_metal = (std::f64::consts::PI / 4.0) * (OD * OD - D * D);
    let vol = a_fluid * seg_l;
    let mass_solid = RHO_CU * a_metal * seg_l;
    let conv_area = std::f64::consts::PI * D * seg_l;
    let at = |i: f64, y: f64, pos: f64| -> Value {
        json!({ "x": i * 170.0, "y": y, "position": pos_x(pos) })
    };
    let corr_for = |i: usize| -> Value {
        match correlation_model {
            "darrHartwig" => json!({
                "model": "darrHartwig", "diameter": D, "flowArea": a_fluid, "axialPosition": i as f64 * seg_l,
            }),
            "ttWf" => {
                let mut c = json!({
                    "model": "ttWf", "diameter": D, "flowArea": a_fluid,
                    "axialPosition": i as f64 * seg_l, "segmentLength": seg_l,
                });
                if fluid_front {
                    c["fluidFront"] = json!(true);
                }
                c
            }
            _ => json!({ "model": "miropolskii", "diameter": D, "flowArea": a_fluid }),
        }
    };
    let inlet_k = o.inlet_restriction_k;
    let layout = o.end_node_layout.unwrap_or("boundary");
    if inlet_k.is_some() && layout != "internal" {
        return Err(Error::Invalid(
            "buildChilldownTwoPhase: inletRestrictionK needs endNodeLayout 'internal' (the restriction replaces the short inlet branch)".into(),
        ));
    }
    if let Some(k) = inlet_k
        && !(k >= 0.0 && k.is_finite())
    {
        return Err(Error::Invalid(format!(
            "buildChilldownTwoPhase: inletRestrictionK must be a finite K ≥ 0; got {k}"
        )));
    }
    let mut settings = json!({ "mode": "transient", "tolerance": 1e-5, "maxIterations": 200, "relaxation": 0.7, "endTime": end_time });
    if o.longitudinal_inertia == Some(true) {
        settings["momentumFlux"] = json!(true);
        settings["kineticEnergy"] = json!(true);
    }
    if time_stepping == "fixed" {
        settings["dt"] = json!(dt);
        settings["timeStepping"] = json!("fixed");
    } else {
        settings["timeStepping"] = json!("adaptive");
        settings["adaptive"] = json!({
            "dtInitial": dt, "dtMin": 0.2, "dtMax": 15, "relTol": 5e-2, "absTolP": 5000, "absTolT": 2.0, "safety": 0.9,
        });
    }
    let name = format!("Cryogenic chilldown — two-phase {fluid_name} (NBS/GFSSP Fig.14)");
    let fluid = json!({ "model": "realFluid", "params": { "fluidName": fluid_name } });

    let inlet_node = |pos: f64, canvas_x: f64, p: f64| -> Value {
        let mut v = json!({
            "id": "f0", "type": "boundary", "x": canvas_x, "y": 0, "position": pos_x(pos), "pressure": p, "label": "Inlet",
        });
        match t_inlet {
            None => v["quality"] = json!(0),
            Some(t) => v["temperature"] = json!(t),
        }
        v
    };

    if layout == "internal" {
        let lb = o.end_branch_length.unwrap_or(0.05);
        let n_int = n + 1;
        let mut nodes: Vec<Value> = Vec::new();
        let mut walls: Vec<Value> = Vec::new();
        let mut conds: Vec<Value> = Vec::new();
        let mut brs: Vec<Value> = Vec::new();
        let mut f0 = inlet_node(-lb, 0.0, p_in);
        if fluid_front {
            f0["fluidFrontInlet"] = json!(1);
        }
        nodes.push(f0);
        for j in 0..=n {
            let frac = if j == 0 || j == n {
                end_wall_fraction
            } else {
                1.0
            };
            let p0 = p_in - (p_in - p_out) * (j as f64 / n as f64);
            let mut nd = at((j + 1) as f64, 0.0, j as f64 * seg_l);
            nd["id"] = json!(format!("f{}", j + 1));
            nd["type"] = json!("internal");
            nd["pressure"] = json!(p0);
            nd["temperature"] = json!(t_init);
            nd["volume"] = json!(vol * frac);
            nd["label"] = json!(format!("Node {j}"));
            nodes.push(nd);
            let mut w = at((j + 1) as f64, 80.0, j as f64 * seg_l);
            w["id"] = json!(format!("s{j}"));
            w["type"] = json!("solid");
            w["temperature"] = json!(t_init);
            w["mass"] = json!(mass_solid * frac);
            w["cp"] = cp_cu.clone();
            w["label"] = json!(if j == 0 {
                "Wall inlet".to_string()
            } else if j == n {
                "Wall outlet".to_string()
            } else {
                format!("Wall {j}")
            });
            walls.push(w);
            conds.push(json!({
                "id": format!("conv{j}"), "from": format!("f{}", j + 1), "to": format!("s{j}"),
                "type": { "kind": "convection", "area": conv_area * frac, "correlation": corr_for(j) },
                "label": format!("Conv {j}"),
            }));
        }
        nodes.push(json!({
            "id": format!("f{}", n + 2), "type": "boundary", "x": (n_int + 1) as f64 * 170.0, "y": 0,
            "position": pos_x(l + lb), "pressure": p_out, "temperature": t_out, "label": "Outlet",
        }));
        for j in 0..n {
            conds.push(json!({
                "id": format!("cond{j}"), "from": format!("s{j}"), "to": format!("s{}", j + 1),
                "type": { "kind": "conduction", "k": k_cu, "area": a_metal, "length": seg_l },
                "label": format!("Cond {j}"),
            }));
        }
        let pipe_of = |len: f64| json!({ "type": "pipe", "length": len, "diameter": D, "roughness": ROUGHNESS });
        brs.push(json!({
            "id": "pipe0", "from": "f0", "to": "f1",
            "component": match inlet_k { None => pipe_of(lb), Some(k) => json!({ "type": "resistance", "k": k, "area": a_fluid }) },
            "label": if inlet_k.is_none() { "Inlet branch" } else { "Inlet restriction" },
        }));
        for j in 1..=n {
            brs.push(json!({
                "id": format!("pipe{j}"), "from": format!("f{j}"), "to": format!("f{}", j + 1),
                "component": pipe_of(seg_l), "label": format!("Pipe {j}"),
            }));
        }
        brs.push(json!({
            "id": format!("pipe{}", n + 1), "from": format!("f{}", n + 1), "to": format!("f{}", n + 2),
            "component": pipe_of(lb), "label": "Outlet branch",
        }));
        return decode_config(
            &name,
            json!({
                "meta": { "name": name, "version": 2 }, "settings": settings, "fluid": fluid,
                "nodes": nodes, "solidNodes": walls, "conductors": conds, "branches": brs,
            }),
        );
    }

    let mut f0 = inlet_node(0.0, 0.0, p_in);
    f0["position"] = pos_x(0.0);
    if fluid_front {
        f0["fluidFrontInlet"] = json!(1);
    }
    let mut nodes: Vec<Value> = vec![f0];
    let mut walls: Vec<Value> = Vec::new();
    {
        let mut w = at(0.0, 80.0, 0.0);
        w["id"] = json!("s0");
        w["type"] = json!("solid");
        w["temperature"] = json!(t_init);
        w["mass"] = json!(mass_solid * end_wall_fraction);
        w["cp"] = cp_cu.clone();
        w["label"] = json!("Wall inlet");
        walls.push(w);
    }
    for i in 1..n {
        let p0 = p_in - (p_in - p_out) * (i as f64 / n as f64);
        let mut nd = at(i as f64, 0.0, i as f64 * seg_l);
        nd["id"] = json!(format!("f{i}"));
        nd["type"] = json!("internal");
        nd["pressure"] = json!(p0);
        nd["temperature"] = json!(t_init);
        nd["volume"] = json!(vol);
        nd["label"] = json!(format!("Node {i}"));
        nodes.push(nd);
        let mut w = at(i as f64, 80.0, i as f64 * seg_l);
        w["id"] = json!(format!("s{i}"));
        w["type"] = json!("solid");
        w["temperature"] = json!(t_init);
        w["mass"] = json!(mass_solid);
        w["cp"] = cp_cu.clone();
        w["label"] = json!(format!("Wall {i}"));
        walls.push(w);
    }
    let mut fo = at(n as f64, 0.0, n as f64 * seg_l);
    fo["id"] = json!(format!("f{n}"));
    fo["type"] = json!("boundary");
    fo["pressure"] = json!(p_out);
    fo["temperature"] = json!(t_out);
    fo["label"] = json!("Outlet");
    nodes.push(fo);
    let mut wo = at(n as f64, 80.0, n as f64 * seg_l);
    wo["id"] = json!(format!("s{n}"));
    wo["type"] = json!("solid");
    wo["temperature"] = json!(t_init);
    wo["mass"] = json!(mass_solid * end_wall_fraction);
    wo["cp"] = cp_cu.clone();
    wo["label"] = json!("Wall outlet");
    walls.push(wo);
    let mut conductors: Vec<Value> = Vec::new();
    for i in 0..=n {
        let from = if i == n && outlet_wall_coupling == "upwind" {
            format!("f{}", n - 1)
        } else if i == 0 && inlet_wall_coupling == "downwind" {
            "f1".to_string()
        } else {
            format!("f{i}")
        };
        conductors.push(json!({
            "id": format!("conv{i}"), "from": from, "to": format!("s{i}"),
            "type": {
                "kind": "convection",
                "area": if i == 0 || i == n { conv_area * end_wall_fraction } else { conv_area },
                "correlation": corr_for(i),
            },
            "label": format!("Conv {i}"),
        }));
    }
    for i in 0..n {
        conductors.push(json!({
            "id": format!("cond{i}"), "from": format!("s{i}"), "to": format!("s{}", i + 1),
            "type": { "kind": "conduction", "k": k_cu, "area": a_metal, "length": seg_l },
            "label": format!("Cond {i}"),
        }));
    }
    let branches: Vec<Value> = (0..n)
        .map(|i| {
            json!({
                "id": format!("pipe{i}"), "from": format!("f{i}"), "to": format!("f{}", i + 1),
                "component": { "type": "pipe", "length": seg_l, "diameter": D, "roughness": ROUGHNESS },
                "label": format!("Pipe {i}"),
            })
        })
        .collect();
    decode_config(
        &name,
        json!({
            "meta": { "name": name, "version": 2 }, "settings": settings, "fluid": fluid,
            "nodes": nodes, "solidNodes": walls, "conductors": conductors, "branches": branches,
        }),
    )
}
