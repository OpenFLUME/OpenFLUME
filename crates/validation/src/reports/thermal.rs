//! Thermal-network validation report
//! (`scripts/thermal-validation-report.ts`): composite wall, radiation–
//! convection equilibrium, lumped capacitance, heated pipe, counterflow heat
//! exchanger (ε–NTU) and the Anzelius–Schumann conjugate chilldown.

use openflume_core::math::DetMath;
use std::collections::HashMap;

use openflume_core::schema::{NetworkConfig, SteadyResult, TransientResult};
use serde_json::{Value, json};

use super::cfg::{boundary, branch, internal};
use super::charts::{ChartStyle, Legend, LineChart, MarkerShape, Mode, Series};
use super::jsfmt::{exponential, fixed, num};
use super::{Ctx, join, max_of, min_of, render, solve_steady, solve_transient};
use crate::error::{Error, Result};
use crate::network::{decode_config, require_valid};
use crate::schumann::schumann_wall_temperature;
use crate::schumann_conjugate::*;

const T0: &str = include_str!("templates/thermal-validation-report/t0.tmpl");
const T1: &str = include_str!("templates/thermal-validation-report/t1.tmpl");
const T2: &str = include_str!("templates/thermal-validation-report/t2.tmpl");

const SIGMA: f64 = 5.670374419e-8;
const CP_WATER: f64 = 4182.0;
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
fn fmt_k(t: f64, d: usize) -> String {
    fixed(t, d)
}
fn sci(x: f64) -> String {
    exponential(x, 2)
}
fn ord(x: f64) -> String {
    fixed(x, 2)
}

fn steady_settings() -> Value {
    json!({ "mode": "steady", "tolerance": 1e-9, "maxIterations": 500, "relaxation": 0.9 })
}

struct Parts {
    settings: Option<Value>,
    nodes: Vec<Value>,
    solid: Vec<Value>,
    conductors: Vec<Value>,
    branches: Vec<Value>,
}

fn make_config(name: &str, p: Parts) -> Result<NetworkConfig> {
    let mut v = json!({
        "meta": { "name": name, "version": 2 },
        "settings": p.settings.unwrap_or_else(steady_settings),
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": p.nodes,
        "branches": p.branches,
    });
    if !p.solid.is_empty() {
        v["solidNodes"] = json!(p.solid);
    }
    if !p.conductors.is_empty() {
        v["conductors"] = json!(p.conductors);
    }
    decode_config(name, v)
}
fn solve_checked(c: &NetworkConfig) -> Result<SteadyResult> {
    require_valid("invalid network", c)
        .map_err(|e| Error::Network(format!("invalid network: {e}")))?;
    let r = solve_steady(c)?;
    if !r.converged {
        return Err(Error::Network(format!("{}: did not converge", c.meta.name)));
    }
    Ok(r)
}
fn solve_transient_checked(c: &NetworkConfig) -> Result<TransientResult> {
    require_valid("invalid network", c)
        .map_err(|e| Error::Network(format!("invalid network: {e}")))?;
    let r = solve_transient(c)?;
    if !r.converged {
        return Err(Error::Network(format!("{}: did not converge", c.meta.name)));
    }
    Ok(r)
}
fn solid(id: &str, x: f64, y: f64, t: f64) -> Value {
    json!({ "id": id, "type": "solid", "x": x, "y": y, "temperature": t })
}
fn conv(id: &str, from: &str, to: &str, h: f64, area: f64) -> Value {
    json!({ "id": id, "from": from, "to": to, "type": { "kind": "convection", "h": h, "area": area } })
}
fn dummy(from: &str, to: &str) -> Value {
    branch(
        "dummy",
        from,
        to,
        json!({ "type": "flowSource", "massFlow": 0 }),
    )
}
fn flow_src(id: &str, from: &str, to: &str, m: f64) -> Value {
    branch(id, from, to, json!({ "type": "flowSource", "massFlow": m }))
}

struct Wall {
    thot: f64,
    tcold: f64,
    h1: f64,
    h2: f64,
    k1: f64,
    l1: f64,
    k2: f64,
    l2: f64,
    a: f64,
}
struct Rad {
    tinf: f64,
    h: f64,
    aconv: f64,
    eps: f64,
    arad: f64,
    f: f64,
}
struct Hx {
    th_in: f64,
    tc_in: f64,
    mdot_h: f64,
    mdot_c: f64,
    h: f64,
    atot: f64,
}

fn rad_conv_equilibrium(r: &Rad, q: f64) -> f64 {
    let ha = r.h * r.aconv;
    let s_eaf = SIGMA * r.eps * r.arad * r.f;
    let mut t = r.tinf + q / ha;
    for _ in 0..100 {
        let f = ha * (t - r.tinf) + s_eaf * (t.dpowf(4.0) - r.tinf.dpowf(4.0)) - q;
        let df = ha + 4.0 * s_eaf * t.dpowf(3.0);
        let step = f / df;
        t -= step;
        if step.abs() < 1e-12 {
            break;
        }
    }
    t
}

struct HxRun {
    n_seg: usize,
    res: SteadyResult,
    th_out: f64,
    tc_out: f64,
    eps: f64,
    eps_err: f64,
    th_out_err_k: f64,
    tc_out_err_k: f64,
    balance_err: f64,
}

pub fn generate(ctx: &Ctx) -> Result<()> {
    let mut figures: Vec<String> = vec![String::new(); 11];
    let mut write_fig = |n: usize, name: &str, svg: String| -> Result<()> {
        let file = format!("fig{:02}-{name}.svg", n);
        ctx.write_figure("thermal", &file, &svg)?;
        figures[n] = file;
        Ok(())
    };
    let style = ChartStyle::LocalStripTags;
    ctx.log("Generating thermal-network validation report…");

    // Case 1: composite plane wall
    ctx.log("Case 1 — composite plane wall");
    let w1 = Wall {
        thot: 500.0,
        tcold: 300.0,
        h1: 40.0,
        h2: 10.0,
        k1: 1.2,
        l1: 0.1,
        k2: 0.05,
        l2: 0.05,
        a: 1.0,
    };
    let r_conv1 = 1.0 / (w1.h1 * w1.a);
    let r_cond_a = w1.l1 / (w1.k1 * w1.a);
    let r_cond_b = w1.l2 / (w1.k2 * w1.a);
    let r_conv2 = 1.0 / (w1.h2 * w1.a);
    let wall_rtot = r_conv1 + r_cond_a + r_cond_b + r_conv2;
    let wall_qan = (w1.thot - w1.tcold) / wall_rtot;
    let wall_tan = [
        w1.thot - wall_qan * r_conv1,
        w1.thot - wall_qan * (r_conv1 + r_cond_a),
        w1.tcold + wall_qan * r_conv2,
    ];
    let wall_cfg = make_config(
        "composite wall",
        Parts {
            settings: None,
            nodes: vec![
                boundary("fHot", 0.0, 0.0, 1e5, w1.thot),
                boundary("fCold", 5.0, 0.0, 1e5, w1.tcold),
            ],
            solid: vec![
                solid("s1", 1.0, 0.0, 450.0),
                solid("s2", 2.0, 0.0, 400.0),
                solid("s3", 3.0, 0.0, 320.0),
            ],
            conductors: vec![
                conv("conv1", "fHot", "s1", w1.h1, w1.a),
                json!({ "id": "condA", "from": "s1", "to": "s2", "type": { "kind": "conduction", "k": w1.k1, "area": w1.a, "length": w1.l1 } }),
                json!({ "id": "condB", "from": "s2", "to": "s3", "type": { "kind": "conduction", "k": w1.k2, "area": w1.a, "length": w1.l2 } }),
                conv("conv2", "s3", "fCold", w1.h2, w1.a),
            ],
            branches: vec![dummy("fHot", "fCold")],
        },
    )?;
    let wall_res = solve_checked(&wall_cfg)?;
    let wc = wall_res.conductors.as_ref().unwrap();
    let ws = wall_res.solid_nodes.as_ref().unwrap();
    let wall_qnum = wc["condA"].heat_rate;
    let wall_tnum = [
        ws["s1"].temperature,
        ws["s2"].temperature,
        ws["s3"].temperature,
    ];
    let wall_qerr = (wall_qnum - wall_qan).abs() / wall_qan;
    let wall_terr_max_k = max_of(
        &(0..3)
            .map(|i| (wall_tnum[i] - wall_tan[i]).abs())
            .collect::<Vec<_>>(),
    );
    let wall_terr_max_rel = max_of(
        &(0..3)
            .map(|i| (wall_tnum[i] - wall_tan[i]).abs() / wall_tan[i])
            .collect::<Vec<_>>(),
    );
    let wall_qspread = max_of(
        &["conv1", "condA", "condB", "conv2"]
            .iter()
            .map(|id| (wc[*id].heat_rate - wall_qan).abs() / wall_qan)
            .collect::<Vec<_>>(),
    );
    ctx.log(format!(
        "  Q analytic={} W  solver={} W  err={}  maxΔT={} K  chain spread={}",
        fixed(wall_qan, 4),
        fixed(wall_qnum, 4),
        pct(wall_qerr, 2),
        exponential(wall_terr_max_k, 2),
        pct(wall_qspread, 2)
    ));

    // Case 2: radiation–convection equilibrium
    ctx.log("Case 2 — radiation–convection equilibrium");
    let r2 = Rad {
        tinf: 300.0,
        h: 15.0,
        aconv: 0.05,
        eps: 0.8,
        arad: 0.05,
        f: 1.0,
    };
    let rad_cfg = |q: f64| -> Result<NetworkConfig> {
        let mut s1 = solid("s1", 0.0, 1.0, 500.0);
        s1["heatInput"] = json!(q);
        make_config(
            &format!("rad-conv q={}", num(q)),
            Parts {
                settings: None,
                nodes: vec![
                    boundary("f1", 0.0, 0.0, 1e5, r2.tinf),
                    boundary("f2", 1.0, 0.0, 1e5, r2.tinf),
                ],
                solid: vec![
                    s1,
                    json!({ "id": "a1", "type": "ambient", "x": 1, "y": 1, "temperature": r2.tinf }),
                ],
                conductors: vec![
                    conv("cv", "s1", "f1", r2.h, r2.aconv),
                    json!({ "id": "rd", "from": "s1", "to": "a1", "type": { "kind": "radiation", "emissivity": r2.eps, "area": r2.arad, "viewFactor": r2.f } }),
                ],
                branches: vec![dummy("f1", "f2")],
            },
        )
    };
    let rad_qs = [100.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0];
    struct RadPoint {
        q: f64,
        tan: f64,
        tnum: f64,
        err: f64,
        balance_err: f64,
    }
    let mut rad_points = Vec::new();
    for q in rad_qs {
        let res = solve_checked(&rad_cfg(q)?)?;
        let tnum = res.solid_nodes.as_ref().unwrap()["s1"].temperature;
        let tan = rad_conv_equilibrium(&r2, q);
        let bal = r2.h * r2.aconv * (tnum - r2.tinf)
            + SIGMA * r2.eps * r2.arad * r2.f * (tnum.dpowf(4.0) - r2.tinf.dpowf(4.0))
            - q;
        rad_points.push(RadPoint {
            q,
            tan,
            tnum,
            err: (tnum - tan).abs() / tan,
            balance_err: bal.abs() / q,
        });
    }
    let rad_err_max = max_of(&rad_points.iter().map(|p| p.err).collect::<Vec<_>>());
    let rad_bal_max = max_of(&rad_points.iter().map(|p| p.balance_err).collect::<Vec<_>>());
    for p in &rad_points {
        ctx.log(format!(
            "  q={} W  T_eq analytic={} K  solver={} K  err={}",
            num(p.q),
            fixed(p.tan, 3),
            fixed(p.tnum, 3),
            pct(p.err, 2)
        ));
    }
    let rad_top = &rad_points[rad_points.len() - 1];
    let rad_frac_top =
        (SIGMA * r2.eps * r2.arad * r2.f * (rad_top.tnum.dpowf(4.0) - r2.tinf.dpowf(4.0)))
            / rad_top.q;
    let rad_bottom = &rad_points[0];
    let rad_frac_bottom =
        (SIGMA * r2.eps * r2.arad * r2.f * (rad_bottom.tnum.dpowf(4.0) - r2.tinf.dpowf(4.0)))
            / rad_bottom.q;

    // Case 3: lumped capacitance
    ctx.log("Case 3 — lumped-capacitance transient");
    let (l3_m, l3_cp, l3_h, l3_a, l3_t0, l3_tinf) = (1.0, 500.0, 10.0, 1.0, 400.0, 300.0);
    let tau = (l3_m * l3_cp) / (l3_h * l3_a);
    let lumped_end = 3.0 * tau;
    let lumped_analytic = |t: f64| l3_tinf + (l3_t0 - l3_tinf) * (-t / tau).dexp();
    let lumped_cfg = |dt: f64| -> Result<NetworkConfig> {
        let mut s = solid("s1", 1.0, 1.0, l3_t0);
        s["mass"] = json!(l3_m);
        s["cp"] = json!(l3_cp);
        make_config(
            &format!("lumped dt={}", num(dt)),
            Parts {
                settings: Some(
                    json!({ "mode": "transient", "dt": dt, "endTime": lumped_end, "tolerance": 1e-9, "maxIterations": 200, "relaxation": 0.9 }),
                ),
                nodes: vec![
                    boundary("f1", 0.0, 0.0, 1e5, l3_tinf),
                    boundary("f2", 1.0, 0.0, 1e5, l3_tinf),
                ],
                solid: vec![s],
                conductors: vec![conv("c1", "s1", "f1", l3_h, l3_a)],
                branches: vec![dummy("f1", "f2")],
            },
        )
    };
    let lumped_dt1 = tau / 25.0;
    let lumped_dt2 = tau / 100.0;
    let lumped_res1 = solve_transient_checked(&lumped_cfg(lumped_dt1)?)?;
    let lumped_res2 = solve_transient_checked(&lumped_cfg(lumped_dt2)?)?;
    let s1t = |r: &TransientResult| r.solid_nodes.as_ref().unwrap()["s1"].temperature.clone();
    let (tr1, tr2) = (s1t(&lumped_res1), s1t(&lumped_res2));
    let lumped_err_at = |tr: &[f64], dt: f64, t: f64| -> f64 {
        let idx = (t / dt).round() as usize;
        (tr[idx] - lumped_analytic(t)).abs()
    };
    let err_tau1 = lumped_err_at(&tr1, lumped_dt1, tau);
    let err3_tau1 = lumped_err_at(&tr1, lumped_dt1, 3.0 * tau);
    let _err_tau2 = lumped_err_at(&tr2, lumped_dt2, tau);
    let err3_tau2 = lumped_err_at(&tr2, lumped_dt2, 3.0 * tau);
    let lumped_ratio = err3_tau1 / err3_tau2;
    let lumped_span = l3_t0 - l3_tinf;
    let lumped_max_err = |tr: &[f64], dt: f64| -> f64 {
        let mut worst: f64 = 0.0;
        for (i, v) in tr.iter().enumerate() {
            worst = worst.max((v - lumped_analytic(i as f64 * dt)).abs() / lumped_span);
        }
        worst
    };
    let lumped_max1 = lumped_max_err(&tr1, lumped_dt1);
    let lumped_max2 = lumped_max_err(&tr2, lumped_dt2);
    ctx.log(format!(
        "  τ={} s  max1={} max2={}",
        num(tau),
        pct(lumped_max1, 2),
        pct(lumped_max2, 2)
    ));

    // Case 4: heated pipe with constant wall temperature
    ctx.log("Case 4 — heated pipe, constant wall temperature");
    let (hp_n, hp_lseg, hp_d, hp_rough, hp_tin, hp_twall, hp_ua_seg, hp_pin, hp_pout) = (
        10usize, 0.2, 0.02, 1e-5, 300.0, 350.0, 250.0, 200000.0, 180000.0,
    );
    let (hp_orifice_area, hp_orifice_cd) = (1e-4, 0.6);
    let hp_ltot = hp_n as f64 * hp_lseg;
    let hp_ua_tot = hp_n as f64 * hp_ua_seg;
    let hp_cfg = {
        let mut nodes = vec![boundary("n0", 0.0, 0.0, hp_pin, hp_tin)];
        let mut branches = Vec::new();
        for i in 1..=hp_n {
            nodes.push(internal(
                &format!("n{i}"),
                i as f64,
                0.0,
                hp_pin - ((hp_pin - hp_pout) * i as f64) / (hp_n as f64 + 1.0),
                hp_tin,
            ));
            branches.push(branch(
                &format!("hp{i}"),
                &format!("n{}", i - 1),
                &format!("n{i}"),
                json!({ "type": "heatedPipe", "length": hp_lseg, "diameter": hp_d, "roughness": hp_rough, "ua": hp_ua_seg, "wallTemperature": hp_twall }),
            ));
        }
        nodes.push(boundary("amb", hp_n as f64 + 1.0, 0.0, hp_pout, hp_tin));
        branches.push(branch(
            "orf",
            &format!("n{hp_n}"),
            "amb",
            json!({ "type": "orifice", "area": hp_orifice_area, "cd": hp_orifice_cd }),
        ));
        make_config(
            "heated pipe string",
            Parts {
                settings: None,
                nodes,
                solid: vec![],
                conductors: vec![],
                branches,
            },
        )?
    };
    let hp_res = solve_checked(&hp_cfg)?;
    let hp_mdot = hp_res.branches["hp1"].mdot;
    let hp_ntu_seg = hp_ua_seg / (hp_mdot * CP_WATER);
    let hp_ntu_tot = hp_n as f64 * hp_ntu_seg;
    let hp_analytic_at = |x: f64| {
        hp_twall - (hp_twall - hp_tin) * ((-hp_ua_tot * x) / (hp_mdot * CP_WATER * hp_ltot)).dexp()
    };
    let mut hp_stations: Vec<(f64, f64, f64)> = Vec::new();
    for i in 1..=hp_n {
        let x = i as f64 * hp_lseg;
        hp_stations.push((
            x,
            hp_analytic_at(x),
            hp_res.nodes[format!("n{i}").as_str()].temperature,
        ));
    }
    let hp_err_max_rel = max_of(
        &hp_stations
            .iter()
            .map(|s| (s.2 - s.1).abs() / s.1)
            .collect::<Vec<_>>(),
    );
    let hp_outlet = hp_stations[hp_stations.len() - 1];
    let hp_outlet_err_k = (hp_outlet.2 - hp_outlet.1).abs();
    let hp_eps_tot = 1.0 - (-hp_ntu_tot).dexp();
    ctx.log(format!(
        "  mdot={} kg/s  NTU_total={}  maxErr={}",
        fixed(hp_mdot, 5),
        fixed(hp_ntu_tot, 3),
        pct(hp_err_max_rel, 2)
    ));

    // Case 5: counterflow heat exchanger
    ctx.log("Case 5 — counterflow heat exchanger");
    let hx = Hx {
        th_in: 400.0,
        tc_in: 300.0,
        mdot_h: 0.2,
        mdot_c: 0.3,
        h: 500.0,
        atot: 5.0,
    };
    let hx_ch = hx.mdot_h * CP_WATER;
    let hx_cc = hx.mdot_c * CP_WATER;
    let hx_cmin = f64::min(hx_ch, hx_cc);
    let hx_cmax = f64::max(hx_ch, hx_cc);
    let hx_cr = hx_cmin / hx_cmax;
    let hx_ua = (hx.h * hx.atot) / 2.0;
    let hx_ntu = hx_ua / hx_cmin;
    let hx_eps_an =
        (1.0 - (-hx_ntu * (1.0 - hx_cr)).dexp()) / (1.0 - hx_cr * (-hx_ntu * (1.0 - hx_cr)).dexp());
    let hx_dtmax = hx.th_in - hx.tc_in;
    let hx_duty_an = hx_eps_an * hx_cmin * hx_dtmax;
    let hx_th_out_an = hx.th_in - hx_duty_an / hx_ch;
    let hx_tc_out_an = hx.tc_in + hx_duty_an / hx_cc;
    let hx_profiles = |x: f64| -> (f64, f64) {
        let a = hx_ua * (1.0 / hx_ch - 1.0 / hx_cc);
        let d0 = hx.th_in - hx_tc_out_an;
        let th = hx.th_in - ((hx_ua / hx_ch) * d0 * (1.0 - (-a * x).dexp())) / a;
        (th, th - d0 * (-a * x).dexp())
    };
    {
        let end = hx_profiles(1.0);
        let c1 = (end.0 - hx_th_out_an).abs();
        let c2 = (end.1 - hx.tc_in).abs();
        if c1 > 1e-9 || c2 > 1e-9 {
            return Err(Error::Network(format!(
                "HX profile cross-check failed: ΔTh={c1}, ΔTc={c2}"
            )));
        }
    }
    let build_hx = |n_seg: usize| -> Result<NetworkConfig> {
        let aseg = hx.atot / n_seg as f64;
        let mut nodes = vec![
            boundary("h_in", 0.0, 0.0, 1e5, hx.th_in),
            boundary("h_out", n_seg as f64 + 1.0, 0.0, 1e5, hx.th_in),
            boundary("c_in", n_seg as f64 + 1.0, 2.0, 1e5, hx.tc_in),
            boundary("c_out", 0.0, 2.0, 1e5, hx.tc_in),
        ];
        let (mut solids, mut conductors, mut branches) = (Vec::new(), Vec::new(), Vec::new());
        for i in 1..=n_seg {
            nodes.push(internal(&format!("h{i}"), i as f64, 0.0, 1e5, hx.th_in));
            nodes.push(internal(&format!("c{i}"), i as f64, 2.0, 1e5, hx.tc_in));
            solids.push(solid(
                &format!("w{i}"),
                i as f64,
                1.0,
                (hx.th_in + hx.tc_in) / 2.0,
            ));
            conductors.push(conv(
                &format!("hw{i}"),
                &format!("h{i}"),
                &format!("w{i}"),
                hx.h,
                aseg,
            ));
            conductors.push(conv(
                &format!("cw{i}"),
                &format!("w{i}"),
                &format!("c{i}"),
                hx.h,
                aseg,
            ));
        }
        for i in 0..=n_seg {
            let from = if i == 0 {
                "h_in".to_string()
            } else {
                format!("h{i}")
            };
            let to = if i == n_seg {
                "h_out".to_string()
            } else {
                format!("h{}", i + 1)
            };
            branches.push(flow_src(&format!("hb{}", i + 1), &from, &to, hx.mdot_h));
        }
        branches.push(flow_src("cb1", "c_in", &format!("c{n_seg}"), hx.mdot_c));
        for i in (2..=n_seg).rev() {
            branches.push(flow_src(
                &format!("cb{}", n_seg - i + 2),
                &format!("c{i}"),
                &format!("c{}", i - 1),
                hx.mdot_c,
            ));
        }
        branches.push(flow_src(
            &format!("cb{}", n_seg + 1),
            "c1",
            "c_out",
            hx.mdot_c,
        ));
        make_config(
            &format!("counterflow HX N={n_seg}"),
            Parts {
                settings: None,
                nodes,
                solid: solids,
                conductors,
                branches,
            },
        )
    };
    let run_hx = |n_seg: usize| -> Result<HxRun> {
        let res = solve_checked(&build_hx(n_seg)?)?;
        let th_out = res.nodes[format!("h{n_seg}").as_str()].temperature;
        let tc_out = res.nodes["c1"].temperature;
        let duty_hot = hx_ch * (hx.th_in - th_out);
        let duty_cold = hx_cc * (tc_out - hx.tc_in);
        let duty = (duty_hot + duty_cold) / 2.0;
        let eps = duty / (hx_cmin * hx_dtmax);
        Ok(HxRun {
            n_seg,
            res,
            th_out,
            tc_out,
            eps,
            eps_err: (eps - hx_eps_an).abs() / hx_eps_an,
            th_out_err_k: (th_out - hx_th_out_an).abs(),
            tc_out_err_k: (tc_out - hx_tc_out_an).abs(),
            balance_err: (duty_hot - duty_cold).abs() / duty,
        })
    };
    let hx_sweep_ns = [2usize, 3, 5, 8, 12, 16, 20, 28];
    let mut hx_runs = Vec::new();
    for n in hx_sweep_ns {
        hx_runs.push(run_hx(n)?);
    }
    let hx_main_idx = hx_runs.len() - 2;
    if hx_runs[hx_main_idx].n_seg != 20 {
        return Err(Error::Network("expected N=20 flagship run".into()));
    }
    for r in &hx_runs {
        ctx.log(format!(
            "  N={:>2}  ε={} (analytic {}, err={})  Th_out err={} K  Tc_out err={} K  balance={}",
            r.n_seg,
            fixed(r.eps, 4),
            fixed(hx_eps_an, 4),
            pct(r.eps_err, 2),
            fixed(r.th_out_err_k, 3),
            fixed(r.tc_out_err_k, 3),
            pct(r.balance_err, 2)
        ));
    }
    let hx_main = &hx_runs[hx_main_idx];
    let (mut hx_hot_pts, mut hx_cold_pts): (Vec<(f64, f64, f64)>, Vec<(f64, f64, f64)>) =
        (vec![], vec![]);
    for i in 1..=hx_main.n_seg {
        let xh = i as f64 / hx_main.n_seg as f64;
        let xc = (i - 1) as f64 / hx_main.n_seg as f64;
        hx_hot_pts.push((
            xh,
            hx_main.res.nodes[format!("h{i}").as_str()].temperature,
            hx_profiles(xh).0,
        ));
        hx_cold_pts.push((
            xc,
            hx_main.res.nodes[format!("c{i}").as_str()].temperature,
            hx_profiles(xc).1,
        ));
    }
    let hx_profile_dev_k = max_of(
        &hx_hot_pts
            .iter()
            .chain(&hx_cold_pts)
            .map(|p| (p.1 - p.2).abs())
            .collect::<Vec<_>>(),
    );
    ctx.log(format!(
        "  N=20 profiles: max axial deviation {} K over both streams",
        fixed(hx_profile_dev_k, 3)
    ));

    // Case 6: Anzelius–Schumann conjugate chilldown
    ctx.log("Case 6 — Anzelius–Schumann conjugate chilldown");
    let sch_bs = [0.94, 4.0];
    let sch_ns = [10usize, 20, 40];
    let sch_dts = [2.0, 1.0, 0.5, 0.25, 0.125, 0.0625, 0.03125];
    let sch_dt_fine = sch_dts[sch_dts.len() - 1];
    let sch_n_fine = sch_ns[sch_ns.len() - 1];
    let mut sch_runs: HashMap<String, SchumannRun> = HashMap::new();
    let mut sch_order_keys: Vec<String> = Vec::new();
    let sch_key = |b: f64, n: usize, dt: f64| format!("{}|{}|{}", num(b), n, num(dt));
    let sch_t0 = std::time::Instant::now();
    for b in sch_bs {
        for n in sch_ns {
            for dt in sch_dts {
                let r = run_schumann_case(&solve_transient_fn, &SchumannSpec::new(n, dt, b))?;
                if !r.converged || r.stalled_steps > 0 {
                    return Err(Error::Network(format!(
                        "Schumann b={} N={} dt={}: converged={}, stalled steps={}",
                        num(b),
                        n,
                        num(dt),
                        r.converged,
                        r.stalled_steps
                    )));
                }
                let k = sch_key(b, n, dt);
                sch_order_keys.push(k.clone());
                sch_runs.insert(k, r);
            }
        }
    }
    let sch_sweep_seconds = sch_t0.elapsed().as_secs_f64();
    let sch_run = |b: f64, n: usize, dt: f64| -> &SchumannRun { &sch_runs[&sch_key(b, n, dt)] };
    let sch_err = |b: f64, n: usize, dt: f64| sch_run(b, n, dt).max_error;
    struct Orders {
        joint_a: Vec<f64>,
        joint_b: Vec<f64>,
        spatial: Vec<f64>,
        temporal: Vec<f64>,
    }
    let sch_orders = |b: f64| -> Orders {
        let joint = |pairs: &[(usize, f64)]| -> Vec<f64> {
            observed_orders(
                &pairs
                    .iter()
                    .map(|(n, dt)| (1.0 / *n as f64, sch_err(b, *n, *dt)))
                    .collect::<Vec<_>>(),
            )
        };
        Orders {
            joint_a: joint(&[(10, 1.0), (20, 0.5), (40, 0.25)]),
            joint_b: joint(&[(10, 0.5), (20, 0.25), (40, 0.125)]),
            spatial: observed_orders(
                &sch_ns
                    .iter()
                    .map(|n| (1.0 / *n as f64, sch_err(b, *n, sch_dt_fine)))
                    .collect::<Vec<_>>(),
            ),
            temporal: observed_orders(
                &sch_dts
                    .iter()
                    .map(|dt| (*dt, sch_err(b, sch_n_fine, *dt)))
                    .collect::<Vec<_>>(),
            ),
        }
    };
    let ord_for = |b: f64| if b == 0.94 { 0 } else { 1 };
    let sch_ord: Vec<Orders> = sch_bs.iter().map(|b| sch_orders(*b)).collect();
    let sch_par: Vec<SchumannDerived> = sch_bs
        .iter()
        .map(|b| schumann_parameters(&SchumannSpec::new(10, 1.0, *b)))
        .collect();
    let sch_all: Vec<&SchumannRun> = sch_order_keys.iter().map(|k| &sch_runs[k]).collect();
    let sch_energy_max = max_of(&sch_all.iter().map(|r| r.energy_closure).collect::<Vec<_>>());
    let sch_stalled_total: usize = sch_all.iter().map(|r| r.stalled_steps).sum();
    let sch_gate_err: Vec<f64> = sch_bs.iter().map(|b| sch_err(*b, 20, 0.25)).collect();
    for b in sch_bs {
        let o = &sch_ord[ord_for(b)];
        ctx.log(format!(
            "  b={}: N=40,dt={} err={}  joint orders: {} / {}  spatial: {}",
            num(b),
            num(sch_dt_fine),
            sci(sch_err(b, 40, sch_dt_fine)),
            join(o.joint_a.iter().map(|x| ord(*x)), ", "),
            join(o.joint_b.iter().map(|x| ord(*x)), ", "),
            join(o.spatial.iter().map(|x| ord(*x)), ", ")
        ));
    }
    ctx.log(format!(
        "  sweep: {} solves in {} s, stalled steps {}, worst energy closure {}",
        sch_all.len(),
        fixed(sch_sweep_seconds, 1),
        sch_stalled_total,
        exponential(sch_energy_max, 1)
    ));

    // Schematic figures
    {
        let (w, h, y_top, wall_h, x_a, w_a, w_b) = (720.0, 290.0, 90.0, 150.0, 250.0, 140.0, 70.0);
        let yc = y_top + wall_h / 2.0;
        let s: Vec<String> = vec![
            num(w),
            num(h),
            num(w / 2.0),
            num(x_a),
            num(y_top),
            num(w_a),
            num(wall_h),
            num(x_a + w_a),
            num(w_b),
            num(x_a + w_a / 2.0),
            num(yc - 8.0),
            num(yc + 10.0),
            num(w1.k1),
            num(yc + 28.0),
            num(w1.l1),
            num(x_a + w_a + w_b / 2.0),
            num(w1.k2),
            num(w1.l2),
            num(x_a - 90.0),
            num(yc - 26.0),
            num(w1.thot),
            num(w1.h1),
            num(x_a + w_a + w_b + 92.0),
            num(w1.tcold),
            num(w1.h2),
            num(x_a - 50.0),
            num(yc + 44.0),
            num(x_a - 8.0),
            num(x_a - 20.0),
            num(yc + 38.0),
            num(yc + 50.0),
            num(x_a + w_a + w_b + 8.0),
            num(x_a + w_a + w_b + 50.0),
            num(x_a + w_a + w_b + 38.0),
            num(x_a + (w_a + w_b) / 2.0),
            num(y_top + wall_h + 30.0),
            num(y_top - 12.0),
            num(x_a + w_a + w_b),
            num(y_top - 20.0),
        ];
        write_fig(1, "composite-wall-schematic", render(T0, &s))?;
    }
    {
        let (w, h, x0, ch_w, ch_h, y_hot, y_cold) = (720.0, 296.0, 110.0, 480.0, 42.0, 90.0, 210.0);
        let y_wall = (y_hot + ch_h + y_cold) / 2.0;
        let n_show = 6;
        let mut cells: Vec<String> = Vec::new();
        for i in 0..n_show {
            let cx = x0 + ((i as f64 + 0.5) * ch_w) / n_show as f64;
            cells.push(format!(
                "<rect x=\"{}\" y=\"{}\" width=\"14\" height=\"14\" fill=\"#eee\" stroke=\"#333\" stroke-width=\"1.2\"/>",
                num(cx - 7.0), num(y_wall - 7.0)
            ));
            cells.push(format!(
                "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"#888\" stroke-width=\"1.2\" stroke-dasharray=\"4 3\"/>",
                num(cx), num(y_hot + ch_h), num(cx), num(y_wall - 7.0)
            ));
            cells.push(format!(
                "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"#888\" stroke-width=\"1.2\" stroke-dasharray=\"4 3\"/>",
                num(cx), num(y_wall + 7.0), num(cx), num(y_cold)
            ));
        }
        let s: Vec<String> = vec![
            num(w),
            num(h),
            num(w / 2.0),
            num(x0),
            num(y_hot),
            num(ch_w),
            num(ch_h),
            num(y_cold),
            cells.join("\n"),
            num(x0 - 62.0),
            num(y_hot + ch_h / 2.0),
            num(x0 - 8.0),
            num(x0 - 20.0),
            num(y_hot + ch_h / 2.0 - 6.0),
            num(y_hot + ch_h / 2.0 + 6.0),
            num(x0 + ch_w + 8.0),
            num(x0 + ch_w + 62.0),
            num(x0 + ch_w + 50.0),
            num(y_cold + ch_h / 2.0),
            num(x0 + ch_w + 20.0),
            num(y_cold + ch_h / 2.0 - 6.0),
            num(y_cold + ch_h / 2.0 + 6.0),
            num(x0 - 50.0),
            num(x0 - 12.0),
            num(y_hot - 10.0),
            num(hx.mdot_h),
            num(hx.th_in),
            num(x0 + ch_w + 12.0),
            num(y_cold + ch_h + 24.0),
            num(hx.mdot_c),
            num(hx.tc_in),
            num(x0 + ch_w / 2.0),
            num(y_wall + 34.0),
            num(hx.h),
            num(hx.atot),
        ];
        write_fig(2, "hx-schematic", render(T1, &s))?;
    }

    // Result figures
    let to_cm = |m: f64| m * 100.0;
    write_fig(
        3,
        "composite-wall-profile",
        LineChart::new(
            "Composite wall: temperature through the wall",
            "Position x [cm] (0 = hot surface)",
            "Temperature [K]",
            vec![
                Series::line(
                    &format!("Hot fluid T∞₁ = {} K", num(w1.thot)),
                    vec![(-4.0, w1.thot), (0.0, w1.thot)],
                    C_RED,
                )
                .dash("6 4"),
                Series::line(
                    "Analytic (series resistances)",
                    vec![
                        (0.0, wall_tan[0]),
                        (to_cm(w1.l1), wall_tan[1]),
                        (to_cm(w1.l1 + w1.l2), wall_tan[2]),
                    ],
                    C_ANALYTIC,
                ),
                Series::markers(
                    "Solver solid nodes",
                    vec![
                        (0.0, wall_tnum[0]),
                        (to_cm(w1.l1), wall_tnum[1]),
                        (to_cm(w1.l1 + w1.l2), wall_tnum[2]),
                    ],
                    C_BLUE,
                )
                .marker(MarkerShape::Circle),
                Series::line(
                    &format!("Cold fluid T∞₂ = {} K", num(w1.tcold)),
                    vec![
                        (to_cm(w1.l1 + w1.l2), w1.tcold),
                        (to_cm(w1.l1 + w1.l2) + 4.0, w1.tcold),
                    ],
                    C_BLUE,
                )
                .dash("6 4"),
            ],
        )
        .legend(Legend::BottomLeft)
        .style(style)
        .render(),
    )?;
    let mut rad_dense = Vec::new();
    let mut q = 50.0;
    while q <= 4200.0 {
        rad_dense.push((q, rad_conv_equilibrium(&r2, q)));
        q += 25.0;
    }
    write_fig(
        4,
        "radiation-convection-equilibrium",
        LineChart::new(
            "Radiation–convection equilibrium: T<tspan font-size=\"11\" dy=\"4\">eq</tspan><tspan dy=\"-4\"> vs heat input</tspan>",
            "Heat input q [W]",
            "Equilibrium temperature [K]",
            vec![
                Series::line("Newton root-solve of the balance", rad_dense, C_ANALYTIC),
                Series::markers("Solver (steady solid node)", rad_points.iter().map(|p| (p.q, p.tnum)).collect(), C_RED)
                    .marker(MarkerShape::Square),
            ],
        )
        .legend(Legend::BottomRight)
        .style(style)
        .render(),
    )?;
    let mut lumped_dense = Vec::new();
    let mut t = 0.0;
    while t <= lumped_end + 1e-9 {
        lumped_dense.push((t, lumped_analytic(t)));
        t += lumped_end / 240.0;
    }
    let subsample = |tr: &[f64], dt: f64, every: usize| -> Vec<(f64, f64)> {
        let mut pts = Vec::new();
        let mut i = 0;
        while i < tr.len() {
            pts.push((i as f64 * dt, tr[i]));
            i += every;
        }
        pts
    };
    write_fig(
        5,
        "lumped-transient",
        LineChart::new(
            "Lumped-capacitance cooldown: T(t), backward Euler vs exponential",
            "Time t [s]",
            "Solid temperature [K]",
            vec![
                Series::line("Analytic T∞ + (T₀−T∞)e^(−t/τ)", lumped_dense, C_ANALYTIC),
                Series::markers(
                    &format!("Numerical, dt = τ/25 = {} s", num(lumped_dt1)),
                    subsample(&tr1, lumped_dt1, 3),
                    C_RED,
                )
                .marker(MarkerShape::Square),
                Series::markers(
                    &format!("Numerical, dt = τ/100 = {} s", num(lumped_dt2)),
                    subsample(&tr2, lumped_dt2, 12),
                    C_BLUE,
                )
                .marker(MarkerShape::Circle),
            ],
        )
        .legend(Legend::TopRight)
        .style(style)
        .render(),
    )?;
    let mut hp_dense = Vec::new();
    let mut x = 0.0;
    while x <= hp_ltot + 1e-9 {
        hp_dense.push((x, hp_analytic_at(x)));
        x += hp_ltot / 200.0;
    }
    let mut hp_num = vec![(0.0, hp_tin)];
    hp_num.extend(hp_stations.iter().map(|s| (s.0, s.2)));
    write_fig(
        6,
        "heated-pipe-profile",
        LineChart::new(
            "Heated pipe: axial fluid temperature, constant wall temperature",
            "Axial distance x [m]",
            "Fluid temperature [K]",
            vec![
                Series::line(
                    &format!("Wall T<tspan font-size=\"8.5\" dy=\"3\">w</tspan><tspan dy=\"-3\"> = {} K</tspan>", num(hp_twall)),
                    vec![(0.0, hp_twall), (hp_ltot, hp_twall)],
                    C_ORANGE,
                )
                .dash("6 4"),
                Series::line("Analytic exponential approach", hp_dense, C_ANALYTIC),
                Series::markers(&format!("Numerical, {} segments", hp_n), hp_num, C_BLUE).marker(MarkerShape::Circle),
            ],
        )
        .legend(Legend::BottomRight)
        .style(style)
        .render(),
    )?;
    let (mut hx_dense_hot, mut hx_dense_cold) = (Vec::new(), Vec::new());
    let mut x = 0.0;
    while x <= 1.0 + 1e-9 {
        let p = hx_profiles(x);
        hx_dense_hot.push((x, p.0));
        hx_dense_cold.push((x, p.1));
        x += 1.0 / 200.0;
    }
    let mut hot_num = vec![(0.0, hx.th_in)];
    hot_num.extend(hx_hot_pts.iter().map(|p| (p.0, p.1)));
    let mut cold_num: Vec<(f64, f64)> = hx_cold_pts.iter().map(|p| (p.0, p.1)).collect();
    cold_num.push((1.0, hx.tc_in));
    write_fig(
        7,
        "hx-profiles",
        LineChart::new(
            &format!(
                "Counterflow HX: axial temperature profiles (N = {} segments)",
                hx_main.n_seg
            ),
            "Normalized position x/L (hot flows left → right)",
            "Temperature [K]",
            vec![
                Series::line("Hot stream — analytic", hx_dense_hot, C_ANALYTIC),
                Series::markers("Hot stream — numerical", hot_num, C_RED)
                    .marker(MarkerShape::Circle),
                Series::line("Cold stream — analytic", hx_dense_cold, C_ANALYTIC).dash("7 4"),
                Series::markers("Cold stream — numerical", cold_num, C_BLUE)
                    .marker(MarkerShape::Square),
            ],
        )
        .legend(Legend::TopRight)
        .style(style)
        .render(),
    )?;
    write_fig(
        8,
        "hx-segmentation",
        LineChart::new(
            "Counterflow HX: effectiveness vs segment count (UA fixed)",
            "Number of wall segments N",
            "Effectiveness ε",
            vec![
                Series::line(
                    &format!("ε–NTU closed form ({})", fixed(hx_eps_an, 4)),
                    vec![
                        (hx_sweep_ns[0] as f64, hx_eps_an),
                        (hx_sweep_ns[hx_sweep_ns.len() - 1] as f64, hx_eps_an),
                    ],
                    C_ANALYTIC,
                )
                .dash("7 4"),
                {
                    let mut s = Series::new(
                        "Numerical (segmented wall model)",
                        hx_runs.iter().map(|r| (r.n_seg as f64, r.eps)).collect(),
                        C_GREEN,
                        Mode::Both,
                    );
                    s.marker = Some(MarkerShape::Triangle);
                    s
                },
            ],
        )
        .legend(Legend::BottomRight)
        .y_pad(0.15)
        .style(style)
        .render(),
    )?;
    let sch_colors = [C_BLUE, C_RED, C_GREEN];
    let sch_markers = [
        MarkerShape::Circle,
        MarkerShape::Square,
        MarkerShape::Triangle,
    ];
    let schumann_figure = |b: f64| -> Result<String> {
        let run = sch_run(b, sch_n_fine, sch_dt_fine);
        let p = &sch_par[ord_for(b)].closed_form;
        let t_end = run.times[run.times.len() - 1];
        let mut dense = Vec::new();
        let mut t = 0.0;
        while t <= t_end + 1e-9 {
            dense.push(t);
            t += 0.5;
        }
        let every = (5.0 / sch_dt_fine).round() as usize;
        let mut series = Vec::new();
        for (i, st) in run.stations.iter().enumerate() {
            let mut pts = Vec::new();
            for t in &dense {
                pts.push((*t, schumann_wall_temperature(p, st.z, *t)?));
            }
            series.push(Series::line(
                &format!("z = {} cm, closed form", fixed(st.z * 100.0, 2)),
                pts,
                sch_colors[i],
            ));
        }
        for (i, st) in run.stations.iter().enumerate() {
            series.push(
                Series::markers(
                    &format!("z = {} cm, OpenFLUME", fixed(st.z * 100.0, 2)),
                    run.times
                        .iter()
                        .enumerate()
                        .filter(|(k, _)| k % every == 0)
                        .map(|(k, t)| (*t, st.numeric[k]))
                        .collect(),
                    sch_colors[i],
                )
                .marker(sch_markers[i]),
            );
        }
        Ok(LineChart::new(
            &format!(
                "Anzelius–Schumann chilldown: wall temperature (b = {} 1/m)",
                num(b)
            ),
            "Time [s]",
            "Wall temperature [K]",
            series,
        )
        .legend(Legend::TopRight)
        .style(style)
        .render())
    };
    write_fig(9, "schumann-wall-b0.94", schumann_figure(0.94)?)?;
    write_fig(10, "schumann-wall-b4", schumann_figure(4.0)?)?;

    // Report
    let fig = |n: usize, caption: &str| {
        format!(
            "![Figure {n}](figures/thermal/{})\n\n*Figure {n}. {caption}*",
            figures[n]
        )
    };
    let rad_rows = join(
        rad_points.iter().map(|p| {
            format!(
                "| {} | {} | {} | {} |",
                num(p.q),
                fmt_k(p.tan, 3),
                fmt_k(p.tnum, 3),
                pct(p.err, 2)
            )
        }),
        "\n",
    );
    let hx_rows = join(
        hx_runs.iter().map(|r| {
            format!(
                "| {} | {} | {} | {} | {} | {} |",
                r.n_seg,
                fixed(r.eps, 4),
                pct(r.eps_err, 2),
                fmt_k(r.th_out, 2),
                fmt_k(r.tc_out, 2),
                pct(r.balance_err, 2)
            )
        }),
        "\n",
    );
    let sch_err_table = |b: f64| -> String {
        let mut lines = vec![
            format!(
                "| N \\ Δt [s] | {} |",
                join(sch_dts.iter().map(|d| num(*d)), " | ")
            ),
            format!(
                "| {} |",
                join(std::iter::repeat("---").take(1 + sch_dts.len()), " | ")
            ),
        ];
        for n in sch_ns {
            lines.push(format!(
                "| {} | {} |",
                n,
                join(sch_dts.iter().map(|dt| sci(sch_err(b, n, *dt))), " | ")
            ));
        }
        lines.join("\n")
    };
    let sch_order_rows = join(
        sch_bs.iter().map(|b| {
            let o = &sch_ord[ord_for(*b)];
            let j = |v: &[f64]| join(v.iter().map(|x| ord(*x)), ", ");
            format!(
                "| {} | {} | {} | {} | {} |",
                num(*b),
                j(&o.joint_a),
                j(&o.joint_b),
                j(&o.spatial),
                j(&o.temporal)
            )
        }),
        "\n",
    );
    let sch_station_rows = join(
        sch_bs.iter().flat_map(|b| {
            sch_run(*b, sch_n_fine, sch_dt_fine)
                .stations
                .iter()
                .map(|st| {
                    format!(
                        "| {} | {} | {} | {} |",
                        num(*b),
                        fixed(st.z * 100.0, 2),
                        sci(st.max_error),
                        sci(st.rms_error)
                    )
                })
                .collect::<Vec<_>>()
        }),
        "\n",
    );
    let g = SCHUMANN_GEOMETRY;
    let sp = SCHUMANN_PROPERTIES;
    let par = |b: f64| &sch_par[ord_for(b)];
    let sch_param_rows = {
        let rows: Vec<(&str, Box<dyn Fn(f64) -> String>)> = vec![
            ("a = hP/(ρ_w c_w A_w) [1/s]", Box::new(|b| num(par(b).a))),
            ("b = hP/(ṁ c_f) [1/m]", Box::new(|b| num(b))),
            (
                "film coefficient h [W/m²K]",
                Box::new(|b| fixed(par(b).h, 1)),
            ),
            ("mass flow ṁ [kg/s]", Box::new(|b| sci(par(b).mdot))),
            ("fluid velocity u [m/s]", Box::new(|b| fixed(par(b).u, 2))),
            (
                "transit time L/u [s]",
                Box::new(|b| fixed(g.l / par(b).u, 2)),
            ),
            ("total NTU, bL", Box::new(|b| fixed(b * g.l, 2))),
        ];
        join(
            rows.iter()
                .map(|(name, f)| format!("| {name} | {} | {} |", f(0.94), f(4.0))),
            "\n",
        )
    };
    let sch_aw = (PI / 4.0) * (g.od.dpowf(2.0) - g.id.dpowf(2.0));
    let sch_af = (PI / 4.0) * g.id.dpowf(2.0);
    let sch_cap_ratio = (sp.rho_f * sch_af * sp.c_f) / (sp.rho_w * sch_aw * sp.c_w);
    let mut sch_joint_all: Vec<f64> = Vec::new();
    let mut sch_spatial_all: Vec<f64> = Vec::new();
    for o in &sch_ord {
        sch_joint_all.extend(&o.joint_a);
        sch_joint_all.extend(&o.joint_b);
        sch_spatial_all.extend(&o.spatial);
    }
    let sch_sta = join(
        SCHUMANN_STATIONS_M.iter().map(|z| fixed(z * 100.0, 2)),
        ", ",
    );
    let radq0 = rad_qs[0];
    let radq1 = rad_qs[rad_qs.len() - 1];
    let slots: Vec<String> = vec![
        pct(wall_qerr, 2),                                              // 0
        pct(rad_err_max, 2),                                            // 1
        pct(lumped_max2, 2),                                            // 2
        fixed(lumped_ratio, 2),                                         // 3
        pct(hp_err_max_rel, 2),                                         // 4
        hx_main.n_seg.to_string(),                                      // 5
        pct(hx_main.eps_err, 2),                                        // 6
        fmt_k(f64::max(hx_main.th_out_err_k, hx_main.tc_out_err_k), 3), // 7
        sci(sch_err(0.94, sch_n_fine, sch_dt_fine)),                    // 8
        sci(sch_err(4.0, sch_n_fine, sch_dt_fine)),                     // 9
        sch_n_fine.to_string(),                                         // 10
        num(sch_dt_fine),                                               // 11
        ord(sch_ord[0].joint_a[1]),                                     // 12
        ord(sch_ord[1].joint_a[1]),                                     // 13
        hp_n.to_string(),                                               // 14
        num(w1.thot),                                                   // 15
        num(w1.h1),                                                     // 16
        num(to_cm(w1.l1)),                                              // 17
        num(w1.k1),                                                     // 18
        num(to_cm(w1.l2)),                                              // 19
        num(w1.k2),                                                     // 20
        num(w1.tcold),                                                  // 21
        num(w1.h2),                                                     // 22
        num(w1.a),                                                      // 23
        fig(
            1,
            "Composite wall: three solid nodes (surfaces and interface), two conduction and two convection conductors between two fluid boundary nodes.",
        ), // 24
        num(hx.mdot_h),                                                 // 25
        num(hx.th_in),                                                  // 26
        num(hx.mdot_c),                                                 // 27
        num(hx.tc_in),                                                  // 28
        num(hx.h),                                                      // 29
        num(hx.atot),                                                   // 30
        fixed(hx_ua, 0),                                                // 31
        fixed(hx_cr, 4),                                                // 32
        fig(
            2,
            "Counterflow heat exchanger: per-segment wall solid nodes with convection conductors to both streams, mirroring GFSSP Example 5.",
        ), // 33
        fixed(to_cm(g.l), 2),                                           // 34
        num(sp.tw0),                                                    // 35
        num(sp.tf0),                                                    // 36
        num(sp.rho_f),                                                  // 37
        num(sp.c_f),                                                    // 38
        num(sp.rho_w),                                                  // 39
        num(sp.c_w),                                                    // 40
        sch_sta,                                                        // 41
        sch_param_rows,                                                 // 42
        fixed(wall_rtot, 6),                                            // 43
        fixed(wall_qan, 4),                                             // 44
        fixed(hx_ntu, 4),                                               // 45
        fixed(hx_eps_an, 4),                                            // 46
        pct(sch_cap_ratio, 1),                                          // 47
        pct(wall_qspread, 2),                                           // 48
        exponential(wall_terr_max_k, 2),                                // 49
        pct(wall_terr_max_rel, 2),                                      // 50
        rad_qs.len().to_string(),                                       // 51
        pct(rad_bal_max, 2),                                            // 52
        pct(lumped_max1, 2),                                            // 53
        exponential(hp_outlet_err_k, 2),                                // 54
        fixed(wall_qnum, 4),                                            // 55
        fmt_k(wall_tnum[0], 2),                                         // 56
        fmt_k(wall_tnum[1], 2),                                         // 57
        fmt_k(wall_tnum[2], 2),                                         // 58
        fmt_k(wall_tan[0], 2),                                          // 59
        fmt_k(wall_tan[1], 2),                                          // 60
        fmt_k(wall_tan[2], 2),                                          // 61
        pct(r_cond_b / wall_rtot, 1),                                   // 62
        fig(
            3,
            "Temperature through the composite wall: analytic piecewise-linear profile and solver solid-node temperatures; dashed levels are the two fluid reservoir temperatures.",
        ), // 63
        num(r2.h),                                                      // 64
        num(r2.aconv),                                                  // 65
        num(r2.tinf),                                                   // 66
        num(r2.eps),                                                    // 67
        num(r2.arad),                                                   // 68
        num(r2.f),                                                      // 69
        num(radq0),                                                     // 70
        num(radq1),                                                     // 71
        fmt_k(rad_points[0].tnum, 1),                                   // 72
        fmt_k(rad_top.tnum, 1),                                         // 73
        pct(rad_frac_bottom, 1),                                        // 74
        pct(rad_frac_top, 1),                                           // 75
        rad_rows,                                                       // 76
        fig(
            4,
            "Equilibrium temperature vs heat input: Newton root-solve of the convection + radiation balance (line) and steady solver results (markers).",
        ), // 77
        num(l3_m),                                                      // 78
        num(l3_cp),                                                     // 79
        num(l3_t0),                                                     // 80
        num(l3_h * l3_a),                                               // 81
        num(l3_tinf),                                                   // 82
        num(tau),                                                       // 83
        num(lumped_dt1),                                                // 84
        num(lumped_span),                                               // 85
        fixed(err_tau1, 3),                                             // 86
        fixed(err3_tau1, 3),                                            // 87
        num(lumped_dt2),                                                // 88
        fixed(err3_tau2, 4),                                            // 89
        fig(
            5,
            "Lumped-capacitance cooldown: analytic exponential and backward-Euler traces at dt = τ/25 and dt = τ/100 (markers subsampled for legibility).",
        ), // 90
        num(hp_d),                                                      // 91
        num(hp_ltot),                                                   // 92
        num(hp_ua_seg),                                                 // 93
        num(hp_tin),                                                    // 94
        num(hp_twall),                                                  // 95
        fixed(hp_mdot, 5),                                              // 96
        fixed(hp_ntu_tot, 3),                                           // 97
        fixed(hp_eps_tot * 100.0, 1),                                   // 98
        fmt_k(hp_outlet.2, 3),                                          // 99
        fmt_k(hp_outlet.1, 3),                                          // 100
        fig(
            6,
            "Heated pipe: analytic exponential approach to the wall temperature and solved node temperatures along the pipe string.",
        ), // 101
        fixed(hx_main.eps, 4),                                          // 102
        fmt_k(hx_main.th_out, 2),                                       // 103
        fmt_k(hx_main.tc_out, 2),                                       // 104
        fmt_k(hx_th_out_an, 2),                                         // 105
        fmt_k(hx_tc_out_an, 2),                                         // 106
        fmt_k(hx_main.th_out_err_k, 3),                                 // 107
        fmt_k(hx_main.tc_out_err_k, 3),                                 // 108
        pct(hx_main.balance_err, 2),                                    // 109
        fmt_k(hx_profile_dev_k, 3),                                     // 110
        pct(hx_runs[0].eps_err, 2),                                     // 111
        hx_runs[0].n_seg.to_string(),                                   // 112
        pct(hx_runs[hx_runs.len() - 1].eps_err, 2),                     // 113
        hx_runs[hx_runs.len() - 1].n_seg.to_string(),                   // 114
        hx_rows,                                                        // 115
        fig(
            7,
            "Counterflow HX axial temperature profiles at N = 20: analytic (lines) vs numerical node temperatures (markers), hot stream flowing left to right, cold stream right to left.",
        ), // 116
        fig(
            8,
            "Effectiveness vs segment count at fixed total UA: monotone first-order approach of the segmented wall model to the ε–NTU closed form.",
        ), // 117
        num(sp.tw0 - sp.tf0),                                           // 118
        sch_all.len().to_string(),                                      // 119
        sch_stalled_total.to_string(),                                  // 120
        exponential(sch_energy_max, 1),                                 // 121
        fixed(sch_sweep_seconds.round(), 0),                            // 122
        fixed(0.94 * g.l, 2),                                           // 123
        sch_err_table(0.94),                                            // 124
        fixed(4.0 * g.l, 2),                                            // 125
        sch_err_table(4.0),                                             // 126
        sch_order_rows,                                                 // 127
        ord(min_of(&sch_joint_all)),                                    // 128
        ord(max_of(&sch_joint_all)),                                    // 129
        ord(min_of(&sch_spatial_all)),                                  // 130
        ord(max_of(&sch_spatial_all)),                                  // 131
        sch_station_rows,                                               // 132
        fixed(g.l / par(0.94).u, 2),                                    // 133
        fixed(g.l / par(4.0).u, 2),                                     // 134
        fixed(1.0 / SCHUMANN_A, 1),                                     // 135
        sci(sch_gate_err[0]),                                           // 136
        sci(sch_gate_err[1]),                                           // 137
        fig(
            9,
            "Anzelius–Schumann chilldown, b = 0.94 1/m: wall temperature at three stations, closed form (lines) and OpenFLUME at N = 40, Δt = 0.03125 s (markers, one per 5 s).",
        ), // 138
        fig(
            10,
            "Anzelius–Schumann chilldown, b = 4 1/m: wall temperature at three stations, closed form (lines) and OpenFLUME at N = 40, Δt = 0.03125 s (markers, one per 5 s).",
        ), // 139
        pct(sch_err(0.94, 10, sch_dt_fine), 1),                         // 140
        pct(sch_err(4.0, 10, sch_dt_fine), 1),                          // 141
    ];
    let _ = (
        hp_orifice_area,
        hp_orifice_cd,
        hp_rough,
        hp_pin,
        hx_cmax,
        w1.k2,
    );
    ctx.write_report("thermal-network-report.md", &render(T2, &slots))
}

fn solve_transient_fn(c: &NetworkConfig) -> Result<TransientResult> {
    solve_transient(c)
}
