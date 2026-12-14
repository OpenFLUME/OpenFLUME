//! Steady incompressible network-hydraulics validation report
//! (`scripts/hydraulics-validation-report.ts`): six cases with exact or
//! independently converged references.

use openflume_core::js_compat::js_sign;
use serde_json::json;

use super::cfg::*;
use super::charts::{BarChart, BarSeries, ChartStyle, Legend, LineChart, MarkerShape, Series};
use super::jsfmt::{exponential, fixed, num};
use super::{Ctx, join, max_of, min_of, render};
use crate::error::Result;

const T0: &str = include_str!("templates/hydraulics-validation-report/t0.tmpl");

const RHO: f64 = 998.0;
const MU: f64 = 1e-3;
const G: f64 = 9.80665;
const KPA: f64 = 1000.0;
const PI: f64 = std::f64::consts::PI;

// Palette of the hydraulics script (`analytic` instead of `ref`).
const C_ANALYTIC: &str = "#000000";
const C_BLUE: &str = "#1f5fa8";
const C_RED: &str = "#c0392b";
const C_GREEN: &str = "#1e8449";
const C_ORANGE: &str = "#d68910";

fn area_of(d: f64) -> f64 {
    (PI / 4.0) * d * d
}
fn rel_err(n: f64, r: f64) -> f64 {
    (n - r).abs() / f64::max(r.abs(), 1e-300)
}
fn pct_e(x: f64) -> String {
    format!("{} %", exponential(x * 100.0, 2))
}
fn fmt(x: f64, d: usize) -> String {
    fixed(x, d)
}

fn solve_linear(a: &[Vec<f64>], b: &[f64]) -> Vec<f64> {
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
                let v = m[i][j];
                m[k][j] -= factor * v;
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

fn bisection(f: &dyn Fn(f64) -> f64, mut lo: f64, mut hi: f64, tol: f64, max_iter: usize) -> f64 {
    let mut flo = f(lo);
    for _ in 0..max_iter {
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

struct LoopBranch {
    id: &'static str,
    from: &'static str,
    to: &'static str,
    k: f64,
    a: f64,
    r: f64,
}

const LOOP_A: f64 = 0.001;

fn loop_branches() -> Vec<LoopBranch> {
    let defs: [(&str, &str, &str, f64); 12] = [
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
    defs.iter()
        .map(|&(id, from, to, k)| LoopBranch {
            id,
            from,
            to,
            k,
            a: LOOP_A,
            r: k / (2.0 * RHO * LOOP_A * LOOP_A),
        })
        .collect()
}

fn fig1_loop_schematic(lb: &[LoopBranch]) -> String {
    let (w, h) = (680.0, 450.0);
    let node_pos: [(&str, f64, f64); 8] = [
        ("HP", 110.0, 235.0),
        ("N1", 270.0, 105.0),
        ("N2", 430.0, 105.0),
        ("N3", 270.0, 235.0),
        ("N4", 430.0, 235.0),
        ("N5", 270.0, 365.0),
        ("N6", 430.0, 365.0),
        ("LP", 580.0, 235.0),
    ];
    let pos = |id: &str| node_pos.iter().find(|n| n.0 == id).map(|n| (n.1, n.2)).unwrap();
    let mut parts: Vec<String> = vec![
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" viewBox=\"0 0 {} {}\" font-family=\"Helvetica, Arial, sans-serif\">",
            num(w), num(h), num(w), num(h)
        ),
        format!("<rect width=\"{}\" height=\"{}\" fill=\"white\"/>", num(w), num(h)),
        format!(
            "<text x=\"{}\" y=\"26\" text-anchor=\"middle\" font-size=\"15\" font-weight=\"bold\">Multi-loop water network (case 4)</text>",
            num(w / 2.0)
        ),
    ];
    for b in lb {
        let (x1, y1) = pos(b.from);
        let (x2, y2) = pos(b.to);
        let (mx, my) = ((x1 + x2) / 2.0, (y1 + y2) / 2.0);
        let (dx, dy, anchor) = match b.id {
            "b1" => (-8.0, -6.0, true),
            "b9" => (8.0, 16.0, false),
            _ => (6.0, -6.0, false),
        };
        parts.push(format!(
            "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"#666\" stroke-width=\"1.6\"/>",
            num(x1), num(y1), num(x2), num(y2)
        ));
        parts.push(format!(
            "<text x=\"{}\" y=\"{}\"{} font-size=\"10.5\" fill=\"#333\">{} (K={})</text>",
            num(mx + dx),
            num(my + dy),
            if anchor { " text-anchor=\"end\"" } else { "" },
            b.id,
            num(b.k)
        ));
    }
    for (id, x, y) in node_pos {
        let boundary = id == "HP" || id == "LP";
        parts.push(format!(
            "<circle cx=\"{}\" cy=\"{}\" r=\"17\" fill=\"{}\" stroke=\"#333\" stroke-width=\"1.6\"/>",
            num(x), num(y), if boundary { "#fdebd0" } else { "#eef4fb" }
        ));
        parts.push(format!(
            "<text x=\"{}\" y=\"{}\" text-anchor=\"middle\" font-size=\"11.5\" font-weight=\"bold\">{id}</text>",
            num(x), num(y + 4.0)
        ));
    }
    parts.push("<text x=\"110\" y=\"285\" text-anchor=\"middle\" font-size=\"11.5\">500 kPa</text>".into());
    parts.push("<text x=\"580\" y=\"285\" text-anchor=\"middle\" font-size=\"11.5\">100 kPa</text>".into());
    parts.push(format!(
        "<text x=\"{}\" y=\"{}\" text-anchor=\"middle\" font-size=\"12\">All 12 branches are square-law resistances ΔP = K·ṁ|ṁ|/(2ρA²), A = 0.001 m².</text>",
        num(w / 2.0),
        num(h - 14.0)
    ));
    parts.push("</svg>".into());
    parts.join("\n")
}

struct SweepPoint {
    dp: f64,
    mdot_an: f64,
    mdot: f64,
    re: f64,
    err: f64,
}

fn two_node_pipe(name: &str, pin: f64, pout: f64, comp: serde_json::Value) -> Result<openflume_core::schema::NetworkConfig> {
    network(
        name,
        steady_settings(0.9),
        water(),
        vec![boundary("A", 0.0, 0.0, pin, 300.0), boundary("B", 1.0, 0.0, pout, 300.0)],
        vec![branch("p1", "A", "B", comp)],
    )
}

fn sweep_table(points: &[SweepPoint]) -> String {
    let mut lines = vec![
        "| ΔP [kPa] | ṁ analytic [kg/s] | ṁ numerical [kg/s] | Re | ṁ error |".to_string(),
        "| -------- | ----------------- | ------------------ | -- | ------- |".to_string(),
    ];
    for p in points {
        lines.push(format!(
            "| {} | {} | {} | {} | {} |",
            fixed(p.dp / KPA, 3),
            exponential(p.mdot_an, 5),
            exponential(p.mdot, 5),
            fixed(p.re, 0),
            pct_e(p.err)
        ));
    }
    lines.join("\n")
}

pub fn generate(ctx: &Ctx) -> Result<()> {
    let mut figures: Vec<String> = vec![String::new(); 8];
    let mut write_fig = |n: usize, name: &str, svg: String| -> Result<()> {
        let file = format!("fig{:02}-{name}.svg", n);
        ctx.write_figure("hydraulics", &file, &svg)?;
        figures[n] = file;
        Ok(())
    };
    let style = ChartStyle::Local;
    ctx.log("Generating incompressible hydraulics validation report…");

    let lb = loop_branches();
    write_fig(1, "network-schematic", fig1_loop_schematic(&lb))?;

    // Case 1 — laminar pipe flow
    ctx.log("Case 1 — laminar pipe flow (Hagen–Poiseuille)");
    let (lam_d, lam_l, lam_pin) = (0.01, 10.0, 200_000.0);
    let mut lam_points = Vec::new();
    for re_target in [200.0, 400.0, 600.0, 800.0, 1000.0, 1200.0, 1400.0, 1600.0, 1800.0] {
        let mdot_an = (re_target * PI * lam_d * MU) / 4.0;
        let dp = (128.0 * MU * lam_l * mdot_an) / (PI * RHO * f64::powf(lam_d, 4.0));
        let cfg = two_node_pipe(
            "hydraulics case 1 laminar",
            lam_pin,
            lam_pin - dp,
            json!({ "type": "pipe", "length": lam_l, "diameter": lam_d, "roughness": 0 }),
        )?;
        let res = run_steady(&cfg)?;
        let b = &res.branches["p1"];
        lam_points.push(SweepPoint { dp, mdot_an, mdot: b.mdot, re: b.reynolds, err: rel_err(b.mdot, mdot_an) });
    }
    let lam_max_err = max_of(&lam_points.iter().map(|p| p.err).collect::<Vec<_>>());
    let lam_re_min = min_of(&lam_points.iter().map(|p| p.re).collect::<Vec<_>>());
    let lam_re_max = max_of(&lam_points.iter().map(|p| p.re).collect::<Vec<_>>());
    ctx.log(format!(
        "  {} points, Re {}–{}, max mdot err = {}",
        lam_points.len(), fixed(lam_re_min, 0), fixed(lam_re_max, 0), pct_e(lam_max_err)
    ));
    let mut lam_dense = Vec::new();
    {
        let dp_max = max_of(&lam_points.iter().map(|p| p.dp).collect::<Vec<_>>());
        for i in 0..=100 {
            let dp = (dp_max * i as f64) / 100.0;
            let mdot_an = (PI * RHO * dp * f64::powf(lam_d, 4.0)) / (128.0 * MU * lam_l);
            lam_dense.push((dp / KPA, mdot_an * 1000.0));
        }
    }
    write_fig(
        2,
        "laminar-flow",
        LineChart::new(
            "Laminar pipe flow: mass flow vs pressure drop (Hagen–Poiseuille)",
            "Pressure drop ΔP [kPa]",
            "Mass flow rate ṁ [g/s]",
            vec![
                Series::line("Analytical (Hagen–Poiseuille)", lam_dense, C_ANALYTIC),
                Series::markers(
                    "Numerical (OpenFLUME)",
                    lam_points.iter().map(|p| (p.dp / KPA, p.mdot * 1000.0)).collect(),
                    C_BLUE,
                )
                .marker(MarkerShape::Circle),
            ],
        )
        .legend(Legend::TopLeft)
        .style(style)
        .render(),
    )?;

    // Case 2 — turbulent pipe flow
    ctx.log("Case 2 — turbulent pipe flow (Darcy–Weisbach, fixed f)");
    let (turb_d, turb_l, turb_f, turb_pin) = (0.05, 10.0, 0.02, 300_000.0);
    let turb_a = area_of(turb_d);
    let mut turb_points = Vec::new();
    {
        let n = 8;
        for i in 0..n {
            let dp = 5_000.0 * f64::powf(100_000.0 / 5_000.0, i as f64 / (n - 1) as f64);
            let mdot_an = turb_a * ((2.0 * RHO * dp) / (turb_f * (turb_l / turb_d))).sqrt();
            let cfg = two_node_pipe(
                "hydraulics case 2 turbulent",
                turb_pin,
                turb_pin - dp,
                json!({ "type": "pipe", "length": turb_l, "diameter": turb_d, "roughness": 0, "frictionFactor": turb_f }),
            )?;
            let res = run_steady(&cfg)?;
            let b = &res.branches["p1"];
            turb_points.push(SweepPoint { dp, mdot_an, mdot: b.mdot, re: b.reynolds, err: rel_err(b.mdot, mdot_an) });
        }
    }
    let turb_max_err = max_of(&turb_points.iter().map(|p| p.err).collect::<Vec<_>>());
    let turb_re_min = min_of(&turb_points.iter().map(|p| p.re).collect::<Vec<_>>());
    ctx.log(format!(
        "  {} points, Re ≥ {}, max mdot err = {}",
        turb_points.len(), exponential(turb_re_min, 1), pct_e(turb_max_err)
    ));
    let mut turb_dense = Vec::new();
    {
        let dp_max = max_of(&turb_points.iter().map(|p| p.dp).collect::<Vec<_>>());
        for i in 0..=120 {
            let dp = (dp_max * i as f64) / 120.0;
            let mdot_an = turb_a * ((2.0 * RHO * dp) / (turb_f * (turb_l / turb_d))).sqrt();
            turb_dense.push((dp / KPA, mdot_an));
        }
    }
    write_fig(
        3,
        "turbulent-flow",
        LineChart::new(
            &format!("Turbulent pipe flow: mass flow vs pressure drop (fixed f = {})", num(turb_f)),
            "Pressure drop ΔP [kPa]",
            "Mass flow rate ṁ [kg/s]",
            vec![
                Series::line("Analytical (Darcy–Weisbach)", turb_dense, C_ANALYTIC),
                Series::markers(
                    "Numerical (OpenFLUME)",
                    turb_points.iter().map(|p| (p.dp / KPA, p.mdot)).collect(),
                    C_RED,
                )
                .marker(MarkerShape::Square),
            ],
        )
        .legend(Legend::TopLeft)
        .style(style)
        .render(),
    )?;

    // Case 3 — parallel-pipe flow split
    ctx.log("Case 3 — parallel-pipe flow split");
    let (par_pin, par_pout) = (250_000.0, 200_000.0);
    let par_pipes: [(&str, f64, f64, f64); 3] = [("p1", 0.04, 8.0, 0.02), ("p2", 0.06, 12.0, 0.025), ("p3", 0.025, 6.0, 0.03)];
    let par_dp = par_pin - par_pout;
    let par_analytic: Vec<f64> = par_pipes
        .iter()
        .map(|p| area_of(p.1) * ((2.0 * RHO * par_dp * p.1) / (p.3 * p.2)).sqrt())
        .collect();
    let par_cfg = network(
        "hydraulics case 3 parallel",
        steady_settings(0.9),
        water(),
        vec![boundary("A", 0.0, 0.0, par_pin, 300.0), boundary("B", 1.0, 0.0, par_pout, 300.0)],
        par_pipes
            .iter()
            .map(|p| {
                branch(
                    p.0,
                    "A",
                    "B",
                    json!({ "type": "pipe", "length": p.2, "diameter": p.1, "roughness": 0, "frictionFactor": p.3 }),
                )
            })
            .collect(),
    )?;
    let par_res = run_steady(&par_cfg)?;
    let par_num: Vec<f64> = par_pipes.iter().map(|p| par_res.branches[p.0].mdot).collect();
    let par_errs: Vec<f64> = par_num.iter().enumerate().map(|(i, m)| rel_err(*m, par_analytic[i])).collect();
    let par_total_an = par_analytic.iter().fold(0.0, |a, b| a + b);
    let par_total_num = par_num.iter().fold(0.0, |a, b| a + b);
    let par_max_err = max_of(&par_errs);
    let par_total_err = rel_err(par_total_num, par_total_an);
    ctx.log(format!(
        "  branch errs = [{}], total err = {}",
        join(par_errs.iter().map(|e| pct_e(*e)), ", "),
        pct_e(par_total_err)
    ));
    write_fig(
        4,
        "parallel-split",
        BarChart {
            style,
            legend_right: true,
            ..BarChart::new(
                "Parallel-pipe flow split: branch mass flows at ΔP = 50 kPa",
                "Branch",
                "Mass flow rate ṁ [kg/s]",
                par_pipes
                    .iter()
                    .map(|p| format!("{} (D={} mm, L={} m, f={})", p.0, fixed(p.1 * 1000.0, 0), num(p.2), num(p.3)))
                    .collect(),
                vec![
                    BarSeries { label: "Analytical".into(), values: par_analytic.clone(), color: C_ANALYTIC },
                    BarSeries { label: "Numerical".into(), values: par_num.clone(), color: C_BLUE },
                ],
            )
        }
        .render(),
    )?;

    // Case 4 — multi-loop water network
    ctx.log("Case 4 — multi-loop water network");
    let (hp_p, lp_p) = (500_000.0, 100_000.0);
    let loop_ids = ["N1", "N2", "N3", "N4", "N5", "N6"];
    let mut loop_nodes = vec![boundary("HP", 0.0, 0.0, hp_p, 300.0)];
    let layout: [(f64, f64, f64); 6] = [
        (1.0, 2.0, 400_000.0),
        (2.0, 2.0, 300_000.0),
        (1.0, 1.0, 400_000.0),
        (2.0, 1.0, 300_000.0),
        (1.0, 0.0, 400_000.0),
        (2.0, 0.0, 300_000.0),
    ];
    for (i, id) in loop_ids.iter().enumerate() {
        loop_nodes.push(internal(id, layout[i].0, layout[i].1, layout[i].2, 300.0));
    }
    loop_nodes.push(boundary("LP", 3.0, 1.0, lp_p, 300.0));
    let loop_cfg = network(
        "hydraulics case 4 multi-loop",
        json!({ "mode": "steady", "tolerance": 1e-9, "maxIterations": 500, "relaxation": 0.8 }),
        water(),
        loop_nodes,
        lb.iter()
            .map(|b| branch(b.id, b.from, b.to, json!({ "type": "resistance", "k": b.k, "area": b.a })))
            .collect(),
    )?;
    let loop_res = run_steady(&loop_cfg)?;

    // Independent Newton reference on the nodal continuity equations.
    let ni = loop_ids.len();
    let mut ref_p: Vec<f64> = vec![(hp_p + lp_p) / 2.0; ni];
    let idx_of = |id: &str| loop_ids.iter().position(|x| *x == id);
    let node_p = |rp: &[f64], id: &str| -> f64 {
        if id == "HP" {
            hp_p
        } else if id == "LP" {
            lp_p
        } else {
            rp[idx_of(id).unwrap()]
        }
    };
    let mass_residuals = |rp: &[f64]| -> Vec<f64> {
        let mut f = vec![0.0; ni];
        for b in &lb {
            let dp = node_p(rp, b.from) - node_p(rp, b.to);
            let mdot = js_sign(dp) * (dp.abs() / b.r).sqrt();
            if let Some(i) = idx_of(b.from) {
                f[i] -= mdot;
            }
            if let Some(i) = idx_of(b.to) {
                f[i] += mdot;
            }
        }
        f
    };
    let mut ref_iterations = 0;
    for iter in 0..500 {
        ref_iterations = iter + 1;
        let f = mass_residuals(&ref_p);
        if max_of(&f.iter().map(|v| v.abs()).collect::<Vec<_>>()) < 1e-12 {
            break;
        }
        let mut jac = vec![vec![0.0; ni]; ni];
        for k in 0..ni {
            let h = f64::max(ref_p[k].abs(), 1.0) * 1e-7;
            ref_p[k] += h;
            let fp = mass_residuals(&ref_p);
            for j in 0..ni {
                jac[j][k] = (fp[j] - f[j]) / h;
            }
            ref_p[k] -= h;
        }
        let dp = solve_linear(&jac, &f.iter().map(|v| -v).collect::<Vec<_>>());
        for k in 0..ni {
            ref_p[k] += 0.9 * dp[k];
        }
    }
    let ref_flows: Vec<f64> = lb
        .iter()
        .map(|b| {
            let dp = node_p(&ref_p, b.from) - node_p(&ref_p, b.to);
            js_sign(dp) * (dp.abs() / b.r).sqrt()
        })
        .collect();
    let mut loop_max_flow_err: f64 = 0.0;
    for (i, b) in lb.iter().enumerate() {
        loop_max_flow_err = loop_max_flow_err.max(rel_err(loop_res.branches[b.id].mdot, ref_flows[i]));
    }
    let mut loop_max_p_err: f64 = 0.0;
    for (i, id) in loop_ids.iter().enumerate() {
        loop_max_p_err = loop_max_p_err.max(rel_err(loop_res.nodes[*id].pressure, ref_p[i]));
    }
    let loop_defs: [(&[&str], &[f64]); 4] = [
        (&["b1", "b2", "b11", "b5", "b4"], &[1.0, 1.0, 1.0, -1.0, -1.0]),
        (&["b10", "b5", "b11", "b2"], &[1.0, 1.0, -1.0, -1.0]),
        (&["b7", "b8", "b12", "b5"], &[1.0, 1.0, -1.0, -1.0]),
        (&["b3", "b6", "b11"], &[1.0, -1.0, -1.0]),
    ];
    let sys_dp = hp_p - lp_p;
    let mut loop_max_closure: f64 = 0.0;
    for (branches, signs) in loop_defs {
        let mut sum = 0.0;
        for (i, b) in branches.iter().enumerate() {
            sum += signs[i] * loop_res.branches[*b].d_p;
        }
        loop_max_closure = loop_max_closure.max(sum.abs() / sys_dp);
    }
    ctx.log(format!(
        "  reference Newton: {} iterations; max flow err = {}, max node-P err = {}, max loop closure = {}",
        ref_iterations, pct_e(loop_max_flow_err), pct_e(loop_max_p_err), exponential(loop_max_closure, 1)
    ));
    {
        let lo = min_of(&ref_flows) * 0.9;
        let hi = max_of(&ref_flows) * 1.05;
        write_fig(
            5,
            "loop-parity",
            LineChart::new(
                "Multi-loop network: branch-flow parity (12 branches)",
                "Reference mass flow ṁ [kg/s] (independent Newton)",
                "Solver mass flow ṁ [kg/s]",
                vec![
                    Series::line("Perfect agreement (y = x)", vec![(lo, lo), (hi, hi)], C_ANALYTIC).dash("6 4"),
                    Series::markers(
                        "OpenFLUME branches",
                        lb.iter().enumerate().map(|(i, b)| (ref_flows[i], loop_res.branches[b.id].mdot)).collect(),
                        C_GREEN,
                    )
                    .marker(MarkerShape::Diamond),
                ],
            )
            .legend(Legend::TopLeft)
            .style(style)
            .render(),
        )?;
    }

    // Case 5 — hydrostatics
    ctx.log("Case 5 — hydrostatics");
    let (col_nseg, col_h, col_d, col_p0) = (10usize, 2.0, 0.02, 300_000.0);
    let col_total = col_nseg as f64 * col_h;
    let col_top_p = col_p0 - RHO * G * col_total;
    let mut col_nodes = Vec::new();
    let mut col_branches = Vec::new();
    for i in 0..=col_nseg {
        let z = i as f64 * col_h;
        let pan = col_p0 - RHO * G * z;
        if i == 0 {
            col_nodes.push(boundary("c0", 0.0, 0.0, col_p0, 300.0));
        } else if i == col_nseg {
            col_nodes.push(boundary(&format!("c{i}"), 0.0, i as f64, col_top_p, 300.0));
        } else {
            col_nodes.push(internal(&format!("c{i}"), 0.0, i as f64, pan, 300.0));
        }
    }
    for i in 0..col_nseg {
        col_branches.push(branch(
            &format!("cb{i}"),
            &format!("c{i}"),
            &format!("c{}", i + 1),
            json!({ "type": "pipe", "length": col_h, "diameter": col_d, "roughness": 0, "elevationChange": col_h }),
        ));
    }
    let col_cfg = network("hydraulics case 5 static column", steady_settings(0.9), water(), col_nodes, col_branches)?;
    let col_res = run_steady(&col_cfg)?;
    let mut col_max_dev: f64 = 0.0;
    for i in 1..col_nseg {
        let z = i as f64 * col_h;
        let pan = col_p0 - RHO * G * z;
        col_max_dev = col_max_dev.max((col_res.nodes[&format!("c{i}")].pressure - pan).abs());
    }
    let col_span = RHO * G * col_total;
    let col_max_dev_rel = col_max_dev / col_span;
    let col_max_mdot = max_of(
        &(0..col_nseg).map(|i| col_res.branches[&format!("cb{i}")].mdot.abs()).collect::<Vec<_>>(),
    );
    ctx.log(format!(
        "  static column: max node-P deviation = {} Pa ({} of ρgH), max |mdot| = {} kg/s",
        exponential(col_max_dev, 2), pct_e(col_max_dev_rel), exponential(col_max_mdot, 2)
    ));

    let (ris_l, ris_d, ris_f, ris_dz, ris_dpfric, ris_pbot) = (20.0, 0.05, 0.02, 5.0, 30_000.0, 300_000.0);
    let riser_mdot_an = area_of(ris_d) * ((2.0 * RHO * ris_dpfric) / (ris_f * (ris_l / ris_d))).sqrt();
    let riser_ptop = ris_pbot - (RHO * G * ris_dz + ris_dpfric);
    let riser_cfg = network(
        "hydraulics case 5 riser",
        steady_settings(0.9),
        water(),
        vec![boundary("bot", 0.0, 0.0, ris_pbot, 300.0), boundary("top", 1.0, 1.0, riser_ptop, 300.0)],
        vec![branch(
            "r1",
            "bot",
            "top",
            json!({ "type": "pipe", "length": ris_l, "diameter": ris_d, "roughness": 0, "frictionFactor": ris_f, "elevationChange": ris_dz }),
        )],
    )?;
    let riser_res = run_steady(&riser_cfg)?;
    let riser_mdot = riser_res.branches["r1"].mdot;
    let riser_err = rel_err(riser_mdot, riser_mdot_an);
    ctx.log(format!(
        "  flowing riser: mdot = {} kg/s (analytic {}), err = {}",
        fmt(riser_mdot, 6), fmt(riser_mdot_an, 6), pct_e(riser_err)
    ));
    write_fig(
        6,
        "hydrostatic-pressure",
        LineChart::new(
            "Static column: nodal pressure vs elevation (20 m water column)",
            "Elevation z [m]",
            "Pressure [kPa]",
            vec![
                Series::line(
                    "Analytical P = P₀ − ρgz",
                    vec![(0.0, col_p0 / KPA), (col_total, col_top_p / KPA)],
                    C_ANALYTIC,
                ),
                Series::markers(
                    "Numerical node pressures",
                    (0..=col_nseg)
                        .map(|i| {
                            let z = i as f64 * col_h;
                            let p = if i == 0 {
                                col_p0
                            } else if i == col_nseg {
                                col_top_p
                            } else {
                                col_res.nodes[&format!("c{i}")].pressure
                            };
                            (z, p / KPA)
                        })
                        .collect(),
                    C_ORANGE,
                )
                .marker(MarkerShape::Triangle),
            ],
        )
        .style(style)
        .render(),
    )?;

    // Case 6 — pump operating point
    ctx.log("Case 6 — pump operating point");
    let pump_curve: [(f64, f64); 3] = [(0.0, 200_000.0), (0.01, 150_000.0), (0.02, 50_000.0)];
    let (ps_l, ps_d, ps_f, ps_dz, ps_pres) = (10.0, 0.05, 0.02, 5.0, 100_000.0);
    let pump_rise = |mdot: f64| -> f64 {
        let q = mdot / RHO;
        let c = &pump_curve;
        if q <= c[0].0 {
            let slope = (c[1].1 - c[0].1) / (c[1].0 - c[0].0);
            return c[0].1 + slope * (q - c[0].0);
        }
        if q >= c[c.len() - 1].0 {
            let slope = (c[c.len() - 1].1 - c[c.len() - 2].1) / (c[c.len() - 1].0 - c[c.len() - 2].0);
            return c[c.len() - 1].1 + slope * (q - c[c.len() - 1].0);
        }
        for i in 0..c.len() - 1 {
            if q >= c[i].0 && q <= c[i + 1].0 {
                let frac = (q - c[i].0) / (c[i + 1].0 - c[i].0);
                return c[i].1 + frac * (c[i + 1].1 - c[i].1);
            }
        }
        c[c.len() - 1].1
    };
    let system_demand = |mdot: f64| -> f64 {
        let a = area_of(ps_d);
        let v = mdot / (RHO * a);
        RHO * G * ps_dz + ps_f * (ps_l / ps_d) * ((RHO * v * v.abs()) / 2.0)
    };
    let pump_mdot_ref = bisection(&|m| pump_rise(m) - system_demand(m), 0.0, pump_curve[2].0 * RHO, 1e-12, 200);
    let pump_rise_ref = pump_rise(pump_mdot_ref);
    let pump_cfg = network(
        "hydraulics case 6 pump",
        steady_settings(0.9),
        water(),
        vec![
            boundary("supply", 0.0, 0.0, ps_pres, 300.0),
            internal("mid", 1.0, 0.0, 250_000.0, 300.0),
            boundary("disch", 2.0, 0.0, ps_pres, 300.0),
        ],
        vec![
            branch("pump", "supply", "mid", json!({ "type": "pump", "curve": pump_curve })),
            branch(
                "pipe",
                "mid",
                "disch",
                json!({ "type": "pipe", "length": ps_l, "diameter": ps_d, "roughness": 0, "frictionFactor": ps_f, "elevationChange": ps_dz }),
            ),
        ],
    )?;
    let pump_res = run_steady(&pump_cfg)?;
    let pump_mdot_num = pump_res.branches["pump"].mdot;
    let pump_rise_num = -pump_res.branches["pump"].d_p;
    let pump_mdot_err = rel_err(pump_mdot_num, pump_mdot_ref);
    let pump_rise_err = rel_err(pump_rise_num, pump_rise_ref);
    ctx.log(format!(
        "  operating point: mdot = {} kg/s (ref {}), rise = {} kPa (ref {}); errs {} / {}",
        fmt(pump_mdot_num, 6), fmt(pump_mdot_ref, 6), fmt(pump_rise_num / KPA, 3), fmt(pump_rise_ref / KPA, 3),
        pct_e(pump_mdot_err), pct_e(pump_rise_err)
    ));
    {
        let m_max = 18.0;
        let mut pump_pts = Vec::new();
        let mut sys_pts = Vec::new();
        for i in 0..=120 {
            let m = (m_max * i as f64) / 120.0;
            pump_pts.push((m, pump_rise(m) / KPA));
            sys_pts.push((m, system_demand(m) / KPA));
        }
        write_fig(
            7,
            "pump-operating-point",
            LineChart::new(
                "Pump operating point: pump curve vs system curve",
                "Mass flow rate ṁ [kg/s]",
                "Pressure rise / demand [kPa]",
                vec![
                    Series::line("Pump curve (piecewise linear)", pump_pts, C_BLUE),
                    Series::line("System curve ρgΔz + f(L/D)ρV²/2", sys_pts, C_RED).dash("7 4"),
                    Series::markers(
                        "Solver operating point",
                        vec![(pump_mdot_num, pump_rise_num / KPA)],
                        C_GREEN,
                    )
                    .marker(MarkerShape::Diamond),
                ],
            )
            .legend(Legend::CenterLeft)
            .style(style)
            .render(),
        )?;
    }

    // Report markdown
    let fig = |n: usize, caption: &str| {
        format!("![Figure {n}](figures/hydraulics/{})\n\n*Figure {n}. {caption}*", figures[n])
    };
    let loop_flow_table = {
        let mut lines = vec![
            "| Branch | K | ṁ reference [kg/s] | ṁ solver [kg/s] | error |".to_string(),
            "| ------ | - | ------------------ | --------------- | ----- |".to_string(),
        ];
        for (i, b) in lb.iter().enumerate() {
            let r = ref_flows[i];
            let s = loop_res.branches[b.id].mdot;
            lines.push(format!(
                "| {} ({}→{}) | {} | {} | {} | {} |",
                b.id, b.from, b.to, num(b.k), fixed(r, 6), fixed(s, 6), pct_e(rel_err(s, r))
            ));
        }
        lines.join("\n")
    };
    let loop_pressure_table = {
        let mut lines = vec![
            "| Node | P reference [kPa] | P solver [kPa] | error |".to_string(),
            "| ---- | ----------------- | -------------- | ----- |".to_string(),
        ];
        for (i, id) in loop_ids.iter().enumerate() {
            let r = ref_p[i];
            let s = loop_res.nodes[*id].pressure;
            lines.push(format!(
                "| {} | {} | {} | {} |",
                id, fixed(r / KPA, 3), fixed(s / KPA, 3), pct_e(rel_err(s, r))
            ));
        }
        lines.join("\n")
    };
    let parallel_table = {
        let mut lines = vec![
            "| Branch | D [mm] | L [m] | f | ṁ analytic [kg/s] | ṁ numerical [kg/s] | error |".to_string(),
            "| ------ | ------ | ----- | - | ----------------- | ------------------ | ----- |".to_string(),
        ];
        for (i, p) in par_pipes.iter().enumerate() {
            lines.push(format!(
                "| {} | {} | {} | {} | {} | {} | {} |",
                p.0, fixed(p.1 * 1000.0, 0), num(p.2), num(p.3), fixed(par_analytic[i], 6), fixed(par_num[i], 6), pct_e(par_errs[i])
            ));
        }
        lines.push(format!(
            "| **total** | — | — | — | {} | {} | {} |",
            fixed(par_total_an, 6), fixed(par_total_num, 6), pct_e(par_total_err)
        ));
        lines.join("\n")
    };
    let n_compared = lam_points.len() + turb_points.len() + par_pipes.len() + 1 + lb.len() + loop_ids.len() + (col_nseg - 1) + 1 + 1 + 1;
    let max_err_all = max_of(&[
        lam_max_err, turb_max_err, par_max_err, par_total_err, loop_max_flow_err, loop_max_p_err,
        col_max_dev_rel, riser_err, pump_mdot_err, pump_rise_err,
    ]);
    let turb_re_max = max_of(&turb_points.iter().map(|p| p.re).collect::<Vec<_>>());
    let slots: Vec<String> = vec![
        n_compared.to_string(),                                                           // 0
        pct_e(max_err_all),                                                               // 1
        exponential(max_err_all, 1),                                                      // 2
        num(RHO),                                                                         // 3
        num(MU),                                                                          // 4
        fixed(lam_re_min, 0),                                                             // 5
        fixed(lam_re_max, 0),                                                             // 6
        fig(1, "Topology of the multi-loop water network (case 4): two pressure boundaries at 500 kPa and 100 kPa, six internal nodes, twelve square-law resistance branches forming four independent loops."), // 7
        ref_iterations.to_string(),                                                       // 8
        num(G),                                                                           // 9
        lam_points.len().to_string(),                                                     // 10
        pct_e(lam_max_err),                                                               // 11
        turb_points.len().to_string(),                                                    // 12
        pct_e(turb_max_err),                                                              // 13
        par_pipes.len().to_string(),                                                      // 14
        pct_e(par_max_err),                                                               // 15
        pct_e(par_total_err),                                                             // 16
        lb.len().to_string(),                                                             // 17
        pct_e(loop_max_flow_err),                                                         // 18
        loop_ids.len().to_string(),                                                       // 19
        pct_e(loop_max_p_err),                                                            // 20
        (col_nseg - 1).to_string(),                                                       // 21
        pct_e(col_max_dev_rel),                                                           // 22
        pct_e(riser_err),                                                                 // 23
        pct_e(pump_mdot_err),                                                             // 24
        pct_e(pump_rise_err),                                                             // 25
        fixed(lam_d * 1000.0, 0),                                                         // 26
        num(lam_l),                                                                       // 27
        sweep_table(&lam_points),                                                         // 28
        fig(2, "Laminar pipe flow: solved mass flow rate vs pressure drop against the exact Hagen–Poiseuille line."), // 29
        fixed(turb_d * 1000.0, 0),                                                        // 30
        num(turb_l),                                                                      // 31
        num(turb_f),                                                                      // 32
        fixed(turb_points[0].dp / KPA, 0),                                                // 33
        fixed(turb_points[turb_points.len() - 1].dp / KPA, 0),                            // 34
        exponential(turb_re_min, 1),                                                      // 35
        exponential(turb_re_max, 1),                                                      // 36
        sweep_table(&turb_points),                                                        // 37
        fig(3, "Turbulent pipe flow with fixed friction factor: solved mass flow rate vs pressure drop against the exact Darcy–Weisbach inversion."), // 38
        fixed(par_dp / KPA, 0),                                                           // 39
        parallel_table,                                                                   // 40
        fig(4, "Parallel-pipe flow split: analytic vs numerical branch flows for three unequal pipes at common ΔP."), // 41
        exponential(loop_max_closure, 1),                                                 // 42
        loop_flow_table,                                                                  // 43
        loop_pressure_table,                                                              // 44
        fig(5, "Multi-loop network: parity of solver branch flows against the independent Newton reference — all 12 branches on the y = x line."), // 45
        num(col_total),                                                                   // 46
        col_nseg.to_string(),                                                             // 47
        fixed(col_p0 / KPA, 0),                                                           // 48
        fixed(col_top_p / KPA, 2),                                                        // 49
        exponential(col_max_dev, 2),                                                      // 50
        fixed(col_span / KPA, 1),                                                         // 51
        exponential(col_max_mdot, 2),                                                     // 52
        num(ris_l),                                                                       // 53
        num(ris_dz),                                                                      // 54
        fixed((RHO * G * ris_dz) / KPA, 2),                                               // 55
        fixed(ris_dpfric / KPA, 0),                                                       // 56
        fmt(riser_mdot, 6),                                                               // 57
        fmt(riser_mdot_an, 6),                                                            // 58
        fig(6, "Static water column: solved nodal pressures vs the analytic hydrostatic line P = P₀ − ρgz."), // 59
        join(pump_curve.iter().map(|(q, p)| format!("{} kPa at {} m³/s", fixed(p / KPA, 0), num(*q))), ", "), // 60
        fixed(ps_d * 1000.0, 0),                                                          // 61
        num(ps_l),                                                                        // 62
        num(ps_dz),                                                                       // 63
        fmt(pump_mdot_ref, 6),                                                            // 64
        fixed(pump_rise_ref / KPA, 3),                                                    // 65
        fmt(pump_mdot_num, 6),                                                            // 66
        fixed(pump_rise_num / KPA, 3),                                                    // 67
        fig(7, "Pump operating point: pump curve, system curve, and the solver's converged operating point at their intersection."), // 68
        pct_e(max_of(&[lam_max_err, turb_max_err, par_max_err, loop_max_flow_err, loop_max_p_err, col_max_dev_rel, riser_err, pump_mdot_err, pump_rise_err])), // 69
    ];
    let _ = col_d;
    ctx.write_report("incompressible-hydraulics-report.md", &render(T0, &slots))
}
