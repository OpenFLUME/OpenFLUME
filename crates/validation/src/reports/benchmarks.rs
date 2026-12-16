//! Code-to-code benchmark report (`scripts/benchmarks-report.ts`): reference
//! type, achieved error and CI gate for every benchmark of user manual §8.3.

use openflume_core::components::{DropContext, Pipe, Valve};
use openflume_core::math::DetMath;
use openflume_core::schema::SolveMode;
use openflume_core::solver::component_pressure_drop;

use super::jsfmt::{fixed, num};
use super::models;
use super::{Ctx, join, max_of, min_of, render, solve_steady, solve_transient};
use crate::error::{Error, Result};

const T0: &str = include_str!("templates/benchmarks-report/t0.tmpl");

fn last(a: &[f64]) -> f64 {
    a[a.len() - 1]
}
fn pct(x: f64, d: usize) -> String {
    super::pct(x, d)
}
fn k_diff(x: f64, d: usize) -> String {
    format!(
        "{}{} K",
        if x >= 0.0 { "+" } else { "−" },
        fixed(x.abs(), d)
    )
}

struct Row {
    benchmark: String,
    quantity: String,
    ref_type: String,
    reference: String,
    achieved: String,
    gate: String,
}

fn row(b: &str, q: &str, rt: &str, r: &str, a: String, g: &str) -> Row {
    Row {
        benchmark: b.into(),
        quantity: q.into(),
        ref_type: rt.into(),
        reference: r.into(),
        achieved: a,
        gate: g.into(),
    }
}

fn find_peaks(a: &[f64]) -> Vec<usize> {
    let mut idx = Vec::new();
    for i in 1..a.len().saturating_sub(1) {
        if a[i] > a[i - 1] && a[i] > a[i + 1] && a[i] > 0.0 {
            idx.push(i);
        }
    }
    idx
}

fn require_converged(ok: bool, what: &str) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(Error::Network(format!("Benchmark {what} did not converge")))
    }
}

fn bench_a(rows: &mut Vec<Row>) -> Result<()> {
    let cfg = models::builder("gfssp-ex13-conduction-rod")?;
    let res = solve_transient(&cfg)?;
    require_converged(res.converged, "A")?;
    let analytical_t = |x_ft: f64| {
        let tf = 70.0 + 4.653 * (1.714 * x_ft).dexp() - 42.65 * (-1.714 * x_ft).dexp();
        ((tf - 32.0) * 5.0) / 9.0 + 273.15
    };
    let l = 0.6096;
    let solids = res.solid_nodes.as_ref().unwrap();
    let devs: Vec<f64> = (0..5)
        .map(|i| {
            let x_ft = ((i as f64 + 0.5) * l) / 5.0 / 0.3048;
            last(&solids[format!("s{i}").as_str()].temperature) - analytical_t(x_ft)
        })
        .collect();
    let k = 16.27;
    let a = 2.028e-3;
    let conv = |f: f64| (f * 5.0) / 9.0 / 0.3048;
    let q_cold_ana = k * a * conv(81.08);
    let q_hot_ana = k * a * conv(248.2);
    let cond = res.conductors.as_ref().unwrap();
    let q_cold = -last(&cond["c_cold_s0"].heat_rate);
    let q_hot = -last(&cond["c_s4_hot"].heat_rate);
    let mut q_conv = 0.0;
    for i in 0..5 {
        q_conv += last(&cond[format!("c_s{i}_air").as_str()].heat_rate);
    }
    let imbalance = (q_hot - (q_cold + q_conv)).abs() / q_hot;
    let mut worst = devs[0];
    for &b in &devs[1..] {
        if b.abs() > worst.abs() {
            worst = b;
        }
    }
    let b = "A. GFSSP Example 13, conduction rod with convection";
    rows.push(row(
        b,
        "Solid temperatures, 5 nodes",
        "Analytic (fin solution)",
        "T(x) of the Example 13 fin equation",
        format!(
            "largest deviation {} K ({})",
            fixed(worst.abs(), 2),
            join(devs.iter().map(|d| k_diff(*d, 2)), ", ")
        ),
        "3.0 K",
    ));
    rows.push(row(
        b,
        "End conduction heat flows",
        "Analytic (fin solution)",
        "−kA dT/dx at the ends",
        format!(
            "cold end {}, hot end {}",
            pct(q_cold.abs() / q_cold_ana - 1.0, 2),
            pct(q_hot.abs() / q_hot_ana - 1.0, 2)
        ),
        "7 %",
    ));
    rows.push(row(
        b,
        "Global energy balance",
        "Conservation",
        "Q_hot = Q_cold + Q_conv",
        format!("{} %", fixed(imbalance * 100.0, 2)),
        "0.5 %",
    ));
    Ok(())
}

fn bench_b(rows: &mut Vec<Row>) -> Result<()> {
    let cfg = models::builder("gfssp-n2-n2-counterflow-hx")?;
    let res = solve_transient(&cfg)?;
    require_converged(res.converged, "B")?;
    let cp = 1040.0;
    let (mh, mc, th_in, tc_in) = (1.175, 1.193, 394.26, 294.26);
    let th = last(&res.nodes["h5"].temperature);
    let tc = last(&res.nodes["c1"].temperature);
    let q = mh * cp * (th_in - th);
    let pi = std::f64::consts::PI;
    let ai = (pi * 0.0508 * 0.6096) / 5.0;
    let ao = (pi * 0.05715 * 0.6096) / 5.0;
    let ua = 5.0 / (1.0 / (970.0 * ai) + 1.0 / (1250.0 * ao));
    let cmin = f64::min(mh, mc) * cp;
    let cr = cmin / (f64::max(mh, mc) * cp);
    let ntu = ua / cmin;
    let eps = (1.0 - (-ntu * (1.0 - cr)).dexp()) / (1.0 - cr * (-ntu * (1.0 - cr)).dexp());
    let q_ntu = eps * cmin * (th_in - tc_in);
    let qc = mc * cp * (tc - tc_in);
    let b = "B. N₂–N₂ counterflow heat exchanger";
    rows.push(row(
        b,
        "Duty",
        "Analytic (ε-NTU)",
        &format!("{} kW", fixed(q_ntu / 1000.0, 2)),
        format!("{} kW ({})", fixed(q / 1000.0, 2), pct(q / q_ntu - 1.0, 2)),
        "5 %",
    ));
    rows.push(row(
        b,
        "Hot / cold outlet temperature",
        "GFSSP output",
        "390.3 K / 298.2 K",
        format!(
            "{} K ({}) / {} K ({})",
            fixed(th, 2),
            k_diff(th - 390.3, 2),
            fixed(tc, 2),
            k_diff(tc - 298.2, 2)
        ),
        "2.5 K",
    ));
    rows.push(row(
        b,
        "Hot/cold duty balance",
        "Conservation",
        "Q_hot = Q_cold",
        format!("{} %", fixed(((q - qc).abs() / f64::max(q, qc)) * 100.0, 3)),
        "1 %",
    ));
    Ok(())
}

fn bench_c(rows: &mut Vec<Row>) -> Result<()> {
    let mut cfg = models::builder("gfssp-ex5-water-water-hx")?;
    cfg.settings.mode = SolveMode::Steady;
    let res = solve_steady(&cfg)?;
    require_converged(res.converged, "C")?;
    let th = res.nodes["h12"].temperature;
    let tc = res.nodes["c1"].temperature;
    let q = 0.4014 * 4182.0 * (310.93 - th);
    let b = "C. GFSSP Example 5, water–water heat exchanger";
    rows.push(row(
        b,
        "Hot outlet temperature",
        "GFSSP output",
        "295.67 K",
        format!("{} K ({})", fixed(th, 2), k_diff(th - 295.67, 2)),
        "1.0 K",
    ));
    rows.push(row(
        b,
        "Cold outlet temperature",
        "GFSSP output",
        "290.94 K",
        format!("{} K ({})", fixed(tc, 2), k_diff(tc - 290.94, 2)),
        "0.5 K",
    ));
    rows.push(row(
        b,
        "Duty",
        "GFSSP output",
        "25.6 kW",
        format!(
            "{} kW ({})",
            fixed(q / 1000.0, 2),
            pct(q / 25600.0 - 1.0, 2)
        ),
        "3 %",
    ));
    Ok(())
}

fn bench_d(rows: &mut Vec<Row>) -> Result<()> {
    let cfg = models::builder("lee-martin-default")?;
    let dt = cfg.settings.dt.unwrap();
    let res = solve_transient(&cfg)?;
    require_converged(res.converged, "D")?;
    let p = &res.nodes["12"].pressure;
    let pk = find_peaks(p);
    let first = p[pk[0]] / 1e6;
    let periods: Vec<f64> = (1..pk.len())
        .map(|i| (pk[i] - pk[i - 1]) as f64 * dt)
        .collect();

    // Independent rigid-column RK4 at a refined solver step (as in
    // leeMartin.test.ts): one pipe of 10 × segment length, the valve ramp,
    // and the polytropic gas cushion.
    let solver_dt = 0.003;
    let cfg_f = models::builder("lee-martin-dt0.003-end4")?;
    let res_f = solve_transient(&cfg_f)?;
    let node12 = cfg_f.nodes.iter().find(|n| n.id == "12").unwrap();
    let gc = node12.gas_cushion.as_ref().unwrap();
    let n = gc.polytropic_index.value().unwrap();
    let vg0 = gc.initial_gas_volume.value().unwrap();
    let vtot = node12.volume.as_ref().unwrap().value().unwrap();
    let p0 = node12.pressure.as_ref().unwrap().value().unwrap();
    let pr = cfg_f
        .nodes
        .iter()
        .find(|x| x.id == "1")
        .unwrap()
        .pressure
        .as_ref()
        .unwrap()
        .value()
        .unwrap();
    let d = 0.026035;
    let a = (std::f64::consts::PI / 4.0) * d * d;
    let ltot = 10.0 * 0.6096;
    let cg = p0 * vg0.dpowf(n);
    let pipe = Pipe::new(ltot, d, 1.5e-6);
    let valve = Valve::new(
        a,
        0.6,
        0.0,
        Some(vec![
            (0.0, 0.0).into(),
            (0.15, 0.0).into(),
            (0.4, 1.0).into(),
        ]),
    );
    let f = |t: f64, y: [f64; 2]| -> Result<[f64; 2]> {
        if valve.get_position(Some(t)) <= 0.0 {
            return Ok([0.0, 0.0]);
        }
        let pg = cg / (vtot - y[1]).dpowf(n);
        let ctx = DropContext::at_time(t);
        let dp = component_pressure_drop(y[0], 998.0, 1e-3, &pipe, &ctx)
            .map_err(|e| Error::Network(e.to_string()))?
            + component_pressure_drop(y[0], 998.0, 1e-3, &valve, &ctx)
                .map_err(|e| Error::Network(e.to_string()))?;
        Ok([(a / ltot) * (pr - dp - pg), y[0] / 998.0])
    };
    let h = 0.001;
    let mut y = [0.0, vtot - vg0];
    let mut prk = vec![p0];
    let steps = (4.0f64 / h).round() as usize;
    let axpy = |y: [f64; 2], s: f64, k: [f64; 2]| [y[0] + s * k[0], y[1] + s * k[1]];
    for s in 1..=steps {
        let t = (s - 1) as f64 * h;
        let k1 = f(t, y)?;
        let k2 = f(t + h / 2.0, axpy(y, h / 2.0, k1))?;
        let k3 = f(t + h / 2.0, axpy(y, h / 2.0, k2))?;
        let k4 = f(t + h, axpy(y, h, k3))?;
        y = [
            y[0] + (h / 6.0) * (k1[0] + 2.0 * k2[0] + 2.0 * k3[0] + k4[0]),
            y[1] + (h / 6.0) * (k1[1] + 2.0 * k2[1] + 2.0 * k3[1] + k4[1]),
        ];
        prk.push(cg / (vtot - y[1]).dpowf(n));
    }
    let pf = &res_f.nodes["12"].pressure;
    let p_s = find_peaks(pf);
    let p_r = find_peaks(&prk);
    let amp_err = pf[p_s[0]] / prk[p_r[0]] - 1.0;
    let t_err = (p_s[0] as f64 * solver_dt) / (p_r[0] as f64 * h) - 1.0;
    let per_err = ((p_s[1] - p_s[0]) as f64 * solver_dt) / ((p_r[1] - p_r[0]) as f64 * h) - 1.0;
    let b = "D. Lee & Martin entrapped air";
    rows.push(row(
        b,
        "First pressure peak (Δt = 0.01 s)",
        "GFSSP output (figure)",
        "≈ 1.90 MPa",
        format!(
            "{} MPa ({}) at t = {} s",
            fixed(first, 3),
            pct(first / 1.9 - 1.0, 1),
            fixed(pk[0] as f64 * dt, 2)
        ),
        "±15 %; peak at 0.6–0.9 s",
    ));
    rows.push(row(
        b,
        "Oscillation period (Δt = 0.01 s)",
        "GFSSP output (figure)",
        "≈ 0.55–0.60 s",
        format!(
            "{}–{} s",
            fixed(min_of(&periods), 2),
            fixed(max_of(&periods), 2)
        ),
        "0.5–0.65 s",
    ));
    rows.push(row(
        b,
        "First peak, its time, first period (Δt = 0.003 s)",
        "Independent RK4 (same lumped ODE)",
        "RK4, h = 1 ms",
        format!(
            "{}, {}, {}",
            pct(amp_err, 1),
            pct(t_err, 1),
            pct(per_err, 1)
        ),
        "8 % each",
    ));
    let _ = num(0.0);
    Ok(())
}

fn bench_e(ctx: &Ctx, rows: &mut Vec<Row>) -> Result<()> {
    let psi = 6894.757293168;
    let rank = 5.0 / 9.0;
    let lbm_hr = 0.45359237 / 3600.0;
    let cfg = models::example("lh2-tank-no-vent-fill")?;
    let res = ctx.solve_transient(&cfg)?;
    require_converged(res.converged, "E")?;
    let g = res.final_registers.as_ref().unwrap();
    let b = "E. SINDA/FLUINT Sample F, LH₂ no-vent fill (emulated with logic rules)";
    let mut q = |quantity: &str, model: f64, deck: f64, unit: &str, d: usize, gate: &str| {
        rows.push(Row {
            benchmark: b.into(),
            quantity: quantity.into(),
            ref_type: "SINDA/FLUINT output".into(),
            reference: format!("{} {unit}", fixed(deck, d)).trim().to_string(),
            achieved: format!(
                "{} {unit} ({})",
                fixed(model, d),
                pct(model / deck - 1.0, 1)
            )
            .replacen("  ", " ", 1),
            gate: gate.into(),
        })
    };
    q(
        "Fill fraction at 15 min",
        g["fillFrac"],
        0.739,
        "",
        3,
        "5 %",
    );
    q(
        "Tank pressure at 15 min",
        g["Ptank"] / psi,
        59.721,
        "psia",
        2,
        "0.5 %",
    );
    q(
        "Vapor temperature at 15 min",
        g["TV"] / rank,
        47.387,
        "R",
        2,
        "5 %",
    );
    q(
        "Liquid temperature at 15 min",
        g["TL"] / rank,
        38.098,
        "R",
        2,
        "5 %",
    );
    q(
        "TVS vent flow at 15 min",
        g["mdotTvs"] / lbm_hr,
        0.0522,
        "lbm/hr",
        4,
        "5 %",
    );
    Ok(())
}

pub fn generate(ctx: &Ctx) -> Result<()> {
    ctx.log("Generating code-to-code benchmark report…");
    let mut rows = Vec::new();
    bench_a(&mut rows)?;
    bench_b(&mut rows)?;
    bench_c(&mut rows)?;
    bench_d(&mut rows)?;
    bench_e(ctx, &mut rows)?;
    let table = join(
        rows.iter().map(|r| {
            format!(
                "| {} | {} | {} | {} | {} | {} |",
                r.benchmark, r.quantity, r.ref_type, r.reference, r.achieved, r.gate
            )
        }),
        "\n",
    );
    ctx.write_report("benchmarks-report.md", &render(T0, &[table]))
}
