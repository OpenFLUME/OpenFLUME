//! `buildAuditChilldownConfig()` of `src/core/__tests__/helpers/chilldownAuditConfig.ts`:
//! the standard two-phase chilldown at nominal parameters — N=4 segments of
//! the full 60.96 m LN₂ line, saturated-liquid inlet at 0.5169 MPa (quality
//! 0), warm-vapour outlet at 101325 Pa / 300 K, fixed dt = 15 s to t = 300 s.
use openflume_core::schema::NetworkConfig;
use serde_json::{Value, json};

pub fn audit_chilldown_json() -> Value {
    let n = 4usize;
    let l = 60.96;
    let (p_in, p_out, t_out) = (0.5169e6, 101325.0, 300.0);
    let (d, od, roughness) = (0.015875_f64, 0.01905_f64, 1.5e-6);
    let (rho_cu, cp_cu, k_cu) = (8960.0, 385.0, 400.0);
    let seg_l = l / n as f64;
    let a_fluid = (std::f64::consts::PI / 4.0) * d * d;
    let a_metal = (std::f64::consts::PI / 4.0) * (od * od - d * d);
    let vol = a_fluid * seg_l;
    let mass_solid = rho_cu * a_metal * seg_l;
    let conv_area = std::f64::consts::PI * d * seg_l;

    let mut nodes = vec![
        json!({ "id": "f0", "type": "boundary", "x": 0, "y": 0, "pressure": p_in, "quality": 0 }),
    ];
    let solid = |i: usize, x: f64| {
        json!({ "id": format!("s{i}"), "type": "solid", "x": x, "y": 1,
        "temperature": t_out, "mass": mass_solid, "cp": cp_cu })
    };
    let mut solids = vec![solid(0, 0.0)];
    for i in 1..n {
        let x = i as f64 * seg_l;
        let p0 = p_in - (p_in - p_out) * (i as f64 / n as f64);
        nodes.push(
            json!({ "id": format!("f{i}"), "type": "internal", "x": x, "y": 0, "pressure": p0,
            "temperature": t_out, "volume": vol }),
        );
        solids.push(solid(i, x));
    }
    nodes.push(json!({ "id": format!("f{n}"), "type": "boundary", "x": l, "y": 0, "pressure": p_out, "temperature": t_out }));
    solids.push(solid(n, l));

    let mut conductors: Vec<Value> = (0..=n)
        .map(|i| {
            json!({ "id": format!("conv{i}"), "from": format!("f{i}"), "to": format!("s{i}"),
            "type": { "kind": "convection", "area": conv_area,
                "correlation": { "model": "miropolskii", "diameter": d, "flowArea": a_fluid } } })
        })
        .collect();
    conductors.extend((0..n).map(|i| {
        json!({ "id": format!("cond{i}"), "from": format!("s{i}"), "to": format!("s{}", i + 1),
        "type": { "kind": "conduction", "k": k_cu, "area": a_metal, "length": seg_l } })
    }));
    let branches: Vec<Value> = (0..n)
        .map(|i| json!({ "id": format!("pipe{i}"), "from": format!("f{i}"), "to": format!("f{}", i + 1),
            "component": { "type": "pipe", "length": seg_l, "diameter": d, "roughness": roughness } }))
        .collect();
    json!({
        "meta": { "name": "audit chilldown N=4", "version": 2 },
        "settings": { "mode": "transient", "tolerance": 1e-5, "maxIterations": 200, "relaxation": 0.7,
            "endTime": 300, "dt": 15, "timeStepping": "fixed" },
        "fluid": { "model": "realFluid", "params": { "fluidName": "Nitrogen" } },
        "nodes": nodes, "solidNodes": solids, "conductors": conductors, "branches": branches
    })
}

pub fn audit_chilldown_config() -> NetworkConfig {
    super::solve::cfg(audit_chilldown_json())
}
