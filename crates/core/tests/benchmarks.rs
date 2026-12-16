//! Port of `benchmarks.test.ts` (scientific tier): eight solver benchmarks
//! against independent references — B1 multi-loop water network (nodal Newton
//! reference), B2 pump + valve + pipe system curve (bisection), B3 ideal-gas
//! series pipes, B4 two-tank transient equalisation (coupled 4-ODE RK4), B5
//! heated flow string (analytic cumulative heating), B6 blowdown through a
//! valve schedule (coupled mass + energy RK4), B7 a 30-node scalability
//! ladder, B8 regression goldens captured from the passing TS B1–B3 runs.

mod support;

use openflume_core::components::{BranchComponent, DropContext, Orifice, Pipe, Pump, Valve};
use openflume_core::fluids::{FluidModelExt, IdealGas};
use serde_json::{Value, json};
use support::solve::{cfg, steady, transient};

/// Dense linear solver (Gauss elimination with partial pivoting).
fn solve_linear(a: &[Vec<f64>], b: &[f64]) -> Vec<f64> {
    let n = b.len();
    let mut m: Vec<Vec<f64>> = a
        .iter()
        .enumerate()
        .map(|(i, row)| row.iter().copied().chain([b[i]]).collect())
        .collect();
    for i in 0..n {
        let mut max_row = i;
        let mut max_val = m[i][i].abs();
        for k in i + 1..n {
            let v = m[k][i].abs();
            if v > max_val {
                max_val = v;
                max_row = k;
            }
        }
        if max_val < 1e-14 {
            return vec![0.0; n];
        }
        m.swap(i, max_row);
        for k in i + 1..n {
            let factor = m[k][i] / m[i][i];
            for j in i..=n {
                let t = m[i][j];
                m[k][j] -= factor * t;
            }
        }
    }
    let mut x = vec![0.0; n];
    for i in (0..n).rev() {
        let mut sum = m[i][n];
        for j in i + 1..n {
            sum -= m[i][j] * x[j];
        }
        x[i] = sum / m[i][i];
    }
    x
}

fn bisection(f: impl Fn(f64) -> f64, mut lo: f64, mut hi: f64, tol: f64) -> f64 {
    let mut flo = f(lo);
    let fhi = f(hi);
    if flo * fhi > 0.0 {
        let mut fhi = fhi;
        for _ in 0..60 {
            if flo * fhi <= 0.0 {
                break;
            }
            let mid = (lo + hi) / 2.0;
            let fmid = f(mid);
            if flo * fmid <= 0.0 {
                hi = mid;
                fhi = fmid;
            } else {
                lo = mid;
                flo = fmid;
            }
        }
    }
    for _ in 0..200 {
        let mid = (lo + hi) / 2.0;
        let fmid = f(mid);
        if (hi - lo).abs() < tol || fmid.abs() < tol {
            return mid;
        }
        if flo * fmid <= 0.0 {
            hi = mid;
        } else {
            lo = mid;
            flo = fmid;
        }
    }
    (lo + hi) / 2.0
}

fn bnd(id: &str, p: f64, t: f64) -> Value {
    json!({ "id": id, "type": "boundary", "x": 0, "y": 0, "pressure": p, "temperature": t })
}

fn int(id: &str, p: f64, t: f64) -> Value {
    json!({ "id": id, "type": "internal", "x": 1, "y": 0, "pressure": p, "temperature": t })
}

fn steady_settings(tol: f64, max_it: u32, relax: f64) -> Value {
    json!({ "mode": "steady", "tolerance": tol, "maxIterations": max_it, "relaxation": relax })
}

/// (id, from, to, K) of the B1 network; every branch has A = 1e-3.
const B1_BRANCHES: [(&str, &str, &str, f64); 12] = [
    ("b1", "HP", "N1", 10.0),
    ("b2", "N1", "N2", 5.0),
    ("b3", "N2", "LP", 10.0),
    ("b4", "HP", "N3", 8.0),
    ("b5", "N3", "N4", 6.0),
    ("b6", "N4", "LP", 8.0),
    ("b7", "N3", "N5", 10.0),
    ("b8", "N5", "N6", 5.0),
    ("b9", "N6", "LP", 10.0),
    ("b10", "N1", "N3", 2.0),
    ("b11", "N2", "N4", 2.0),
    ("b12", "N4", "N6", 2.0),
];

fn b1_config() -> openflume_core::schema::NetworkConfig {
    cfg(json!({
        "meta": { "name": "b1", "version": 2 }, "settings": steady_settings(1e-9, 500, 0.8),
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [bnd("HP", 500_000.0, 300.0), int("N1", 400_000.0, 300.0), int("N2", 300_000.0, 300.0), int("N3", 400_000.0, 300.0),
            int("N4", 300_000.0, 300.0), int("N5", 400_000.0, 300.0), int("N6", 300_000.0, 300.0), bnd("LP", 100_000.0, 300.0)],
        "branches": B1_BRANCHES.iter().map(|(id, f, t, k)| json!({ "id": id, "from": f, "to": t,
            "component": { "type": "resistance", "k": k, "area": 0.001 } })).collect::<Vec<_>>()
    }))
}

mod b1_multi_loop_water_network {
    use super::*;

    #[test]
    fn matches_independent_nodal_reference_within_0_5_percent() {
        let rho = 998.0;
        let (hp, lp) = (500_000.0, 100_000.0);
        let internal = ["N1", "N2", "N3", "N4", "N5", "N6"];
        // Branch effective R = K/(2·ρ·A²).
        let branches: Vec<(&str, &str, &str, f64)> = B1_BRANCHES
            .iter()
            .map(|(id, f, t, k)| (*id, *f, *t, k / (2.0 * rho * 0.001 * 0.001)))
            .collect();
        let res = steady(&b1_config());
        assert!(res.converged);

        // Independent reference: nodal Newton on ΔP = R·q·|q|.
        let mut pg: std::collections::HashMap<&str, f64> =
            internal.iter().map(|id| (*id, (hp + lp) / 2.0)).collect();
        let pressure = |pg: &std::collections::HashMap<&str, f64>, id: &str| match id {
            "HP" => hp,
            "LP" => lp,
            _ => pg[id],
        };
        let residual = |pg: &std::collections::HashMap<&str, f64>| -> Vec<f64> {
            let mut f = vec![0.0; internal.len()];
            for (_, from, to, r) in &branches {
                let dp = pressure(pg, from) - pressure(pg, to);
                let mdot = dp.signum() * (dp.abs() / r).sqrt();
                if let Some(i) = internal.iter().position(|x| x == from) {
                    f[i] -= mdot;
                }
                if let Some(i) = internal.iter().position(|x| x == to) {
                    f[i] += mdot;
                }
            }
            f
        };
        for _ in 0..500 {
            let f = residual(&pg);
            if f.iter().map(|v| v.abs()).fold(0.0, f64::max) < 1e-12 {
                break;
            }
            let n = internal.len();
            let mut jac = vec![vec![0.0; n]; n];
            for k in 0..n {
                let h = pg[internal[k]].abs().max(1.0) * 1e-7;
                *pg.get_mut(internal[k]).unwrap() += h;
                let fp = residual(&pg);
                for j in 0..n {
                    jac[j][k] = (fp[j] - f[j]) / h;
                }
                *pg.get_mut(internal[k]).unwrap() -= h;
            }
            let dp = solve_linear(&jac, &f.iter().map(|v| -v).collect::<Vec<_>>());
            for k in 0..n {
                *pg.get_mut(internal[k]).unwrap() += 0.9 * dp[k];
            }
        }
        let ref_flow = |id: &str| {
            let (_, from, to, r) = branches.iter().find(|b| b.0 == id).unwrap();
            let dp = pressure(&pg, from) - pressure(&pg, to);
            dp.signum() * (dp.abs() / r).sqrt()
        };
        // Branch flows within 0.5 %.
        for (id, ..) in &branches {
            let (s, r) = (res.branches[*id].mdot, ref_flow(id));
            assert!((s - r).abs() / r.abs().max(1e-12) < 0.005, "{id}");
        }
        // Mass imbalance at every internal node < 1e-9 relative.
        let max_mdot = branches
            .iter()
            .map(|b| res.branches[b.0].mdot.abs())
            .fold(0.0, f64::max);
        for nid in internal {
            let mut sum = 0.0;
            for (id, from, to, _) in &branches {
                if *from == nid {
                    sum -= res.branches[*id].mdot;
                }
                if *to == nid {
                    sum += res.branches[*id].mdot;
                }
            }
            assert!(sum.abs() / max_mdot < 1e-9, "{nid}");
        }
        // Loop pressure-drop sums < 1e-6 of the system ΔP.
        let sys_dp = hp - lp;
        let loops: [(&[&str], &[f64]); 4] = [
            (
                &["b1", "b2", "b11", "b5", "b4"],
                &[1.0, 1.0, 1.0, -1.0, -1.0],
            ), // HP→N1→N2→N4→N3→HP
            (&["b10", "b5", "b11", "b2"], &[1.0, 1.0, -1.0, -1.0]), // N1→N3→N4→N2→N1
            (&["b7", "b8", "b12", "b5"], &[1.0, 1.0, -1.0, -1.0]),  // N3→N5→N6→N4→N3
            (&["b3", "b6", "b11"], &[1.0, -1.0, -1.0]),             // N2→LP→N4→N2
        ];
        for (ids, signs) in loops {
            let sum: f64 = ids
                .iter()
                .zip(signs)
                .map(|(id, s)| s * res.branches[*id].d_p)
                .sum();
            assert!(sum.abs() / sys_dp < 1e-6);
        }
    }
}

fn b2_config(valve_pos: f64) -> openflume_core::schema::NetworkConfig {
    cfg(json!({
        "meta": { "name": "b2", "version": 2 }, "settings": steady_settings(1e-9, 500, 0.9),
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [bnd("supply", 100_000.0, 300.0), int("mid1", 250_000.0, 300.0), int("mid2", 200_000.0, 300.0), bnd("disch", 100_000.0, 300.0)],
        "branches": [
            { "id": "pump", "from": "supply", "to": "mid1", "component": { "type": "pump", "curve": [[0, 200_000], [0.01, 150_000], [0.02, 50_000]] } },
            { "id": "pipe", "from": "mid1", "to": "mid2", "component": { "type": "pipe", "length": 10, "diameter": 0.05, "roughness": 1e-5, "elevationChange": 5 } },
            { "id": "valve", "from": "mid2", "to": "disch", "component": { "type": "valve", "area": 0.001, "cd": 0.6, "position": valve_pos } }
        ]
    }))
}

mod b2_pump_valve_pipe_system_curve {
    use super::*;

    fn system_residual(mdot: f64, pos: f64) -> f64 {
        let (rho, mu, p_supply, p_disch) = (998.0, 1e-3, 100_000.0, 100_000.0);
        let ctx = DropContext::default();
        let dp_pump = Pump::new(vec![[0.0, 200_000.0], [0.01, 150_000.0], [0.02, 50_000.0]])
            .pressure_drop(mdot, rho, mu, &ctx)
            .unwrap();
        let dp_pipe = Pipe::new(10.0, 0.05, 1e-5)
            .with_elevation_change(5.0)
            .pressure_drop(mdot, rho, mu, &ctx)
            .unwrap();
        let dp_valve = Valve::new(0.001, 0.6, pos, None)
            .pressure_drop(mdot, rho, mu, &ctx)
            .unwrap();
        -dp_pump - dp_pipe - dp_valve - (p_disch - p_supply)
    }

    #[test]
    fn operating_point_at_pos_0_5_matches_bisection_within_0_5_percent() {
        let f = |m: f64| system_residual(m, 0.5);
        let mut hi = 1.0;
        while f(hi) > 0.0 {
            hi *= 2.0;
        }
        let mdot_ref = bisection(f, 0.0, hi, 1e-12);
        let res = steady(&b2_config(0.5));
        assert!(res.converged);
        assert!((res.branches["pump"].mdot - mdot_ref).abs() / mdot_ref.abs() < 0.005);
    }

    #[test]
    fn flow_is_monotonic_with_valve_position() {
        let flows: Vec<f64> = [0.25, 0.5, 0.75]
            .iter()
            .map(|pos| {
                let r = steady(&b2_config(*pos));
                assert!(r.converged);
                r.branches["pump"].mdot
            })
            .collect();
        assert!(flows[0] < flows[1] && flows[1] < flows[2]);
    }
}

fn b3_config() -> openflume_core::schema::NetworkConfig {
    let pipe = |id: &str, f: &str, t: &str| json!({ "id": id, "from": f, "to": t, "component": { "type": "pipe", "length": 5, "diameter": 0.05, "roughness": 1e-5 } });
    cfg(json!({
        "meta": { "name": "b3", "version": 2 }, "settings": steady_settings(1e-9, 500, 0.9),
        "fluid": { "model": "idealGas", "preset": "air" },
        "nodes": [bnd("IN", 10e5, 300.0), int("N1", 7e5, 300.0), int("N2", 4e5, 300.0), bnd("OUT", 1e5, 300.0)],
        "branches": [pipe("p1", "IN", "N1"), pipe("p2", "N1", "N2"), pipe("p3", "N2", "OUT")]
    }))
}

mod b3_ideal_gas_isothermal_series_pipes {
    use super::*;

    #[test]
    fn mdot_uniform_dp_consistent_velocity_accelerates() {
        let (t, p1, p4) = (300.0, 10e5, 1e5);
        let fluid = IdealGas::air();
        let pipe = Pipe::new(5.0, 0.05, 1e-5);
        let ctx = DropContext::default();
        let total_residual = |mdot: f64| {
            let mut p = p1;
            for _ in 0..3 {
                let rho = fluid.density(p, t).unwrap();
                let mu = fluid.viscosity(p, t).unwrap();
                p -= pipe.pressure_drop(mdot, rho, mu, &ctx).unwrap();
            }
            p - p4
        };
        let mdot_ref = bisection(total_residual, 0.0, 5.0, 1e-12);
        assert!((mdot_ref - 3.6978287432393704).abs() / 3.6978287432393704 < 0.01);
        let res = steady(&b3_config());
        assert!(res.converged);
        let mdots = [
            res.branches["p1"].mdot,
            res.branches["p2"].mdot,
            res.branches["p3"].mdot,
        ];
        let max_m = mdots.iter().map(|m| m.abs()).fold(0.0, f64::max);
        for m in mdots {
            assert!((m - mdots[0]).abs() / max_m < 1e-9);
        }
        // Each branch ΔP consistent with Darcy–Weisbach at the upstream density.
        for (id, up) in [("p1", "IN"), ("p2", "N1"), ("p3", "N2")] {
            let p_up = res.nodes[up].pressure;
            let rho = fluid.density(p_up, t).unwrap();
            let mu = fluid.viscosity(p_up, t).unwrap();
            let dp_calc = pipe.pressure_drop(mdots[0], rho, mu, &ctx).unwrap();
            let dp_solver = res.branches[id].d_p;
            assert!((dp_calc - dp_solver).abs() / dp_solver.abs() < 1e-6, "{id}");
        }
        // Downstream velocity > upstream velocity.
        let (v1, v2, v3) = (
            res.branches["p1"].velocity,
            res.branches["p2"].velocity,
            res.branches["p3"].velocity,
        );
        assert!(v2 > v1 && v3 > v2);
    }
}

#[test]
fn b4_two_tank_transient_equalization_converges_and_matches_coupled_rk4_within_2_percent() {
    let (r, cp) = (287.0, 1005.0);
    let cv = cp - r;
    let (t0, v1, v2, p1_0, p2_0, a_orifice, cd) = (300.0, 0.05, 0.1, 5e5, 2e5, 1e-4, 0.6);
    let orifice = Orifice::new(a_orifice, cd);
    let (end_time, dt_solver): (f64, f64) = (3.0, 0.05);
    let dt_ref = dt_solver / 100.0;
    // Coupled 4-ODE RK4 reference: y = [m1, U1, m2, U2].
    let m1_0 = (p1_0 * v1) / (r * t0);
    let m2_0 = (p2_0 * v2) / (r * t0);
    let ode = |_t: f64, y: &[f64]| -> Vec<f64> {
        let (m1, u1, m2, u2) = (y[0], y[1], y[2], y[3]);
        let (t1, t2) = (u1 / (m1 * cv), u2 / (m2 * cv));
        let (p1, p2) = ((m1 * r * t1) / v1, (m2 * r * t2) / v2);
        let dp = p1 - p2;
        let (t_up, p_up, p_down) = if dp > 0.0 { (t1, p1, p2) } else { (t2, p2, p1) };
        let mdot = orifice.mass_flow(p_up, p_down, t_up, r, 1.4) * dp.signum();
        vec![-mdot, -mdot * cp * t_up, mdot, mdot * cp * t_up]
    };
    let steps = (end_time / dt_ref).round() as usize;
    let h = end_time / steps as f64;
    let mut y = vec![m1_0, m1_0 * cv * t0, m2_0, m2_0 * cv * t0];
    let (mut ref_p1, mut ref_p2) = (vec![p1_0], vec![p2_0]);
    for _ in 0..steps {
        let k1 = ode(0.0, &y);
        let y2: Vec<f64> = y.iter().zip(&k1).map(|(v, k)| v + h * k / 2.0).collect();
        let k2 = ode(0.0, &y2);
        let y3: Vec<f64> = y.iter().zip(&k2).map(|(v, k)| v + h * k / 2.0).collect();
        let k3 = ode(0.0, &y3);
        let y4: Vec<f64> = y.iter().zip(&k3).map(|(v, k)| v + h * k).collect();
        let k4 = ode(0.0, &y4);
        for j in 0..4 {
            y[j] += (h / 6.0) * (k1[j] + 2.0 * k2[j] + 2.0 * k3[j] + k4[j]);
        }
        let (t1, t2) = (y[1] / (y[0] * cv), y[3] / (y[2] * cv));
        ref_p1.push((y[0] * r * t1) / v1);
        ref_p2.push((y[2] * r * t2) / v2);
    }
    // Solver network (needs one boundary; attach a closed valve).
    let res = transient(&cfg(json!({
        "meta": { "name": "b4", "version": 2 },
        "settings": { "mode": "transient", "dt": dt_solver, "endTime": end_time, "tolerance": 1e-9, "maxIterations": 500, "relaxation": 0.9 },
        "fluid": { "model": "idealGas", "preset": "air" },
        "nodes": [
            { "id": "tank1", "type": "internal", "pressure": p1_0, "temperature": t0, "volume": v1 },
            { "id": "tank2", "type": "internal", "pressure": p2_0, "temperature": t0, "volume": v2 },
            bnd("amb", 1e5, t0)
        ],
        "branches": [
            { "id": "o1", "from": "tank1", "to": "tank2", "component": { "type": "orifice", "area": a_orifice, "cd": cd } },
            { "id": "v1", "from": "tank1", "to": "amb", "component": { "type": "valve", "area": 1e-4, "cd": cd, "position": 0 } }
        ]
    })));
    assert!(res.converged);
    // Tiny valve flow must be negligible (skip the t = 0 initial guess).
    let max_o = res.branches["o1"].mdot[1..]
        .iter()
        .map(|m| m.abs())
        .fold(0.0, f64::max);
    let max_v = res.branches["v1"].mdot[1..]
        .iter()
        .map(|m| m.abs())
        .fold(0.0, f64::max);
    assert!(max_v / max_o < 1e-4);
    // Pressures converge to the analytical equilibrium within 0.5 %.
    let p_eq = (p1_0 * v1 + p2_0 * v2) / (v1 + v2);
    let (p1, p2) = (&res.nodes["tank1"].pressure, &res.nodes["tank2"].pressure);
    assert!((p1.last().unwrap() - p_eq).abs() / p_eq < 0.005);
    assert!((p2.last().unwrap() - p_eq).abs() / p_eq < 0.005);
    // Expanding tank cools, receiving tank warms.
    assert!(*res.nodes["tank1"].temperature.last().unwrap() < t0);
    assert!(*res.nodes["tank2"].temperature.last().unwrap() > t0);
    // Trajectory matches coupled RK4 within 2 % (at the solver's time points).
    for i in 1..res.times.len() {
        let idx = ((res.times[i] / dt_ref).round() as usize).min(ref_p1.len() - 1);
        assert!((p1[i] - ref_p1[idx]).abs() / p1_0 < 0.02, "i={i}");
        assert!((p2[i] - ref_p2[idx]).abs() / p1_0 < 0.02, "i={i}");
    }
    // Total mass conserved to 0.1 % with the variable temperatures.
    let m0 = (p1_0 * v1) / (r * t0) + (p2_0 * v2) / (r * t0);
    let max_err = (0..res.times.len())
        .map(|i| {
            let m = (p1[i] * v1) / (r * res.nodes["tank1"].temperature[i])
                + (p2[i] * v2) / (r * res.nodes["tank2"].temperature[i]);
            (m - m0).abs() / m0
        })
        .fold(0.0, f64::max);
    assert!(max_err < 0.001, "{max_err}");
}

#[test]
fn b5_heated_flow_string_node_temperatures_match_analytical_cumulative_heating_within_0_2_percent()
{
    let (cp, t_in, a, cd) = (4182.0, 300.0, 0.001, 0.6);
    let q = [1000.0, 2000.0, 3000.0, 4000.0];
    let orifice = |id: &str, f: &str, t: &str| json!({ "id": id, "from": f, "to": t, "component": { "type": "orifice", "area": a, "cd": cd } });
    let res = steady(&cfg(json!({
        "meta": { "name": "b5", "version": 2 }, "settings": steady_settings(1e-9, 500, 0.9),
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            bnd("IN", 300_000.0, t_in),
            { "id": "N1", "type": "internal", "x": 1, "y": 0, "pressure": 250_000, "temperature": t_in, "heatInput": q[0] },
            { "id": "N2", "type": "internal", "x": 2, "y": 0, "pressure": 200_000, "temperature": t_in, "heatInput": q[1] },
            { "id": "N3", "type": "internal", "x": 3, "y": 0, "pressure": 150_000, "temperature": t_in, "heatInput": q[2] },
            { "id": "N4", "type": "internal", "x": 4, "y": 0, "pressure": 120_000, "temperature": t_in, "heatInput": q[3] },
            bnd("OUT", 100_000.0, t_in)
        ],
        "branches": [orifice("o1", "IN", "N1"), orifice("o2", "N1", "N2"), orifice("o3", "N2", "N3"), orifice("o4", "N3", "N4"), orifice("o5", "N4", "OUT")]
    })));
    assert!(res.converged);
    let mdot = res.branches["o1"].mdot;
    let mut t_sum = t_in;
    for (i, qi) in q.iter().enumerate() {
        t_sum += qi / (mdot * cp);
        let t_node = res.nodes[format!("N{}", i + 1).as_str()].temperature;
        assert!((t_node - t_sum).abs() / t_sum < 0.002, "N{}", i + 1);
    }
}

#[test]
fn b6_blowdown_through_valve_schedule_matches_coupled_rk4_within_2_percent_and_discharged_mass_within_0_5_percent()
 {
    let (r, cp) = (287.0, 1005.0);
    let cv = cp - r;
    let (t0, v, p0, p_amb, cd, a_valve, a_orifice) = (300.0, 0.1, 5e5, 1e5, 0.6, 0.001, 0.001);
    let (end_time, dt_solver): (f64, f64) = (4.0, 0.05);
    let cda_v = cd * a_valve;
    let valve_pos = |t: f64| if t <= 2.0 { t / 2.0 } else { 1.0 };
    // Bisection: series valve (Bernoulli) + orifice (Y-factor) for ṁ.
    let series = Orifice::new(a_orifice, cd);
    let mdot_from_pt = |p_tank: f64, t_tank: f64, pos: f64| -> f64 {
        if p_tank <= p_amb {
            return 0.0;
        }
        let rho_tank = p_tank / (r * t_tank);
        let eff = (cda_v * pos).max(1e-9);
        let residual = |m: f64| {
            let dp_valve = (m * m) / (2.0 * rho_tank * eff * eff);
            let p_mid = p_tank - dp_valve;
            if p_mid <= p_amb {
                return -m - 1.0;
            }
            series.mass_flow_from_state(p_mid, p_amb, p_mid / (r * t_tank), Some(1.4)) - m
        };
        let mut hi = eff * (2.0 * rho_tank * (p_tank - p_amb)).sqrt();
        for _ in 0..60 {
            if residual(hi) <= 0.0 {
                break;
            }
            hi *= 2.0;
        }
        bisection(residual, 0.0, hi, 1e-12)
    };
    let m0 = (p0 * v) / (r * t0);
    // RK4 reference at dt/20.
    let dt_ref = dt_solver / 20.0;
    let steps = (end_time / dt_ref).round() as usize;
    let h = end_time / steps as f64;
    let (mut m, mut u) = (m0, m0 * cv * t0);
    let mut p_final_ref = p0;
    let rates = |m: f64, u: f64, pos: f64| {
        let t = u / (m * cv);
        let p = (m * r * t) / v;
        let mdot = mdot_from_pt(p, t, pos);
        (-mdot, -mdot * cp * t)
    };
    for i in 0..steps {
        let pos = valve_pos(i as f64 * h);
        let k1 = rates(m, u, pos);
        let k2 = rates(m + h * k1.0 / 2.0, u + h * k1.1 / 2.0, pos);
        let k3 = rates(m + h * k2.0 / 2.0, u + h * k2.1 / 2.0, pos);
        let k4 = rates(m + h * k3.0, u + h * k3.1, pos);
        m += (h / 6.0) * (k1.0 + 2.0 * k2.0 + 2.0 * k3.0 + k4.0);
        u += (h / 6.0) * (k1.1 + 2.0 * k2.1 + 2.0 * k3.1 + k4.1);
        let t_new = u / (m * cv);
        p_final_ref = (m * r * t_new) / v;
    }
    // Solver network: tank → mid (tiny volume) → ambient.
    let res = transient(&cfg(json!({
        "meta": { "name": "b6", "version": 2 },
        "settings": { "mode": "transient", "dt": dt_solver, "endTime": end_time, "tolerance": 1e-6, "maxIterations": 800, "relaxation": 0.8 },
        "fluid": { "model": "idealGas", "preset": "air" },
        "nodes": [
            { "id": "tank", "type": "internal", "pressure": p0, "temperature": t0, "volume": v },
            { "id": "mid", "type": "internal", "pressure": p_amb, "temperature": t0, "volume": 1e-3 },
            bnd("amb", p_amb, t0)
        ],
        "branches": [
            { "id": "v1", "from": "tank", "to": "mid", "component": { "type": "valve", "area": a_valve, "cd": cd, "position": 0,
                "positionSchedule": [[0, 0], [2, 1], [4, 1]] } },
            { "id": "o1", "from": "mid", "to": "amb", "component": { "type": "orifice", "area": a_orifice, "cd": cd } }
        ]
    })));
    assert!(res.converged);
    // Final pressure within 2 %.
    assert!((res.nodes["tank"].pressure.last().unwrap() - p_final_ref).abs() / p0 < 0.02);
    // Integrated discharged mass matches the tank mass loss within 0.5 %.
    let discharged: f64 = res.branches["o1"].mdot[1..]
        .iter()
        .map(|m| m.abs() * dt_solver)
        .sum();
    let mass_loss = v * (p0 / (r * t0) - res.nodes["tank"].density.last().unwrap());
    assert!((discharged - mass_loss).abs() / mass_loss < 0.005);
    // Adiabatic cooling.
    assert!(*res.nodes["tank"].temperature.last().unwrap() < t0);
    // Valve and orifice ṁ agree to ~1 % (the mid node stores a little mass).
    for i in 1..res.times.len() {
        let denom = res.branches["o1"].mdot[i].abs().max(1e-8);
        let diff = (res.branches["v1"].mdot[i] - res.branches["o1"].mdot[i]).abs();
        assert!(diff / denom < 0.015, "i={i}");
    }
}

#[test]
fn b7_scalability_ladder_network_30_internal_nodes_61_branches_converges_in_under_30_s() {
    let n_pairs = 15usize; // 30 internal nodes
    let mut nodes = vec![bnd("HP", 400_000.0, 300.0), bnd("LP", 100_000.0, 300.0)];
    for i in 1..=n_pairs {
        nodes.push(int(&format!("T{i}"), 300_000.0, 300.0));
        nodes.push(int(&format!("B{i}"), 300_000.0, 300.0));
    }
    let pipe_spec = json!({ "type": "pipe", "length": 2, "diameter": 0.03, "roughness": 1e-5 });
    let mut branches: Vec<(String, String, String)> = Vec::new();
    // Top and bottom rails.
    for (rail, prefix) in [("t", "T"), ("b", "B")] {
        branches.push((format!("{rail}0"), "HP".into(), format!("{prefix}1")));
        for i in 1..n_pairs {
            branches.push((
                format!("{rail}{i}"),
                format!("{prefix}{i}"),
                format!("{prefix}{}", i + 1),
            ));
        }
        branches.push((
            format!("{rail}{n_pairs}"),
            format!("{prefix}{n_pairs}"),
            "LP".into(),
        ));
    }
    for i in 1..=n_pairs {
        branches.push((format!("r{i}"), format!("T{i}"), format!("B{i}"))); // rungs
    }
    for i in 1..n_pairs {
        branches.push((format!("d{i}"), format!("T{}", i + 1), format!("B{i}"))); // extra diagonals
    }
    let config = cfg(json!({
        "meta": { "name": "b7", "version": 2 }, "settings": steady_settings(1e-8, 1000, 0.7),
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": nodes,
        "branches": branches.iter().map(|(id, f, t)| json!({ "id": id, "from": f, "to": t, "component": pipe_spec })).collect::<Vec<_>>()
    }));
    let t_start = std::time::Instant::now();
    let res = steady(&config);
    assert!(t_start.elapsed().as_secs_f64() < 30.0);
    assert!(res.converged);
    assert_eq!(branches.len(), 61);
    // Mass balance everywhere < 1e-8 relative.
    let max_mdot = branches
        .iter()
        .map(|b| res.branches[b.0.as_str()].mdot.abs())
        .fold(0.0, f64::max);
    for i in 1..=n_pairs {
        for nid in [format!("T{i}"), format!("B{i}")] {
            let mut sum = 0.0;
            for (id, from, to) in &branches {
                if *from == nid {
                    sum -= res.branches[id.as_str()].mdot;
                }
                if *to == nid {
                    sum += res.branches[id.as_str()].mdot;
                }
            }
            assert!(sum.abs() / max_mdot < 1e-8, "{nid}");
        }
    }
    // Strictly decreasing (by > 1 Pa) pressure along both rails.
    for prefix in ["T", "B"] {
        let mut p = vec![res.nodes["HP"].pressure];
        p.extend((1..=n_pairs).map(|i| res.nodes[format!("{prefix}{i}").as_str()].pressure));
        p.push(res.nodes["LP"].pressure);
        for i in 0..p.len() - 1 {
            assert!(p[i] > p[i + 1] + 1.0, "{prefix} rail i={i}");
        }
    }
}

mod b8_regression_goldens {
    use super::*;

    fn rel(a: f64, b: f64) -> f64 {
        (a - b).abs() / b.abs()
    }

    #[test]
    fn b1_exact_branch_flows_and_node_pressures() {
        let res = steady(&b1_config());
        assert!(res.converged);
        // Golden values (relative 1e-6) — captured from the converged TS B1 run.
        let mdots = [
            ("b1", 6.607217765337947),
            ("b2", 5.61067107328098),
            ("b3", 4.52159910376039),
            ("b4", 7.40387969753758),
            ("b5", 5.128094096144156),
            ("b6", 5.0258883423937695),
            ("b7", 3.2723322934503907),
            ("b8", 3.2723322934503907),
            ("b9", 4.4636100167213675),
            ("b10", 0.9965466920569666),
            ("b11", 1.0890719695205906),
            ("b12", 1.1912777232709766),
        ];
        let pressures = [
            ("N1", 281285.93888478295),
            ("N2", 202429.15057678721),
            ("N3", 280290.8433843324),
            ("N4", 201240.69591266353),
            ("N5", 226642.75401179583),
            ("N6", 199818.70932552757),
        ];
        for (id, val) in mdots {
            assert!(rel(res.branches[id].mdot, val) < 1e-6, "{id}");
        }
        for (id, val) in pressures {
            assert!(rel(res.nodes[id].pressure, val) < 1e-6, "{id}");
        }
    }

    #[test]
    fn b2_exact_operating_point_at_valve_0_5() {
        let res = steady(&b2_config(0.5));
        assert!(res.converged);
        assert!(rel(res.branches["pump"].mdot, 4.600762731665299) < 1e-6);
    }

    #[test]
    fn b3_exact_mdot_and_intermediate_pressures() {
        let res = steady(&b3_config());
        assert!(res.converged);
        assert!(rel(res.branches["p1"].mdot, 3.6978287432393704) < 1e-6);
        assert!(rel(res.nodes["N1"].pressure, 786422.4963551194) < 1e-6);
        assert!(rel(res.nodes["N2"].pressure, 514841.37471279444) < 1e-6);
    }
}
