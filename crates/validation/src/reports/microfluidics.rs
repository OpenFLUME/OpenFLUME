//! Microfluidic network validation report
//! (`scripts/microfluidics-validation-report.ts`): exact-solution checks of
//! the capillary / rectangular-channel closures (Part A) and six published
//! networks (Part B).

use openflume_core::components::{
    rect_capillary_pressure, rect_hydraulic_diameter, rect_laminar_resistance,
    rect_poiseuille_number,
};
use openflume_core::schema::{CapillaryEventKind, NetworkConfig, TransientResult};
use serde_json::{Value, json};

use super::charts::{BarChart, BarSeries, ChartStyle, Legend, LineChart, MarkerShape, Series, colors as C};
use super::jsfmt::{exponential, fixed, num};
use super::models;
use super::{Ctx, join, max_of, render, solve_steady, solve_transient};
use crate::error::{Error, Result};
use crate::microfluidics::*;
use crate::network::{decode_config, require_valid};

const T0: &str = include_str!("templates/microfluidics-validation-report/t0.tmpl");

const P0: f64 = 101325.0;
const RHO: f64 = 998.0;
const MU: f64 = 1e-3;
const MU_G: f64 = 1.81e-5;
const G: f64 = 9.80665;
const GAMMA: f64 = 0.072;

fn pct(x: f64, d: usize) -> String {
    format!("{} %", fixed(x * 100.0, d))
}
fn sci(x: f64, d: usize) -> String {
    exponential(x, d)
}
fn rel_err(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs()
}

struct CapNode {
    id: &'static str,
    internal: bool,
    p: Option<f64>,
    wet: Option<bool>,
}
fn nd(id: &'static str, internal: bool, p: Option<f64>, wet: Option<bool>) -> CapNode {
    CapNode { id, internal, p, wet }
}

fn cap_network(
    nodes: &[CapNode],
    branches: &[(&str, &str, &str, Value)],
    dt: f64,
    end_time: f64,
) -> Result<NetworkConfig> {
    let nodes: Vec<Value> = nodes
        .iter()
        .map(|n| {
            let mut o = json!({
                "id": n.id,
                "type": if n.internal { "internal" } else { "boundary" },
                "x": 0, "y": 0,
                "pressure": n.p.unwrap_or(P0),
                "temperature": 293,
            });
            if n.internal {
                o["volume"] = json!(1e-12);
            }
            if let Some(w) = n.wet {
                o["initiallyWet"] = json!(w);
            }
            o
        })
        .collect();
    let branches: Vec<Value> = branches
        .iter()
        .map(|(id, from, to, c)| json!({ "id": id, "from": from, "to": to, "component": c }))
        .collect();
    decode_config(
        "microfluidics report",
        json!({
            "meta": { "name": "microfluidics report", "version": 2 },
            "settings": {
                "mode": "transient", "tolerance": 1e-9, "maxIterations": 200,
                "dt": dt, "endTime": end_time,
            },
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": nodes,
            "branches": branches,
        }),
    )
}

fn run(cfg: &NetworkConfig) -> Result<TransientResult> {
    require_valid("microfluidics report", cfg)?;
    let r = solve_transient(cfg)?;
    if !r.converged {
        return Err(Error::Network(format!("{}: did not converge", cfg.meta.name)));
    }
    Ok(r)
}

fn cap(extra: Value) -> Value {
    let mut o = json!({ "type": "capillaryChannel", "contactAngle": 30 });
    if let Value::Object(m) = extra {
        for (k, v) in m {
            o[&k] = v;
        }
    }
    o
}

fn kind_str(k: CapillaryEventKind) -> String {
    serde_json::to_value(k)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

pub fn generate(ctx: &Ctx) -> Result<()> {
    let mut figures: Vec<String> = vec![String::new(); 8];
    let mut write_fig = |n: usize, name: &str, svg: String| -> Result<()> {
        let file = format!("fig{:02}-{name}.svg", n);
        ctx.write_figure("microfluidics", &file, &svg)?;
        figures[n] = file;
        Ok(())
    };
    let style = ChartStyle::Local;

    // A1. Rectangular-duct laminar law
    ctx.log("A1 rectangular duct");
    let shah_london = [(1.0, 56.908), (0.5, 62.192), (0.25, 72.932), (0.125, 82.34)];
    let shah_rows: Vec<(f64, f64, f64)> = shah_london
        .iter()
        .map(|&(a, po)| (a, po, rect_poiseuille_number(1.0, a)))
        .collect();
    let shah_max = max_of(&shah_rows.iter().map(|r| rel_err(r.2, r.1)).collect::<Vec<_>>());
    let mut po_curve = Vec::new();
    for k in 0..=60 {
        let a = 10f64.powf(-2.0 + (2.0 * k as f64) / 60.0);
        po_curve.push((a, rect_poiseuille_number(1.0, a)));
    }
    let (w21, h21) = (100e-6, 50e-6);
    let dh21 = rect_hydraulic_diameter(w21, h21);
    let pipe_over_rect = rect_laminar_resistance(w21, h21, 1.0, MU)
        / ((128.0 * MU) / (std::f64::consts::PI * dh21.powf(4.0)));
    write_fig(
        1,
        "rect-poiseuille",
        LineChart::new(
            "Rectangular duct: laminar f·Re vs aspect ratio",
            "aspect ratio α = h/w (log scale, 10^x)",
            "Darcy f · Re (hydraulic diameter)",
            vec![
                Series::line(
                    "OpenFLUME rectChannel (exact series)",
                    po_curve.iter().map(|&(a, p)| (a.log10(), p)).collect(),
                    C::BLUE,
                ),
                Series::markers(
                    "Shah &amp; London (1978) Table 41",
                    shah_london.iter().map(|&(a, p)| (a.log10(), p)).collect(),
                    C::REF,
                )
                .marker(MarkerShape::Square),
                Series::line("circular pipe (64)", vec![(-2.0, 64.0), (0.0, 64.0)], C::GREY)
                    .dash("5 4"),
            ],
        )
        .style(style)
        .render(),
    )?;

    // A2. Washburn filling
    ctx.log("A2 Washburn");
    let (wb_w, wb_h, wb_l, wb_theta) = (100e-6, 50e-6, 0.01, 30.0);
    let wb_a = wb_w * wb_h;
    let wb_pc = rect_capillary_pressure(wb_w, wb_h, GAMMA, 30.0, 30.0, 30.0);
    let wb_rl = rect_laminar_resistance(wb_w, wb_h, 1.0, MU);
    let wb_rg = rect_laminar_resistance(wb_w, wb_h, 1.0, MU_G);
    let washburn_t = |s: f64, ru: f64, dp: f64| {
        (wb_a * ((ru + wb_rg * wb_l) * s + ((wb_rl - wb_rg) * s * s) / 2.0)) / (dp + wb_pc)
    };
    let classic_t = |s: f64| (wb_a * wb_rl * s * s) / (2.0 * wb_pc);
    let wb_fill = washburn_t(wb_l, 0.0, 0.0);
    let wb_run = |steps: f64| -> Result<TransientResult> {
        run(&cap_network(
            &[nd("in", false, None, Some(true)), nd("out", false, None, None)],
            &[(
                "c",
                "in",
                "out",
                cap(json!({ "width": wb_w, "height": wb_h, "length": wb_l })),
            )],
            wb_fill / steps,
            wb_fill * 1.2,
        )?)
    };
    let mut wb_errors = Vec::new();
    for steps in [5usize, 50, 500] {
        let r = wb_run(steps as f64)?;
        let cp = r.capillary.as_ref().unwrap();
        let f = &cp.branches["c"].fill;
        let mut err: f64 = 0.0;
        for (i, t) in r.times.iter().enumerate() {
            if f[i] > 0.0 && f[i] < 1.0 {
                err = err.max((t - washburn_t(f[i] * wb_l, 0.0, 0.0)).abs() / wb_fill);
            }
        }
        let arrival = cp
            .events
            .iter()
            .find(|e| e.kind == CapillaryEventKind::NodeWetted)
            .unwrap();
        wb_errors.push((steps, err, arrival.time));
    }
    let wb_coarse = wb_run(20.0)?;
    let wb_fill_hist = &wb_coarse.capillary.as_ref().unwrap().branches["c"].fill;
    let wb_pts: Vec<(f64, f64)> = wb_coarse
        .times
        .iter()
        .enumerate()
        .map(|(i, t)| (*t, wb_fill_hist[i] * wb_l * 1e3))
        .filter(|&(_, x)| x > 0.0)
        .collect();
    let mut wb_curve = Vec::new();
    let mut wb_classic = Vec::new();
    for k in 0..=80 {
        let s = (k as f64 / 80.0) * wb_l;
        wb_curve.push((washburn_t(s, 0.0, 0.0), s * 1e3));
        if classic_t(s) <= wb_fill * 1.2 {
            wb_classic.push((classic_t(s), s * 1e3));
        }
    }
    write_fig(
        2,
        "washburn",
        LineChart::new(
            "Capillary filling of a 100 × 50 µm channel (θ = 30°)",
            "time [s]",
            "meniscus position [mm]",
            vec![
                Series::line("exact, with displaced-air resistance", wb_curve, C::REF),
                Series::line("classic Washburn (air neglected)", wb_classic, C::GREY).dash("5 4"),
                Series::markers("OpenFLUME, 20 time steps", wb_pts, C::BLUE),
            ],
        )
        .legend(Legend::BottomRight)
        .style(style)
        .render(),
    )?;

    // A3. Jurin rise
    ctx.log("A3 Jurin");
    let (ju_w, ju_l) = (500e-6, 0.1);
    let ju_pc = rect_capillary_pressure(ju_w, ju_w, GAMMA, 30.0, 30.0, 30.0);
    let ju_heq = ju_pc / (RHO * G);
    let ju_run = run(&cap_network(
        &[nd("pool", false, None, Some(true)), nd("top", false, None, None)],
        &[(
            "c",
            "pool",
            "top",
            cap(json!({ "width": ju_w, "height": ju_w, "length": ju_l, "elevationChange": ju_l })),
        )],
        0.05,
        120.0,
    )?)?;
    let ju_rise: Vec<f64> = ju_run.capillary.as_ref().unwrap().branches["c"]
        .fill
        .iter()
        .map(|f| f * ju_l)
        .collect();
    let ju_final = ju_rise[ju_rise.len() - 1];
    let mut ju_monotone = true;
    for i in 1..ju_rise.len() {
        if ju_rise[i] < ju_rise[i - 1] - 1e-15 || ju_rise[i] > ju_heq * (1.0 + 1e-9) {
            ju_monotone = false;
        }
    }
    write_fig(
        3,
        "jurin",
        LineChart::new(
            "Capillary rise in a vertical 500 µm square channel",
            "time [s]",
            "liquid height [mm]",
            vec![
                Series::line(
                    "Jurin height Pcap/(ρg)",
                    vec![(0.0, ju_heq * 1e3), (8.0, ju_heq * 1e3)],
                    C::REF,
                )
                .dash("5 4"),
                Series::line(
                    "OpenFLUME",
                    ju_run
                        .times
                        .iter()
                        .enumerate()
                        .map(|(i, t)| (*t, ju_rise[i] * 1e3))
                        .filter(|&(t, _)| t <= 8.0)
                        .collect(),
                    C::BLUE,
                ),
            ],
        )
        .legend(Legend::BottomRight)
        .style(style)
        .render(),
    )?;

    // A4. Flow-driven and resistance-coupled filling
    ctx.log("A4 coupling");
    let sy_q = 1e-9 / 60.0;
    let sy_l = 5e-3;
    let sy_run = run(&cap_network(
        &[
            nd("src", false, None, Some(true)),
            nd("in", true, None, Some(true)),
            nd("out", false, None, None),
        ],
        &[
            ("pump", "src", "in", json!({ "type": "flowSource", "massFlow": sy_q * RHO })),
            (
                "c",
                "in",
                "out",
                cap(json!({ "width": wb_w, "height": wb_h, "length": sy_l, "contactAngle": 100 })),
            ),
        ],
        0.02,
        1.6,
    )?)?;
    let mut sy_err: f64 = 0.0;
    let sy_fill = &sy_run.capillary.as_ref().unwrap().branches["c"].fill;
    for (i, t) in sy_run.times.iter().enumerate() {
        let f = sy_fill[i];
        if f < 1.0 {
            sy_err = sy_err.max((f - (sy_q * t) / (wb_a * sy_l)).abs());
        }
    }
    let feed_l = 0.02;
    let feed_r = rect_laminar_resistance(50e-6, 20e-6, feed_l, MU);
    let feed_dp = 500.0;
    let feed_t = washburn_t(wb_l, feed_r, feed_dp);
    let feed_run = run(&cap_network(
        &[
            nd("res", false, Some(P0 + feed_dp), None),
            nd("J", true, None, None),
            nd("vent", false, None, None),
        ],
        &[
            (
                "feed",
                "res",
                "J",
                json!({ "type": "rectChannel", "width": 50e-6, "height": 20e-6, "length": feed_l }),
            ),
            (
                "c",
                "J",
                "vent",
                cap(json!({ "width": wb_w, "height": wb_h, "length": wb_l })),
            ),
        ],
        feed_t / 25.0,
        feed_t * 1.1,
    )?)?;
    let mut feed_err: f64 = 0.0;
    let feed_fill = &feed_run.capillary.as_ref().unwrap().branches["c"].fill;
    for (i, t) in feed_run.times.iter().enumerate() {
        let f = feed_fill[i];
        if f > 0.0 && f < 1.0 {
            feed_err = feed_err.max((t - washburn_t(f * wb_l, feed_r, feed_dp)).abs() / feed_t);
        }
    }

    // A5. The shipped capillary-circuit example
    ctx.log("A5 capillary circuit");
    let circuit = run(&models::example("capillary-circuit-stop-plus-trigger-valve")?)?;
    let circuit_events: Vec<_> = circuit
        .capillary
        .as_ref()
        .unwrap()
        .events
        .iter()
        .filter(|e| e.kind != CapillaryEventKind::Released)
        .collect();

    // Part B — published cases
    ctx.log("B1 Vasilakis");
    let vas = vasilakis_2019(&solve_steady)?;
    let vas_data = vasilakis_2019_data();
    ctx.log("B2 Tan & Takeuchi");
    let tan = tan_takeuchi_2007(&solve_steady)?;
    ctx.log("B3 Guermonprez");
    let mut ladder = Vec::new();
    for c in GUERMONPREZ_2015_CASES.iter() {
        ladder.push((*c, guermonprez_ladder(&solve_steady, GUERMONPREZ_2015_BRANCHES, c.ratio)?));
    }
    ctx.log("B4 Reis");
    let reis = REIS_2021;
    let reis_measured = reis_2021_flow(&solve_steady, reis.measured.h_over_l, None)?;
    let reis_lo = reis_2021_flow(
        &solve_steady,
        reis.measured.h_over_l,
        Some(reis.diameter - reis.diameter_sd),
    )?;
    let reis_hi = reis_2021_flow(
        &solve_steady,
        reis.measured.h_over_l,
        Some(reis.diameter + reis.diameter_sd),
    )?;
    let reis_fig2 = reis_2021_flow(&solve_steady, reis.fig2.h / reis.fig2.l, None)?;
    let reis_diameter_fit =
        reis.diameter * (reis.measured.flow / reis_measured.solved).powf(0.25);
    let reis_curve = |d: f64| -> Result<Vec<(f64, f64)>> {
        [0.15, 0.3, 0.45, 0.6, 0.75, 0.85]
            .iter()
            .map(|&x| Ok((x, reis_2021_flow(&solve_steady, x, Some(d))?.solved * 1e9)))
            .collect()
    };
    ctx.log("B5 Olanrewaju");
    let olan = olanrewaju_2016();
    ctx.log("B6 Lee");
    let lee = LEE_2012;
    let mut lee_runs = Vec::new();
    for v in lee.bubbles {
        lee_runs.push((v, lee_2012(&solve_transient, v, 1e-9, 200.0)?));
    }
    let lee_tol = lee_2012(&solve_transient, 5.0, 1e-6, 200.0)?;
    let lee_err = |r: &Lee2012Result| {
        let mut e: f64 = 0.0;
        let mut s: f64 = 0.0;
        for (i, q) in r.q1.iter().enumerate() {
            e = e.max((q - r.reference[i]).abs());
            s = s.max(r.reference[i].abs());
        }
        e / s
    };
    let mut lee_conv = Vec::new();
    for n in [100.0, 200.0, 800.0] {
        lee_conv.push(lee_err(&lee_2012(&solve_transient, 5.0, 1e-6, n)?));
    }
    let mut lee_collapse: f64 = 0.0;
    for (i, q) in lee_runs[0].1.q1.iter().enumerate() {
        lee_collapse = lee_collapse.max((q - lee_runs[2].1.q1[i]).abs() / lee_runs[0].1.q1[0]);
    }

    // Figures for Part B
    let col3 = [C::RED, C::BLUE, C::GREEN];
    let mk3 = [MarkerShape::Circle, MarkerShape::Square, MarkerShape::Triangle];
    let mut lad_series = Vec::new();
    for (k, (c, r)) in ladder.iter().enumerate() {
        lad_series.push(
            Series::markers(
                &format!("OpenFLUME R/Rb = {}", num(c.ratio)),
                r.fractions.iter().enumerate().map(|(i, f)| ((i + 1) as f64, *f)).collect(),
                col3[k],
            )
            .marker(mk3[k]),
        );
        lad_series.push(Series::line(
            &format!("exact nodal solve R/Rb = {}", num(c.ratio)),
            r.reference.iter().enumerate().map(|(i, f)| ((i + 1) as f64, *f)).collect(),
            col3[k],
        ));
    }
    write_fig(
        4,
        "ladder",
        LineChart::new(
            "20-branch ladder manifold: branch-flow distribution",
            "branch index",
            "fraction of total flow",
            lad_series,
        )
        .legend(Legend::TopLeft)
        .style(style)
        .render(),
    )?;
    write_fig(
        5,
        "siphon",
        LineChart::new(
            "Gravity siphon, 10 bores: flow vs head ratio",
            "H / L",
            "flow rate [µL/s]",
            vec![
                Series::line("OpenFLUME, Dh = 204 µm", reis_curve(reis.diameter)?, C::BLUE),
                Series::line(
                    "Dh + 13.8 µm (stated SD)",
                    reis_curve(reis.diameter + reis.diameter_sd)?,
                    C::BLUE,
                )
                .dash("4 4"),
                Series::line(
                    "Dh − 13.8 µm (stated SD)",
                    reis_curve(reis.diameter - reis.diameter_sd)?,
                    C::BLUE,
                )
                .dash("4 4"),
                Series::markers(
                    "measured 3.63 ± 0.07 µL/s",
                    vec![(reis.measured.h_over_l, reis.measured.flow * 1e9)],
                    C::RED,
                )
                .marker(MarkerShape::Square),
                Series::markers(
                    "reported ≈2.5 µL/s (Fig. 2 devices)",
                    vec![(reis.fig2.h / reis.fig2.l, reis.fig2.flow * 1e9)],
                    C::ORANGE,
                )
                .marker(MarkerShape::Diamond),
            ],
        )
        .legend(Legend::TopLeft)
        .style(style)
        .render(),
    )?;
    write_fig(
        6,
        "rbv-pressures",
        BarChart {
            style,
            ..BarChart::new(
                "Retention burst valve pressures (Olanrewaju 2016, Table 1)",
                "valve width × height [µm]",
                "|capillary pressure| [Pa]",
                olan.rbv
                    .iter()
                    .map(|v| format!("{}×{}", num(v.entry.w), num(v.entry.h)))
                    .collect(),
                vec![
                    BarSeries {
                        label: "paper, Table 1".into(),
                        values: olan.rbv.iter().map(|v| -v.entry.p).collect(),
                        color: C::REF,
                    },
                    BarSeries {
                        label: "OpenFLUME, cover 89°".into(),
                        values: olan.rbv.iter().map(|v| -v.solved).collect(),
                        color: C::BLUE,
                    },
                    BarSeries {
                        label: "OpenFLUME, cover 95° (stated)".into(),
                        values: olan.rbv.iter().map(|v| -v.solved_rbv_text_angle).collect(),
                        color: C::ORANGE,
                    },
                ],
            )
        }
        .render(),
    )?;
    let sub = |xs: Vec<(f64, f64)>, every: usize| -> Vec<(f64, f64)> {
        xs.into_iter().enumerate().filter(|(i, _)| i % every == 0).map(|(_, p)| p).collect()
    };
    let mut lee_series = vec![Series::line(
        "exact isothermal-bubble ODE",
        lee_runs[1]
            .1
            .scaled_time
            .iter()
            .enumerate()
            .map(|(i, t)| (*t, lee_runs[1].1.reference[i] * 6e10))
            .collect(),
        C::REF,
    )];
    for (k, (v, r)) in lee_runs.iter().enumerate() {
        lee_series.push(
            Series::markers(
                &format!("OpenFLUME, {} µL bubble", num(*v)),
                sub(
                    r.scaled_time.iter().enumerate().map(|(i, t)| (*t, r.q1[i] * 6e10)).collect(),
                    41 + 13 * k,
                ),
                col3[k],
            )
            .marker(mk3[k]),
        );
    }
    write_fig(
        7,
        "bubble-damping",
        LineChart::new(
            "Bubble-damped syringe step (Lee 2012 network)",
            "scaled time t / t₀,  t₀ = bubble volume × outlet resistance / pressure",
            "flow from syringe 1 [µL/min]",
            lee_series,
        )
        .legend(Legend::BottomRight)
        .style(style)
        .render(),
    )?;

    // Report
    let fig = |n: usize, caption: &str| {
        format!(
            "![Figure {n}](figures/microfluidics/{})\n\n*Figure {n}. {caption}*",
            figures[n]
        )
    };
    let max_rbv = max_of(&olan.rbv.iter().map(|v| rel_err(v.solved, v.entry.p)).collect::<Vec<_>>());
    let max_lee = max_of(&lee_runs.iter().map(|l| lee_err(&l.1)).collect::<Vec<_>>());
    let max_wb = max_of(&wb_errors.iter().map(|e| e.1).collect::<Vec<_>>());
    let ladder_dev = max_of(
        &ladder
            .iter()
            .flat_map(|(_, r)| {
                r.fractions.iter().enumerate().map(|(i, f)| (f - r.reference[i]).abs())
            })
            .collect::<Vec<_>>(),
    );
    let vp = &vas_data.published;
    let slots: Vec<String> = vec![
        pct(shah_max, 3),                                                              // 0
        sci(max_wb, 2),                                                                // 1
        sci(rel_err(ju_final, ju_heq), 2),                                             // 2
        sci(sy_err.max(feed_err), 2),                                                  // 3
        fixed(vas.inlet_pressure_a, 1),                                                // 4
        num(vp.inlet_pressure_comsol),                                                 // 5
        pct(max_rbv, 1),                                                               // 6
        sci(max_lee, 2),                                                               // 7
        join(
            shah_rows.iter().map(|r| {
                format!("| {} | {} | {} | {} |", num(r.0), num(r.1), fixed(r.2, 3), pct(rel_err(r.2, r.1), 3))
            }),
            "\n",
        ),                                                                             // 8
        pct((1.0 - pipe_over_rect).abs(), 0),                                          // 9
        if pipe_over_rect < 1.0 { "less" } else { "more" }.into(),                     // 10
        fig(1, "Laminar f·Re of a rectangular duct against Shah & London's tabulated values."), // 11
        num(wb_w * 1e6),                                                               // 12
        num(wb_h * 1e6),                                                               // 13
        num(wb_l * 1e3),                                                               // 14
        num(wb_theta),                                                                 // 15
        num(GAMMA),                                                                    // 16
        fixed(wb_fill, 4),                                                             // 17
        join(
            wb_errors.iter().map(|e| format!("| {} | {} | {} |", e.0, sci(e.1, 2), fixed(e.2, 4))),
            "\n",
        ),                                                                             // 18
        fig(2, "Front position against the exact law with displaced-air resistance and the classic (air-free) Washburn law; markers are a 20-step OpenFLUME run."), // 19
        num(ju_w * 1e6),                                                               // 20
        num(ju_l * 1e3),                                                               // 21
        fixed(ju_heq * 1e3, 3),                                                        // 22
        fixed(ju_final * 1e3, 3),                                                      // 23
        if ju_monotone { "yes" } else { "NO" }.into(),                                 // 24
        fig(3, "Capillary rise approaching the Jurin height."),                        // 25
        sci(sy_err, 2),                                                                // 26
        num(feed_dp),                                                                  // 27
        num(feed_l * 1e3),                                                             // 28
        sci(feed_err, 2),                                                              // 29
        join(
            circuit_events.iter().map(|e| {
                format!("| {} | {} | {} | {} |", fixed(e.time, 4), kind_str(e.kind), e.branch, e.node)
            }),
            "\n",
        ),                                                                             // 30
        fixed(vas.inlet_pressure_b, 1),                                                // 31
        fixed(vas.ratio, 3),                                                           // 32
        fixed((0.7 - vas.ratio) / 0.01, 0),                                            // 33
        join(
            tan.iter().map(|d| {
                let dv = &d.device;
                format!(
                    "| {} | {}/{}/{}/{}/{} | {} | {} | {} | {} |",
                    dv.id,
                    num(dv.w1), num(dv.l1), num(dv.w2), num(dv.l2), num(dv.h),
                    fixed(d.ratio, 3),
                    num(dv.ratio_paper),
                    if d.predicts_trapping { "yes" } else { "no" },
                    if dv.trapped { "every bead trapped" } else { "no bead trapped" }
                )
            }),
            "\n",
        ),                                                                             // 34
        join(
            ladder.iter().map(|(c, r)| {
                format!(
                    "| {} | {} | {} | {} |",
                    num(c.ratio),
                    pct(r.end_share, 1),
                    pct(r.spread, 2),
                    match c.end_share {
                        Some(e) => format!("≈ {}", pct(e, 0)),
                        None => format!("spread ≤ {}", pct(c.max_spread.unwrap(), 0)),
                    }
                )
            }),
            "\n",
        ),                                                                             // 35
        sci(ladder_dev, 2),                                                            // 36
        fig(4, "Branch-flow fractions of the 20-branch ladder for three resistance ratios."), // 37
        fixed(reis_measured.solved * 1e9, 2),                                          // 38
        fixed(reis_lo.solved * 1e9, 2),                                                // 39
        fixed(reis_hi.solved * 1e9, 2),                                                // 40
        fixed(reis_fig2.solved * 1e9, 2),                                              // 41
        sci(rel_err(reis_measured.solved, reis_measured.hagen_poiseuille), 2),         // 42
        fixed(reis_diameter_fit * 1e6, 0),                                             // 43
        fig(5, "Siphon flow against head ratio with the diameter-uncertainty band and the two reported measurements."), // 44
        join(
            olan.rbv.iter().map(|v| {
                format!(
                    "| {} × {} | {} | {} | {} | {} | {} |",
                    num(v.entry.w), num(v.entry.h), num(v.entry.p),
                    fixed(v.solved, 0),
                    pct(rel_err(v.solved, v.entry.p), 1),
                    fixed(v.solved_rbv_text_angle, 0),
                    pct(rel_err(v.solved_rbv_text_angle, v.entry.p), 1)
                )
            }),
            "\n",
        ),                                                                             // 45
        fixed(olan.pump.solved, 0),                                                    // 46
        pct(rel_err(olan.pump.solved, olan.pump.entry.p), 1),                          // 47
        fig(6, "Retention burst valve pressures: paper Table 1 against OpenFLUME with both stated cover angles."), // 48
        join(
            lee_runs.iter().map(|(v, r)| format!("| {} µL | 10⁻⁹ | {} |", num(*v), sci(lee_err(r), 2))),
            "\n",
        ),                                                                             // 49
        sci(lee_err(&lee_tol), 2),                                                     // 50
        join(lee_conv.iter().map(|e| sci(*e, 2)), " / "),                              // 51
        sci(lee_collapse, 2),                                                          // 52
        fig(7, "Flow from syringe 1 (branch R₁) after the syringe step, in scaled time: three bubble volumes on one exact curve."), // 53
        vas_data.citation.into(),                                                      // 54
        vas_data.doi.into(),                                                           // 55
        TAN_TAKEUCHI_2007_CITATION.into(),                                             // 56
        TAN_TAKEUCHI_2007_DOI.into(),                                                  // 57
        GUERMONPREZ_2015_CITATION.into(),                                              // 58
        GUERMONPREZ_2015_DOI.into(),                                                   // 59
        REIS_2021_CITATION.into(),                                                     // 60
        REIS_2021_DOI.into(),                                                          // 61
        OLANREWAJU_2016_CITATION.into(),                                               // 62
        OLANREWAJU_2016_DOI.into(),                                                    // 63
        LEE_2012_CITATION.into(),                                                      // 64
        LEE_2012_DOI.into(),                                                           // 65
    ];
    ctx.write_report("microfluidics-report.md", &render(T0, &slots))
}
