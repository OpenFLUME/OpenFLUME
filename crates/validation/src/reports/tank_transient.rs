//! Lumped-tank transient validation report: ideal-gas blowdown, two-tank
//! equalization, fill heating and a scheduled-valve blowdown against RK4
//! references of the tank ODEs and closed forms.

use openflume_core::js_compat::js_sign;
use openflume_core::math::DetMath;
use openflume_core::schema::{NetworkConfig, TransientResult};
use serde_json::{Value, json};

use super::cfg::{boundary, branch, internal};
use super::charts::{ChartStyle, Legend, LineChart, MarkerShape, Mode, Series};
use super::jsfmt::{exponential, fixed, num};
use super::{Ctx, join, max_of, render, solve_transient};
use crate::error::{Error, Result};
use crate::network::{decode_config, require_valid};

const T0: &str = include_str!("templates/tank-transient-validation-report/t0.tmpl");
const T1: &str = include_str!("templates/tank-transient-validation-report/t1.tmpl");
const T2: &str = include_str!("templates/tank-transient-validation-report/t2.tmpl");

const GAMMA: f64 = 1.4;
const R_AIR: f64 = 287.0;
const MU_AIR: f64 = 1.8e-5;
fn cp() -> f64 {
    (GAMMA * R_AIR) / (GAMMA - 1.0)
}
fn cv() -> f64 {
    cp() - R_AIR
}

const C_ANALYTIC: &str = "#000000";
const C_BLUE: &str = "#1f5fa8";
const C_RED: &str = "#c0392b";
const C_GREEN: &str = "#1e8449";
const C_ORANGE: &str = "#d68910";

fn fluid() -> Value {
    json!({ "model": "idealGas", "params": { "R": R_AIR, "gamma": GAMMA, "mu": MU_AIR, "cp": cp() } })
}
fn to_bar(pa: f64) -> f64 {
    pa / 1e5
}
fn pct(x: f64, d: usize) -> String {
    format!("{} %", fixed(x * 100.0, d))
}
fn pct_smart(x: f64) -> String {
    let v = x * 100.0;
    if v == 0.0 {
        return "0 %".into();
    }
    if v >= 0.01 {
        format!("{} %", fixed(v, 2))
    } else {
        format!("{} %", exponential(v, 1))
    }
}

fn rk4_trace(
    f: &dyn Fn(f64, &[f64]) -> Vec<f64>,
    y0: &[f64],
    t_end: f64,
    h: f64,
) -> (Vec<f64>, Vec<Vec<f64>>) {
    let steps = (t_end / h).round() as usize;
    let dt = t_end / steps as f64;
    let mut y = y0.to_vec();
    let mut times = vec![0.0];
    let mut states = vec![y.clone()];
    let axpy = |y: &[f64], s: f64, k: &[f64]| -> Vec<f64> {
        y.iter().enumerate().map(|(j, v)| v + s * k[j]).collect()
    };
    for i in 0..steps {
        let t = i as f64 * dt;
        let k1 = f(t, &y);
        let k2 = f(t + dt / 2.0, &axpy(&y, dt / 2.0, &k1));
        let k3 = f(t + dt / 2.0, &axpy(&y, dt / 2.0, &k2));
        let k4 = f(t + dt, &axpy(&y, dt, &k3));
        y = y
            .iter()
            .enumerate()
            .map(|(j, v)| v + (dt / 6.0) * (k1[j] + 2.0 * k2[j] + 2.0 * k3[j] + k4[j]))
            .collect();
        times.push((i + 1) as f64 * dt);
        states.push(y.clone());
    }
    (times, states)
}

fn crit_pr() -> f64 {
    (2.0 / (GAMMA + 1.0)).dpowf(GAMMA / (GAMMA - 1.0))
}
fn choked_flux() -> f64 {
    GAMMA.sqrt() * (2.0 / (GAMMA + 1.0)).dpowf((GAMMA + 1.0) / (2.0 * (GAMMA - 1.0)))
}
fn isentropic_mdot(cda: f64, p_up: f64, p_down: f64, t_up: f64) -> f64 {
    if p_up <= 0.0 || t_up <= 0.0 {
        return 0.0;
    }
    let pr = p_down / p_up;
    if pr >= 1.0 {
        return 0.0;
    }
    let base = (cda * p_up) / (R_AIR * t_up).sqrt();
    if pr <= crit_pr() {
        return base * choked_flux();
    }
    let term =
        ((2.0 * GAMMA) / (GAMMA - 1.0)) * (pr.dpowf(2.0 / GAMMA) - pr.dpowf((GAMMA + 1.0) / GAMMA));
    if term <= 0.0 { 0.0 } else { base * term.sqrt() }
}

fn bisection(f: &dyn Fn(f64) -> f64, mut lo: f64, mut hi: f64, tol: f64, max_iter: usize) -> f64 {
    let mut flo = f(lo);
    let mut fhi = f(hi);
    if flo * fhi > 0.0 {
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

fn solve_validated(config: &NetworkConfig) -> Result<TransientResult> {
    require_valid("invalid network", config)
        .map_err(|e| Error::Network(format!("invalid network: {e}")))?;
    solve_transient(config)
}

struct RefTrace<'a> {
    h: f64,
    p: &'a [f64],
    t: &'a [f64],
}
fn ref_idx(t: f64, h: f64, len: usize) -> usize {
    ((t / h).round() as usize).min(len - 1)
}

struct TraceErrors {
    max_p: f64,
    max_t: f64,
    final_p: f64,
    final_t: f64,
}

fn tank_trace_errors(
    res: &TransientResult,
    node_id: &str,
    r: &RefTrace,
    pnorm: f64,
    tnorm: f64,
) -> TraceErrors {
    let node = &res.nodes[node_id];
    let (mut max_p, mut max_t): (f64, f64) = (0.0, 0.0);
    for i in 1..res.times.len() {
        let k = ref_idx(res.times[i], r.h, r.p.len());
        max_p = max_p.max((node.pressure[i] - r.p[k]).abs() / pnorm);
        max_t = max_t.max((node.temperature[i] - r.t[k]).abs() / tnorm);
    }
    let last = res.times.len() - 1;
    TraceErrors {
        max_p,
        max_t,
        final_p: (node.pressure[last] - r.p[r.p.len() - 1]).abs() / pnorm,
        final_t: (node.temperature[last] - r.t[r.t.len() - 1]).abs() / tnorm,
    }
}

fn mass_conservation_err(
    res: &TransientResult,
    node_id: &str,
    branch_id: &str,
    v: f64,
    rho0: f64,
) -> f64 {
    let mdots = &res.branches[branch_id].mdot;
    let mut integ = 0.0;
    for i in 1..mdots.len() {
        integ += mdots[i].abs() * (res.times[i] - res.times[i - 1]);
    }
    let dens = &res.nodes[node_id].density;
    let dm = (v * (rho0 - dens[dens.len() - 1])).abs();
    (integ - dm).abs() / dm
}

#[derive(Clone, Copy)]
struct CaseStats {
    max_p: f64,
    max_t: f64,
    final_p: f64,
    final_t: f64,
    cons: f64,
    steps: usize,
    converged: bool,
}

fn marker_pts(times: &[f64], vals: &[f64], step: usize, skip_first: bool) -> Vec<(f64, f64)> {
    let mut pts = Vec::new();
    for i in (if skip_first { 1 } else { 0 })..times.len() {
        if i % step != 0 && i != times.len() - 1 {
            continue;
        }
        pts.push((times[i], vals[i]));
    }
    pts
}

fn line_pts(times: &[f64], vals: &[f64], max_pts: usize) -> Vec<(f64, f64)> {
    let n = times.len();
    let step = usize::max(1, n / max_pts);
    let mut pts = Vec::new();
    let mut i = 0;
    while i < n {
        pts.push((times[i], vals[i]));
        i += step;
    }
    if pts[pts.len() - 1].0 != times[n - 1] {
        pts.push((times[n - 1], vals[n - 1]));
    }
    pts
}
fn lp(times: &[f64], vals: &[f64]) -> Vec<(f64, f64)> {
    line_pts(times, vals, 240)
}
fn bar(v: &[f64]) -> Vec<f64> {
    v.iter().map(|x| to_bar(*x)).collect()
}

fn net(
    name: &str,
    settings: Value,
    nodes: Vec<Value>,
    branches: Vec<Value>,
) -> Result<NetworkConfig> {
    decode_config(
        name,
        json!({
            "meta": { "name": name, "version": 2 },
            "settings": settings,
            "fluid": fluid(),
            "nodes": nodes,
            "branches": branches,
        }),
    )
}
fn tsettings(dt: f64, end: f64) -> Value {
    json!({ "mode": "transient", "dt": dt, "endTime": end, "tolerance": 1e-9, "maxIterations": 500, "relaxation": 0.9 })
}
fn with_volume(mut n: Value, v: f64) -> Value {
    n["volume"] = json!(v);
    n
}

struct BlowdownRun {
    dt: f64,
    res: TransientResult,
    stats: CaseStats,
    max_mdot: f64,
}

pub fn generate(ctx: &Ctx) -> Result<()> {
    let mut figures: Vec<String> = vec![String::new(); 14];
    let mut write_fig = |n: usize, name: &str, svg: String| -> Result<()> {
        let file = format!("fig{:02}-{name}.svg", n);
        ctx.write_figure("tank", &file, &svg)?;
        figures[n] = file;
        Ok(())
    };
    let style = ChartStyle::Local;
    let (cp_, cv_) = (cp(), cv());

    ctx.log("Generating tank transient validation report…");
    // Schematics
    {
        let (w, h, tx, ty, tw, th) = (720.0, 284.0, 110.0, 92.0, 150.0, 105.0);
        let yc = ty + th / 2.0;
        let (ox, bx) = (380.0, 560.0);
        let slots: Vec<String> = [
            w,
            h,
            w / 2.0,
            tx,
            ty,
            tw,
            th,
            tx + tw / 2.0,
            yc - 12.0,
            yc + 8.0,
            yc + 28.0,
            tx + tw,
            yc,
            ox - 22.0,
            ox - 34.0,
            yc - 6.0,
            yc + 6.0,
            ox - 18.0,
            yc - 16.0,
            ox,
            yc + 16.0,
            ox + 18.0,
            yc - 26.0,
            ox + 22.0,
            bx - 30.0,
            bx - 42.0,
            bx,
            yc - 2.0,
            yc + 14.0,
            ty + th + 34.0,
            ty + th + 52.0,
            ty + th + 70.0,
        ]
        .iter()
        .map(|v| num(*v))
        .collect();
        write_fig(1, "tank-schematic", render(T0, &slots))?;
    }
    {
        let (w, h, t1x, t2x, ty, tw, th) = (720.0, 200.0, 100.0, 470.0, 80.0, 150.0, 100.0);
        let yc = ty + th / 2.0;
        let ox = (t1x + tw + t2x) / 2.0;
        let slots: Vec<String> = [
            w,
            h,
            w / 2.0,
            t1x,
            ty,
            tw,
            th,
            t1x + tw / 2.0,
            yc - 12.0,
            yc + 6.0,
            yc + 24.0,
            t2x,
            t2x + tw / 2.0,
            t1x + tw,
            yc,
            ox - 22.0,
            ox - 34.0,
            yc - 6.0,
            ox - 18.0,
            yc - 16.0,
            ox,
            yc + 16.0,
            ox + 18.0,
            yc - 26.0,
            ox + 22.0,
            ty - 28.0,
            t1x + tw / 2.0 + 8.0,
            ty - 16.0,
        ]
        .iter()
        .map(|v| num(*v))
        .collect();
        write_fig(2, "twotank-schematic", render(T1, &slots))?;
    }

    // Cases 1 & 2 — blowdown
    ctx.log("Case 1 — adiabatic choked blowdown");
    let (bd_v, bd_p0, bd_t0, bd_pout, bd_a, bd_cd, bd_end) = (0.1, 1e6, 300.0, 1e5, 1e-4, 0.6, 8.0);
    let bd_cda = bd_cd * bd_a;
    let bd_m0 = (bd_p0 * bd_v) / (R_AIR * bd_t0);
    let bd_u0 = bd_m0 * cv_ * bd_t0;
    let bd_ode = |_t: f64, y: &[f64]| -> Vec<f64> {
        let (m, u) = (y[0], y[1]);
        let t = u / (m * cv_);
        let p = (m * R_AIR * t) / bd_v;
        let md = isentropic_mdot(bd_cda, p, bd_pout, t);
        vec![-md, -md * cp_ * t]
    };
    let bd_href = 1e-3;
    let (bd_ref_times, bd_ref_states) = rk4_trace(&bd_ode, &[bd_m0, bd_u0], bd_end, bd_href);
    let (mut bd_ref_t, mut bd_ref_p, mut bd_ref_mdot) = (Vec::new(), Vec::new(), Vec::new());
    for s in &bd_ref_states {
        let t = s[1] / (s[0] * cv_);
        let p = (s[0] * R_AIR * t) / bd_v;
        bd_ref_t.push(t);
        bd_ref_p.push(p);
        bd_ref_mdot.push(isentropic_mdot(bd_cda, p, bd_pout, t));
    }
    let bd_tau = bd_v / (bd_cda * choked_flux() * (R_AIR * bd_t0).sqrt());
    let bd_closed_m =
        |t: f64| (1.0 + ((GAMMA - 1.0) / 2.0) * (t / bd_tau)).dpowf(-2.0 / (GAMMA - 1.0));
    let bd_closed_p = |t: f64| bd_p0 * bd_closed_m(t).dpowf(GAMMA);
    let bd_closed_t = |t: f64| bd_t0 * bd_closed_m(t).dpowf(GAMMA - 1.0);
    let mut bd_closed_form_dev: f64 = 0.0;
    for i in 0..bd_ref_times.len() {
        bd_closed_form_dev =
            bd_closed_form_dev.max((bd_ref_p[i] - bd_closed_p(bd_ref_times[i])).abs() / bd_p0);
    }
    let bd_unchoke_p = bd_pout / crit_pr();
    let bd_final_pr = bd_pout / bd_ref_p[bd_ref_p.len() - 1];

    let run_blowdown = |dt: f64| -> Result<BlowdownRun> {
        let cfg = net(
            "tank blowdown validation",
            tsettings(dt, bd_end),
            vec![
                with_volume(internal("tank", 0.0, 0.0, bd_p0, bd_t0), bd_v),
                boundary("out", 1.0, 0.0, bd_pout, bd_t0),
            ],
            vec![branch(
                "o1",
                "tank",
                "out",
                json!({ "type": "orifice", "area": bd_a, "cd": bd_cd }),
            )],
        )?;
        let res = solve_validated(&cfg)?;
        let e = tank_trace_errors(
            &res,
            "tank",
            &RefTrace {
                h: bd_href,
                p: &bd_ref_p,
                t: &bd_ref_t,
            },
            bd_p0,
            bd_t0,
        );
        let cons = mass_conservation_err(&res, "tank", "o1", bd_v, bd_p0 / (R_AIR * bd_t0));
        let mut max_mdot: f64 = 0.0;
        for i in 1..res.times.len() {
            let k = ref_idx(res.times[i], bd_href, bd_ref_mdot.len());
            max_mdot =
                max_mdot.max((res.branches["o1"].mdot[i] - bd_ref_mdot[k]).abs() / bd_ref_mdot[0]);
        }
        let stats = CaseStats {
            max_p: e.max_p,
            max_t: e.max_t,
            final_p: e.final_p,
            final_t: e.final_t,
            cons,
            steps: res.times.len() - 1,
            converged: res.converged,
        };
        Ok(BlowdownRun {
            dt,
            res,
            stats,
            max_mdot,
        })
    };
    let bd_dts = [0.4, 0.2, 0.1, 0.05];
    let mut bd_runs = Vec::new();
    for dt in bd_dts {
        bd_runs.push(run_blowdown(dt)?);
    }
    let bd_fine = &bd_runs[bd_runs.len() - 1];
    for r in &bd_runs {
        ctx.log(format!(
            "  dt={}: converged={} maxP={} maxT={} finalP={} mdot={} cons={}",
            num(r.dt),
            r.stats.converged,
            pct(r.stats.max_p, 2),
            pct(r.stats.max_t, 2),
            pct(r.stats.final_p, 2),
            pct(r.max_mdot, 2),
            pct(r.stats.cons, 3)
        ));
    }
    let mut bd_orders = Vec::new();
    for i in 1..bd_runs.len() {
        bd_orders.push((bd_runs[i - 1].stats.final_p / bd_runs[i].stats.final_p).dlog2());
    }
    let bd_tank_p = &bd_fine.res.nodes["tank"].pressure;
    let bd_tank_t = &bd_fine.res.nodes["tank"].temperature;
    let bd_times = &bd_fine.res.times;
    let ls = |s: Series| s;
    write_fig(
        3,
        "blowdown-pressure",
        LineChart::new(
            "Adiabatic choked blowdown: tank pressure",
            "Time t [s]",
            "Tank pressure [bar]",
            vec![
                ls(Series::line(
                    "Analytical (RK4)",
                    lp(&bd_ref_times, &bar(&bd_ref_p)),
                    C_ANALYTIC,
                )),
                Series::line(
                    "Closed form (choked)",
                    lp(
                        &bd_ref_times,
                        &bd_ref_times
                            .iter()
                            .map(|t| to_bar(bd_closed_p(*t)))
                            .collect::<Vec<_>>(),
                    ),
                    C_ORANGE,
                )
                .dash("7 4"),
                Series::markers(
                    "Numerical, dt = 0.05 s",
                    marker_pts(bd_times, &bar(bd_tank_p), 8, false),
                    C_BLUE,
                )
                .marker(MarkerShape::Circle),
            ],
        )
        .style(style)
        .render(),
    )?;
    write_fig(
        4,
        "blowdown-temperature",
        LineChart::new(
            "Adiabatic choked blowdown: tank temperature",
            "Time t [s]",
            "Tank temperature [K]",
            vec![
                Series::line("Analytical (RK4)", lp(&bd_ref_times, &bd_ref_t), C_ANALYTIC),
                Series::line(
                    "Closed form T₀(m/m₀)^(γ−1)",
                    lp(
                        &bd_ref_times,
                        &bd_ref_times
                            .iter()
                            .map(|t| bd_closed_t(*t))
                            .collect::<Vec<_>>(),
                    ),
                    C_ORANGE,
                )
                .dash("7 4"),
                Series::markers(
                    "Numerical, dt = 0.05 s",
                    marker_pts(bd_times, bd_tank_t, 8, false),
                    C_BLUE,
                )
                .marker(MarkerShape::Circle),
            ],
        )
        .style(style)
        .render(),
    )?;
    write_fig(
        5,
        "blowdown-mdot",
        LineChart::new(
            "Adiabatic choked blowdown: vent mass flow rate",
            "Time t [s]",
            "Mass flow rate [kg/s]",
            vec![
                Series::line(
                    "Analytical (RK4)",
                    lp(&bd_ref_times, &bd_ref_mdot),
                    C_ANALYTIC,
                ),
                Series::markers(
                    "Numerical, dt = 0.05 s",
                    marker_pts(bd_times, &bd_fine.res.branches["o1"].mdot, 8, true),
                    C_BLUE,
                )
                .marker(MarkerShape::Circle),
            ],
        )
        .style(style)
        .render(),
    )?;
    ctx.log("Case 2 — time-step convergence study");
    let tank_p = |i: usize| bar(&bd_runs[i].res.nodes["tank"].pressure);
    write_fig(
        6,
        "dt-study-pressure",
        LineChart::new(
            "Time-step study: tank pressure during blowdown",
            "Time t [s]",
            "Tank pressure [bar]",
            vec![
                Series::line(
                    "Analytical (RK4)",
                    lp(&bd_ref_times, &bar(&bd_ref_p)),
                    C_ANALYTIC,
                ),
                Series::markers(
                    "Numerical, dt = 0.4 s",
                    marker_pts(&bd_runs[0].res.times, &tank_p(0), 1, false),
                    C_RED,
                )
                .marker(MarkerShape::Square),
                Series::markers(
                    "Numerical, dt = 0.2 s",
                    marker_pts(&bd_runs[1].res.times, &tank_p(1), 2, false),
                    C_GREEN,
                )
                .marker(MarkerShape::Triangle),
                Series::markers(
                    "Numerical, dt = 0.1 s",
                    marker_pts(&bd_runs[2].res.times, &tank_p(2), 4, false),
                    C_BLUE,
                )
                .marker(MarkerShape::Circle),
            ],
        )
        .style(style)
        .render(),
    )?;
    let both =
        |label: &str, f: &dyn Fn(&BlowdownRun) -> f64, color: &'static str, m: MarkerShape| {
            let mut s = Series::new(
                label,
                bd_runs.iter().map(|r| (r.dt, f(r) * 100.0)).collect(),
                color,
                Mode::Both,
            );
            s.marker = Some(m);
            s
        };
    write_fig(
        7,
        "dt-convergence",
        LineChart::new(
            "Time-step convergence: deviation from the RK4 reference",
            "Time step dt [s]",
            "Deviation [% of P₀ / T₀]",
            vec![
                both(
                    "Final tank pressure",
                    &|r| r.stats.final_p,
                    C_BLUE,
                    MarkerShape::Circle,
                ),
                both(
                    "Max pressure over trace",
                    &|r| r.stats.max_p,
                    C_RED,
                    MarkerShape::Square,
                ),
                both(
                    "Max temperature over trace",
                    &|r| r.stats.max_t,
                    C_GREEN,
                    MarkerShape::Triangle,
                ),
            ],
        )
        .legend(Legend::TopLeft)
        .style(style)
        .render(),
    )?;

    // Case 3 — two-tank equalization
    ctx.log("Case 3 — two-tank equalization");
    let (tt_v1, tt_v2, tt_p1_0, tt_p2_0, tt_t0, tt_a, tt_cd, tt_end, tt_dt) =
        (0.05, 0.1, 5e5, 2e5, 300.0, 1e-4, 0.6, 3.0, 0.05);
    let tt_m1_0 = (tt_p1_0 * tt_v1) / (R_AIR * tt_t0);
    let tt_m2_0 = (tt_p2_0 * tt_v2) / (R_AIR * tt_t0);
    let tt_ode = |_t: f64, y: &[f64]| -> Vec<f64> {
        let (m1, u1, m2, u2) = (y[0], y[1], y[2], y[3]);
        let t1 = u1 / (m1 * cv_);
        let t2 = u2 / (m2 * cv_);
        let p1 = (m1 * R_AIR * t1) / tt_v1;
        let p2 = (m2 * R_AIR * t2) / tt_v2;
        let dp = p1 - p2;
        let t_up = if dp > 0.0 { t1 } else { t2 };
        let md =
            isentropic_mdot(tt_cd * tt_a, f64::max(p1, p2), f64::min(p1, p2), t_up) * js_sign(dp);
        vec![-md, -md * cp_ * t_up, md, md * cp_ * t_up]
    };
    let tt_href = 5e-4;
    let (tt_ref_times, tt_ref_states) = rk4_trace(
        &tt_ode,
        &[
            tt_m1_0,
            tt_m1_0 * cv_ * tt_t0,
            tt_m2_0,
            tt_m2_0 * cv_ * tt_t0,
        ],
        tt_end,
        tt_href,
    );
    let (mut tt_ref_p1, mut tt_ref_p2, mut tt_ref_t1, mut tt_ref_t2) =
        (vec![], vec![], vec![], vec![]);
    for s in &tt_ref_states {
        let t1 = s[1] / (s[0] * cv_);
        let t2 = s[3] / (s[2] * cv_);
        tt_ref_p1.push((s[0] * R_AIR * t1) / tt_v1);
        tt_ref_p2.push((s[2] * R_AIR * t2) / tt_v2);
        tt_ref_t1.push(t1);
        tt_ref_t2.push(t2);
    }
    let tt_peq = (tt_p1_0 * tt_v1 + tt_p2_0 * tt_v2) / (tt_v1 + tt_v2);
    let tt_cfg = net(
        "two-tank equalization validation",
        tsettings(tt_dt, tt_end),
        vec![
            with_volume(internal("tank1", 0.0, 0.0, tt_p1_0, tt_t0), tt_v1),
            with_volume(internal("tank2", 1.0, 0.0, tt_p2_0, tt_t0), tt_v2),
            boundary("amb", 2.0, 0.0, 1e5, tt_t0),
        ],
        vec![
            branch(
                "o1",
                "tank1",
                "tank2",
                json!({ "type": "orifice", "area": tt_a, "cd": tt_cd }),
            ),
            branch(
                "v1",
                "tank1",
                "amb",
                json!({ "type": "valve", "area": 1e-4, "cd": tt_cd, "position": 0 }),
            ),
        ],
    )?;
    let tt_res = solve_validated(&tt_cfg)?;
    let tt_e1 = tank_trace_errors(
        &tt_res,
        "tank1",
        &RefTrace {
            h: tt_href,
            p: &tt_ref_p1,
            t: &tt_ref_t1,
        },
        tt_p1_0,
        tt_t0,
    );
    let tt_e2 = tank_trace_errors(
        &tt_res,
        "tank2",
        &RefTrace {
            h: tt_href,
            p: &tt_ref_p2,
            t: &tt_ref_t2,
        },
        tt_p1_0,
        tt_t0,
    );
    let tt_mass0 = tt_m1_0 + tt_m2_0;
    let mut tt_mass_drift: f64 = 0.0;
    for i in 0..tt_res.times.len() {
        let m = tt_res.nodes["tank1"].density[i] * tt_v1 + tt_res.nodes["tank2"].density[i] * tt_v2;
        tt_mass_drift = tt_mass_drift.max((m - tt_mass0).abs() / tt_mass0);
    }
    let abs_max = |v: &[f64]| max_of(&v[1..].iter().map(|x| x.abs()).collect::<Vec<_>>());
    let tt_max_orifice = abs_max(&tt_res.branches["o1"].mdot);
    let tt_max_valve = abs_max(&tt_res.branches["v1"].mdot);
    let tt_leak_ratio = tt_max_valve / tt_max_orifice;
    let tt_last = tt_res.times.len() - 1;
    let tt_final_p1 = tt_res.nodes["tank1"].pressure[tt_last];
    let tt_final_p2 = tt_res.nodes["tank2"].pressure[tt_last];
    let tt_final_t1 = tt_res.nodes["tank1"].temperature[tt_last];
    let tt_final_t2 = tt_res.nodes["tank2"].temperature[tt_last];
    let tt_peq_err1 = (tt_final_p1 - tt_peq).abs() / tt_peq;
    let tt_peq_err2 = (tt_final_p2 - tt_peq).abs() / tt_peq;
    let tt_stats = CaseStats {
        max_p: f64::max(tt_e1.max_p, tt_e2.max_p),
        max_t: f64::max(tt_e1.max_t, tt_e2.max_t),
        final_p: f64::max(tt_peq_err1, tt_peq_err2),
        final_t: f64::max(tt_e1.final_t, tt_e2.final_t),
        cons: tt_mass_drift,
        steps: tt_res.times.len() - 1,
        converged: tt_res.converged,
    };
    ctx.log(format!(
        "  converged={} maxP={} maxT={} Peq err={} massDrift={} leak={}",
        tt_stats.converged,
        pct(tt_stats.max_p, 2),
        pct(tt_stats.max_t, 2),
        pct(tt_stats.final_p, 2),
        pct(tt_mass_drift, 4),
        exponential(tt_leak_ratio, 1)
    ));
    let t1p = bar(&tt_res.nodes["tank1"].pressure);
    let t2p = bar(&tt_res.nodes["tank2"].pressure);
    write_fig(
        8,
        "twotank-pressure",
        LineChart::new(
            "Two-tank equalization: tank pressures",
            "Time t [s]",
            "Pressure [bar]",
            vec![
                Series::line(
                    "Tank 1 — analytical (RK4)",
                    lp(&tt_ref_times, &bar(&tt_ref_p1)),
                    C_ANALYTIC,
                ),
                Series::line(
                    "Tank 2 — analytical (RK4)",
                    lp(&tt_ref_times, &bar(&tt_ref_p2)),
                    C_ANALYTIC,
                )
                .dash("7 4"),
                Series::markers(
                    "Tank 1 — numerical",
                    marker_pts(&tt_res.times, &t1p, 3, false),
                    C_BLUE,
                )
                .marker(MarkerShape::Circle),
                Series::markers(
                    "Tank 2 — numerical",
                    marker_pts(&tt_res.times, &t2p, 3, false),
                    C_RED,
                )
                .marker(MarkerShape::Square),
                Series::line(
                    "Equilibrium (P₁V₁+P₂V₂)/(V₁+V₂)",
                    vec![(0.0, to_bar(tt_peq)), (tt_end, to_bar(tt_peq))],
                    C_GREEN,
                )
                .dash("2 4"),
            ],
        )
        .style(style)
        .render(),
    )?;
    write_fig(
        9,
        "twotank-temperature",
        LineChart::new(
            "Two-tank equalization: tank temperatures",
            "Time t [s]",
            "Temperature [K]",
            vec![
                Series::line(
                    "Tank 1 — analytical (RK4)",
                    lp(&tt_ref_times, &tt_ref_t1),
                    C_ANALYTIC,
                ),
                Series::line(
                    "Tank 2 — analytical (RK4)",
                    lp(&tt_ref_times, &tt_ref_t2),
                    C_ANALYTIC,
                )
                .dash("7 4"),
                Series::markers(
                    "Tank 1 — numerical",
                    marker_pts(&tt_res.times, &tt_res.nodes["tank1"].temperature, 3, false),
                    C_BLUE,
                )
                .marker(MarkerShape::Circle),
                Series::markers(
                    "Tank 2 — numerical",
                    marker_pts(&tt_res.times, &tt_res.nodes["tank2"].temperature, 3, false),
                    C_RED,
                )
                .marker(MarkerShape::Square),
            ],
        )
        .legend(Legend::CenterRight)
        .style(style)
        .render(),
    )?;

    // Case 4 — adiabatic fill
    ctx.log("Case 4 — adiabatic fill heating");
    let (fl_v, fl_p0, fl_psup, fl_tsup, fl_a, fl_k, fl_end, fl_dt) =
        (0.1, 1e5, 5e5, 300.0, 0.001, 10.0, 5.0, 0.05);
    let fl_rho_sup = fl_psup / (R_AIR * fl_tsup);
    let fl_mdot = |p: f64| {
        let dp = f64::max(fl_psup - p, 1e-6);
        fl_a * ((2.0 * fl_rho_sup * dp) / fl_k).sqrt()
    };
    let fl_m0 = (fl_p0 * fl_v) / (R_AIR * fl_tsup);
    let fl_ode = |_t: f64, y: &[f64]| -> Vec<f64> {
        let (m, u) = (y[0], y[1]);
        let t = u / (m * cv_);
        let p = (m * R_AIR * t) / fl_v;
        let md = fl_mdot(p);
        vec![md, md * cp_ * fl_tsup]
    };
    let fl_href = 5e-4;
    let (fl_ref_times, fl_ref_states) =
        rk4_trace(&fl_ode, &[fl_m0, fl_m0 * cv_ * fl_tsup], fl_end, fl_href);
    let (mut fl_ref_p, mut fl_ref_t) = (vec![], vec![]);
    for s in &fl_ref_states {
        let t = s[1] / (s[0] * cv_);
        fl_ref_t.push(t);
        fl_ref_p.push((s[0] * R_AIR * t) / fl_v);
    }
    let fl_tf_closed = (GAMMA * fl_tsup * fl_psup) / (fl_psup + (GAMMA - 1.0) * fl_p0);
    let fl_cfg = net(
        "adiabatic fill validation",
        tsettings(fl_dt, fl_end),
        vec![
            with_volume(internal("tank", 0.0, 0.0, fl_p0, fl_tsup), fl_v),
            boundary("sup", 1.0, 0.0, fl_psup, fl_tsup),
        ],
        vec![branch(
            "r1",
            "sup",
            "tank",
            json!({ "type": "resistance", "k": fl_k, "area": fl_a }),
        )],
    )?;
    let fl_res = solve_validated(&fl_cfg)?;
    let fl_e = tank_trace_errors(
        &fl_res,
        "tank",
        &RefTrace {
            h: fl_href,
            p: &fl_ref_p,
            t: &fl_ref_t,
        },
        fl_psup,
        fl_tsup,
    );
    let fl_cons = mass_conservation_err(&fl_res, "tank", "r1", fl_v, fl_p0 / (R_AIR * fl_tsup));
    let fl_last = fl_res.times.len() - 1;
    let fl_final_t = fl_res.nodes["tank"].temperature[fl_last];
    let fl_final_p = fl_res.nodes["tank"].pressure[fl_last];
    let fl_tf_closed_err = (fl_final_t - fl_tf_closed).abs() / fl_tf_closed;
    let fl_stats = CaseStats {
        max_p: fl_e.max_p,
        max_t: fl_e.max_t,
        final_p: fl_e.final_p,
        final_t: fl_e.final_t,
        cons: fl_cons,
        steps: fl_res.times.len() - 1,
        converged: fl_res.converged,
    };
    ctx.log(format!(
        "  converged={} maxP={} maxT={} T_final={} K (closed form {} K, err={}) cons={}",
        fl_stats.converged,
        pct(fl_stats.max_p, 2),
        pct(fl_stats.max_t, 2),
        fixed(fl_final_t, 1),
        fixed(fl_tf_closed, 1),
        pct(fl_tf_closed_err, 2),
        pct(fl_cons, 3)
    ));
    write_fig(
        10,
        "fill-pressure",
        LineChart::new(
            "Adiabatic fill: tank pressure",
            "Time t [s]",
            "Tank pressure [bar]",
            vec![
                Series::line(
                    "Analytical (RK4)",
                    lp(&fl_ref_times, &bar(&fl_ref_p)),
                    C_ANALYTIC,
                ),
                Series::markers(
                    "Numerical, dt = 0.05 s",
                    marker_pts(
                        &fl_res.times,
                        &bar(&fl_res.nodes["tank"].pressure),
                        5,
                        false,
                    ),
                    C_BLUE,
                )
                .marker(MarkerShape::Circle),
            ],
        )
        .legend(Legend::BottomRight)
        .style(style)
        .render(),
    )?;
    write_fig(
        11,
        "fill-temperature",
        LineChart::new(
            "Adiabatic fill: tank temperature (fill heating)",
            "Time t [s]",
            "Tank temperature [K]",
            vec![
                Series::line("Analytical (RK4)", lp(&fl_ref_times, &fl_ref_t), C_ANALYTIC),
                Series::line(
                    "Closed-form final T",
                    vec![(0.0, fl_tf_closed), (fl_end, fl_tf_closed)],
                    C_ORANGE,
                )
                .dash("2 4"),
                Series::markers(
                    "Numerical, dt = 0.05 s",
                    marker_pts(&fl_res.times, &fl_res.nodes["tank"].temperature, 5, false),
                    C_BLUE,
                )
                .marker(MarkerShape::Circle),
            ],
        )
        .legend(Legend::BottomRight)
        .style(style)
        .render(),
    )?;

    // Case 5 — scheduled valve
    ctx.log("Case 5 — blowdown through a scheduled valve");
    let (vs_v, vs_p0, vs_t0, vs_pamb, vs_cd, vs_avalve, vs_aorifice, vs_ramp_end, vs_end, vs_dt) =
        (0.1, 5e5, 300.0, 1e5, 0.6, 0.001, 0.001, 2.0, 4.0, 0.05);
    let vs_cdav = vs_cd * vs_avalve;
    let vs_cdao = vs_cd * vs_aorifice;
    let vs_pos = |t: f64| {
        if t <= vs_ramp_end {
            t / vs_ramp_end
        } else {
            1.0
        }
    };
    let vs_mdot_from_pt = |p_tank: f64, t_tank: f64, pos: f64| -> f64 {
        if p_tank <= vs_pamb {
            return 0.0;
        }
        let rho_tank = p_tank / (R_AIR * t_tank);
        let eff_cdav = f64::max(vs_cdav * pos, 1e-9);
        let orifice_mdot = |p_mid: f64| isentropic_mdot(vs_cdao, p_mid, vs_pamb, t_tank);
        let residual = |p_mid: f64| {
            let m = orifice_mdot(p_mid);
            p_tank - p_mid - (m * m) / (2.0 * rho_tank * eff_cdav * eff_cdav)
        };
        orifice_mdot(bisection(&residual, vs_pamb, p_tank, 1e-9, 200))
    };
    let vs_m0 = (vs_p0 * vs_v) / (R_AIR * vs_t0);
    let vs_ode = |t: f64, y: &[f64]| -> Vec<f64> {
        let (m, u) = (y[0], y[1]);
        let tt = u / (m * cv_);
        let p = (m * R_AIR * tt) / vs_v;
        let md = vs_mdot_from_pt(p, tt, vs_pos(t));
        vec![-md, -md * cp_ * tt]
    };
    let vs_href = vs_dt / 20.0;
    let (vs_ref_times, vs_ref_states) =
        rk4_trace(&vs_ode, &[vs_m0, vs_m0 * cv_ * vs_t0], vs_end, vs_href);
    let (mut vs_ref_p, mut vs_ref_t, mut vs_ref_mdot) = (vec![], vec![], vec![]);
    for (i, s) in vs_ref_states.iter().enumerate() {
        let t = s[1] / (s[0] * cv_);
        let p = (s[0] * R_AIR * t) / vs_v;
        vs_ref_p.push(p);
        vs_ref_t.push(t);
        vs_ref_mdot.push(vs_mdot_from_pt(p, t, vs_pos(vs_ref_times[i])));
    }
    let vs_peak_mdot = max_of(&vs_ref_mdot);
    let vs_cfg = net(
        "scheduled-valve blowdown validation",
        tsettings(vs_dt, vs_end),
        vec![
            with_volume(internal("tank", 0.0, 0.0, vs_p0, vs_t0), vs_v),
            with_volume(internal("mid", 1.0, 0.0, vs_p0, vs_t0), 1e-6),
            boundary("amb", 2.0, 0.0, vs_pamb, vs_t0),
        ],
        vec![
            branch(
                "v1",
                "tank",
                "mid",
                json!({
                    "type": "valve", "area": vs_avalve, "cd": vs_cd, "position": 0,
                    "positionSchedule": [[0, 0], [vs_ramp_end, 1], [vs_end, 1]],
                }),
            ),
            branch(
                "o1",
                "mid",
                "amb",
                json!({ "type": "orifice", "area": vs_aorifice, "cd": vs_cd }),
            ),
        ],
    )?;
    let vs_res = solve_validated(&vs_cfg)?;
    let vs_e = tank_trace_errors(
        &vs_res,
        "tank",
        &RefTrace {
            h: vs_href,
            p: &vs_ref_p,
            t: &vs_ref_t,
        },
        vs_p0,
        vs_t0,
    );
    let vs_cons = mass_conservation_err(&vs_res, "tank", "o1", vs_v, vs_p0 / (R_AIR * vs_t0));
    let mut vs_max_mdot: f64 = 0.0;
    for i in 1..vs_res.times.len() {
        let k = ref_idx(vs_res.times[i], vs_href, vs_ref_mdot.len());
        vs_max_mdot =
            vs_max_mdot.max((vs_res.branches["o1"].mdot[i] - vs_ref_mdot[k]).abs() / vs_peak_mdot);
    }
    let vs_stats = CaseStats {
        max_p: vs_e.max_p,
        max_t: vs_e.max_t,
        final_p: vs_e.final_p,
        final_t: vs_e.final_t,
        cons: vs_cons,
        steps: vs_res.times.len() - 1,
        converged: vs_res.converged,
    };
    let vs_last = vs_res.times.len() - 1;
    let vs_final_p = vs_res.nodes["tank"].pressure[vs_last];
    let vs_final_t = vs_res.nodes["tank"].temperature[vs_last];
    ctx.log(format!(
        "  converged={} maxP={} maxT={} finalP={} mdot={} cons={}",
        vs_stats.converged,
        pct(vs_stats.max_p, 2),
        pct(vs_stats.max_t, 2),
        pct(vs_stats.final_p, 2),
        pct(vs_max_mdot, 2),
        pct(vs_cons, 3)
    ));
    write_fig(
        12,
        "valve-pressure",
        LineChart::new(
            "Scheduled-valve blowdown: tank pressure",
            "Time t [s]",
            "Tank pressure [bar]",
            vec![
                Series::line(
                    "Analytical (RK4, scheduled area)",
                    lp(&vs_ref_times, &bar(&vs_ref_p)),
                    C_ANALYTIC,
                ),
                Series::markers(
                    "Numerical, dt = 0.05 s",
                    marker_pts(
                        &vs_res.times,
                        &bar(&vs_res.nodes["tank"].pressure),
                        4,
                        false,
                    ),
                    C_BLUE,
                )
                .marker(MarkerShape::Circle),
            ],
        )
        .style(style)
        .render(),
    )?;
    write_fig(
        13,
        "valve-mdot",
        LineChart::new(
            "Scheduled-valve blowdown: vent mass flow rate",
            "Time t [s]",
            "Mass flow rate [kg/s]",
            vec![
                Series::line(
                    "Analytical (RK4, scheduled area)",
                    lp(&vs_ref_times, &vs_ref_mdot),
                    C_ANALYTIC,
                ),
                Series::markers(
                    "Numerical, dt = 0.05 s",
                    marker_pts(&vs_res.times, &vs_res.branches["o1"].mdot, 4, true),
                    C_BLUE,
                )
                .marker(MarkerShape::Circle),
            ],
        )
        .style(style)
        .render(),
    )?;

    // Report
    let fig = |n: usize, caption: &str| {
        format!(
            "![Figure {n}](figures/tank/{})\n\n*Figure {n}. {caption}*",
            figures[n]
        )
    };
    let stats_row = |name: &str, s: &CaseStats| {
        format!(
            "| {name} | {} | {} | {} | {} | {} | {} |",
            pct(s.max_p, 2),
            pct(s.max_t, 2),
            pct(s.final_p, 3),
            pct(s.final_t, 3),
            pct(s.cons, 3),
            s.steps
        )
    };
    let bd_dts_join = |sep: &str| join(bd_dts.iter().map(|d| num(*d)), sep);
    let bd_stats = &bd_fine.stats;
    let last_of = |v: &[f64]| v[v.len() - 1];
    let slots: Vec<String> = vec![
        pct(
            max_of(&[
                bd_stats.max_p,
                bd_stats.max_t,
                tt_stats.max_p,
                tt_stats.max_t,
                fl_stats.max_p,
                fl_stats.max_t,
                vs_stats.max_p,
                vs_stats.max_t,
            ]),
            1,
        ), // 0
        pct(vs_max_mdot, 1), // 1
        pct(
            max_of(&[bd_stats.cons, fl_stats.cons, vs_stats.cons, tt_stats.cons]),
            3,
        ), // 2
        num(GAMMA),          // 3
        num(R_AIR),          // 4
        fixed(cp_, 1),       // 5
        fixed(cv_, 1),       // 6
        num(bd_v),           // 7
        fixed(to_bar(bd_p0), 0), // 8
        bd_dts_join(" / "),  // 9
        num(tt_v1),          // 10
        fixed(to_bar(tt_p1_0), 0), // 11
        num(tt_v2),          // 12
        fixed(to_bar(tt_p2_0), 0), // 13
        num(fl_v),           // 14
        fixed(to_bar(fl_p0), 0), // 15
        fixed(to_bar(fl_psup), 0), // 16
        num(vs_v),           // 17
        fixed(to_bar(vs_p0), 0), // 18
        num(vs_ramp_end),    // 19
        num(bd_cd),          // 20
        fixed(to_bar(bd_pout), 0), // 21
        fixed(crit_pr(), 4), // 22
        num(bd_end),         // 23
        fixed(to_bar(last_of(&bd_ref_p)), 2), // 24
        fixed(to_bar(bd_unchoke_p), 2), // 25
        fixed(bd_final_pr, 3), // 26
        fixed(crit_pr(), 3), // 27
        num(fl_tsup),        // 28
        num(fl_k),           // 29
        num(fl_a),           // 30
        fig(
            1,
            "Lumped tank connected to a pressure boundary through a flow component (cases 1, 2, 4, 5).",
        ), // 31
        exponential(tt_cd * tt_a, 1), // 32
        num(tt_t0),          // 33
        if tt_max_valve == 0.0 {
            "0".into()
        } else {
            exponential(tt_max_valve, 1)
        }, // 34
        fig(2, "Two-tank equalization layout (case 3)."), // 35
        fixed(bd_href * 1000.0, 0), // 36
        fixed(tt_href * 1000.0, 1), // 37
        fixed(vs_href * 1000.0, 1), // 38
        fixed(bd_tau, 3),    // 39
        pct_smart(bd_closed_form_dev), // 40
        fixed(to_bar(tt_peq), 2), // 41
        fixed(fl_tf_closed, 1), // 42
        fixed(GAMMA * fl_tsup, 0), // 43
        num(fl_end),         // 44
        bd_dts_join(", "),   // 45
        join(bd_runs.iter().map(|r| r.stats.steps), " / "), // 46
        pct(bd_runs[0].stats.final_p, 2), // 47
        num(bd_dts[0]),      // 48
        pct(bd_stats.final_p, 2), // 49
        num(bd_dts[3]),      // 50
        join(bd_orders.iter().map(|o| fixed(*o, 2)), ", "), // 51
        pct(bd_runs[0].stats.max_p, 1), // 52
        join(
            bd_runs.iter().map(|r| {
                format!(
                    "| {} | {} | {} | {} | {} | {} |",
                    num(r.dt),
                    r.stats.steps,
                    pct(r.stats.max_p, 2),
                    pct(r.stats.max_t, 2),
                    pct(r.stats.final_p, 2),
                    pct(r.max_mdot, 2)
                )
            }),
            "\n",
        ), // 53
        fig(
            6,
            "Time-step study: blowdown pressure traces at dt = 0.4, 0.2, and 0.1 s against the RK4 reference.",
        ), // 54
        fig(
            7,
            "Deviation from the RK4 reference versus time step: near-linear decay confirms first-order backward-Euler convergence.",
        ), // 55
        stats_row("1 — Choked blowdown (dt = 0.05 s)", bd_stats), // 56
        stats_row(
            &format!(
                "3 — Two-tank equalization (vs P_eq{})",
                if tt_stats.converged {
                    ""
                } else {
                    ", not converged"
                }
            ),
            &tt_stats,
        ), // 57
        stats_row("4 — Adiabatic fill", &fl_stats), // 58
        stats_row("5 — Scheduled valve", &vs_stats), // 59
        num(bd_t0),          // 60
        pct(1.0 - bd_ref_states[bd_ref_states.len() - 1][0] / bd_m0, 1), // 61
        fixed(bd_m0, 3),     // 62
        fixed(last_of(&bd_ref_t), 1), // 63
        pct(bd_stats.max_p, 2), // 64
        pct(bd_stats.max_t, 2), // 65
        pct(bd_fine.max_mdot, 2), // 66
        pct_smart(bd_stats.cons), // 67
        fig(
            3,
            "Tank pressure during choked adiabatic blowdown: RK4 reference, choked closed form, and solver.",
        ), // 68
        fig(
            4,
            "Tank temperature during choked adiabatic blowdown: the gas cools following T/T₀ = (m/m₀)^(γ−1).",
        ), // 69
        fig(5, "Vent mass flow rate during choked blowdown."), // 70
        fixed(to_bar(tt_final_p1), 3), // 71
        fixed(to_bar(tt_final_p2), 3), // 72
        pct_smart(f64::max(tt_peq_err1, tt_peq_err2)), // 73
        pct(tt_stats.max_p, 2), // 74
        fixed(tt_final_t1, 1), // 75
        fixed(tt_final_t2, 1), // 76
        fixed(last_of(&tt_ref_t1), 1), // 77
        fixed(last_of(&tt_ref_t2), 1), // 78
        pct_smart(tt_mass_drift), // 79
        fig(
            8,
            "Two-tank equalization: both tank pressures converge to the closed-form equilibrium (P₁V₁+P₂V₂)/(V₁+V₂).",
        ), // 80
        fig(
            9,
            "Two-tank equalization: the discharging tank cools, the receiving tank heats.",
        ), // 81
        fixed(fl_final_t, 1), // 82
        pct_smart(fl_tf_closed_err), // 83
        fixed(to_bar(fl_final_p), 3), // 84
        pct(fl_stats.max_p, 2), // 85
        pct(fl_stats.max_t, 2), // 86
        pct_smart(fl_stats.cons), // 87
        fig(
            10,
            "Tank pressure during adiabatic charging from a constant-pressure supply.",
        ), // 88
        fig(
            11,
            "Tank temperature during adiabatic charging: fill heating carries the contents above the supply temperature toward the γT_s limit.",
        ), // 89
        fixed(to_bar(vs_pamb), 0), // 90
        fixed(to_bar(vs_final_p), 3), // 91
        fixed(to_bar(last_of(&vs_ref_p)), 3), // 92
        fixed(vs_final_t, 1), // 93
        fixed(last_of(&vs_ref_t), 1), // 94
        fixed(vs_peak_mdot, 3), // 95
        pct(vs_stats.max_p, 2), // 96
        pct(vs_max_mdot, 2), // 97
        pct_smart(vs_stats.cons), // 98
        fig(
            12,
            "Tank pressure during blowdown through a valve following a linear opening schedule.",
        ), // 99
        fig(
            13,
            "Vent mass flow during the scheduled-valve blowdown: the flow follows the valve ramp, peaks, and collapses as the tank empties.",
        ), // 100
        pct_smart(tt_stats.final_p), // 101
    ];
    let _ = (
        bd_closed_t(0.0),
        tt_stats.final_t,
        fl_stats.final_t,
        vs_stats.final_t,
    );
    ctx.write_report("tank-transient-report.md", &render(T2, &slots))
}
