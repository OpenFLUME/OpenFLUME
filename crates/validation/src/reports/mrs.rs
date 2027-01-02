//! MRS radiator system-level validation report: the pre-registered comparison
//! of `docs/validation/mrs-protocol.md` — panel chains of two test points
//! against the test data, the 1973 model and an independent hand calculation,
//! with the discretisation and sensitivity runs.
//!
//! The report runs the eleven solve sets on threads.

use std::collections::BTreeMap;

use openflume_core::fluids::FluidModelExt;
use openflume_core::math::DetMath;

use super::charts::{Legend, LineChart, MarkerShape, Mode, Series, colors as C};
use super::jsfmt::{exponential, fixed, num};
use super::{Ctx, join, max_of, min_of, render, solve_steady};
use crate::error::{Error, Result};
use crate::mrs_data::*;
use crate::mrs_radiator::*;
use crate::real_fluid::{PropertyBackend, real_fluid};

const T0: &str = include_str!("templates/mrs-validation-report/t0.tmpl");

const POINTS: [&str; 2] = ["1A", "54"];
const CHEAP: &str = "1A";
const SENS: [&str; 8] = [
    "muPlus",
    "muMinus",
    "kPlus",
    "kMinus",
    "fluxPlus",
    "fluxMinus",
    "epsPlus",
    "epsMinus",
];

struct RunSpec {
    name: String,
    variant: String,
    segments: usize,
    points: Vec<&'static str>,
}

#[derive(Clone)]
struct Row {
    test_point: String,
    run: MrsPanelRun,
}

fn run_set(
    spec: &RunSpec,
    registry: &[MrsRegistryEntry],
    backend: PropertyBackend,
) -> Result<Vec<Row>> {
    let variants = mrs_variants();
    let variant = variants
        .iter()
        .find(|(n, _)| *n == spec.variant)
        .map(|(_, v)| v.clone())
        .ok_or_else(|| Error::Invalid(format!("unknown variant {}", spec.variant)))?;
    let mut options = variant.options;
    options.segments = Some(spec.segments);
    // The networks name their backend (`build_mrs_panel_network`), so the
    // panel threads need no report context.
    options.backend = Some(backend);
    let mut rows = Vec::new();
    for entry in registry
        .iter()
        .filter(|r| spec.points.contains(&r.test_point.as_str()))
    {
        let sides = variant
            .sides_override
            .as_ref()
            .and_then(|o| o.iter().find(|(tp, _)| *tp == entry.test_point))
            .map(|(_, s)| *s)
            .unwrap_or(entry.sides);
        for (li, panels) in entry.legs.iter().enumerate() {
            let leg = MrsLegSpec {
                panels: panels.clone(),
                mdot: entry.total_flow_lbhr * entry.fractions[li] * LBHR_TO_KGS,
                tin_f: entry.tin_f,
                flux: entry.flux.clone(),
                sides,
                tubes: None,
            };
            for run in solve_mrs_leg_chained(&solve_steady_closure, &leg, &options)? {
                rows.push(Row {
                    test_point: entry.test_point.clone(),
                    run,
                });
            }
        }
    }
    Ok(rows)
}

fn solve_steady_closure(
    c: &openflume_core::schema::NetworkConfig,
) -> Result<openflume_core::schema::SteadyResult> {
    solve_steady(c)
}

fn f0(x: f64) -> String {
    fixed(x, 0)
}
fn f1(x: f64) -> String {
    fixed(x, 1)
}
fn f2(x: f64) -> String {
    fixed(x, 2)
}
fn s1(x: f64) -> String {
    format!("{}{}", if x >= 0.0 { "+" } else { "-" }, fixed(x.abs(), 1))
}
fn s2(x: f64) -> String {
    format!("{}{}", if x >= 0.0 { "+" } else { "-" }, fixed(x.abs(), 2))
}
fn sci(x: f64) -> String {
    exponential(x, 1)
}
/// The power of ten above a closure residual (energy or mass imbalance of a
/// converged panel), printed in place of its digits.  The residual is set by
/// the outer iterate at which the solve certifies, so its digits differ
/// between the tabular and HEOS backends (TP1A energy 6.5e-6 against 9.0e-6,
/// mass 0 against 2.0e-16) while the bound is the result.  `floor` keeps a
/// round-off residual, which may be exactly 0, on a stable decade.
fn below(x: f64, floor: f64) -> String {
    format!("1e{}", x.max(floor).dlog10().floor() as i32 + 1)
}
/// Round-off floor of a panel's mass imbalance.
const MASS_ROUND_OFF: f64 = 2.0 * f64::EPSILON;
/// Smallest energy imbalance printed as its own decade.
const ENERGY_FLOOR: f64 = 1e-12;
fn stat_line(s: &ErrorStats) -> String {
    format!(
        "RMS {}, max {}, bias {}",
        f2(s.rms),
        f2(s.max_abs),
        s2(s.bias)
    )
}
fn table(head: &[&str], rows: &[Vec<String>]) -> String {
    let mut lines = vec![
        format!("| {} |", head.join(" | ")),
        format!(
            "| {} |",
            head.iter().map(|_| "---").collect::<Vec<_>>().join(" | ")
        ),
    ];
    for r in rows {
        lines.push(format!("| {} |", r.join(" | ")));
    }
    lines.join("\n")
}

struct PanelLine {
    leg: String,
    position: usize,
    panel: u32,
    tin: f64,
    test: f64,
    m73: f64,
    hand: f64,
    of8: f64,
    of4: f64,
    of16: Option<f64>,
}

struct PointResult {
    tp: String,
    entry: MrsRegistryEntry,
    lines: Vec<PanelLine>,
    e_of: ErrorStats,
    e73: ErrorStats,
    e_hand: ErrorStats,
    e_of_hand: ErrorStats,
    e_of_rich: ErrorStats,
    met_of: MrsPointMetrics,
    met_hand: MrsPointMetrics,
    closure_max: f64,
    mass_max: f64,
    p_offset_max: f64,
    q_rej: f64,
    q_flu: f64,
    seconds: f64,
    n_panels: usize,
}

fn tout_map(rows: &[Row], tp: &str) -> BTreeMap<u32, f64> {
    rows.iter()
        .filter(|r| r.test_point == tp)
        .map(|r| (r.run.panel, r.run.tout_f))
        .collect()
}

fn pct_of(calc: Option<f64>, test: Option<f64>) -> f64 {
    match (calc, test) {
        (Some(c), Some(t)) if t != 0.0 => 100.0 * (c / t - 1.0),
        _ => f64::NAN,
    }
}

pub fn generate(ctx: &Ctx) -> Result<()> {
    ctx.log("Generating MRS validation report…");
    let backend = ctx.backend();
    let data = crate::data::digitized_dir().join("mrs");
    let read = |f: &str| -> Result<String> {
        std::fs::read_to_string(data.join(f))
            .map_err(|e| Error::Data(format!("{}: {e}", data.join(f).display())))
    };
    let registry = read_registry(&read("mrs_test_point_registry.csv")?)?;
    let outlets = read_panel_outlets(&read("mrs_panel_outlets_figs15_33.csv")?);
    let system = read_system_outlets(&read("mrs_system_outlets_figs15_33.csv")?);
    let hand_rows = parse_csv_records(&read("mrs_hand_calc_results.csv")?);
    let hand_of = |tp: &str| -> BTreeMap<u32, f64> {
        let mut m = BTreeMap::new();
        for r in &hand_rows {
            if r.get("test_point").map(String::as_str) == Some(tp) {
                if let Some(p) = r.get("panel").filter(|p| !p.is_empty()) {
                    if let (Ok(p), Some(t)) = (
                        p.parse::<u32>(),
                        r.get("Tout_calc_F").and_then(|t| t.parse::<f64>().ok()),
                    ) {
                        m.insert(p, t);
                    }
                }
            }
        }
        m
    };

    // Runs (eleven independent solve sets, each on its own thread up to the
    // machine's parallelism; the results are kept in spec order)
    let mut specs: Vec<RunSpec> = vec![
        RunSpec {
            name: "base_8".into(),
            variant: "base".into(),
            segments: 8,
            points: POINTS.to_vec(),
        },
        RunSpec {
            name: "base_4".into(),
            variant: "base".into(),
            segments: 4,
            points: POINTS.to_vec(),
        },
        RunSpec {
            name: "base_16".into(),
            variant: "base".into(),
            segments: 16,
            points: vec![CHEAP],
        },
    ];
    for v in SENS {
        specs.push(RunSpec {
            name: format!("{v}_4"),
            variant: v.into(),
            segments: 4,
            points: vec![CHEAP],
        });
    }
    ctx.log(format!("running {} solve sets", specs.len()));
    let workers = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .clamp(1, specs.len());
    let results: Vec<Result<Vec<Row>>> = {
        // Reversed so that `pop` starts base_8, the longest set, first.
        let queue = std::sync::Mutex::new((0..specs.len()).rev().collect::<Vec<_>>());
        let out = std::sync::Mutex::new(Vec::<Option<Result<Vec<Row>>>>::new());
        out.lock().unwrap().resize_with(specs.len(), || None);
        let _pool = super::solve_pool_lock();
        std::thread::scope(|s| {
            for _ in 0..workers {
                s.spawn(|| {
                    loop {
                        let next = queue.lock().unwrap().pop();
                        let Some(i) = next else { break };
                        let r = run_set(&specs[i], &registry, backend);
                        out.lock().unwrap()[i] = Some(r);
                    }
                });
            }
        });
        out.into_inner()
            .unwrap()
            .into_iter()
            .map(|o| o.unwrap())
            .collect()
    };
    let mut runs: BTreeMap<String, Vec<Row>> = BTreeMap::new();
    for (spec, r) in specs.iter().zip(results) {
        runs.insert(spec.name.clone(), r?);
    }
    let base8 = &runs["base_8"];
    let base4 = &runs["base_4"];
    let base16 = &runs["base_16"];

    // Mixes outlet enthalpies of solved states: the model's backend.
    let fluid = real_fluid("R21", backend)?;
    let h = |t_f: f64| -> f64 {
        fluid
            .enthalpy_pt(MRS_PRESSURE, f2k(t_f))
            .unwrap_or(f64::NAN)
    };
    let t_inv = |hh: f64| -> f64 {
        let (mut lo, mut hi) = (-150.0, 250.0);
        for _ in 0..60 {
            let mid = 0.5 * (lo + hi);
            if h(mid) < hh {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        0.5 * (lo + hi)
    };
    let entry_of = |tp: &str| -> Result<&MrsRegistryEntry> {
        registry
            .iter()
            .find(|r| r.test_point == tp)
            .ok_or_else(|| Error::Data(format!("test point {tp} not in the registry")))
    };

    let analyse = |tp: &str| -> Result<PointResult> {
        let entry = entry_of(tp)?.clone();
        let o8 = tout_map(base8, tp);
        let o4 = tout_map(base4, tp);
        let o16 = tout_map(base16, tp);
        let hand = hand_of(tp);
        let mut lines = Vec::new();
        for leg in &entry.legs {
            for (i, &panel) in leg.iter().enumerate() {
                let o = outlets[tp].get(&panel);
                let (Some(test), Some(m73)) =
                    (o.and_then(|o| o.test_f), o.and_then(|o| o.model_1973_f))
                else {
                    return Err(Error::Data(format!(
                        "missing outlet data for TP{tp} panel {panel}"
                    )));
                };
                lines.push(PanelLine {
                    leg: join(leg.iter(), "-"),
                    position: i + 1,
                    panel,
                    tin: if i == 0 { entry.tin_f } else { o8[&leg[i - 1]] },
                    test,
                    m73,
                    hand: hand[&panel],
                    of8: o8[&panel],
                    of4: o4[&panel],
                    of16: o16.get(&panel).copied(),
                });
            }
        }
        let rows: Vec<&Row> = base8.iter().filter(|r| r.test_point == tp).collect();
        let err = |f: &dyn Fn(&PanelLine) -> f64| {
            error_stats(&lines.iter().map(|l| f(l) - l.test).collect::<Vec<_>>())
        };
        let met_of = point_metrics(&entry, &o8, &outlets[tp], system.get(tp), &h, &t_inv);
        let met_hand = point_metrics(&entry, &hand, &outlets[tp], system.get(tp), &h, &t_inv);
        Ok(PointResult {
            tp: tp.to_string(),
            e_of: err(&|l| l.of8),
            e73: err(&|l| l.m73),
            e_hand: err(&|l| l.hand),
            e_of_hand: error_stats(&lines.iter().map(|l| l.of8 - l.hand).collect::<Vec<_>>()),
            e_of_rich: err(&|l| 2.0 * l.of8 - l.of4),
            met_of,
            met_hand,
            closure_max: max_of(
                &rows
                    .iter()
                    .map(|r| r.run.energy_closure)
                    .collect::<Vec<_>>(),
            ),
            mass_max: max_of(&rows.iter().map(|r| r.run.mass_closure).collect::<Vec<_>>()),
            p_offset_max: max_of(
                &rows
                    .iter()
                    .map(|r| r.run.max_pressure_offset)
                    .collect::<Vec<_>>(),
            ),
            q_rej: rows.iter().fold(0.0, |s, r| s + r.run.q_rejected),
            q_flu: rows.iter().fold(0.0, |s, r| s + r.run.q_fluid),
            seconds: rows.iter().fold(0.0, |s, r| s + r.run.wall_seconds),
            n_panels: rows.len(),
            lines,
            entry,
        })
    };
    let mut results = Vec::new();
    for tp in POINTS {
        results.push(analyse(tp)?);
    }
    let r_of = |tp: &str| results.iter().find(|r| r.tp == tp).unwrap();
    let pooled = |f: &dyn Fn(&PointResult) -> Vec<f64>| {
        error_stats(&results.iter().flat_map(|r| f(r)).collect::<Vec<_>>())
    };
    let all_of = pooled(&|r| r.lines.iter().map(|l| l.of8 - l.test).collect());
    let all73 = pooled(&|r| r.lines.iter().map(|l| l.m73 - l.test).collect());
    let all_hand = pooled(&|r| r.lines.iter().map(|l| l.hand - l.test).collect());
    let all_of_hand = pooled(&|r| r.lines.iter().map(|l| l.of8 - l.hand).collect());
    let all_rich = pooled(&|r| {
        r.lines
            .iter()
            .map(|l| 2.0 * l.of8 - l.of4 - l.test)
            .collect()
    });

    // Figures
    let chain_figure = |r: &PointResult, title: &str| -> String {
        let mut series: Vec<Series> = Vec::new();
        let legs: Vec<String> = r.entry.legs.iter().map(|l| join(l.iter(), "-")).collect();
        let mut add = |label: &str,
                       get: &dyn Fn(&PanelLine) -> Option<f64>,
                       color: &'static str,
                       mode: Mode,
                       marker: MarkerShape,
                       dash: Option<&'static str>,
                       first_leg_only: bool| {
            for (li, leg) in legs.iter().enumerate() {
                if first_leg_only && li > 0 {
                    continue;
                }
                let mut pts: Vec<(f64, f64)> = Vec::new();
                if mode != Mode::Markers {
                    pts.push((0.0, r.entry.tin_f));
                }
                for l in r.lines.iter().filter(|x| &x.leg == leg) {
                    if let Some(v) = get(l) {
                        pts.push((l.position as f64, v));
                    }
                }
                if pts.len() > 1 || (mode == Mode::Markers && !pts.is_empty()) {
                    let mut s = Series::new(
                        if li == 0 { label } else { "" },
                        pts,
                        color,
                        if li == 0 || mode == Mode::Markers {
                            mode
                        } else {
                            Mode::Markers
                        },
                    );
                    s.marker = Some(marker);
                    s.dash = dash;
                    series.push(s);
                }
            }
        };
        add(
            "OpenFLUME N=4",
            &|l| Some(l.of4),
            "#9db8d8",
            Mode::Line,
            MarkerShape::Circle,
            Some("4 3"),
            true,
        );
        if r.lines.iter().any(|l| l.of16.is_some()) {
            add(
                "OpenFLUME N=16",
                &|l| l.of16,
                "#5b88c0",
                Mode::Line,
                MarkerShape::Circle,
                Some("2 3"),
                true,
            );
        }
        add(
            "OpenFLUME N=8",
            &|l| Some(l.of8),
            C::BLUE,
            Mode::Both,
            MarkerShape::Circle,
            None,
            false,
        );
        add(
            "Hand calculation",
            &|l| Some(l.hand),
            C::GREEN,
            Mode::Both,
            MarkerShape::Triangle,
            None,
            false,
        );
        add(
            "1973 model",
            &|l| Some(l.m73),
            C::ORANGE,
            Mode::Both,
            MarkerShape::Square,
            Some("6 3"),
            false,
        );
        add(
            "Test",
            &|l| Some(l.test),
            C::REF,
            Mode::Markers,
            MarkerShape::Diamond,
            None,
            false,
        );
        let n = r.lines.iter().map(|l| l.position).max().unwrap();
        LineChart::new(
            title,
            "Panels from the chain inlet (0 is the main inlet)",
            "Panel main outlet temperature [F]",
            series,
        )
        .x_range(0.0, n as f64)
        .legend(Legend::TopRight)
        .render()
    };
    let fig_name = |tp: &str| {
        format!(
            "fig0{}-tp{}-chain.svg",
            POINTS.iter().position(|p| *p == tp).unwrap() + 1,
            tp.to_lowercase()
        )
    };
    for tp in POINTS {
        let r = r_of(tp);
        let chain_len = r.lines.iter().map(|l| l.position).max().unwrap();
        let what = if r.entry.legs.len() == 1 {
            "one chain".to_string()
        } else {
            format!("{} chains", r.entry.legs.len())
        };
        ctx.write_figure(
            "mrs",
            &fig_name(tp),
            &chain_figure(
                r,
                &format!(
                    "MRS test point {tp}, outlet temperature along {what} of {chain_len} panels"
                ),
            ),
        )?;
    }

    // Sensitivity
    let o4 = tout_map(base4, CHEAP);
    let cheap = entry_of(CHEAP)?;
    let met_base4 = point_metrics(cheap, &o4, &outlets[CHEAP], system.get(CHEAP), &h, &t_inv);
    let variants = mrs_variants();
    struct Sens {
        v: &'static str,
        desc: String,
        first: f64,
        end: f64,
        max: f64,
        tmix: f64,
        q: f64,
        rms_err: f64,
    }
    let mut sens_rows: Vec<Sens> = Vec::new();
    for v in SENS {
        let rows = &runs[&format!("{v}_4")];
        let m = tout_map(rows, CHEAP);
        let met = point_metrics(cheap, &m, &outlets[CHEAP], system.get(CHEAP), &h, &t_inv);
        let d = |p: u32| m[&p] - o4[&p];
        let ends: Vec<u32> = cheap.legs.iter().map(|l| l[l.len() - 1]).collect();
        let all: Vec<f64> = o4.keys().map(|p| d(*p)).collect();
        let rms_err = error_stats(
            &cheap
                .legs
                .iter()
                .flatten()
                .map(|p| m[p] - outlets[CHEAP][p].test_f.unwrap())
                .collect::<Vec<_>>(),
        )
        .rms;
        let desc = variants
            .iter()
            .find(|(n, _)| *n == v)
            .unwrap()
            .1
            .description
            .to_string();
        sens_rows.push(Sens {
            v,
            desc,
            first: d(cheap.legs[0][0]),
            end: ends.iter().map(|p| d(*p)).fold(0.0, |s, x| s + x) / ends.len() as f64,
            max: max_of(&all.iter().map(|x| x.abs()).collect::<Vec<_>>()),
            tmix: met.tmix.calc.unwrap() - met_base4.tmix.calc.unwrap(),
            q: pct_of(met.q_bank.calc, met_base4.q_bank.calc),
            rms_err,
        });
    }
    let rms_base4 = error_stats(
        &cheap
            .legs
            .iter()
            .flatten()
            .map(|p| o4[p] - outlets[CHEAP][p].test_f.unwrap())
            .collect::<Vec<_>>(),
    )
    .rms;

    // Report text
    let entry_1a = entry_of("1A")?;
    let entry_54 = entry_of("54")?;
    let r1a = r_of("1A");
    let r54 = r_of("54");
    let max_energy = max_of(
        &base8
            .iter()
            .map(|r| r.run.energy_closure)
            .collect::<Vec<_>>(),
    );
    let max_mass = max_of(&base8.iter().map(|r| r.run.mass_closure).collect::<Vec<_>>());
    let max_p = max_of(
        &base8
            .iter()
            .map(|r| r.run.max_pressure_offset)
            .collect::<Vec<_>>(),
    );
    let sec_total = base8.iter().fold(0.0, |s, r| s + r.run.wall_seconds);
    let n_solid = base8[0].run.n_solid;
    let n_fluid = base8[0].run.n_fluid;
    let all_converged = base8.iter().all(|r| r.run.converged);
    let flux_range = |e: &MrsRegistryEntry| -> String {
        let v: Vec<f64> = e.flux.values().copied().collect();
        format!("{} to {}", num(min_of(&v)), num(max_of(&v)))
    };
    let panel_table = |r: &PointResult| -> String {
        let mut body: Vec<Vec<String>> = r
            .lines
            .iter()
            .map(|l| {
                vec![
                    l.leg.clone(),
                    l.panel.to_string(),
                    f1(l.tin),
                    f1(l.test),
                    f1(l.m73),
                    f1(l.hand),
                    f1(l.of8),
                    s1(l.m73 - l.test),
                    s1(l.hand - l.test),
                    s1(l.of8 - l.test),
                    s1(l.of8 - l.hand),
                ]
            })
            .collect();
        let stat = |name: &str, f: &dyn Fn(&ErrorStats) -> String| -> Vec<String> {
            let mut v = vec![name.to_string()];
            v.extend(std::iter::repeat(String::new()).take(6));
            v.push(f(&r.e73));
            v.push(f(&r.e_hand));
            v.push(f(&r.e_of));
            v.push(f(&r.e_of_hand));
            v
        };
        body.push(stat("RMS", &|s| f2(s.rms)));
        body.push(stat("Max abs", &|s| f2(s.max_abs)));
        body.push(stat("Bias", &|s| s2(s.bias)));
        table(
            &[
                "Chain",
                "Panel",
                "Inlet (OpenFLUME)",
                "Test",
                "1973 model",
                "Hand calc",
                "OpenFLUME N=8",
                "1973 - test",
                "Hand - test",
                "OpenFLUME - test",
                "OpenFLUME - hand",
            ],
            &body,
        )
    };
    let point_table = || -> String {
        let rows: Vec<Vec<String>> = results
            .iter()
            .map(|r| {
                let t = &r.met_of;
                let hd = &r.met_hand;
                let ptest = t.tmix_printed.test.unwrap();
                vec![
                    format!("TP{}", r.tp),
                    f1(ptest),
                    s1(t.tmix_printed.model_1973.unwrap() - ptest),
                    s1(hd.tmix.calc.unwrap() - ptest),
                    s1(t.tmix.calc.unwrap() - ptest),
                    f1(t.tmix.test.unwrap()),
                    f1(t.q_bank.test.unwrap()),
                    s1(pct_of(t.q_bank.model_1973, t.q_bank.test)),
                    s1(pct_of(hd.q_bank.calc, t.q_bank.test)),
                    s1(pct_of(t.q_bank.calc, t.q_bank.test)),
                ]
            })
            .collect();
        table(
            &[
                "Point",
                "Printed test main outlet [F]",
                "1973 error [F]",
                "Hand error [F]",
                "OpenFLUME error [F]",
                "Mixture of test leg ends [F]",
                "Test bank heat [Btu/hr]",
                "1973 heat error [%]",
                "Hand heat error [%]",
                "OpenFLUME heat error [%]",
            ],
            &rows,
        )
    };
    let closure_table = || -> String {
        table(
            &[
                "Point",
                "Panel solves",
                "All converged",
                "Max energy imbalance of a panel",
                "Heat rejected less absorbed [W]",
                "Fluid enthalpy drop [W]",
                "Max mass imbalance",
                "Max pressure offset [Pa]",
                "Solve time [s]",
            ],
            &results
                .iter()
                .map(|r| {
                    vec![
                        format!("TP{}", r.tp),
                        r.n_panels.to_string(),
                        if base8
                            .iter()
                            .filter(|x| x.test_point == r.tp)
                            .all(|x| x.run.converged)
                        {
                            "yes"
                        } else {
                            "no"
                        }
                        .to_string(),
                        format!("< {}", below(r.closure_max, ENERGY_FLOOR)),
                        f1(r.q_rej),
                        f1(r.q_flu),
                        format!("< {}", below(r.mass_max, MASS_ROUND_OFF)),
                        f1(r.p_offset_max),
                        f1(r.seconds),
                    ]
                })
                .collect::<Vec<_>>(),
        )
    };
    let disc_table = |r: &PointResult| -> String {
        let has16 = r.lines.iter().any(|l| l.of16.is_some());
        let mut head = vec!["Panel", "Hand calc", "N=4", "N=8"];
        if has16 {
            head.push("N=16");
        }
        head.push("Extrapolated 4 and 8");
        if has16 {
            head.push("Extrapolated 8 and 16");
        }
        head.push("N=8 - hand");
        if has16 {
            head.push("N=16 - hand");
        }
        let rows: Vec<Vec<String>> = r
            .lines
            .iter()
            .map(|l| {
                let mut v = vec![l.panel.to_string(), f2(l.hand), f2(l.of4), f2(l.of8)];
                if has16 {
                    v.push(f2(l.of16.unwrap()));
                }
                v.push(f2(2.0 * l.of8 - l.of4));
                if has16 {
                    v.push(f2(2.0 * l.of16.unwrap() - l.of8));
                }
                v.push(s2(l.of8 - l.hand));
                if has16 {
                    v.push(s2(l.of16.unwrap() - l.hand));
                }
                v
            })
            .collect();
        table(&head, &rows)
    };
    let all16 = r1a.lines.iter().all(|l| l.of16.is_some());
    let rich16 = all16.then(|| {
        error_stats(
            &r1a.lines
                .iter()
                .map(|l| 2.0 * l.of16.unwrap() - l.of8 - l.hand)
                .collect::<Vec<_>>(),
        )
    });
    let of16_hand = all16.then(|| {
        error_stats(
            &r1a.lines
                .iter()
                .map(|l| l.of16.unwrap() - l.hand)
                .collect::<Vec<_>>(),
        )
    });
    let all_rich_hand = pooled(&|r| {
        r.lines
            .iter()
            .map(|l| 2.0 * l.of8 - l.of4 - l.hand)
            .collect()
    });
    let rich_hand = |r: &PointResult| {
        error_stats(
            &r.lines
                .iter()
                .map(|l| 2.0 * l.of8 - l.of4 - l.hand)
                .collect::<Vec<_>>(),
        )
    };
    let drops = |r: &PointResult| -> (f64, f64) {
        let d: Vec<f64> = r
            .entry
            .legs
            .iter()
            .map(|leg| {
                let last = r
                    .lines
                    .iter()
                    .find(|l| l.panel == leg[leg.len() - 1])
                    .unwrap();
                r.entry.tin_f - last.of8
            })
            .collect();
        (min_of(&d), max_of(&d))
    };
    let range = |d: (f64, f64)| -> String {
        if f0(d.0) == f0(d.1) {
            f0(d.0)
        } else {
            format!("{} to {}", f0(d.0), f0(d.1))
        }
    };
    let drop_1a = drops(r1a);
    let drop_54 = drops(r54);
    let tol16 = max_of(&base16.iter().map(|r| r.run.tolerance).collect::<Vec<_>>());
    let close16 = max_of(
        &base16
            .iter()
            .map(|r| r.run.energy_closure)
            .collect::<Vec<_>>(),
    );
    let mut sorted: Vec<&Sens> = sens_rows.iter().collect();
    sorted.sort_by(|a, b| {
        b.max
            .partial_cmp(&a.max)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let worst = sorted[0];
    let by_name = |n: &str| sens_rows.iter().find(|s| s.v == n).unwrap();
    let upper_first = |s: &str| -> String {
        let mut c = s.chars();
        match c.next() {
            Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
            None => String::new(),
        }
    };
    let _ = (&all_of_hand, &all_rich_hand);
    let slots: Vec<String> = vec![
        f1(entry_1a.tin_f),        // 0
        f1(entry_54.tin_f),        // 1
        all_of.n.to_string(),      // 2
        stat_line(&all_of),        // 3
        stat_line(&all73),         // 4
        stat_line(&all_hand),      // 5
        f2(all_of_hand.rms),       // 6
        f2(all_of_hand.max_abs),   // 7
        f2(all_rich_hand.rms),     // 8
        f2(all_rich_hand.max_abs), // 9
        s2(all_of.bias),           // 10
        s2(all_rich.bias),         // 11
        s2(all_hand.bias),         // 12
        if all_converged {
            "All panel solves converged. "
        } else {
            "Not all panel solves converged. "
        }
        .into(), // 13
        below(max_energy, ENERGY_FLOOR), // 14
        below(max_mass, MASS_ROUND_OFF), // 15
        fixed(MRS_GEOMETRY.id / 0.0254, 3), // 16
        table(
            &[
                "Point",
                "Configuration",
                "Chains (panel order)",
                "Sides",
                "Inlet [F]",
                "Main flow [lb/hr]",
                "Absorbed flux [Btu/hr-ft2]",
            ],
            &[entry_1a, entry_54]
                .iter()
                .map(|e| {
                    vec![
                        format!("TP{}", e.test_point),
                        e.configuration.clone(),
                        join(e.legs.iter().map(|l| join(l.iter(), "-")), ", "),
                        e.sides.to_string(),
                        f1(e.tin_f),
                        num(e.total_flow_lbhr),
                        flux_range(e),
                    ]
                })
                .collect::<Vec<_>>(),
        ), // 17
        num(MRS_CHOICES.k_al),     // 18
        num(MRS_CHOICES.emissivity), // 19
        num(MRS_CHOICES.sink_f),   // 20
        fixed(1.0 + MRS_CHOICES.two_sided_extra, 2), // 21
        num(MRS_CHOICES.nu_laminar), // 22
        n_solid.to_string(),       // 23
        n_fluid.to_string(),       // 24
        (4 * n_solid).to_string(), // 25
        (4 * n_fluid).to_string(), // 26
        (2 * n_solid).to_string(), // 27
        (2 * n_fluid).to_string(), // 28
        f1(max_p),                 // 29
        panel_table(r1a),          // 30
        fig_name("1A"),            // 31
        panel_table(r54),          // 32
        fig_name("54"),            // 33
        point_table(),             // 34
        closure_table(),           // 35
        base8.len().to_string(),   // 36
        f1(sec_total),             // 37
        table(
            &["Comparison", "RMS [F]", "Max abs [F]", "Bias [F]"],
            &[
                vec![
                    "1973 model - test".into(),
                    f2(all73.rms),
                    f2(all73.max_abs),
                    s2(all73.bias),
                ],
                vec![
                    "Hand calculation - test".into(),
                    f2(all_hand.rms),
                    f2(all_hand.max_abs),
                    s2(all_hand.bias),
                ],
                vec![
                    "OpenFLUME N=8 - test".into(),
                    f2(all_of.rms),
                    f2(all_of.max_abs),
                    s2(all_of.bias),
                ],
                vec![
                    "OpenFLUME N=8 extrapolated - test".into(),
                    f2(all_rich.rms),
                    f2(all_rich.max_abs),
                    s2(all_rich.bias),
                ],
                vec![
                    "OpenFLUME N=8 - hand calculation".into(),
                    f2(all_of_hand.rms),
                    f2(all_of_hand.max_abs),
                    s2(all_of_hand.bias),
                ],
            ],
        ), // 38
        disc_table(r1a),           // 39
        disc_table(r54),           // 40
        f2(r1a.e_of_hand.bias),    // 41
        f2(r1a.e_of_hand.max_abs), // 42
        of16_hand
            .as_ref()
            .map(|s| f2(s.bias))
            .unwrap_or_else(|| "n/a".into()), // 43
        of16_hand
            .as_ref()
            .map(|s| f2(s.max_abs))
            .unwrap_or_else(|| "n/a".into()), // 44
        f2(rich_hand(r1a).max_abs), // 45
        rich16
            .as_ref()
            .map(|s| f2(s.max_abs))
            .unwrap_or_else(|| "n/a".into()), // 46
        s2(r54.e_of_hand.bias),    // 47
        f2(r54.e_of_hand.max_abs), // 48
        f2(rich_hand(r54).max_abs), // 49
        range(drop_54),            // 50
        range(drop_1a),            // 51
        fixed(r54.e_of_hand.bias / r1a.e_of_hand.bias, 1), // 52
        sci(tol16),                // 53
        below(close16, ENERGY_FLOOR), // 54
        f2(rms_base4),             // 55
        table(
            &[
                "Change",
                "Panel 1 [F]",
                "Chain end, mean [F]",
                "Max over 8 outlets [F]",
                "Mixed outlet [F]",
                "Bank heat [%]",
                "RMS error vs test [F]",
            ],
            &sens_rows
                .iter()
                .map(|s| {
                    vec![
                        s.desc.clone(),
                        s2(s.first),
                        s2(s.end),
                        f2(s.max),
                        s2(s.tmix),
                        s2(s.q),
                        f2(s.rms_err),
                    ]
                })
                .collect::<Vec<_>>(),
        ), // 56
        upper_first(&worst.desc).chars().take(1).collect::<String>(), // 57
        worst.desc.chars().skip(1).collect::<String>(), // 58
        f2(worst.max),             // 59
        f2(f64::max(
            by_name("fluxPlus").end.abs(),
            by_name("fluxMinus").end.abs(),
        )), // 60
        f2(f64::max(
            by_name("epsPlus").end.abs(),
            by_name("epsMinus").end.abs(),
        )), // 61
        s1(all_of.bias),           // 62
        f2(by_name("fluxMinus").rms_err), // 63
        s2(by_name("muPlus").end), // 64
        s2(by_name("muMinus").end), // 65
        s2(by_name("kPlus").end),  // 66
        s2(by_name("kMinus").end), // 67
    ];
    let _ = (&r_of("1A").e_of_rich, &sens_rows[0].v);
    ctx.write_report("mrs-report.md", &render(T0, &slots))
}
