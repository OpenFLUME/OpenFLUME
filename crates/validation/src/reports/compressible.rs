//! Compressible-flow validation report
//! (`scripts/compressible-validation-report.ts`): Fanno, Rayleigh, combined
//! friction + heat and converging–diverging nozzle flow of an ideal gas
//! against RK4 integration of the generalized 1-D flow equations.

use openflume_core::math::DetMath;
use openflume_core::schema::NetworkConfig;
use serde_json::{Value, json};

use super::cfg::{boundary, branch, run_steady_unchecked_converged};
use super::charts::{ChartStyle, Legend, LineChart, MarkerShape, Series};
use super::jsfmt::{fixed, num};
use super::{Ctx, join, render};
use crate::error::Result;
use crate::network::{decode_config, require_valid};

const T0: &str = include_str!("templates/compressible-validation-report/t0.tmpl");
const T1: &str = include_str!("templates/compressible-validation-report/t1.tmpl");
const T2: &str = include_str!("templates/compressible-validation-report/t2.tmpl");
const T3: &str = include_str!("templates/compressible-validation-report/t3.tmpl");

const GAMMA: f64 = 1.4;
const R_N2: f64 = 296.8;
const MU_N2: f64 = 1.78e-5;
const PSI: f64 = 6894.757;
const INCH: f64 = 0.0254;
const BTU: f64 = 1055.056;
const PI: f64 = std::f64::consts::PI;

const C_ANALYTIC: &str = "#000000";
const C_BLUE: &str = "#1f5fa8";
const C_RED: &str = "#c0392b";
const C_GREEN: &str = "#1e8449";

fn cp() -> f64 {
    (GAMMA * R_N2) / (GAMMA - 1.0)
}
fn p1() -> f64 {
    50.0 * PSI
}
fn t1() -> f64 {
    ((80.0 - 32.0) * 5.0) / 9.0 + 273.15
}
fn d_pipe() -> f64 {
    6.0 * INCH
}
fn to_psia(pa: f64) -> f64 {
    pa / PSI
}
fn to_rankine(k: f64) -> f64 {
    k * 1.8
}
fn to_inch(m: f64) -> f64 {
    m / INCH
}
fn pct(x: f64, d: usize) -> String {
    format!("{} %", fixed(x * 100.0, d))
}

struct DuctDef {
    d: Box<dyn Fn(f64) -> f64>,
    d_ddx: Box<dyn Fn(f64) -> f64>,
    f: f64,
    q: f64,
    p1: f64,
    t1: f64,
    m1: f64,
}

fn area_of(d: f64) -> f64 {
    (PI / 4.0) * d * d
}
fn sound_speed(t: f64) -> f64 {
    (GAMMA * R_N2 * t).sqrt()
}
fn analytic_mdot(d: &DuctDef) -> f64 {
    let rho1 = d.p1 / (R_N2 * d.t1);
    rho1 * d.m1 * sound_speed(d.t1) * area_of((d.d)(0.0))
}

#[derive(Clone, Copy)]
struct DuctStation {
    x: f64,
    m: f64,
    #[allow(dead_code)]
    t0: f64,
    t: f64,
    p: f64,
}

fn integrate_duct(d: &DuctDef, xs: &[f64], substeps: usize, m_max: f64) -> Vec<DuctStation> {
    let mdot = analytic_mdot(d);
    let t0_in = d.t1 * (1.0 + ((GAMMA - 1.0) / 2.0) * d.m1 * d.m1);
    let a0 = area_of((d.d)(0.0));
    let rhs = |x: f64, m: f64, t0: f64| -> (f64, f64) {
        let dd = (d.d)(x);
        let a = area_of(dd);
        let da_dx = (PI / 2.0) * dd * (d.d_ddx)(x);
        let dt0dx = (d.q * PI * dd) / (mdot * cp());
        let m2 = m * m;
        let coeff = (m * (1.0 + ((GAMMA - 1.0) / 2.0) * m2)) / (1.0 - m2);
        let dmdx = coeff
            * (((GAMMA * m2) / 2.0) * (d.f / dd) + ((1.0 + GAMMA * m2) / (2.0 * t0)) * dt0dx
                - da_dx / a);
        (dmdx, dt0dx)
    };
    let station_of = |x: f64, m: f64, t0: f64| -> DuctStation {
        let t = t0 / (1.0 + ((GAMMA - 1.0) / 2.0) * m * m);
        let p = d.p1 * ((a0 * d.m1) / (area_of((d.d)(x)) * m)) * (t / d.t1).sqrt();
        DuctStation { x, m, t0, t, p }
    };
    let mut m = d.m1;
    let mut t0 = t0_in;
    let mut out = vec![station_of(0.0, m, t0)];
    for i in 1..xs.len() {
        let h = (xs[i] - xs[i - 1]) / substeps as f64;
        let mut x = xs[i - 1];
        let mut choked = false;
        for _ in 0..substeps {
            let (k1m, k1t) = rhs(x, m, t0);
            let (k2m, k2t) = rhs(x + h / 2.0, m + (h / 2.0) * k1m, t0 + (h / 2.0) * k1t);
            let (k3m, k3t) = rhs(x + h / 2.0, m + (h / 2.0) * k2m, t0 + (h / 2.0) * k2t);
            let (k4m, k4t) = rhs(x + h, m + h * k3m, t0 + h * k3t);
            m += (h / 6.0) * (k1m + 2.0 * k2m + 2.0 * k3m + k4m);
            t0 += (h / 6.0) * (k1t + 2.0 * k2t + 2.0 * k3t + k4t);
            x += h;
            if !(m < m_max) {
                choked = true;
                break;
            }
        }
        if choked {
            break;
        }
        out.push(station_of(xs[i], m, t0));
    }
    out
}
fn integrate(d: &DuctDef, xs: &[f64]) -> Vec<DuctStation> {
    integrate_duct(d, xs, 4000, 0.9995)
}

fn fanno_fl_star_over_d(m: f64) -> f64 {
    let m2 = m * m;
    (1.0 - m2) / (GAMMA * m2)
        + ((1.0 + GAMMA) / (2.0 * GAMMA))
            * (((1.0 + GAMMA) * m2) / (2.0 + (GAMMA - 1.0) * m2)).dln()
}
fn fanno_p_over_pstar(m: f64) -> f64 {
    (1.0 / m) * ((GAMMA + 1.0) / (2.0 + (GAMMA - 1.0) * m * m)).sqrt()
}
fn rayleigh_t0_over_t0star(m: f64) -> f64 {
    let m2 = m * m;
    ((GAMMA + 1.0) * m2 * (2.0 + (GAMMA - 1.0) * m2)) / (1.0 + GAMMA * m2).dpowf(2.0)
}
fn rayleigh_p_over_pstar(m: f64) -> f64 {
    (GAMMA + 1.0) / (1.0 + GAMMA * m * m)
}

fn cosine_grid(l: f64, n: usize) -> Vec<f64> {
    let mut xs: Vec<f64> = (0..=n)
        .map(|i| (l / 2.0) * (1.0 - (PI * i as f64 / n as f64).dcos()))
        .collect();
    xs[0] = 0.0;
    xs[n] = l;
    xs
}
fn uniform_grid(l: f64, n: usize) -> Vec<f64> {
    (0..=n).map(|i| (l * i as f64) / n as f64).collect()
}

#[derive(Clone, Default)]
struct DuctOpts {
    exit_p: f64,
    exit_t: f64,
    guess: Option<(Vec<f64>, Vec<f64>)>,
    initial_mdot: Option<f64>,
    relaxation: Option<f64>,
    scheme: Option<&'static str>,
}

fn build_duct_network(d: &DuctDef, xs: &[f64], o: &DuctOpts) -> Result<NetworkConfig> {
    let n = xs.len() - 1;
    let cv_heat = |i: usize| -> f64 {
        if d.q == 0.0 {
            return 0.0;
        }
        let mut lo = (xs[i - 1] + xs[i]) / 2.0;
        let mut hi = (xs[i] + xs[i + 1]) / 2.0;
        if i == 1 {
            lo = xs[0];
        }
        if i == n - 1 {
            hi = xs[n];
        }
        let dmid = (d.d)((lo + hi) / 2.0);
        d.q * PI * dmid * (hi - lo)
    };
    let mut nodes: Vec<Value> = Vec::new();
    let mut branches: Vec<Value> = Vec::new();
    for i in 0..=n {
        let frac = xs[i] / xs[n];
        let pguess = o
            .guess
            .as_ref()
            .map(|g| g.0[i])
            .unwrap_or(d.p1 + (o.exit_p - d.p1) * frac);
        let tguess = o.guess.as_ref().map(|g| g.1[i]).unwrap_or(d.t1);
        if i == 0 {
            nodes.push(boundary("n0", 0.0, 0.0, d.p1, d.t1));
        } else if i == n {
            nodes.push(boundary(
                &format!("n{i}"),
                i as f64 * 40.0,
                0.0,
                o.exit_p,
                o.exit_t,
            ));
        } else {
            let mut nd = json!({
                "id": format!("n{i}"), "type": "internal", "x": i as f64 * 40.0, "y": 0,
                "pressure": pguess, "temperature": tguess,
            });
            if d.q != 0.0 {
                nd["heatInput"] = json!(cv_heat(i));
            }
            nodes.push(nd);
        }
    }
    for i in 0..n {
        let din = (d.d)(xs[i]);
        let dout = (d.d)(xs[i + 1]);
        let mut comp = json!({
            "type": "pipe", "length": xs[i + 1] - xs[i], "diameter": din,
            "roughness": 0, "frictionFactor": d.f,
        });
        if (dout - din).abs() > 1e-12 {
            comp["diameterOut"] = json!(dout);
        }
        let mut b = branch(
            &format!("b{i}"),
            &format!("n{i}"),
            &format!("n{}", i + 1),
            comp,
        );
        if let Some(m) = o.initial_mdot {
            b["initialMdot"] = json!(m);
        }
        branches.push(b);
    }
    decode_config(
        "compressible validation report",
        json!({
            "meta": { "name": "compressible validation report", "version": 2 },
            "settings": {
                "mode": "steady", "tolerance": 1e-6, "maxIterations": 300,
                "relaxation": o.relaxation.unwrap_or(1.0),
                "momentumFlux": true, "kineticEnergy": true,
                "momentumFluxScheme": o.scheme.unwrap_or("central"),
            },
            "fluid": { "model": "idealGas", "params": { "R": R_N2, "gamma": GAMMA, "mu": MU_N2, "cp": cp() } },
            "nodes": nodes,
            "branches": branches,
        }),
    )
}

struct SolvedProfile {
    xs: Vec<f64>,
    p: Vec<f64>,
    t: Vec<f64>,
    m: Vec<f64>,
    mdot: f64,
    converged: bool,
}

fn solve_profile(d: &DuctDef, xs: &[f64], o: &DuctOpts) -> Result<SolvedProfile> {
    let config = build_duct_network(d, xs, o)?;
    require_valid("invalid network", &config)?;
    let res = run_steady_unchecked_converged(&config)?;
    let mdot = res.branches["b0"].mdot;
    let n = xs.len() - 1;
    let (mut p, mut t, mut m) = (vec![], vec![], vec![]);
    for i in 0..=n {
        let (pp, tt, rho) = match res.nodes.get(format!("n{i}").as_str()) {
            Some(node) => (node.pressure, node.temperature, node.density),
            None => {
                let pp = if i == 0 { d.p1 } else { o.exit_p };
                let tt = if i == 0 { d.t1 } else { o.exit_t };
                (pp, tt, pp / (R_N2 * tt))
            }
        };
        p.push(pp);
        t.push(tt);
        m.push(mdot / (rho * area_of((d.d)(xs[i])) * sound_speed(tt)));
    }
    Ok(SolvedProfile {
        xs: xs.to_vec(),
        p,
        t,
        m,
        mdot,
        converged: res.converged,
    })
}

fn analytic_seed(an: &[DuctStation], xs: &[f64]) -> (Vec<f64>, Vec<f64>) {
    let pick = |i: usize| an[i.min(an.len() - 1)];
    (
        (0..xs.len()).map(|i| pick(i).p).collect(),
        (0..xs.len()).map(|i| pick(i).t).collect(),
    )
}

#[derive(Clone, Copy)]
struct CaseStats {
    mdot_err: f64,
    max_p: f64,
    max_t: f64,
    max_m: f64,
    stations: usize,
    skipped: usize,
}

fn profile_stats(
    sol: &SolvedProfile,
    an: &[DuctStation],
    mdot_an: f64,
    m_skip_above: Option<f64>,
) -> CaseStats {
    let (mut max_p, mut max_t, mut max_m): (f64, f64, f64) = (0.0, 0.0, 0.0);
    let (mut stations, mut skipped) = (0, 0);
    let mut i = 1;
    while i < sol.xs.len() - 1 && i < an.len() {
        let a = an[i];
        i += 1;
        if let Some(s) = m_skip_above {
            if a.m > s {
                skipped += 1;
                continue;
            }
        }
        stations += 1;
        let k = i - 1;
        max_p = max_p.max((sol.p[k] - a.p).abs() / a.p);
        max_t = max_t.max((sol.t[k] - a.t).abs() / a.t);
        max_m = max_m.max((sol.m[k] - a.m).abs() / a.m);
    }
    CaseStats {
        mdot_err: (sol.mdot - mdot_an).abs() / mdot_an,
        max_p,
        max_t,
        max_m,
        stations,
        skipped,
    }
}

fn nozzle_geom() -> (f64, f64, f64, f64, f64) {
    (8.0 * INCH, 6.0 * INCH, 7.2 * INCH, 12.0 * INCH, 30.0 * INCH)
}

fn nozzle_duct(f: f64, q: f64) -> DuctDef {
    let (din, dth, dex, x_th, l) = nozzle_geom();
    let slope_c = (dth - din) / x_th;
    let slope_d = (dex - dth) / (l - x_th);
    DuctDef {
        d: Box::new(move |x| {
            if x <= x_th {
                din + slope_c * x
            } else {
                dth + slope_d * (x - x_th)
            }
        }),
        d_ddx: Box::new(move |x| if x < x_th { slope_c } else { slope_d }),
        f,
        q,
        p1: p1(),
        t1: t1(),
        m1: 0.25,
    }
}
fn nozzle_grid() -> Vec<f64> {
    let (_, _, _, x_th, l) = nozzle_geom();
    let mut xs = Vec::new();
    let (n_c, n_d) = (26usize, 38usize);
    for i in 0..n_c {
        xs.push((x_th / 2.0) * (1.0 - (PI * i as f64 / n_c as f64).dcos()));
    }
    for i in 0..=n_d {
        xs.push(x_th + ((l - x_th) / 2.0) * (1.0 - (PI * i as f64 / n_d as f64).dcos()));
    }
    xs
}
fn nozzle_uniform_grid(n_total: usize) -> Vec<f64> {
    let (_, _, _, x_th, l) = nozzle_geom();
    let n_c = usize::max(2, ((n_total - 1) as f64 * (x_th / l)).round() as usize);
    let n_d = n_total - 1 - n_c;
    let mut xs = Vec::new();
    for i in 0..n_c {
        xs.push((x_th * i as f64) / n_c as f64);
    }
    for i in 0..=n_d {
        xs.push(x_th + ((l - x_th) * i as f64) / n_d as f64);
    }
    xs
}

fn pipe_duct(f: f64, q: f64, m1: f64) -> DuctDef {
    DuctDef {
        d: Box::new(|_| d_pipe()),
        d_ddx: Box::new(|_| 0.0),
        f,
        q,
        p1: p1(),
        t1: t1(),
        m1,
    }
}

fn dense_analytic(d: &DuctDef, l: f64) -> Vec<DuctStation> {
    integrate_duct(d, &uniform_grid(l, 240), 120, 0.9995)
}

fn fig1_pipe_schematic() -> String {
    let (w, h, px, py, pw, ph) = (720.0, 252.0, 150.0, 118.0, 440.0, 52.0);
    let yc = py + ph / 2.0;
    let s: Vec<String> = [
        w,
        h,
        w / 2.0,
        px,
        px + pw,
        py,
        pw,
        ph,
        px + pw / 2.0,
        yc + 4.0,
        px - 70.0,
        yc,
        px - 8.0,
        px - 20.0,
        yc - 6.0,
        yc + 6.0,
        px + pw + 8.0,
        px + pw + 70.0,
        px + pw + 58.0,
        py + ph + 22.0,
        py + ph + 40.0,
        py + ph + 34.0,
        py + ph + 46.0,
        py + ph + 62.0,
    ]
    .iter()
    .map(|v| num(*v))
    .collect();
    render(T0, &s)
}
fn fig2_nozzle_schematic() -> String {
    let (w, h, x0) = (680.0, 252.0, 120.0);
    let scale_x = 440.0 / 30.0;
    let scale_y = 10.0;
    let yc = 140.0;
    let x_th = x0 + 12.0 * scale_x;
    let x_ex = x0 + 30.0 * scale_x;
    let (r_in, r_th, r_ex) = (4.0 * scale_y, 3.0 * scale_y, 3.6 * scale_y);
    let s: Vec<String> = [
        w,
        h,
        w / 2.0,
        x0,
        yc - r_in,
        x_th,
        yc - r_th,
        x_ex,
        yc - r_ex,
        yc + r_ex,
        yc + r_th,
        yc + r_in,
        yc,
        x0 - 8.0,
        x0 - 20.0,
        yc - 6.0,
        yc + 6.0,
        yc - r_in - 22.0,
        yc - r_in - 6.0,
        x0 - 6.0,
        yc + r_in + 18.0,
        yc + r_th + 18.0,
        x_ex + 4.0,
        yc + r_ex + 18.0,
        yc + r_in + 34.0,
        yc + r_in + 28.0,
        yc + r_in + 40.0,
        (x0 + x_ex) / 2.0,
        yc + r_in + 52.0,
    ]
    .iter()
    .map(|v| num(*v))
    .collect();
    render(T1, &s)
}
fn fig3_grid_schematic(xs_in: &[f64]) -> String {
    let (w, h, x0, x1, y) = (680.0, 128.0, 60.0, 620.0, 80.0);
    let l = xs_in[xs_in.len() - 1];
    let dots = join(
        xs_in.iter().map(|x| {
            let px = x0 + ((x1 - x0) * x) / l;
            format!(
                "<circle cx=\"{}\" cy=\"{}\" r=\"4\" fill=\"#1f5fa8\"/>",
                fixed(px, 1),
                num(y)
            )
        }),
        "\n",
    );
    let mut s: Vec<String> = [w, h, w / 2.0, x0, y, x1].iter().map(|v| num(*v)).collect();
    s.push(dots);
    s.push(num(y + 28.0));
    render(T2, &s)
}

struct ProfRun {
    label: String,
    sol: SolvedProfile,
    stats: CaseStats,
    color: &'static str,
    marker: MarkerShape,
}

fn stats_row(name: &str, s: &CaseStats) -> String {
    format!(
        "| {name} | {} | {} | {} | {} | {}{} |",
        pct(s.mdot_err, 2),
        pct(s.max_p, 1),
        pct(s.max_t, 1),
        pct(s.max_m, 1),
        s.stations,
        if s.skipped > 0 {
            format!(" (+{} near-choke excluded)", s.skipped)
        } else {
            String::new()
        }
    )
}

pub fn generate(ctx: &Ctx) -> Result<()> {
    let mut figures: Vec<String> = vec![String::new(); 17];
    let mut write_fig = |n: usize, name: &str, svg: String| -> Result<()> {
        let file = format!("fig{:02}-{name}.svg", n);
        ctx.write_figure("compressible", &file, &svg)?;
        figures[n] = file;
        Ok(())
    };
    let style = ChartStyle::Local;
    ctx.log("Generating compressible validation report…");
    write_fig(1, "pipe-schematic", fig1_pipe_schematic())?;
    write_fig(2, "nozzle-schematic", fig2_nozzle_schematic())?;

    // Case 1: Fanno
    ctx.log("Case 1 — Fanno flow");
    let fanno = pipe_duct(0.002, 0.0, 0.5);
    let lstar_fanno = (d_pipe() / fanno.f) * fanno_fl_star_over_d(fanno.m1);
    let fanno_exit_p = p1() / fanno_p_over_pstar(fanno.m1);
    let fanno_t0_in = t1() * (1.0 + ((GAMMA - 1.0) / 2.0) * fanno.m1.dpowi(2));
    let fanno_exit_t = fanno_t0_in / (1.0 + (GAMMA - 1.0) / 2.0);
    let fanno_mdot_an = analytic_mdot(&fanno);
    let fanno_dense = dense_analytic(&fanno, lstar_fanno);
    write_fig(
        3,
        "grid-distribution",
        fig3_grid_schematic(&cosine_grid(lstar_fanno, 20)),
    )?;
    let grids: Vec<(&str, Vec<f64>, &'static str, MarkerShape)> = vec![
        (
            "21 nodes, uniform",
            uniform_grid(lstar_fanno, 20),
            C_RED,
            MarkerShape::Square,
        ),
        (
            "21 nodes, clustered",
            cosine_grid(lstar_fanno, 20),
            C_BLUE,
            MarkerShape::Circle,
        ),
        (
            "41 nodes, clustered",
            cosine_grid(lstar_fanno, 40),
            C_GREEN,
            MarkerShape::Triangle,
        ),
    ];
    let mut fanno_runs: Vec<ProfRun> = Vec::new();
    for (label, xs, color, marker) in grids {
        let analytic = integrate(&fanno, &xs);
        let sol = solve_profile(
            &fanno,
            &xs,
            &DuctOpts {
                exit_p: fanno_exit_p,
                exit_t: fanno_exit_t,
                initial_mdot: Some(fanno_mdot_an),
                relaxation: Some(0.5),
                guess: Some(analytic_seed(&analytic, &xs)),
                scheme: None,
            },
        )?;
        let stats = profile_stats(&sol, &analytic, fanno_mdot_an, Some(0.95));
        ctx.log(format!(
            "  {label}: converged={} mdotErr={} maxP={} maxT={} maxM={}",
            sol.converged,
            pct(stats.mdot_err, 2),
            pct(stats.max_p, 1),
            pct(stats.max_t, 1),
            pct(stats.max_m, 1)
        ));
        fanno_runs.push(ProfRun {
            label: label.to_string(),
            sol,
            stats,
            color,
            marker,
        });
    }
    let fanno_xs_up = cosine_grid(lstar_fanno, 20);
    let fanno_an_up = integrate(&fanno, &fanno_xs_up);
    let fanno_stats_upwind = profile_stats(
        &solve_profile(
            &fanno,
            &fanno_xs_up,
            &DuctOpts {
                exit_p: fanno_exit_p,
                exit_t: fanno_exit_t,
                initial_mdot: Some(fanno_mdot_an),
                relaxation: Some(0.5),
                guess: Some(analytic_seed(&fanno_an_up, &fanno_xs_up)),
                scheme: Some("upwind"),
            },
        )?,
        &fanno_an_up,
        fanno_mdot_an,
        Some(0.95),
    );
    let fanno_pstar = fanno_exit_p;
    let an_line = |dense: &[DuctStation], f: &dyn Fn(&DuctStation) -> f64| -> Series {
        Series::line(
            "Analytical (RK4)",
            dense.iter().map(|a| (to_inch(a.x), f(a))).collect(),
            C_ANALYTIC,
        )
    };
    let fanno_markers = |f: &dyn Fn(&SolvedProfile, usize) -> f64| -> Vec<Series> {
        fanno_runs
            .iter()
            .map(|r| {
                Series::markers(
                    &format!("Numerical, {}", r.label),
                    r.sol
                        .xs
                        .iter()
                        .enumerate()
                        .map(|(i, x)| (to_inch(*x), f(&r.sol, i)))
                        .collect(),
                    r.color,
                )
                .marker(r.marker)
            })
            .collect()
    };
    let mut s4 = vec![an_line(&fanno_dense, &|a| a.p / fanno_pstar)];
    s4.extend(fanno_markers(&|s, i| s.p[i] / fanno_pstar));
    write_fig(
        4,
        "fanno-pressure",
        LineChart::new(
            "Fanno flow: pressure ratio p/p* along the pipe",
            "Axial distance x [in]",
            "p / p*",
            s4,
        )
        .style(style)
        .render(),
    )?;
    let mut s5 = vec![an_line(&fanno_dense, &|a| to_rankine(a.t))];
    s5.extend(fanno_markers(&|s, i| to_rankine(s.t[i])));
    write_fig(
        5,
        "fanno-temperature",
        LineChart::new(
            "Fanno flow: static temperature along the pipe",
            "Axial distance x [in]",
            "Temperature [°R]",
            s5,
        )
        .legend(Legend::BottomLeft)
        .style(style)
        .render(),
    )?;
    let fanno_main = &fanno_runs[1];
    let one_marker = |sol: &SolvedProfile, f: &dyn Fn(&SolvedProfile, usize) -> f64| -> Series {
        Series::markers(
            "Numerical, 21 nodes clustered",
            sol.xs
                .iter()
                .enumerate()
                .map(|(i, x)| (to_inch(*x), f(sol, i)))
                .collect(),
            C_BLUE,
        )
        .marker(MarkerShape::Circle)
    };
    write_fig(
        6,
        "fanno-mach",
        LineChart::new(
            "Fanno flow: Mach number along the pipe",
            "Axial distance x [in]",
            "Mach number",
            vec![
                an_line(&fanno_dense, &|a| a.m),
                one_marker(&fanno_main.sol, &|s, i| s.m[i]),
            ],
        )
        .style(style)
        .render(),
    )?;

    // Case 2: Rayleigh
    ctx.log("Case 2 — Rayleigh flow");
    let l_pipe = 3207.0 * INCH;
    let ray_m1 = 0.46;
    let ray_t0_in = t1() * (1.0 + ((GAMMA - 1.0) / 2.0) * ray_m1 * ray_m1);
    let ray_t0_star = ray_t0_in / rayleigh_t0_over_t0star(ray_m1);
    let ray_mdot_an = (p1() / (R_N2 * t1())) * ray_m1 * sound_speed(t1()) * area_of(d_pipe());
    let ray_q_total = ray_mdot_an * cp() * (ray_t0_star - ray_t0_in);
    let rayleigh = pipe_duct(0.0, ray_q_total / (PI * d_pipe() * l_pipe), ray_m1);
    let ray_xs = cosine_grid(l_pipe, 20);
    let ray_analytic = integrate(&rayleigh, &ray_xs);
    let ray_dense = dense_analytic(&rayleigh, l_pipe);
    let ray_opts = |scheme: Option<&'static str>| DuctOpts {
        exit_p: p1() / rayleigh_p_over_pstar(ray_m1),
        exit_t: ray_t0_star / (1.0 + (GAMMA - 1.0) / 2.0),
        initial_mdot: Some(ray_mdot_an),
        relaxation: Some(0.5),
        guess: Some(analytic_seed(&ray_analytic, &ray_xs)),
        scheme,
    };
    let ray_sol = solve_profile(&rayleigh, &ray_xs, &ray_opts(None))?;
    let ray_stats = profile_stats(&ray_sol, &ray_analytic, ray_mdot_an, Some(0.92));
    let ray_stats_upwind = profile_stats(
        &solve_profile(&rayleigh, &ray_xs, &ray_opts(Some("upwind")))?,
        &ray_analytic,
        ray_mdot_an,
        Some(0.92),
    );
    ctx.log(format!(
        "  converged={} Q={} Btu/s mdotErr={} maxP={} maxT={} maxM={}",
        ray_sol.converged,
        fixed(ray_q_total / BTU, 0),
        pct(ray_stats.mdot_err, 2),
        pct(ray_stats.max_p, 1),
        pct(ray_stats.max_t, 1),
        pct(ray_stats.max_m, 1)
    ));
    let q_btu = fixed(ray_q_total / BTU, 0);
    write_fig(
        7,
        "rayleigh-temperature",
        LineChart::new(
            &format!("Rayleigh flow: static temperature (Q = {q_btu} Btu/s)"),
            "Axial distance x [in]",
            "Temperature [°R]",
            vec![
                an_line(&ray_dense, &|a| to_rankine(a.t)),
                one_marker(&ray_sol, &|s, i| to_rankine(s.t[i])),
            ],
        )
        .legend(Legend::TopLeft)
        .style(style)
        .render(),
    )?;
    write_fig(
        8,
        "rayleigh-pressure",
        LineChart::new(
            &format!("Rayleigh flow: static pressure (Q = {q_btu} Btu/s)"),
            "Axial distance x [in]",
            "Pressure [psia]",
            vec![
                an_line(&ray_dense, &|a| to_psia(a.p)),
                one_marker(&ray_sol, &|s, i| to_psia(s.p[i])),
            ],
        )
        .style(style)
        .render(),
    )?;
    write_fig(
        9,
        "rayleigh-mach",
        LineChart::new(
            &format!("Rayleigh flow: Mach number (Q = {q_btu} Btu/s)"),
            "Axial distance x [in]",
            "Mach number",
            vec![
                an_line(&ray_dense, &|a| a.m),
                one_marker(&ray_sol, &|s, i| s.m[i]),
            ],
        )
        .legend(Legend::TopLeft)
        .style(style)
        .render(),
    )?;

    // Case 3: combined friction + heat
    ctx.log("Case 3 — combined friction and heat");
    let comb_q = 555.0 * BTU;
    let combined = pipe_duct(0.002, comb_q / (PI * d_pipe() * l_pipe), 0.45);
    let comb_xs_all = cosine_grid(l_pipe, 20);
    let comb_analytic = integrate(&combined, &comb_xs_all);
    let comb_xs: Vec<f64> = comb_xs_all[..comb_analytic.len()].to_vec();
    let comb_last = comb_analytic[comb_analytic.len() - 1];
    let comb_dense = dense_analytic(&combined, comb_xs[comb_xs.len() - 1]);
    let comb_mdot_an = analytic_mdot(&combined);
    let comb_opts = |scheme: Option<&'static str>| DuctOpts {
        exit_p: comb_last.p,
        exit_t: comb_last.t,
        initial_mdot: Some(comb_mdot_an),
        relaxation: Some(0.5),
        guess: Some(analytic_seed(&comb_analytic, &comb_xs)),
        scheme,
    };
    let comb_sol = solve_profile(&combined, &comb_xs, &comb_opts(None))?;
    let comb_stats = profile_stats(&comb_sol, &comb_analytic, comb_mdot_an, Some(0.95));
    let comb_stats_upwind = profile_stats(
        &solve_profile(&combined, &comb_xs, &comb_opts(Some("upwind")))?,
        &comb_analytic,
        comb_mdot_an,
        Some(0.95),
    );
    ctx.log(format!(
        "  converged={} mdotErr={} maxP={} maxT={} maxM={}",
        comb_sol.converged,
        pct(comb_stats.mdot_err, 2),
        pct(comb_stats.max_p, 1),
        pct(comb_stats.max_t, 1),
        pct(comb_stats.max_m, 1)
    ));
    write_fig(
        10,
        "combined-temperature",
        LineChart::new(
            "Combined friction and heat: static temperature (f = 0.002, Q = 555 Btu/s)",
            "Axial distance x [in]",
            "Temperature [°R]",
            vec![
                an_line(&comb_dense, &|a| to_rankine(a.t)),
                one_marker(&comb_sol, &|s, i| to_rankine(s.t[i])),
            ],
        )
        .legend(Legend::TopLeft)
        .style(style)
        .render(),
    )?;
    write_fig(
        11,
        "combined-pressure",
        LineChart::new(
            "Combined friction and heat: static pressure (f = 0.002, Q = 555 Btu/s)",
            "Axial distance x [in]",
            "Pressure [psia]",
            vec![
                an_line(&comb_dense, &|a| to_psia(a.p)),
                one_marker(&comb_sol, &|s, i| to_psia(s.p[i])),
            ],
        )
        .style(style)
        .render(),
    )?;
    write_fig(
        12,
        "combined-mach",
        LineChart::new(
            "Combined friction and heat: Mach number (f = 0.002, Q = 555 Btu/s)",
            "Axial distance x [in]",
            "Mach number",
            vec![
                an_line(&comb_dense, &|a| a.m),
                one_marker(&comb_sol, &|s, i| s.m[i]),
            ],
        )
        .legend(Legend::TopLeft)
        .style(style)
        .render(),
    )?;

    // Cases 4 & 5: nozzle
    ctx.log("Cases 4 & 5 — converging-diverging nozzle");
    let nozzle_f = nozzle_duct(0.05, 0.0);
    let nozzle_fh = nozzle_duct(0.05, 1e6);
    let noz_xs = nozzle_grid();
    let noz_xs_uniform = nozzle_uniform_grid(33);
    let run_nozzle = |d: &DuctDef,
                      xs: &[f64],
                      scheme: Option<&'static str>|
     -> Result<(SolvedProfile, CaseStats)> {
        let analytic = integrate(d, xs);
        let last = analytic[analytic.len() - 1];
        let sol = solve_profile(
            d,
            xs,
            &DuctOpts {
                exit_p: last.p,
                exit_t: last.t,
                guess: Some(analytic_seed(&analytic, xs)),
                scheme,
                ..Default::default()
            },
        )?;
        let stats = profile_stats(&sol, &analytic, analytic_mdot(d), None);
        Ok((sol, stats))
    };
    let (noz_f_sol, noz_f_stats) = run_nozzle(&nozzle_f, &noz_xs, None)?;
    let (noz_fu_sol, noz_fu_stats) = run_nozzle(&nozzle_f, &noz_xs_uniform, None)?;
    let (noz_fh_sol, noz_fh_stats) = run_nozzle(&nozzle_fh, &noz_xs, None)?;
    let (_, noz_f_upwind) = run_nozzle(&nozzle_f, &noz_xs, Some("upwind"))?;
    let (_, noz_fh_upwind) = run_nozzle(&nozzle_fh, &noz_xs, Some("upwind"))?;
    let (_, _, _, _, noz_l) = nozzle_geom();
    let noz_f_dense = dense_analytic(&nozzle_f, noz_l);
    let noz_fh_dense = dense_analytic(&nozzle_fh, noz_l);
    ctx.log(format!(
        "  friction only ({} nodes): converged={} mdotErr={} maxP={} maxT={} maxM={}",
        noz_xs.len(),
        noz_f_sol.converged,
        pct(noz_f_stats.mdot_err, 2),
        pct(noz_f_stats.max_p, 1),
        pct(noz_f_stats.max_t, 1),
        pct(noz_f_stats.max_m, 1)
    ));
    ctx.log(format!(
        "  friction only ({} nodes, uniform): converged={} maxP={}",
        noz_xs_uniform.len(),
        noz_fu_sol.converged,
        pct(noz_fu_stats.max_p, 1)
    ));
    ctx.log(format!(
        "  friction + heat ({} nodes): converged={} mdotErr={} maxP={} maxT={} maxM={}",
        noz_xs.len(),
        noz_fh_sol.converged,
        pct(noz_fh_stats.mdot_err, 2),
        pct(noz_fh_stats.max_p, 1),
        pct(noz_fh_stats.max_t, 1),
        pct(noz_fh_stats.max_m, 1)
    ));
    let mk = |label: &str,
              sol: &SolvedProfile,
              f: &dyn Fn(&SolvedProfile, usize) -> f64,
              color: &'static str,
              m: MarkerShape| {
        Series::markers(
            label,
            sol.xs
                .iter()
                .enumerate()
                .map(|(i, x)| (to_inch(*x), f(sol, i)))
                .collect(),
            color,
        )
        .marker(m)
    };
    write_fig(
        13,
        "nozzle-grid-study",
        LineChart::new(
            "Nozzle grid study: pressure distribution (friction only)",
            "Axial distance x [in]",
            "Pressure [psia]",
            vec![
                an_line(&noz_f_dense, &|a| to_psia(a.p)),
                mk(
                    &format!("Numerical, {} nodes uniform", noz_xs_uniform.len()),
                    &noz_fu_sol,
                    &|s, i| to_psia(s.p[i]),
                    C_RED,
                    MarkerShape::Square,
                ),
                mk(
                    &format!("Numerical, {} nodes clustered", noz_xs.len()),
                    &noz_f_sol,
                    &|s, i| to_psia(s.p[i]),
                    C_BLUE,
                    MarkerShape::Circle,
                ),
            ],
        )
        .style(style)
        .render(),
    )?;
    let four = |title: &str,
                ylabel: &str,
                legend: Option<Legend>,
                f: &dyn Fn(&DuctStation) -> f64,
                g: &dyn Fn(&SolvedProfile, usize) -> f64|
     -> String {
        let mut c = LineChart::new(
            title,
            "Axial distance x [in]",
            ylabel,
            vec![
                Series::line(
                    "Friction only — analytical",
                    noz_f_dense.iter().map(|a| (to_inch(a.x), f(a))).collect(),
                    C_ANALYTIC,
                ),
                mk(
                    "Friction only — numerical",
                    &noz_f_sol,
                    g,
                    C_BLUE,
                    MarkerShape::Circle,
                ),
                Series::line(
                    "Friction + heat — analytical",
                    noz_fh_dense.iter().map(|a| (to_inch(a.x), f(a))).collect(),
                    C_ANALYTIC,
                )
                .dash("7 4"),
                mk(
                    "Friction + heat — numerical",
                    &noz_fh_sol,
                    g,
                    C_RED,
                    MarkerShape::Triangle,
                ),
            ],
        )
        .style(style);
        if let Some(l) = legend {
            c = c.legend(l);
        }
        c.render()
    };
    write_fig(
        14,
        "nozzle-mach",
        four(
            "Nozzle flow: Mach number, friction only vs friction + heat",
            "Mach number",
            None,
            &|a| a.m,
            &|s, i| s.m[i],
        ),
    )?;
    write_fig(
        15,
        "nozzle-pressure",
        four(
            "Nozzle flow: pressure, friction only vs friction + heat",
            "Pressure [psia]",
            None,
            &|a| to_psia(a.p),
            &|s, i| to_psia(s.p[i]),
        ),
    )?;
    write_fig(
        16,
        "nozzle-temperature",
        four(
            "Nozzle flow: temperature, friction only vs friction + heat",
            "Temperature [°R]",
            Some(Legend::TopLeft),
            &|a| to_rankine(a.t),
            &|s, i| to_rankine(s.t[i]),
        ),
    )?;

    // Report
    let fig = |n: usize, caption: &str| {
        format!(
            "![Figure {n}](figures/compressible/{})\n\n*Figure {n}. {caption}*",
            figures[n]
        )
    };
    let slots: Vec<String> = vec![
        fig(1, "Schematic of the constant-area pipe used for cases 1–3."), // 0
        fig(
            2,
            "Schematic of the converging-diverging nozzle used for cases 4–5.",
        ), // 1
        noz_xs.len().to_string(),                                          // 2
        noz_xs_uniform.len().to_string(),                                  // 3
        fig(
            3,
            "Cosine-clustered 21-node distribution for the constant-area duct.",
        ), // 4
        stats_row(
            &format!(
                "1 — Fanno (21 uniform){}",
                if fanno_runs[0].sol.converged {
                    ""
                } else {
                    " (not converged)"
                }
            ),
            &fanno_runs[0].stats,
        ), // 5
        stats_row("1 — Fanno (21 clustered)", &fanno_runs[1].stats),       // 6
        stats_row("1 — Fanno (41 clustered)", &fanno_runs[2].stats),       // 7
        stats_row("2 — Rayleigh (21 clustered)", &ray_stats),              // 8
        stats_row("3 — Combined (21 clustered)", &comb_stats),             // 9
        stats_row(
            &format!("4 — Nozzle, friction ({} clustered)", noz_xs.len()),
            &noz_f_stats,
        ), // 10
        stats_row(
            &format!("5 — Nozzle, friction + heat ({} clustered)", noz_xs.len()),
            &noz_fh_stats,
        ), // 11
        pct(fanno_stats_upwind.mdot_err, 2),                               // 12
        pct(fanno_stats_upwind.max_m, 1),                                  // 13
        fanno_stats_upwind.stations.to_string(),                           // 14
        pct(ray_stats_upwind.mdot_err, 2),                                 // 15
        pct(ray_stats_upwind.max_m, 1),                                    // 16
        ray_stats_upwind.stations.to_string(),                             // 17
        pct(comb_stats_upwind.mdot_err, 2),                                // 18
        pct(comb_stats_upwind.max_m, 1),                                   // 19
        comb_stats_upwind.stations.to_string(),                            // 20
        pct(noz_f_upwind.mdot_err, 2),                                     // 21
        pct(noz_f_upwind.max_m, 1),                                        // 22
        noz_f_upwind.stations.to_string(),                                 // 23
        pct(noz_fh_upwind.mdot_err, 2),                                    // 24
        pct(noz_fh_upwind.max_m, 1),                                       // 25
        noz_fh_upwind.stations.to_string(),                                // 26
        fixed(to_inch(lstar_fanno), 0),                                    // 27
        pct(fanno_runs[0].stats.max_p, 1),                                 // 28
        pct(fanno_runs[1].stats.max_p, 2),                                 // 29
        pct(fanno_runs[1].stats.mdot_err, 2),                              // 30
        fig(
            4,
            "Pressure distribution for Fanno flow with various grid distributions.",
        ), // 31
        fig(
            5,
            "Temperature distribution for Fanno flow with various grid distributions.",
        ), // 32
        fig(6, "Case 1 — Fanno flow: Mach number along the pipe length."), // 33
        fixed(ray_q_total / BTU, 0),                                       // 34
        pct((ray_q_total / BTU - 2088.0).abs() / 2088.0, 1),               // 35
        fig(7, "Temperature distribution for Rayleigh flow."),             // 36
        fig(8, "Pressure distribution for Rayleigh flow."),                // 37
        fig(9, "Mach number distribution for Rayleigh flow."),             // 38
        pct(f64::max(comb_stats.max_p, comb_stats.max_t), 1),              // 39
        pct(comb_stats.max_m, 1),                                          // 40
        fig(
            10,
            "Combined friction and heat transfer: effect on temperature.",
        ), // 41
        fig(
            11,
            "Combined friction and heat transfer: effect on pressure.",
        ), // 42
        fig(
            12,
            "Combined friction and heat transfer: effect on Mach number.",
        ), // 43
        pct(
            f64::max(f64::max(noz_f_stats.max_p, noz_f_stats.max_m), 0.001),
            1,
        ), // 44
        pct(f64::max(noz_f_stats.max_m, noz_fh_stats.max_m), 1),           // 45
        fig(
            13,
            "Grid study on the pressure distribution in the converging-diverging nozzle (friction only).",
        ), // 46
        fig(
            14,
            "Mach number for nozzle flow: friction only and friction + heat, analytical vs numerical.",
        ), // 47
        fig(
            15,
            "Pressure distribution for nozzle flow: friction only and friction + heat, analytical vs numerical.",
        ), // 48
        fig(
            16,
            "Temperature distribution for nozzle flow: friction only and friction + heat, analytical vs numerical.",
        ), // 49
    ];
    ctx.write_report("compressible-report.md", &render(T3, &slots))
}
