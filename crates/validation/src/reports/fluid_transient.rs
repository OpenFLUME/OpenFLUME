//! Rigid-column fluid-transient validation report
//! (`scripts/fluid-transient-validation-report.ts`): flow startup and decay
//! in an inertial pipe, a gas-cushion oscillator and quasi-static cushion
//! compression against closed forms and RK4 references.

use openflume_core::components::{DropContext, Pipe};
use openflume_core::math;
use openflume_core::math::DetMath;
use openflume_core::schema::{NetworkConfig, TransientResult};
use openflume_core::solver::component_pressure_drop;
use serde_json::{Value, json};

use super::cfg::{boundary, branch, internal};
use super::charts::{ChartStyle, Legend, LineChart, MarkerShape, Series};
use super::jsfmt::{exponential, fixed, num};
use super::{Ctx, join, max_of, render, solve_transient};
use crate::error::{Error, Result};
use crate::network::{decode_config, require_valid};

const T0: &str = include_str!("templates/fluid-transient-validation-report/t0.tmpl");
const T1: &str = include_str!("templates/fluid-transient-validation-report/t1.tmpl");

const RHO: f64 = 998.0;
const MU: f64 = 1e-3;
const PI: f64 = std::f64::consts::PI;
const C_ANALYTIC: &str = "#000000";
const C_BLUE: &str = "#1f5fa8";
const C_RED: &str = "#c0392b";
const C_GREEN: &str = "#1e8449";
const C_ORANGE: &str = "#d68910";

fn pct(x: f64, d: usize) -> String {
    format!("{} %", fixed(x * 100.0, d))
}
fn pct_sci(x: f64) -> String {
    format!("{} %", exponential(x * 100.0, 1))
}
fn fmt(x: f64, d: usize) -> String {
    fixed(x, d)
}

fn rk4_vec(f: &dyn Fn(f64, &[f64]) -> Vec<f64>, y0: &[f64], t0: f64, tf: f64, dt: f64) -> Vec<f64> {
    let mut y = y0.to_vec();
    let mut t = t0;
    let steps = ((tf - t0) / dt).ceil() as usize;
    let h = (tf - t0) / steps as f64;
    let adv = |y: &[f64], s: f64, k: &[f64]| -> Vec<f64> {
        y.iter().enumerate().map(|(j, v)| v + s * k[j]).collect()
    };
    for _ in 0..steps {
        let k1 = f(t, &y);
        let k2 = f(
            t + h / 2.0,
            &y.iter()
                .enumerate()
                .map(|(j, v)| v + (h * k1[j]) / 2.0)
                .collect::<Vec<_>>(),
        );
        let k3 = f(
            t + h / 2.0,
            &y.iter()
                .enumerate()
                .map(|(j, v)| v + (h * k2[j]) / 2.0)
                .collect::<Vec<_>>(),
        );
        let k4 = f(t + h, &adv(&y, h, &k3));
        y = y
            .iter()
            .enumerate()
            .map(|(j, v)| v + (h / 6.0) * (k1[j] + 2.0 * k2[j] + 2.0 * k3[j] + k4[j]))
            .collect();
        t += h;
    }
    y
}

fn run_transient(config: &NetworkConfig) -> Result<TransientResult> {
    require_valid("invalid network", config)
        .map_err(|e| Error::Network(format!("invalid network: {e}")))?;
    solve_transient(config)
}

fn rms_rel(sol: &[f64], r: &[f64], scale: f64) -> f64 {
    let n = sol.len().min(r.len());
    let mut sum = 0.0;
    for i in 0..n {
        let d = (sol[i] - r[i]) / scale;
        sum += d * d;
    }
    (sum / n as f64).sqrt()
}

fn cross_time(times: &[f64], ys: &[f64], target: f64, rising: bool) -> f64 {
    for i in 1..ys.len() {
        let before = if rising {
            ys[i - 1] < target
        } else {
            ys[i - 1] > target
        };
        let after = if rising {
            ys[i] >= target
        } else {
            ys[i] <= target
        };
        if before && after {
            let frac = (target - ys[i - 1]) / (ys[i] - ys[i - 1]);
            return times[i - 1] + frac * (times[i] - times[i - 1]);
        }
    }
    f64::NAN
}

fn find_peaks(arr: &[f64]) -> Vec<(usize, f64)> {
    let mut peaks = Vec::new();
    for i in 1..arr.len().saturating_sub(1) {
        if arr[i] > arr[i - 1] && arr[i] > arr[i + 1] && arr[i] > 0.0 {
            peaks.push((i, arr[i]));
        }
    }
    peaks
}
fn mean_peak_spacing(peaks: &[(usize, f64)], times: &[f64]) -> f64 {
    if peaks.len() < 2 {
        return f64::NAN;
    }
    let mut sum = 0.0;
    for i in 1..peaks.len() {
        sum += times[peaks[i].0] - times[peaks[i - 1].0];
    }
    sum / (peaks.len() - 1) as f64
}

fn every<T: Clone>(arr: &[T], n: usize) -> Vec<T> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < arr.len() {
        out.push(arr[i].clone());
        i += n;
    }
    if !arr.is_empty() && (arr.len() - 1) % n != 0 {
        out.push(arr[arr.len() - 1].clone());
    }
    out
}
fn zip(t: &[f64], v: &[f64]) -> Vec<(f64, f64)> {
    t.iter().zip(v).map(|(a, b)| (*a, *b)).collect()
}

struct TraceStats {
    converged: bool,
    final_err: f64,
    tau_err: f64,
    tau_measured: f64,
    rms: f64,
}

struct OscStats {
    converged: bool,
    period: f64,
    period_err_vs_lin: f64,
    period_err_vs_rk4: f64,
    first_peak: f64,
    first_peak_err: f64,
    peak_ratio: f64,
    n_peaks: usize,
    rms: f64,
}

struct Rk4Osc {
    times: Vec<f64>,
    mdots: Vec<f64>,
    p_gas: Vec<f64>,
}

struct Consts {
    a3: f64,
    l3: f64,
    v_tot: f64,
    vg0: f64,
    npoly: f64,
    p_step: f64,
    c_gas: f64,
    vw_eq: f64,
}

fn drop(pipe: &Pipe, mdot: f64) -> Result<f64> {
    component_pressure_drop(mdot, RHO, MU, pipe, &DropContext::default())
        .map_err(|e| Error::Network(e.to_string()))
}

fn oscillator_rk4(c: &Consts, dt: f64, end_time: f64, pipe: &Pipe) -> Result<Rk4Osc> {
    let err = std::cell::RefCell::new(None);
    let ode = |_t: f64, y: &[f64]| -> Vec<f64> {
        let mdot = y[0];
        let vg = c.v_tot - y[1];
        let p_gas = c.c_gas / vg.dpowf(c.npoly);
        let dp_f = match drop(pipe, mdot) {
            Ok(v) => v,
            Err(e) => {
                *err.borrow_mut() = Some(e);
                0.0
            }
        };
        vec![(c.a3 / c.l3) * (c.p_step - dp_f - p_gas), mdot / RHO]
    };
    let mut times = vec![0.0];
    let mut mdots = vec![0.0];
    let mut p_gas = vec![c.c_gas / c.vg0.dpowf(c.npoly)];
    let mut y = vec![0.0, c.vw_eq];
    let steps = (end_time / dt).round() as usize;
    for step in 1..=steps {
        y = rk4_vec(&ode, &y, (step - 1) as f64 * dt, step as f64 * dt, dt / 4.0);
        times.push(step as f64 * dt);
        mdots.push(y[0]);
        p_gas.push(c.c_gas / (c.v_tot - y[1]).dpowf(c.npoly));
    }
    if let Some(e) = err.into_inner() {
        return Err(e);
    }
    Ok(Rk4Osc {
        times,
        mdots,
        p_gas,
    })
}

fn tsettings(dt: f64, end: f64) -> Value {
    json!({ "mode": "transient", "dt": dt, "endTime": end, "tolerance": 1e-6, "maxIterations": 200, "relaxation": 0.9 })
}
fn net(
    name: &str,
    dt: f64,
    end: f64,
    nodes: Vec<Value>,
    branches: Vec<Value>,
) -> Result<NetworkConfig> {
    decode_config(
        name,
        json!({
            "meta": { "name": name, "version": 2 },
            "settings": tsettings(dt, end),
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": nodes,
            "branches": branches,
        }),
    )
}

fn sub(s: &str) -> String {
    format!("<tspan font-size=\"9\" dy=\"3\">{s}</tspan>")
}
fn rs(s: &str) -> String {
    format!("<tspan dy=\"-3\">{s}</tspan>")
}
fn reservoir(x: f64, yc: f64, lines: &[String]) -> String {
    let (w, h) = (88.0, 76.0);
    let y0 = yc - ((lines.len() as f64 - 1.0) / 2.0) * 16.0 + 4.0;
    let mut v = vec![format!(
        "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"#eef4fb\" stroke=\"#333\" stroke-width=\"1.6\"/>",
        num(x),
        num(yc - h / 2.0),
        num(w),
        num(h)
    )];
    for (i, l) in lines.iter().enumerate() {
        v.push(format!(
            "<text x=\"{}\" y=\"{}\" text-anchor=\"middle\" font-size=\"11\">{l}</text>",
            num(x + w / 2.0),
            num(y0 + i as f64 * 16.0)
        ));
    }
    v.join("\n")
}
fn pipe_rect(x1: f64, x2: f64, yc: f64, inner: &str, above: Option<&str>) -> String {
    let ph = 24.0;
    let mut parts = vec![
        format!(
            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"#f5f0e6\" stroke=\"#333\" stroke-width=\"1.6\"/>",
            num(x1),
            num(yc - ph / 2.0),
            num(x2 - x1),
            num(ph)
        ),
        format!(
            "<text x=\"{}\" y=\"{}\" text-anchor=\"middle\" font-size=\"11\">{inner}</text>",
            num((x1 + x2) / 2.0),
            num(yc + 4.0)
        ),
    ];
    if let Some(a) = above {
        parts.push(format!(
            "<text x=\"{}\" y=\"{}\" text-anchor=\"middle\" font-size=\"11.5\">{a}</text>",
            num((x1 + x2) / 2.0),
            num(yc - ph / 2.0 - 8.0)
        ));
    }
    parts.join("\n")
}
fn flow_arrow(x: f64, yc: f64, label: &str, double: bool) -> String {
    let y = yc + 26.0;
    let mut parts = vec![
        format!(
            "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"#1f5fa8\" stroke-width=\"2.2\"/>",
            num(x),
            num(y),
            num(x + 56.0),
            num(y)
        ),
        format!(
            "<polygon points=\"{},{} {},{} {},{}\" fill=\"#1f5fa8\"/>",
            num(x + 56.0),
            num(y),
            num(x + 45.0),
            num(y - 5.5),
            num(x + 45.0),
            num(y + 5.5)
        ),
    ];
    if double {
        parts.push(format!(
            "<polygon points=\"{},{} {},{} {},{}\" fill=\"#1f5fa8\"/>",
            num(x),
            num(y),
            num(x + 11.0),
            num(y - 5.5),
            num(x + 11.0),
            num(y + 5.5)
        ));
    }
    parts.push(format!(
        "<text x=\"{}\" y=\"{}\" font-size=\"11.5\">{label}</text>",
        num(x + 64.0),
        num(y + 4.0)
    ));
    parts.join("\n")
}
fn cushion_tank(x: f64, yc: f64, vg0: f64, npoly: f64, v_tot: f64) -> String {
    let (w, h) = (116.0, 100.0);
    let gas_frac = 0.44;
    let y_top = yc - h / 2.0;
    let y_gas = y_top + h * gas_frac;
    [
        format!("<text x=\"{}\" y=\"{}\" text-anchor=\"middle\" font-size=\"11.5\">gasCushion node</text>", num(x + w / 2.0), num(y_top - 8.0)),
        format!("<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"#fdeaea\"/>", num(x + 1.0), num(y_top + 1.0), num(w - 2.0), num(h * gas_frac - 1.0)),
        format!("<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"#eef4fb\"/>", num(x + 1.0), num(y_gas), num(w - 2.0), num(h * (1.0 - gas_frac) - 1.0)),
        format!("<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"#666\" stroke-width=\"1\" stroke-dasharray=\"5 3\"/>", num(x + 1.0), num(y_gas), num(x + w - 1.0), num(y_gas)),
        format!("<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"none\" stroke=\"#333\" stroke-width=\"1.6\"/>", num(x), num(y_top), num(w), num(h)),
        format!("<text x=\"{}\" y=\"{}\" text-anchor=\"middle\" font-size=\"10.5\">trapped gas</text>", num(x + w / 2.0), num(y_top + 12.0)),
        format!("<text x=\"{}\" y=\"{}\" text-anchor=\"middle\" font-size=\"10.5\">P·V{}{}</text>", num(x + w / 2.0), num(y_top + 24.5), sub("g"), rs("&#8319; = C")),
        format!("<text x=\"{}\" y=\"{}\" text-anchor=\"middle\" font-size=\"10.5\">V{}{}</text>", num(x + w / 2.0), num(y_top + 37.0), sub("g0"), rs(&format!(" = {} L, n = {}", num(vg0 * 1000.0), num(npoly)))),
        format!("<text x=\"{}\" y=\"{}\" text-anchor=\"middle\" font-size=\"10.5\">liquid</text>", num(x + w / 2.0), num(y_gas + 26.0)),
        format!("<text x=\"{}\" y=\"{}\" text-anchor=\"middle\" font-size=\"10.5\">V{}{}</text>", num(x + w / 2.0), num(y_gas + 42.0), sub("tot"), rs(&format!(" = {} L", num(v_tot * 1000.0)))),
    ]
    .join("\n")
}
fn row_caption(y: f64, text: &str) -> String {
    format!(
        "<text x=\"48\" y=\"{}\" font-size=\"12\" font-weight=\"bold\">{text}</text>",
        num(y)
    )
}

pub fn generate(ctx: &Ctx) -> Result<()> {
    let mut figures: Vec<String> = vec![String::new(); 8];
    let mut write_fig = |n: usize, name: &str, svg: String| -> Result<()> {
        let file = format!("fig{:02}-{name}.svg", n);
        ctx.write_figure("fluid-transient", &file, &svg)?;
        figures[n] = file;
        Ok(())
    };
    let style = ChartStyle::Local;
    ctx.log("Generating rigid-column fluid transient validation report…");

    // Case 1 — flow startup
    ctx.log("Case 1 — flow startup (tanh law)");
    let (l1, d1) = (100.0, 0.1);
    let a1 = (PI / 4.0) * d1 * d1;
    let f1 = 0.02;
    let (p_hi, p_lo) = (2e5, 1e5);
    let dp1 = p_hi - p_lo;
    let k1 = (f1 * l1) / (2.0 * RHO * d1 * a1 * a1);
    let mdot_inf = (dp1 / k1).sqrt();
    let tau1 = ((l1 / a1) * mdot_inf) / dp1;
    let v_inf = mdot_inf / (RHO * a1);
    let startup_analytic = |t: f64| mdot_inf * (t / tau1).dtanh();
    let mut pipe1 = Pipe::new(l1, d1, 0.0);
    pipe1.fixed_friction_factor = Some(f1);
    {
        let err = std::cell::RefCell::new(None);
        let ode = |_t: f64, y: &[f64]| -> Vec<f64> {
            let dpf = match drop(&pipe1, y[0]) {
                Ok(v) => v,
                Err(e) => {
                    *err.borrow_mut() = Some(e);
                    0.0
                }
            };
            vec![(a1 / l1) * (dp1 - dpf)]
        };
        let y_end = rk4_vec(&ode, &[0.0], 0.0, 4.0 * tau1, tau1 / 2000.0);
        if let Some(e) = err.into_inner() {
            return Err(e);
        }
        let dev = (y_end[0] - startup_analytic(4.0 * tau1)).abs() / mdot_inf;
        ctx.log(format!(
            "  tanh law vs RK4 of solver friction law: {} % at t = 4τ",
            exponential(dev * 100.0, 2)
        ));
    }
    let (t_end1, dt1_coarse, dt1_fine) = (12.0, 0.05, 0.0125);
    let startup_config = |dt: f64, inertia: bool| -> Result<NetworkConfig> {
        let mut comp = json!({ "type": "pipe", "length": l1, "diameter": d1, "roughness": 0, "frictionFactor": f1 });
        if inertia {
            comp["inertia"] = json!(true);
        }
        let mut b = branch("p1", "A", "B", comp);
        b["initialMdot"] = json!(0);
        net(
            "startup",
            dt,
            t_end1,
            vec![
                boundary("A", 0.0, 0.0, p_hi, 300.0),
                boundary("B", 1.0, 0.0, p_lo, 300.0),
            ],
            vec![b],
        )
    };
    let startup_stats = |res: &TransientResult| -> TraceStats {
        let times = &res.times;
        let sol = &res.branches["p1"].mdot;
        let r: Vec<f64> = times.iter().map(|t| startup_analytic(*t)).collect();
        let target = mdot_inf * 1f64.dtanh();
        let tau_measured = cross_time(times, sol, target, true);
        TraceStats {
            converged: res.converged,
            final_err: (sol[sol.len() - 1] - r[r.len() - 1]).abs() / mdot_inf,
            tau_err: (tau_measured - tau1).abs() / tau1,
            tau_measured,
            rms: rms_rel(sol, &r, mdot_inf),
        }
    };
    let start_coarse = run_transient(&startup_config(dt1_coarse, true)?)?;
    let start_fine = run_transient(&startup_config(dt1_fine, true)?)?;
    let start_no_inertia = run_transient(&startup_config(dt1_coarse, false)?)?;
    let sc = startup_stats(&start_coarse);
    let sf = startup_stats(&start_fine);
    ctx.log(format!(
        "  dt={}: converged={} finalErr={} tauErr={} rms={}",
        num(dt1_coarse),
        sc.converged,
        pct(sc.final_err, 3),
        pct(sc.tau_err, 2),
        pct(sc.rms, 2)
    ));
    ctx.log(format!(
        "  dt={}: converged={} finalErr={} tauErr={} rms={}",
        num(dt1_fine),
        sf.converged,
        pct(sf.final_err, 3),
        pct(sf.tau_err, 2),
        pct(sf.rms, 2)
    ));
    let dense = |f: &dyn Fn(f64) -> f64, t_end: f64, scale: f64| -> Vec<(f64, f64)> {
        (0..=300)
            .map(|i| {
                let t = (t_end * i as f64) / 300.0;
                (t, f(t) / scale)
            })
            .collect()
    };
    let m = |r: &TransientResult| r.branches["p1"].mdot.clone();
    write_fig(
        2,
        "startup-mdot",
        LineChart::new(
            "Flow startup: ṁ(t) under a step ΔP = 1 bar (tanh law)",
            "Time t [s]",
            "Mass flow rate ṁ [kg/s]",
            vec![
                Series::line(
                    "Analytical tanh law",
                    dense(&startup_analytic, t_end1, 1.0),
                    C_ANALYTIC,
                ),
                Series::markers(
                    &format!("Numerical, dt = {} s", num(dt1_coarse)),
                    every(&zip(&start_coarse.times, &m(&start_coarse)), 8),
                    C_BLUE,
                )
                .marker(MarkerShape::Circle),
                Series::markers(
                    &format!("Numerical, dt = {} s", num(dt1_fine)),
                    every(&zip(&start_fine.times, &m(&start_fine)), 48),
                    C_GREEN,
                )
                .marker(MarkerShape::Triangle),
                Series::line(
                    "Without inertia flag",
                    zip(&start_no_inertia.times, &m(&start_no_inertia)),
                    C_ORANGE,
                )
                .dash("4 4"),
            ],
        )
        .legend(Legend::BottomRight)
        .style(style)
        .render(),
    )?;

    // Case 2 — flow decay
    ctx.log("Case 2 — flow decay (hyperbolic law)");
    let mdot0 = mdot_inf;
    let tau_d = l1 / a1 / (k1 * mdot0);
    let decay_analytic = |t: f64| mdot0 / (1.0 + t / tau_d);
    let decay_config = |dt: f64| -> Result<NetworkConfig> {
        let mut b = branch(
            "p1",
            "A",
            "B",
            json!({ "type": "pipe", "length": l1, "diameter": d1, "roughness": 0, "frictionFactor": f1, "inertia": true }),
        );
        b["initialMdot"] = json!(mdot0);
        net(
            "decay",
            dt,
            t_end1,
            vec![
                boundary("A", 0.0, 0.0, p_lo, 300.0),
                boundary("B", 1.0, 0.0, p_lo, 300.0),
            ],
            vec![b],
        )
    };
    let decay_stats = |res: &TransientResult| -> TraceStats {
        let times = &res.times;
        let sol = &res.branches["p1"].mdot;
        let r: Vec<f64> = times.iter().map(|t| decay_analytic(*t)).collect();
        let tau_measured = cross_time(times, sol, mdot0 / 2.0, false);
        TraceStats {
            converged: res.converged,
            final_err: (sol[sol.len() - 1] - r[r.len() - 1]).abs() / mdot0,
            tau_err: (tau_measured - tau_d).abs() / tau_d,
            tau_measured,
            rms: rms_rel(sol, &r, mdot0),
        }
    };
    let decay_coarse = run_transient(&decay_config(dt1_coarse)?)?;
    let decay_fine = run_transient(&decay_config(dt1_fine)?)?;
    let dc = decay_stats(&decay_coarse);
    let df = decay_stats(&decay_fine);
    ctx.log(format!(
        "  dt={}: converged={} finalErr={} tauErr={} rms={}",
        num(dt1_coarse),
        dc.converged,
        pct(dc.final_err, 3),
        pct(dc.tau_err, 2),
        pct(dc.rms, 2)
    ));
    ctx.log(format!(
        "  dt={}: converged={} finalErr={} tauErr={} rms={}",
        num(dt1_fine),
        df.converged,
        pct(df.final_err, 3),
        pct(df.tau_err, 2),
        pct(df.rms, 2)
    ));
    write_fig(
        3,
        "decay-mdot",
        LineChart::new(
            "Flow decay after ΔP removal: ṁ(t) = ṁ₀/(1 + t/τ<tspan font-size=\"11\" dy=\"4\">d</tspan><tspan dy=\"-4\">)</tspan>",
            "Time t [s]",
            "Mass flow rate ṁ [kg/s]",
            vec![
                Series::line("Analytical hyperbolic law", dense(&decay_analytic, t_end1, 1.0), C_ANALYTIC),
                Series::markers(&format!("Numerical, dt = {} s", num(dt1_coarse)), every(&zip(&decay_coarse.times, &m(&decay_coarse)), 8), C_BLUE)
                    .marker(MarkerShape::Circle),
                Series::markers(&format!("Numerical, dt = {} s", num(dt1_fine)), every(&zip(&decay_fine.times, &m(&decay_fine)), 48), C_GREEN)
                    .marker(MarkerShape::Triangle),
            ],
        )
        .style(style)
        .render(),
    )?;

    // Case 3 — gas-cushion oscillator
    ctx.log("Case 3 — gas-cushion oscillator");
    let (l3, d3) = (10.0, 0.05);
    let a3 = (PI / 4.0) * d3 * d3;
    let rough3 = 1e-6;
    let (v_tot, vg0, npoly, p_eq, p_step) = (0.01, 0.005, 1.4, 1e5, 2e5);
    let (dt3, dt3_fine, t_end3) = (0.002, 0.0005, 5.0);
    let pipe3 = Pipe::new(l3, d3, rough3);
    let vw_eq = v_tot - vg0;
    let c_gas = p_eq * math::pow(vg0, npoly);
    let cs = Consts {
        a3,
        l3,
        v_tot,
        vg0,
        npoly,
        p_step,
        c_gas,
        vw_eq,
    };
    let osc_config = |dt: f64, roughness: f64| -> Result<NetworkConfig> {
        let mut r = boundary("R", 0.0, 0.0, p_eq, 300.0);
        r["pressureSchedule"] = json!([[0, p_step], [t_end3, p_step]]);
        let mut c = internal("C", 1.0, 0.0, p_eq, 300.0);
        c["volume"] = json!(v_tot);
        c["gasCushion"] = json!({ "initialGasVolume": vg0, "polytropicIndex": npoly });
        let mut b = branch(
            "p1",
            "R",
            "C",
            json!({ "type": "pipe", "length": l3, "diameter": d3, "roughness": roughness, "inertia": true }),
        );
        b["initialMdot"] = json!(0);
        net("osc", dt, t_end3, vec![r, c], vec![b])
    };
    let vg_eq_new = vg0 * math::pow(p_eq / p_step, 1.0 / npoly);
    let m_eff = RHO * l3 * a3;
    let k_eff = (npoly * p_step * a3 * a3) / vg_eq_new;
    let omega_lin = (k_eff / m_eff).sqrt();
    let t_lin = (2.0 * PI) / omega_lin;
    let osc_rk4 = oscillator_rk4(&cs, dt3, t_end3, &pipe3)?;
    let osc_rk4_fine = oscillator_rk4(&cs, dt3_fine, t_end3, &pipe3)?;
    let osc_sol = run_transient(&osc_config(dt3, rough3)?)?;
    let osc_sol_fine = run_transient(&osc_config(dt3_fine, rough3)?)?;
    let osc_stats =
        |times: &[f64], mdots: &[f64], ref_mdots: &[f64], converged: bool| -> OscStats {
            let peaks = find_peaks(mdots);
            let ref_peaks = find_peaks(ref_mdots);
            let period = mean_peak_spacing(&peaks, times);
            let ref_period = mean_peak_spacing(&ref_peaks, times);
            let mut ratio_sum = 0.0;
            for i in 1..peaks.len() {
                ratio_sum += peaks[i].1 / peaks[i - 1].1;
            }
            let first = peaks.first().map(|p| p.1).unwrap_or(f64::NAN);
            OscStats {
                converged,
                period,
                period_err_vs_lin: (period - t_lin).abs() / t_lin,
                period_err_vs_rk4: (period - ref_period).abs() / ref_period,
                first_peak: first,
                first_peak_err: (first - ref_peaks[0].1).abs() / ref_peaks[0].1,
                peak_ratio: if peaks.len() > 1 {
                    ratio_sum / (peaks.len() - 1) as f64
                } else {
                    f64::NAN
                },
                n_peaks: peaks.len(),
                rms: rms_rel(mdots, ref_mdots, ref_peaks[0].1),
            }
        };
    let rk4_own = |times: &[f64], mdots: &[f64]| -> (f64, f64, f64, usize) {
        let peaks = find_peaks(mdots);
        let mut ratio_sum = 0.0;
        for i in 1..peaks.len() {
            ratio_sum += peaks[i].1 / peaks[i - 1].1;
        }
        (
            mean_peak_spacing(&peaks, times),
            peaks[0].1,
            if peaks.len() > 1 {
                ratio_sum / (peaks.len() - 1) as f64
            } else {
                f64::NAN
            },
            peaks.len(),
        )
    };
    let osc_s = osc_stats(
        &osc_sol.times,
        &m(&osc_sol),
        &osc_rk4.mdots,
        osc_sol.converged,
    );
    let osc_sf = osc_stats(
        &osc_sol_fine.times,
        &m(&osc_sol_fine),
        &osc_rk4_fine.mdots,
        osc_sol_fine.converged,
    );
    let osc_r = rk4_own(&osc_rk4.times, &osc_rk4.mdots);
    let be_per_period = |dt: f64| (-PI * omega_lin * dt).dexp();
    ctx.log(format!(
        "  T_lin={} s  T_rk4={} s  T_solver(dt={})={} s ({} vs lin, {} vs RK4)",
        fmt(t_lin, 3),
        fmt(osc_r.0, 3),
        num(dt3),
        fmt(osc_s.period, 3),
        pct(osc_s.period_err_vs_lin, 1),
        pct(osc_s.period_err_vs_rk4, 1)
    ));
    let osc_sol_rough = run_transient(&osc_config(dt3, 1e-4)?)?;
    let osc_rk4_rough = oscillator_rk4(&cs, dt3, t_end3, &Pipe::new(l3, d3, 1e-4))?;
    let osc_s_rough = osc_stats(
        &osc_sol_rough.times,
        &m(&osc_sol_rough),
        &osc_rk4_rough.mdots,
        osc_sol_rough.converged,
    );
    let osc_r_rough = rk4_own(&osc_rk4_rough.times, &osc_rk4_rough.mdots);
    write_fig(
        4,
        "oscillator-mdot",
        LineChart::new(
            "Gas-cushion oscillator: ṁ(t), solver vs nonlinear RK4",
            "Time t [s]",
            "Mass flow rate ṁ [kg/s]",
            vec![
                Series::line(
                    "Nonlinear RK4 reference",
                    zip(&osc_rk4.times, &osc_rk4.mdots),
                    C_ANALYTIC,
                ),
                Series::markers(
                    &format!("Numerical, dt = {} s", num(dt3)),
                    every(&zip(&osc_sol.times, &m(&osc_sol)), 25),
                    C_BLUE,
                )
                .marker(MarkerShape::Circle),
                Series::line(
                    &format!("Numerical, dt = {} s", num(dt3_fine)),
                    zip(&osc_sol_fine.times, &m(&osc_sol_fine)),
                    C_RED,
                )
                .dash("6 4"),
            ],
        )
        .style(style)
        .render(),
    )?;
    let zoom_end = 1.4 * t_lin;
    let le = |v: Vec<(f64, f64)>| -> Vec<(f64, f64)> {
        v.into_iter().filter(|p| p.0 <= zoom_end).collect()
    };
    write_fig(
        5,
        "oscillator-first-period",
        LineChart::new(
            "Gas-cushion oscillator: first period detail",
            "Time t [s]",
            "Mass flow rate ṁ [kg/s]",
            vec![
                Series::line(
                    "Nonlinear RK4 reference",
                    le(zip(&osc_rk4_fine.times, &osc_rk4_fine.mdots)),
                    C_ANALYTIC,
                ),
                Series::markers(
                    &format!("Numerical, dt = {} s", num(dt3)),
                    every(&le(zip(&osc_sol.times, &m(&osc_sol))), 20),
                    C_BLUE,
                )
                .marker(MarkerShape::Circle),
                Series::markers(
                    &format!("Numerical, dt = {} s", num(dt3_fine)),
                    every(&le(zip(&osc_sol_fine.times, &m(&osc_sol_fine))), 80),
                    C_GREEN,
                )
                .marker(MarkerShape::Triangle),
            ],
        )
        .legend(Legend::BottomLeft)
        .style(style)
        .render(),
    )?;
    let c_p = &osc_sol.nodes["C"].pressure;
    write_fig(
        6,
        "oscillator-pressure",
        LineChart::new(
            "Gas-cushion oscillator: cushion pressure P(t)",
            "Time t [s]",
            "Cushion pressure [kPa]",
            vec![
                Series::line(
                    "Nonlinear RK4 reference",
                    osc_rk4
                        .times
                        .iter()
                        .enumerate()
                        .map(|(i, t)| (*t, osc_rk4.p_gas[i] / 1e3))
                        .collect(),
                    C_ANALYTIC,
                ),
                Series::markers(
                    &format!("Numerical, dt = {} s", num(dt3)),
                    every(
                        &osc_sol
                            .times
                            .iter()
                            .enumerate()
                            .map(|(i, t)| (*t, c_p[i] / 1e3))
                            .collect::<Vec<_>>(),
                        25,
                    ),
                    C_BLUE,
                )
                .marker(MarkerShape::Circle),
            ],
        )
        .style(style)
        .render(),
    )?;
    let osc_p_rms = rms_rel(c_p, &osc_rk4.p_gas, max_of(&osc_rk4.p_gas) - p_eq);

    // Case 4 — quasi-static compression
    ctx.log("Case 4 — gas-cushion compression");
    let (mdot4, dt4, t_end4) = (1.0, 0.01, 2.0);
    let mut cnode = internal("C", 1.0, 0.0, p_eq, 300.0);
    cnode["volume"] = json!(v_tot);
    cnode["gasCushion"] = json!({ "initialGasVolume": vg0, "polytropicIndex": npoly });
    let mut fs1 = branch(
        "fs1",
        "A",
        "C",
        json!({ "type": "flowSource", "massFlow": mdot4 }),
    );
    fs1["initialMdot"] = json!(mdot4);
    let comp_cfg = net(
        "cushion",
        dt4,
        t_end4,
        vec![boundary("A", 0.0, 0.0, p_eq, 300.0), cnode],
        vec![fs1],
    )?;
    let comp_vg = |t: f64| vg0 - (mdot4 / RHO) * t;
    let comp_p = |t: f64| p_eq * math::pow(vg0 / comp_vg(t), npoly);
    let comp_sol = run_transient(&comp_cfg)?;
    let cn = &comp_sol.nodes["C"];
    let gas_vol = cn.gas_volume.as_ref().unwrap();
    let mut comp_max_pv_dev: f64 = 0.0;
    for i in 0..comp_sol.times.len() {
        comp_max_pv_dev =
            comp_max_pv_dev.max((cn.pressure[i] * gas_vol[i].dpowf(npoly) - c_gas).abs() / c_gas);
    }
    let comp_ref_p: Vec<f64> = comp_sol.times.iter().map(|t| comp_p(*t)).collect();
    let last = comp_sol.times.len() - 1;
    let comp_final_err = (cn.pressure[last] - comp_p(t_end4)).abs() / comp_p(t_end4);
    let comp_rms = rms_rel(&cn.pressure, &comp_ref_p, comp_p(t_end4));
    let comp_vg_final_err = (gas_vol[last] - comp_vg(t_end4)).abs() / comp_vg(t_end4);
    write_fig(
        7,
        "cushion-compression",
        LineChart::new(
            "Quasi-static cushion compression: P(t) under constant inflow",
            "Time t [s]",
            "Cushion pressure [kPa]",
            vec![
                Series::line(
                    "Analytical polytropic law",
                    dense(&comp_p, t_end4, 1e3),
                    C_ANALYTIC,
                ),
                Series::markers(
                    &format!("Numerical, dt = {} s", num(dt4)),
                    every(
                        &comp_sol
                            .times
                            .iter()
                            .enumerate()
                            .map(|(i, t)| (*t, cn.pressure[i] / 1e3))
                            .collect::<Vec<_>>(),
                        8,
                    ),
                    C_BLUE,
                )
                .marker(MarkerShape::Circle),
            ],
        )
        .legend(Legend::TopLeft)
        .style(style)
        .render(),
    )?;

    // Schematic (drawn last so it carries the case parameters)
    {
        let (w, h) = (720.0, 470.0);
        let (y_a, y_b, y_c) = (126.0, 256.0, 396.0);
        let bar = |p: f64| fixed(p / 1e5, 0);
        let s: Vec<String> = vec![
            num(w),
            num(h),
            num(w / 2.0),
            row_caption(
                66.0,
                &format!(
                    "(a) Cases 1–2 — startup (step ΔP = {} bar) and decay (ΔP removed)",
                    bar(dp1)
                ),
            ),
            reservoir(
                48.0,
                y_a,
                &[
                    format!("P{}", sub("A")),
                    format!("{} bar — case 1", bar(p_hi)),
                    format!("{} bar — case 2", bar(p_lo)),
                ],
            ),
            pipe_rect(
                136.0,
                584.0,
                y_a,
                &format!(
                    "pipe, inertia: true · L = {} m, D = {} mm, f = {}",
                    num(l1),
                    num(d1 * 1000.0),
                    num(f1)
                ),
                Some(&format!("(L/A)·dṁ/dt + ΔP{}{}", sub("f"), rs("(ṁ)"))),
            ),
            flow_arrow(166.0, y_a, "ṁ(t)", false),
            reservoir(
                584.0,
                y_a,
                &[
                    format!("P{}", sub("B")),
                    format!("{} bar", bar(p_lo)),
                    "(fixed)".to_string(),
                ],
            ),
            row_caption(
                196.0,
                "(b) Case 3 — oscillator: reservoir pressure step against the gas spring",
            ),
            reservoir(
                48.0,
                y_b,
                &[
                    format!("P{}{}", sub("R"), rs("(t)")),
                    format!("{} → {} bar", bar(p_eq), bar(p_step)),
                    "step at t = 0".to_string(),
                ],
            ),
            pipe_rect(
                136.0,
                556.0,
                y_b,
                &format!(
                    "pipe, inertia: true · L = {} m, D = {} mm, roughness 10⁻⁶ m",
                    num(l3),
                    num(d3 * 1000.0)
                ),
                None,
            ),
            flow_arrow(166.0, y_b, "ṁ(t) — oscillates", true),
            cushion_tank(556.0, y_b, vg0, npoly, v_tot),
            row_caption(
                336.0,
                "(c) Case 4 — quasi-static compression: constant flow source, no pipe inertia",
            ),
            reservoir(
                48.0,
                y_c,
                &[
                    format!("P{}", sub("A")),
                    format!("{} bar", bar(p_eq)),
                    "(boundary)".to_string(),
                ],
            ),
            num(y_c),
            num(358.0),
            num(347.0),
            num(y_c - 5.5),
            num(y_c + 5.5),
            num(y_c - 30.0),
            fixed(mdot4, 1),
            cushion_tank(556.0, y_c, vg0, npoly, v_tot),
        ];
        write_fig(1, "schematic", render(T0, &s))?;
    }

    // Report
    let fig = |n: usize, caption: &str| {
        format!(
            "![Figure {n}](figures/fluid-transient/{})\n\n*Figure {n}. {caption}*",
            figures[n]
        )
    };
    let osc_len_fine = t_lin / dt3_fine / 1000.0;
    let bar = |p: f64| fixed(p / 1e5, 0);
    let slots: Vec<String> = vec![
        pct(f64::max(sf.rms, df.rms), 2), // 0
        pct(osc_s.period_err_vs_lin, 1),  // 1
        pct(osc_s.period_err_vs_rk4, 1),  // 2
        pct_sci(comp_max_pv_dev),         // 3
        fmt(tau1, 2),                     // 4
        num(RHO),                         // 5
        bar(dp1),                         // 6
        bar(p_eq),                        // 7
        bar(p_step),                      // 8
        num(mdot4),                       // 9
        num(l1),                          // 10
        fixed(d1 * 1000.0, 0),            // 11
        fixed(a1 * 1e3, 3),               // 12
        num(f1),                          // 13
        num(l3),                          // 14
        fixed(d3 * 1000.0, 0),            // 15
        num(v_tot * 1000.0),              // 16
        num(vg0 * 1000.0),                // 17
        num(npoly),                       // 18
        fig(
            1,
            "The three network topologies: (a) inertial pipe between two pressure boundaries (cases 1–2); (b) reservoir pressure step driving the liquid column against the trapped-gas cushion (case 3); (c) constant flow source compressing the cushion quasi-statically (case 4).",
        ), // 19
        fmt(mdot_inf, 2),                 // 20
        fmt(v_inf, 2),                    // 21
        fmt(tau1, 3),                     // 22
        fmt(tau_d, 3),                    // 23
        fmt(m_eff, 2),                    // 24
        fixed(vg_eq_new * 1000.0, 3),     // 25
        fmt(k_eff, 1),                    // 26
        fmt(omega_lin, 3),                // 27
        fmt(t_lin, 3),                    // 28
        num(t_end4),                      // 29
        fixed(comp_vg(t_end4) * 1000.0, 2), // 30
        fixed(comp_p(t_end4) / 1e3, 1),   // 31
        num(dt1_coarse),                  // 32
        num(dt1_fine),                    // 33
        fixed(tau1 / dt1_coarse, 0),      // 34
        fixed(tau1 / dt1_fine, 0),        // 35
        fixed(tau_d / dt1_coarse, 0),     // 36
        fixed(tau_d / dt1_fine, 0),       // 37
        num(dt3),                         // 38
        num(dt3_fine),                    // 39
        fixed(t_lin / dt3, 0),            // 40
        fixed(t_lin / dt3_fine, 0),       // 41
        num(dt4),                         // 42
        fixed(t_end4 / dt4, 0),           // 43
        sc.converged.to_string(),         // 44
        pct(sc.final_err, 2),             // 45
        pct(sc.tau_err, 2),               // 46
        pct(sc.rms, 2),                   // 47
        sf.converged.to_string(),         // 48
        pct(sf.final_err, 2),             // 49
        pct(sf.tau_err, 2),               // 50
        pct(sf.rms, 2),                   // 51
        dc.converged.to_string(),         // 52
        pct(dc.final_err, 2),             // 53
        pct(dc.tau_err, 2),               // 54
        pct(dc.rms, 2),                   // 55
        df.converged.to_string(),         // 56
        pct(df.final_err, 2),             // 57
        pct(df.tau_err, 2),               // 58
        pct(df.rms, 2),                   // 59
        osc_s.converged.to_string(),      // 60
        pct(osc_s.first_peak_err, 1),     // 61
        pct(osc_s.period_err_vs_rk4, 1),  // 62
        pct(osc_s.period_err_vs_lin, 1),  // 63
        pct(osc_s.rms, 1),                // 64
        osc_sf.converged.to_string(),     // 65
        pct(osc_sf.first_peak_err, 1),    // 66
        pct(osc_sf.period_err_vs_rk4, 1), // 67
        pct(osc_sf.period_err_vs_lin, 1), // 68
        pct(osc_sf.rms, 1),               // 69
        comp_sol.converged.to_string(),   // 70
        pct_sci(comp_final_err),          // 71
        pct_sci(comp_rms),                // 72
        fixed(sc.rms / sf.rms, 1),        // 73
        fmt(sc.tau_measured, 3),          // 74
        if sc.tau_measured > tau1 {
            "overestimates"
        } else {
            "underestimates"
        }
        .into(), // 75
        fixed(start_no_inertia.branches["p1"].mdot[1], 1), // 76
        fig(
            2,
            "Flow startup under a step ΔP: analytic tanh law vs backward-Euler solves at two time steps, plus the quasi-steady jump without the inertia flag.",
        ), // 77
        fig(
            3,
            "Flow decay after removal of the driving ΔP: analytic hyperbolic law vs numerical solution.",
        ), // 78
        osc_s.n_peaks.to_string(),        // 79
        num(t_end3),                      // 80
        osc_r.3.to_string(),              // 81
        fmt(osc_s.period, 3),             // 82
        fmt(osc_r.0, 3),                  // 83
        pct((osc_r.0 - t_lin).abs() / t_lin, 1), // 84
        fmt(osc_s.first_peak, 2),         // 85
        fmt(osc_r.1, 2),                  // 86
        fmt(osc_r.2, 3),                  // 87
        fmt(osc_s.peak_ratio, 3),         // 88
        fmt(omega_lin, 2),                // 89
        fmt(be_per_period(dt3), 3),       // 90
        fmt(be_per_period(dt3) * osc_r.2, 3), // 91
        fmt(be_per_period(dt3_fine), 3),  // 92
        fmt(osc_sf.peak_ratio, 3),        // 93
        fixed(osc_len_fine, 0),           // 94
        pct(osc_p_rms, 1),                // 95
        fmt(osc_r_rough.2, 3),            // 96
        fmt(osc_s_rough.peak_ratio, 3),   // 97
        pct(osc_s_rough.rms, 1),          // 98
        fig(
            4,
            "Gas-cushion oscillator: mass-flow trace, nonlinear RK4 reference vs solver at two time steps.",
        ), // 99
        fig(
            5,
            "First-period detail: both time steps track the RK4 trace closely; the coarse step loses a small amount of amplitude at the trough and second peak.",
        ), // 100
        fig(6, "Cushion pressure P(t): solver vs RK4 reference."), // 101
        fixed(cn.pressure[last] / 1e3, 1), // 102
        pct_sci(comp_vg_final_err),       // 103
        fixed(comp_vg(t_end4) * 1000.0, 3), // 104
        fig(
            7,
            "Quasi-static compression of the trapped-gas cushion: analytic polytropic law vs solver.",
        ), // 105
        pct(f64::max(sc.rms, dc.rms), 1), // 106
        pct(f64::max(osc_s.period_err_vs_rk4, 0.001), 1), // 107
    ];
    let _ = (osc_r_rough.0, osc_r_rough.3, join(["a"], ""));
    ctx.write_report("fluid-transient-report.md", &render(T1, &slots))
}
