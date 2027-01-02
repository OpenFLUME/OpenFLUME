//! NBS 9264 cryogenic chilldown validation report: predicted against measured
//! station-4 chilldown time for the eighteen Table-6 rows, the grid, time step,
//! layout, inertia, inlet-restriction, outlet-pressure and initial temperature
//! studies, and the trace comparison of the digitized runs.
//!
//! About 170 transient solves run on a thread pool (`chilldown_solves`); every
//! metric is computed from the stored histories.  `CHILLDOWN_CACHE=<file>` is
//! not supported (the solves are fast enough to repeat).

use openflume_core::math::DetMath;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use openflume_core::fluids::{FluidModel, FluidModelExt};
use serde::Serialize;

use super::charts::{Legend, LineChart, MarkerShape, Mode, Series, colors as C};
use super::chilldown_solves::*;
use super::jsfmt::{fixed, num};
use super::{Ctx, join, max_of, min_of, render};
use crate::chilldown_metric::{
    ChilldownMetricInput, ChilldownMetricResult, predicted_chilldown_time,
};
use crate::error::{Error, Result};
use crate::nbs_chilldown::*;
use crate::nbs_initial_temperature::*;
use crate::nbs_trace_corpus::*;
use crate::real_fluid::{REFERENCE_BACKEND, real_fluid};
use crate::station_interp::{CrossingDirection, threshold_crossing_time};
use crate::trace_baseline::*;

const T0: &str = include_str!("templates/chilldown-validation-report/t0.tmpl");
const T1: &str = include_str!("templates/chilldown-validation-report/t1.tmpl");

const PRIMARY_N: usize = 30;
const CI_N: usize = 3;
const GRID_NS: [usize; 4] = [3, 6, 12, 30];
const TRACE_N: usize = 6;
const DT_LEVELS_CI: [f64; 4] = [2.0, 1.0, 0.5, 0.25];
const DT_LEVELS_PRIMARY: [f64; 3] = [2.0, 1.0, 0.5];
/// Per-solve wall-time limit: a guard against a runaway solve, not part of any
/// result.  The longest solve (subcooled LN₂ 61.74 psia, N = 30, Δt = 2.5 s)
/// takes 165 s on tabular and 526 s on HEOS on an Apple-silicon workstation;
/// a CI runner is several times slower.
const SOLVE_TIMEOUT_S: f64 = 3600.0;
const REP_CASES: [&str; 4] = [
    "satLN2-P86.73",
    "subLN2-P61.74",
    "satLH2-P74.97",
    "subLH2-P86.73",
];
const DIAG_CASES: [&str; 2] = ["subLN2-P61.74", "satLN2-P86.73"];
const DIAG_NS: [usize; 4] = [3, 6, 12, 30];
const P83_CASE: &str = "subLN2-P61.74";

type Point = &'static ChilldownDataPoint;

fn ser_str<T: Serialize>(v: &T) -> String {
    serde_json::to_value(v)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

fn fmt(x: Option<f64>, d: usize) -> String {
    match x {
        Some(v) if v.is_finite() => fixed(v, d),
        _ => "—".into(),
    }
}
fn signed_pct(x: f64, d: usize) -> String {
    if x.is_finite() {
        format!(
            "{}{} %",
            if x >= 0.0 { "+" } else { "−" },
            fixed(x.abs(), d)
        )
    } else {
        "—".into()
    }
}
fn sp(x: f64) -> String {
    signed_pct(x, 1)
}
fn signed_sec(x: f64, d: usize) -> String {
    if x.is_finite() {
        format!(
            "{}{} s",
            if x >= 0.0 { "+" } else { "−" },
            fixed(x.abs(), d)
        )
    } else {
        "—".into()
    }
}
fn fmt_span(a: Option<f64>, b: Option<f64>, d: usize) -> String {
    if fmt(a, d) == fmt(b, d) {
        fmt(a, d)
    } else {
        format!("{}–{}", fmt(a, d), fmt(b, d))
    }
}
fn range(xs: &[f64], d: usize, f: &dyn Fn(f64, usize) -> String) -> String {
    let v: Vec<f64> = xs.iter().copied().filter(|x| x.is_finite()).collect();
    if v.is_empty() {
        "—".into()
    } else {
        format!("{} to {}", f(min_of(&v), d), f(max_of(&v), d))
    }
}
fn range_pct(xs: &[f64]) -> String {
    range(xs, 1, &signed_pct)
}
fn mean(xs: &[f64]) -> f64 {
    xs.iter().fold(0.0, |a, b| a + b) / xs.len() as f64
}
fn mean_abs(xs: &[f64]) -> f64 {
    mean(&xs.iter().map(|x| x.abs()).collect::<Vec<_>>())
}
fn pearson(a: &[f64], b: &[f64]) -> f64 {
    let (ma, mb) = (mean(a), mean(b));
    let (mut sab, mut saa, mut sbb) = (0.0, 0.0, 0.0);
    for i in 0..a.len() {
        sab += (a[i] - ma) * (b[i] - mb);
        saa += (a[i] - ma).dpowi(2);
        sbb += (b[i] - mb).dpowi(2);
    }
    sab / (saa * sbb).sqrt()
}
fn err_pct(t: Option<f64>, exp: f64) -> f64 {
    t.map(|t| ((t - exp) / exp) * 100.0).unwrap_or(f64::NAN)
}
fn fluid_label(p: Point) -> &'static str {
    if p.fluid == ChilldownFluid::Ln2 {
        "LN₂"
    } else {
        "LH₂"
    }
}
fn cond_str(p: Point) -> &'static str {
    if p.inlet_condition == InletCondition::Saturated {
        "saturated"
    } else {
        "subcooled"
    }
}
fn dt_of(p: Point) -> f64 {
    if p.fluid == ChilldownFluid::Ln2 {
        NBS_TIME_STEP_S.ln2
    } else {
        NBS_TIME_STEP_S.lh2
    }
}
fn psia(p: Point) -> String {
    num(p.driving_pressure.psia)
}
fn jkey(kind: &str, id: &str, n: usize, v: &str, dt: Option<f64>) -> String {
    format!(
        "{kind}|{id}|N{n}|{v}{}",
        dt.map(|d| format!("|dt{}", num(d))).unwrap_or_default()
    )
}
fn mark_of(o: &SolveOut) -> &'static str {
    if o.failed.is_some() || o.stopped_at_s.is_some() {
        "†"
    } else if o.converged {
        ""
    } else {
        "*"
    }
}
fn note_of(o: &SolveOut) -> String {
    if o.failed.is_some() {
        " (failed)".into()
    } else if let Some(t) = o.stopped_at_s {
        format!(" (stopped at t = {} s)", num(t.round()))
    } else if o.converged {
        String::new()
    } else {
        format!(" ({})", non_converged_note(o))
    }
}
/// Why a completed solve is not converged: its stalled steps, or, when none
/// stalled, steps whose fluid energy balances did not close against the wall
/// heat (the solver reports the run, not the step).
fn non_converged_note(o: &SolveOut) -> String {
    match o.stalled_steps.len() {
        0 => "steps that did not converge, none stalled".into(),
        1 => "1 stalled step".into(),
        n => format!("{n} stalled steps"),
    }
}
fn usable(o: &SolveOut) -> bool {
    o.failed.is_none() && o.times_s.len() > 1
}

fn t6_spec(p: Point, n: usize, v: &str, dt: f64) -> SolveSpec {
    let init = initial_wall_temperature_for_point(p);
    let corpus = corpus_initial_wall_temperature();
    let mut s = SolveSpec::new(
        &p.id,
        n,
        dt,
        chilldown_horizon_s(p.experimental_chilldown_time_s),
    );
    if v != "T300" {
        s.initial_k = Some(match v {
            "TLO" => corpus.min_k,
            "THI" => corpus.max_k,
            _ => init.k,
        });
    }
    if v == "LEG" {
        s.legacy = true;
    }
    if v == "NOI" {
        s.inertia = Some(false);
    }
    if v == "NOK" {
        s.inlet_k = Some(None);
    }
    if v.len() > 1 && v.starts_with('K') && v.as_bytes()[1].is_ascii_digit() {
        s.inlet_k = Some(Some(v[1..].parse().unwrap()));
    }
    if v == "P83" {
        s.outlet_pa = Some(NBS_DOCUMENTED_OUTLET_PRESSURE_PA);
    }
    s.diag = matches!(v, "P" | "P83" | "NOI");
    s
}
fn t6(p: Point, n: usize, v: &str) -> SolveSpec {
    t6_spec(p, n, v, dt_of(p))
}
fn trace_spec(run: &TraceRun, n: usize, v: &str) -> SolveSpec {
    let mut s = SolveSpec::new(
        &run.run_id,
        n,
        if run.fluid == crate::data::RunFluid::Ln2 {
            NBS_TIME_STEP_S.ln2
        } else {
            NBS_TIME_STEP_S.lh2
        },
        300.0,
    );
    if v == "P" {
        s.initial_k = Some(initial_wall_temperature_for_run(run));
    }
    s
}

#[derive(Clone)]
struct Row {
    p: Point,
    t: Option<f64>,
    err: f64,
    ok: bool,
    failed: Option<String>,
    stopped: bool,
    stalled: usize,
    closure_pct: Option<f64>,
}
fn closure_of(o: &SolveOut) -> Option<f64> {
    o.diag
        .as_ref()
        .map(|d| (d.fluid_enthalpy_gain_j / d.wall_energy_removed_j - 1.0) * 100.0)
}
fn gfssp_err(p: Point) -> f64 {
    err_pct(
        Some(p.gfssp_predicted_chilldown_time_s),
        p.experimental_chilldown_time_s,
    )
}
fn flag(r: &Row) -> &'static str {
    if r.failed.is_some() || r.stopped {
        "†"
    } else if r.ok {
        ""
    } else {
        "*"
    }
}
fn cell(r: Option<&Row>) -> String {
    match r {
        None => "—".into(),
        Some(r) => match &r.failed {
            Some(f) => format!("failed† ({f})"),
            None => format!("{} ({}){}", fmt(r.t, 1), sp(r.err), flag(r)),
        },
    }
}

struct Stats {
    n: usize,
    mae: f64,
    signed: f64,
    late: usize,
    corr: f64,
}
fn stats_of(rows: &[&Row], ours: bool) -> Stats {
    let good: Vec<&&Row> = rows.iter().filter(|r| r.err.is_finite()).collect();
    let e: Vec<f64> = good
        .iter()
        .map(|r| if ours { r.err } else { gfssp_err(r.p) })
        .collect();
    Stats {
        n: good.len(),
        mae: mean_abs(&e),
        signed: mean(&e),
        late: e.iter().filter(|x| **x > 0.0).count(),
        corr: pearson(
            &good.iter().map(|r| r.err).collect::<Vec<_>>(),
            &good.iter().map(|r| gfssp_err(r.p)).collect::<Vec<_>>(),
        ),
    }
}
fn our(rows: &[&Row]) -> Stats {
    stats_of(rows, true)
}
fn gf(rows: &[&Row]) -> Stats {
    stats_of(rows, false)
}
fn refs(rows: &[Row]) -> Vec<&Row> {
    rows.iter().collect()
}
fn sel<'a>(rows: &[&'a Row], f: &dyn Fn(Point) -> bool) -> Vec<&'a Row> {
    rows.iter().copied().filter(|r| f(r.p)).collect()
}
fn unflagged<'a>(rows: &[&'a Row]) -> Vec<&'a Row> {
    rows.iter().copied().filter(|r| r.ok).collect()
}
fn is_sub_ln2(p: Point) -> bool {
    p.fluid == ChilldownFluid::Ln2 && p.inlet_condition == InletCondition::Subcooled
}

struct Group {
    label: &'static str,
    fluid: ChilldownFluid,
    cond: InletCondition,
}
const GROUPS: [Group; 4] = [
    Group {
        label: "Saturated LN₂",
        fluid: ChilldownFluid::Ln2,
        cond: InletCondition::Saturated,
    },
    Group {
        label: "Subcooled LN₂",
        fluid: ChilldownFluid::Ln2,
        cond: InletCondition::Subcooled,
    },
    Group {
        label: "Saturated LH₂",
        fluid: ChilldownFluid::Lh2,
        cond: InletCondition::Saturated,
    },
    Group {
        label: "Subcooled LH₂",
        fluid: ChilldownFluid::Lh2,
        cond: InletCondition::Subcooled,
    },
];

fn rows_are(n: usize) -> String {
    match n {
        0 => "no row is".into(),
        1 => "1 row is".into(),
        _ => format!("{n} rows are"),
    }
}

fn interpolate_station4(o: &SolveOut) -> Vec<f64> {
    let x = NBS_CHILLDOWN_RIG.stations[3].x_m;
    let xs = &o.wall_x_m;
    let mut j = 0;
    while j < xs.len() - 2 && xs[j + 1] < x {
        j += 1;
    }
    let f = (x - xs[j]) / (xs[j + 1] - xs[j]);
    (0..o.times_s.len())
        .map(|k| o.wall_traces_k[j][k] * (1.0 - f) + o.wall_traces_k[j + 1][k] * f)
        .collect()
}
fn crossing_below(t: &[f64], v: &[f64], th: f64) -> Option<f64> {
    threshold_crossing_time(t, v, th, CrossingDirection::Below)
        .ok()
        .flatten()
}

struct DiagCase {
    id: &'static str,
    n: usize,
    o: SolveOut,
    knee: Option<f64>,
    t250: f64,
    t150: f64,
    t_knee_liquid: Option<f64>,
    shelf_min_h: Option<f64>,
    h_liquid: Option<f64>,
    min_quality: Option<f64>,
    wall_share: BTreeMap<String, f64>,
}

struct TraceSolve {
    run: &'static TraceRun,
    n: usize,
    o: SolveOut,
    model: ModelWallHistory,
    cmp: RunTraceComparison,
}

pub fn generate(ctx: &Ctx) -> Result<()> {
    let mut figures: Vec<String> = vec![String::new(); 40];
    let fig_dir = ctx.opts.out_dir.join("figures").join("chilldown");
    if let Ok(rd) = std::fs::read_dir(&fig_dir) {
        for f in rd.flatten() {
            if f.path().extension().is_some_and(|e| e == "svg") {
                let _ = std::fs::remove_file(f.path());
            }
        }
    }
    let mut write_fig = |n: usize, name: &str, svg: String| -> Result<()> {
        let file = format!("fig{:02}-{name}.svg", n);
        ctx.write_figure("chilldown", &file, &svg)?;
        figures[n] = file;
        Ok(())
    };
    ctx.log("Generating chilldown validation report…");

    let all_points: &'static [ChilldownDataPoint] = nbs_chilldown_data();
    let all: Vec<Point> = all_points.iter().collect();
    let reps: Vec<Point> = REP_CASES
        .iter()
        .map(|id| all_points.iter().find(|x| x.id == *id).unwrap())
        .collect();
    let no_trace: Vec<Point> = all
        .iter()
        .copied()
        .filter(|p| {
            !matches!(
                initial_wall_temperature_for_point(p).source,
                InitialTemperatureSource::Trace { .. }
            )
        })
        .collect();
    let corpus = corpus_initial_wall_temperature();
    let trusted_runs = nbs_trusted_trace_runs();
    let k_sens = NBS_INLET_RESTRICTION_K_SENSITIVITY;

    // The solves
    let mut jobs: Vec<SolveJob> = Vec::new();
    let backend = ctx.backend();
    let mut add = |key: String, mut spec: SolveSpec| {
        spec.backend = Some(backend);
        if !jobs.iter().any(|j| j.key == key) {
            jobs.push(SolveJob { key, spec });
        }
    };
    for p in &all {
        for v in ["P", "T300", "LEG", "NOI", "NOK"] {
            add(jkey("t6", &p.id, CI_N, v, None), t6(p, CI_N, v));
        }
    }
    for p in &no_trace {
        for v in ["TLO", "THI"] {
            add(jkey("t6", &p.id, CI_N, v, None), t6(p, CI_N, v));
        }
    }
    for p in &reps {
        for n in GRID_NS.iter().filter(|n| **n != CI_N) {
            add(jkey("t6", &p.id, *n, "P", None), t6(p, *n, "P"));
        }
        add(
            jkey("t6", &p.id, PRIMARY_N, "NOI", None),
            t6(p, PRIMARY_N, "NOI"),
        );
        for k in k_sens {
            let v = format!("K{}", num(k));
            add(jkey("t6", &p.id, CI_N, &v, None), t6(p, CI_N, &v));
        }
        add(jkey("t6", &p.id, CI_N, "P83", None), t6(p, CI_N, "P83"));
    }
    {
        let p = all_points.iter().find(|x| x.id == P83_CASE).unwrap();
        add(
            jkey("t6", &p.id, PRIMARY_N, "P83", None),
            t6(p, PRIMARY_N, "P83"),
        );
    }
    let dt_key = |id: &str, n: usize, m: f64, dt: f64| {
        if m == 1.0 {
            jkey("t6", id, n, "P", None)
        } else {
            jkey("dt", id, n, "P", Some(dt))
        }
    };
    for p in &reps {
        for (n, levels) in [
            (CI_N, DT_LEVELS_CI.to_vec()),
            (PRIMARY_N, DT_LEVELS_PRIMARY.to_vec()),
        ] {
            for m in levels {
                let dt = dt_of(p) * m;
                add(dt_key(&p.id, n, m, dt), t6_spec(p, n, "P", dt));
            }
        }
    }
    for run in &trusted_runs {
        add(
            jkey("tr", &run.run_id, TRACE_N, "P", None),
            trace_spec(run, TRACE_N, "P"),
        );
    }
    jobs.sort_by(|a, b| b.spec.n.cmp(&a.spec.n));
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(1, 8);
    ctx.log(format!(
        "running {} solves on {workers} threads",
        jobs.len()
    ));
    let quiet = ctx.opts.quiet;
    let solved = run_solve_jobs(&jobs, SOLVE_TIMEOUT_S, workers, &move |m| {
        if !quiet {
            println!("{m}");
        }
    });
    let out = |k: &str| -> Result<&SolveOut> {
        solved
            .get(k)
            .ok_or_else(|| Error::Network(format!("missing solve {k}")))
    };

    // Metrics from the histories
    // Saturation temperatures at solved pressures and Mach numbers of solved
    // states: the backend the networks ran on (`crate::real_fluid`).
    let mut fluid_objs: HashMap<String, Arc<dyn FluidModel>> = HashMap::new();
    for n in ["Nitrogen", "ParaHydrogen"] {
        fluid_objs.insert(n.to_string(), real_fluid(n, backend)?);
    }
    let fluid_for = |name: &str| -> &dyn FluidModel { fluid_objs[name].as_ref() };
    let metric_time =
        |o: &SolveOut, def: &ChilldownTimeDefinition| -> Option<ChilldownMetricResult> {
            if !usable(o) {
                return None;
            }
            let c = spec_conditions(&o.spec).ok()?;
            let f = fluid_for(o.spec.fluid_name.as_deref().unwrap_or(c.fluid_name));
            let sat = |p: f64| f.saturation_temperature(p).unwrap_or(f64::NAN);
            let input = ChilldownMetricInput {
                times_s: &o.times_s,
                wall_x_m: &o.wall_x_m,
                wall_traces_k: &o.wall_traces_k,
                fluid_x_m: &o.fluid_x_m,
                pressure_traces_pa: &o.pressure_traces_pa,
                inlet_liquid_temp_k: c
                    .inlet_temperature_k
                    .unwrap_or_else(|| sat(c.driving_pressure_pa)),
                saturation_temperature_k: &sat,
            };
            predicted_chilldown_time(&input, def).ok()
        };
    let knee15 = DEFAULT_CHILLDOWN_TIME_DEFINITION;
    let knee30 = ChilldownTimeDefinition {
        station: Station::S4,
        threshold: ChilldownThreshold::AboveLocalTsat { margin_k: 30.0 },
    };
    let time_of =
        |o: &SolveOut, def: &ChilldownTimeDefinition| metric_time(o, def).and_then(|k| k.time_s);
    let trace_run_for = |p: Point| -> Option<&'static TraceRun> {
        nbs_trace_runs()
            .iter()
            .find(|r| r.condition_id.as_deref() == Some(p.id.as_str()))
    };
    let trust_of = |p: Point| {
        if trace_run_for(p)
            .is_some_and(|r| r.calibration_tier == TraceCalibrationTier::DiagnosticOnly)
        {
            "diagnostic only"
        } else {
            "trusted"
        }
    };
    let record_of = |p: Point| -> String {
        let Some(run) = trace_run_for(p) else {
            return "not digitized".into();
        };
        let mut bad: Vec<String> = Vec::new();
        for t in &run.traces {
            for f in &t.qc.flags {
                if RUN_COMPROMISING_QC_FLAGS.contains(f) {
                    let s = ser_str(f);
                    if !bad.contains(&s) {
                        bad.push(s);
                    }
                }
            }
        }
        if bad.is_empty() {
            run.figure.clone()
        } else {
            format!(
                "{}: {}",
                run.figure,
                join(
                    bad.iter().map(|f| match f.as_str() {
                        "ambiguousTailAssignment" => "cold tails overlap".to_string(),
                        "preTZeroValveOpening" => "valve opened before t = 0".to_string(),
                        o => o.to_string(),
                    }),
                    ", "
                )
            )
        }
    };
    let row_of = |p: Point, n: usize, v: &str| -> Result<Row> {
        let o = out(&jkey("t6", &p.id, n, v, None))?;
        let t = time_of(o, &knee15);
        Ok(Row {
            p,
            t,
            err: err_pct(t, p.experimental_chilldown_time_s),
            ok: o.converged && o.failed.is_none(),
            failed: o.failed.clone(),
            stopped: o.stopped_at_s.is_some(),
            stalled: o.stalled_steps.len(),
            closure_pct: closure_of(o),
        })
    };
    let rows_at = |pts: &[Point], n: usize, v: &str| -> Result<Vec<Row>> {
        pts.iter().map(|p| row_of(p, n, v)).collect()
    };
    let r_p3 = rows_at(&all, CI_N, "P")?;
    let r_t3 = rows_at(&all, CI_N, "T300")?;
    let r_l3 = rows_at(&all, CI_N, "LEG")?;
    let r_noi3 = rows_at(&all, CI_N, "NOI")?;
    let r_nok3 = rows_at(&all, CI_N, "NOK")?;
    let mut r_grid: HashMap<usize, Vec<Row>> = HashMap::new();
    for n in GRID_NS {
        r_grid.insert(n, rows_at(&reps, n, "P")?);
    }
    let r_noi30 = rows_at(&reps, PRIMARY_N, "NOI")?;
    let mut r_k: Vec<(f64, Vec<Row>)> = Vec::new();
    for k in k_sens {
        r_k.push((k, rows_at(&reps, CI_N, &format!("K{}", num(k)))?));
    }
    let r_p83 = rows_at(&reps, CI_N, "P83")?;
    let rep_row =
        |n: usize, p: Point| -> &Row { r_grid[&n].iter().find(|r| r.p.id == p.id).unwrap() };
    let row_for =
        |rs: &'_ [Row], p: Point| -> Row { rs.iter().find(|r| r.p.id == p.id).unwrap().clone() };
    let not_converged: Vec<(&String, &SolveOut)> = solved
        .iter()
        .filter(|(_, o)| o.failed.is_none() && !o.converged)
        .collect();

    // Knee-margin sensitivity
    struct KneeSens {
        p: Point,
        t15: Option<f64>,
        t30: Option<f64>,
        shift: f64,
        shift_pct: f64,
        threshold_k: Option<f64>,
        p_local_pa: Option<f64>,
    }
    let mut knee_sens = Vec::new();
    for p in &all {
        let o = out(&jkey("t6", &p.id, CI_N, "P", None))?;
        let k15 = metric_time(o, &knee15);
        let t15 = k15.and_then(|k| k.time_s);
        let t30 = time_of(o, &knee30);
        let shift = t15.unwrap_or(f64::NAN) - t30.unwrap_or(f64::NAN);
        knee_sens.push(KneeSens {
            p,
            t15,
            t30,
            shift,
            shift_pct: (shift / p.experimental_chilldown_time_s) * 100.0,
            threshold_k: k15.map(|k| k.threshold_k),
            p_local_pa: k15.and_then(|k| k.p_local_late_pa),
        });
    }
    struct DataKnee {
        p: Point,
        run: &'static TraceRun,
        threshold_k: f64,
        data_knee_s: Option<f64>,
        inlet_ref_knee_s: Option<f64>,
        model_s: Option<f64>,
        min_k: f64,
    }
    let mut data_knees = Vec::new();
    for p in &all {
        let Some(run) = trace_run_for(p) else {
            continue;
        };
        let o = out(&jkey("t6", &p.id, CI_N, "P", None))?;
        let Some(k) = metric_time(o, &knee15) else {
            continue;
        };
        let tr = &run.traces[3];
        data_knees.push(DataKnee {
            p,
            run,
            threshold_k: k.threshold_k,
            data_knee_s: crossing_below(&tr.times_s, &tr.wall_temps_k, k.threshold_k),
            inlet_ref_knee_s: crossing_below(
                &tr.times_s,
                &tr.wall_temps_k,
                run.inlet_liquid_temp_k + 15.0,
            ),
            model_s: k.time_s,
            min_k: min_of(&tr.wall_temps_k),
        });
    }

    // Time-step study
    let dt_levels = DT_LEVELS_CI;
    struct DtRow {
        p: Point,
        n: usize,
        times: Vec<Option<f64>>,
        dts: Vec<f64>,
        converged: Vec<bool>,
        failed: Vec<Option<String>>,
        not_run: Vec<bool>,
        outs: Vec<Option<SolveOut>>,
    }
    let mut dt_rows: Vec<DtRow> = Vec::new();
    for p in &reps {
        for n in [CI_N, PRIMARY_N] {
            let levels: Vec<f64> = if n == CI_N {
                DT_LEVELS_CI.to_vec()
            } else {
                DT_LEVELS_PRIMARY.to_vec()
            };
            let mut r = DtRow {
                p,
                n,
                times: vec![],
                dts: vec![],
                converged: vec![],
                failed: vec![],
                not_run: vec![],
                outs: vec![],
            };
            for m in dt_levels {
                let dt = dt_of(p) * m;
                r.dts.push(dt);
                if levels.contains(&m) {
                    let o = out(&dt_key(&p.id, n, m, dt))?;
                    r.times.push(time_of(o, &knee15));
                    r.converged.push(o.converged);
                    r.failed.push(o.failed.clone());
                    r.not_run.push(false);
                    r.outs.push(Some(o.clone()));
                } else {
                    r.times.push(None);
                    r.converged.push(true);
                    r.failed.push(None);
                    r.not_run.push(true);
                    r.outs.push(None);
                }
            }
            dt_rows.push(r);
        }
    }
    let idt = dt_levels.iter().position(|m| *m == 1.0).unwrap();
    let dt_resid = |r: &DtRow, a: usize, b: usize| {
        (r.times[a].unwrap_or(f64::NAN) - r.times[b].unwrap_or(f64::NAN)).abs()
    };

    // Traces under the unified definition
    let trace_solve_of = |run: &'static TraceRun, n: usize| -> Result<TraceSolve> {
        let o = out(&jkey("tr", &run.run_id, n, "P", None))?.clone();
        let c = spec_conditions(&o.spec)?;
        let f = fluid_for(c.fluid_name);
        let model = ModelWallHistory {
            times_s: o.times_s.clone(),
            wall_x_m: o.wall_x_m.clone(),
            wall_traces_k: o.wall_traces_k.clone(),
            fluid_x_m: Some(o.fluid_x_m.clone()),
            pressure_traces_pa: Some(o.pressure_traces_pa.clone()),
        };
        let sat = |p: f64| f.saturation_temperature(p).unwrap_or(f64::NAN);
        let cmp = compare_run_traces(
            run,
            &model,
            &CompareRunOptions {
                knee_margin_k: None,
                saturation_temperature_k: Some(&sat),
            },
        )?;
        Ok(TraceSolve {
            run,
            n,
            o,
            model,
            cmp,
        })
    };
    let mut ts_n6: Vec<TraceSolve> = Vec::new();
    for r in &trusted_runs {
        ts_n6.push(trace_solve_of(r, TRACE_N)?);
    }
    let feat = |f: &crate::trace_objectives::Feature<f64>| -> f64 {
        f.value().copied().unwrap_or(f64::NAN)
    };
    struct Lag {
        model: f64,
        data: f64,
        lag: f64,
    }
    let lagof = |m: f64, d: f64| Lag {
        model: m,
        data: d,
        lag: if m.is_finite() && d.is_finite() {
            m - d
        } else {
            f64::NAN
        },
    };
    let station_knee = |ts: &TraceSolve, st: usize| -> Lag {
        let s = &ts.cmp.stations[st - 1];
        lagof(
            feat(&s.model_features.knee_time_s),
            feat(&s.data_features.knee_time_s),
        )
    };
    let arrival150 = |ts: &TraceSolve, st: usize| -> Lag {
        let s = &ts.cmp.stations[st - 1];
        lagof(
            feat(&s.model_features.crossing_150k_s),
            feat(&s.data_features.crossing_150k_s),
        )
    };
    let leading_edge = |t: &[f64], v: &[f64]| crossing_below(t, v, v[0] - 30.0);
    let edge_lag = |ts: &TraceSolve, st: usize| -> Lag {
        let m =
            extract_model_station_trace(&ts.model, Station::from_id(st as u8).unwrap()).unwrap();
        let d = &ts.run.traces[st - 1];
        lagof(
            leading_edge(&m.times_s, &m.values_k).unwrap_or(f64::NAN),
            leading_edge(&d.times_s, &d.wall_temps_k).unwrap_or(f64::NAN),
        )
    };
    let between = |t: &[f64], v: &[f64], hi: f64, lo: f64| -> Option<f64> {
        let a = crossing_below(t, v, hi)?;
        let b = crossing_below(t, v, lo)?;
        Some(b - a)
    };
    let front_width = |ts: &TraceSolve| -> (Option<f64>, Option<f64>) {
        let m = extract_model_station_trace(&ts.model, Station::S4).unwrap();
        let d = &ts.run.traces[3];
        let tk = ts.cmp.knee_thresholds_k[3];
        (
            between(&m.times_s, &m.values_k, 250.0, tk),
            if d.qc.cold_tail_usable {
                between(&d.times_s, &d.wall_temps_k, 250.0, tk)
            } else {
                None
            },
        )
    };

    // Diagnosis of the subcooled-nitrogen refinement growth
    let station_cross = |o: &SolveOut, th: f64| {
        crossing_below(&o.times_s, &interpolate_station4(o), th).unwrap_or(f64::NAN)
    };
    let mut diag_cases: Vec<DiagCase> = Vec::new();
    for id in DIAG_CASES {
        for n in DIAG_NS {
            let o = out(&jkey("t6", id, n, "P", None))?.clone();
            if !usable(&o) || o.diag.is_none() {
                diag_cases.push(DiagCase {
                    id,
                    n,
                    o,
                    knee: None,
                    t250: f64::NAN,
                    t150: f64::NAN,
                    t_knee_liquid: None,
                    shelf_min_h: None,
                    h_liquid: None,
                    min_quality: None,
                    wall_share: BTreeMap::new(),
                });
                continue;
            }
            let d = o.diag.as_ref().unwrap();
            let t150 = station_cross(&o, 150.0);
            let knee_t = time_of(&o, &knee15);
            let (mut t_liq, mut h_liq) = (None, None);
            let (mut min_q, mut min_h) = (f64::INFINITY, f64::INFINITY);
            for k in 0..o.times_s.len() {
                let en = &d.end_node;
                if en.wall_temperature_k[k] < 150.0 && en.phase[k] == "twoPhase" {
                    let h = en.h_w_m_k.get(k).copied().unwrap_or(f64::NAN);
                    if h < min_h {
                        min_h = h;
                    }
                    min_q = min_q.min(en.quality[k].unwrap_or(f64::INFINITY));
                }
                if t_liq.is_none() && o.times_s[k] > t150 && en.phase[k] == "liquid" {
                    t_liq = Some(o.times_s[k]);
                    h_liq = en.h_w_m_k.get(k).copied();
                }
            }
            let tot: f64 = d.wall_heat_by_phase_j.values().sum();
            let share: BTreeMap<String, f64> = d
                .wall_heat_by_phase_j
                .iter()
                .map(|(k, v)| (k.clone(), v / tot))
                .collect();
            let t250 = station_cross(&o, 250.0);
            diag_cases.push(DiagCase {
                id,
                n,
                knee: knee_t,
                t250,
                t150,
                t_knee_liquid: t_liq,
                h_liquid: h_liq,
                min_quality: if min_q.is_finite() { Some(min_q) } else { None },
                shelf_min_h: if min_h.is_finite() { Some(min_h) } else { None },
                wall_share: share,
                o,
            });
        }
    }
    let diag_of = |id: &str, n: usize| diag_cases.iter().find(|c| c.id == id && c.n == n).unwrap();

    // Figures
    let rows_nan = |rs: &[Row]| -> Vec<(f64, f64)> {
        rs.iter()
            .map(|r| (r.p.experimental_chilldown_time_s, r.t.unwrap_or(f64::NAN)))
            .collect()
    };
    let t_max = max_of(
        &r_p3
            .iter()
            .chain(r_grid[&PRIMARY_N].iter())
            .flat_map(|r| {
                [
                    r.p.experimental_chilldown_time_s,
                    r.p.gfssp_predicted_chilldown_time_s,
                    r.t.unwrap_or(0.0),
                ]
            })
            .collect::<Vec<_>>(),
    );
    let axis_top = ((t_max * 1.05) / 50.0).ceil() * 50.0;
    let parity_pts = |rs: &[Row], c: InletCondition| -> Vec<(f64, f64)> {
        rows_nan(
            &rs.iter()
                .filter(|r| r.p.inlet_condition == c)
                .cloned()
                .collect::<Vec<_>>(),
        )
    };
    write_fig(
        1,
        "table6-parity",
        LineChart::new(
            "NBS 9264 Table 6: predicted against measured chilldown time",
            "Measured station-4 chilldown time [s]",
            "Predicted chilldown time [s]",
            vec![
                Series::line("Equality", vec![(0.0, 0.0), (axis_top, axis_top)], C::GREY)
                    .dash("6 4"),
                Series::markers(
                    "GFSSP (published, 30 segments)",
                    all.iter()
                        .map(|p| {
                            (
                                p.experimental_chilldown_time_s,
                                p.gfssp_predicted_chilldown_time_s,
                            )
                        })
                        .collect(),
                    C::ORANGE,
                )
                .marker(MarkerShape::Square),
                Series::markers(
                    &format!("OpenFLUME, saturated (N = {CI_N})"),
                    parity_pts(&r_p3, InletCondition::Saturated),
                    C::BLUE,
                )
                .marker(MarkerShape::Circle),
                Series::markers(
                    &format!("OpenFLUME, subcooled (N = {CI_N})"),
                    parity_pts(&r_p3, InletCondition::Subcooled),
                    C::RED,
                )
                .marker(MarkerShape::Triangle),
                Series::markers(
                    &format!("OpenFLUME, four cases at N = {PRIMARY_N}"),
                    rows_nan(&r_grid[&PRIMARY_N]),
                    C::GREEN,
                )
                .marker(MarkerShape::Diamond),
            ],
        )
        .legend(Legend::TopLeft)
        .x_range(0.0, axis_top)
        .y_range(0.0, axis_top)
        .render(),
    )?;
    let grid_colors = [C::BLUE, C::RED, C::GREEN, C::ORANGE];
    let grid_markers = [
        MarkerShape::Circle,
        MarkerShape::Square,
        MarkerShape::Triangle,
        MarkerShape::Diamond,
    ];
    let mut grid_series = vec![
        Series::line(
            "Equality",
            vec![
                (GRID_NS[0] as f64, 1.0),
                (GRID_NS[GRID_NS.len() - 1] as f64, 1.0),
            ],
            C::GREY,
        )
        .dash("6 4"),
    ];
    for (i, p) in reps.iter().enumerate() {
        let mut s = Series::new(
            &format!("{} {}, {} psia", fluid_label(p), cond_str(p), psia(p)),
            GRID_NS
                .iter()
                .map(|n| {
                    (
                        *n as f64,
                        rep_row(*n, p).t.unwrap_or(f64::NAN) / p.experimental_chilldown_time_s,
                    )
                })
                .collect(),
            grid_colors[i],
            Mode::Both,
        );
        s.marker = Some(grid_markers[i]);
        grid_series.push(s);
    }
    write_fig(
        2,
        "grid-study",
        LineChart::new(
            "Chilldown time relative to experiment against axial segments",
            "Pipe segments N",
            "Predicted / measured station-4 chilldown time",
            grid_series,
        )
        .legend(Legend::OutsideRight)
        .render(),
    )?;
    let trace_fig0 = 3;
    let station_colors = [C::BLUE, C::RED, C::GREEN, C::ORANGE];
    for (k, ts) in ts_n6.iter().enumerate() {
        let run = ts.run;
        let mut series = Vec::new();
        for (i, tr) in run.traces.iter().enumerate() {
            let m = extract_model_station_trace(&ts.model, tr.station)?;
            let t_end = max_of(&tr.times_s);
            series.push(Series::line(
                &format!("Station {}, model", tr.station.id()),
                m.times_s
                    .iter()
                    .enumerate()
                    .map(|(j, t)| (*t, m.values_k[j]))
                    .filter(|(t, _)| *t <= t_end + 1e-9)
                    .collect(),
                station_colors[i],
            ));
            let stride = usize::max(1, (tr.times_s.len() as f64 / 40.0).ceil() as usize);
            series.push(
                Series::markers(
                    &format!("Station {}, data", tr.station.id()),
                    tr.times_s
                        .iter()
                        .enumerate()
                        .filter(|(j, _)| j % stride == 0)
                        .map(|(j, t)| (*t, tr.wall_temps_k[j]))
                        .collect(),
                    station_colors[i],
                )
                .marker(MarkerShape::Circle),
            );
        }
        let row = run
            .condition_id
            .as_ref()
            .and_then(|id| all_points.iter().find(|p| &p.id == id));
        let pressure = match row {
            Some(r) => psia(r),
            None => fixed(run.driving_pressure.pa / 6894.757, 1),
        };
        write_fig(
            trace_fig0 + k,
            &format!("trace-{}", run.run_id.replace("nbs9264-", "")),
            LineChart::new(
                &format!(
                    "NBS 9264 {}: {} {} at {} psia",
                    run.figure,
                    ser_str(&run.inlet_condition),
                    ser_str(&run.fluid).replace('2', "₂"),
                    pressure
                ),
                "Time t [s]",
                "Wall temperature [K]",
                series,
            )
            .legend(Legend::OutsideRight)
            .y_range(0.0, 320.0)
            .render(),
        )?;
    }
    let fig_end = trace_fig0 + ts_n6.len();
    {
        let id = "subLN2-P61.74";
        let run = trace_run_for(all_points.iter().find(|p| p.id == id).unwrap()).unwrap();
        let tr = &run.traces[3];
        let stride = usize::max(1, (tr.times_s.len() as f64 / 40.0).ceil() as usize);
        let mut series: Vec<Series> = Vec::new();
        for (i, n) in DIAG_NS.iter().enumerate() {
            let o = out(&jkey("t6", id, *n, "P", None))?;
            let w = if usable(o) {
                interpolate_station4(o)
            } else {
                vec![]
            };
            series.push(Series::line(
                &format!(
                    "Model, N = {n}, Δt = {} s{}",
                    num(NBS_TIME_STEP_S.ln2),
                    note_of(o)
                ),
                w.iter()
                    .enumerate()
                    .map(|(k, t)| (o.times_s[k], *t))
                    .collect(),
                [C::BLUE, C::GREEN, C::ORANGE, C::RED][i],
            ));
        }
        series.push(
            Series::markers(
                "Data (Fig. 13)",
                tr.times_s
                    .iter()
                    .enumerate()
                    .filter(|(j, _)| j % stride == 0)
                    .map(|(j, t)| (*t, tr.wall_temps_k[j]))
                    .collect(),
                C::GREY,
            )
            .marker(MarkerShape::Circle),
        );
        write_fig(
            fig_end,
            "outlet-wall-handoff",
            LineChart::new(
                "Subcooled LN₂, 61.74 psia: station-4 wall temperature against N",
                "Time t [s]",
                "Wall temperature at station 4 [K]",
                series,
            )
            .legend(Legend::OutsideRight)
            .y_range(60.0, 320.0)
            .render(),
        )?;
    }
    let fig_pout = fig_end + 1;
    let p83_case = all_points.iter().find(|x| x.id == P83_CASE).unwrap();
    {
        let p = p83_case;
        let tr = &trace_run_for(p).unwrap().traces[3];
        let stride = usize::max(1, (tr.times_s.len() as f64 / 40.0).ceil() as usize);
        let line = |n: usize,
                    v: &str,
                    color: &'static str,
                    dash: Option<&'static str>|
         -> Result<Series> {
            let o = out(&jkey("t6", &p.id, n, v, None))?;
            let w = if usable(o) {
                interpolate_station4(o)
            } else {
                vec![]
            };
            let mut s = Series::line(
                &format!(
                    "N = {n}, outlet {} kPa{}",
                    if v == "P83" { "83.08" } else { "101.325" },
                    note_of(o)
                ),
                w.iter()
                    .enumerate()
                    .map(|(k, t)| (o.times_s[k], *t))
                    .collect(),
                color,
            );
            s.dash = dash;
            Ok(s)
        };
        let mut series = vec![
            line(CI_N, "P", C::BLUE, None)?,
            line(PRIMARY_N, "P", C::RED, None)?,
            line(CI_N, "P83", C::BLUE, Some("6 4"))?,
            line(PRIMARY_N, "P83", C::RED, Some("6 4"))?,
        ];
        series.push(
            Series::markers(
                &format!("Data ({})", trace_run_for(p).unwrap().figure),
                tr.times_s
                    .iter()
                    .enumerate()
                    .filter(|(j, _)| j % stride == 0)
                    .map(|(j, t)| (*t, tr.wall_temps_k[j]))
                    .collect(),
                C::GREY,
            )
            .marker(MarkerShape::Circle),
        );
        write_fig(
            fig_pout,
            "outlet-pressure",
            LineChart::new(
                &format!(
                    "Subcooled LN₂, {} psia: station-4 wall at two outlet pressures",
                    psia(p)
                ),
                "Time t [s]",
                "Wall temperature at station 4 [K]",
                series,
            )
            .legend(Legend::OutsideRight)
            .y_range(60.0, 320.0)
            .render(),
        )?;
    }

    // Report markdown — derived quantities
    let fig_link = |n: usize, caption: &str| {
        format!(
            "![Figure {n}](figures/chilldown/{})\n\n*Figure {n}. {caption}*",
            figures[n]
        )
    };
    let corpus_traces: usize = nbs_trace_runs().iter().map(|r| r.traces.len()).sum();
    let trusted_traces: usize = trusted_runs.iter().map(|r| r.traces.len()).sum();
    let cold_tail_usable: usize = trusted_runs
        .iter()
        .map(|r| r.traces.iter().filter(|t| t.qc.cold_tail_usable).count())
        .sum();
    let diag_runs = nbs_diagnostic_trace_runs();
    let run_rows = join(
        nbs_trace_runs().iter().map(|r| {
            let usable_tails = r.traces.iter().filter(|t| t.qc.cold_tail_usable).count();
            let n: usize = r.traces.iter().map(|t| t.times_s.len()).sum();
            let mut flags: Vec<String> = Vec::new();
            for t in &r.traces {
                for f in &t.qc.flags {
                    let s = ser_str(f);
                    if !flags.contains(&s) {
                        flags.push(s);
                    }
                }
            }
            format!(
                "| {} | {} | {} | {} | {} | {} | {}/4 | {} | {} |",
                r.figure,
                ser_str(&r.fluid),
                ser_str(&r.inlet_condition),
                num(r.driving_pressure.atm),
                r.condition_id.clone().unwrap_or_else(|| "—".into()),
                n,
                usable_tails,
                if flags.is_empty() {
                    "none".to_string()
                } else {
                    flags.join(", ")
                },
                if r.calibration_tier == TraceCalibrationTier::Trusted {
                    "trusted"
                } else {
                    "diagnostic only"
                }
            )
        }),
        "\n",
    );
    fn trusted_rows<'a>(rs: &[&'a Row], trusted: &dyn Fn(Point) -> bool) -> Vec<&'a Row> {
        sel(rs, trusted)
    }
    let is_trusted = |p: Point| trust_of(p) == "trusted";
    let p3: Vec<&Row> = refs(&r_p3);
    let s3 = our(&p3);
    let g18 = gf(&p3);
    let n_trusted_rows = trusted_rows(&p3, &is_trusted).len();
    let t6_rows = join(
        all.iter().map(|p| {
            let r3 = r_p3.iter().find(|r| r.p.id == p.id).unwrap();
            let r30 = if REP_CASES.contains(&p.id.as_str()) {
                Some(rep_row(PRIMARY_N, p))
            } else {
                None
            };
            let init = initial_wall_temperature_for_point(p);
            format!(
                "| {} | {} | {} | {} | {} ({}) | {} | {} | {} | {} | {}{} | {} | {} |",
                fluid_label(p),
                cond_str(p),
                psia(p),
                num(p.experimental_chilldown_time_s),
                num(p.gfssp_predicted_chilldown_time_s),
                sp(gfssp_err(p)),
                cell(Some(r3)),
                r3.stalled,
                r3.closure_pct.map(sp).unwrap_or_else(|| "—".into()),
                cell(r30),
                fixed(init.k, 0),
                if matches!(init.source, InitialTemperatureSource::Trace { .. }) {
                    ""
                } else {
                    "ᵃ"
                },
                record_of(p),
                trust_of(p)
            )
        }),
        "\n",
    );
    let stat_line = |label: &str, rs: &[&Row]| -> String {
        let o = our(rs);
        let g = gf(rs);
        format!(
            "| {label} | {} | {} % | {} | {} | {} % | {} | {} | {} |",
            o.n,
            fixed(o.mae, 1),
            sp(o.signed),
            o.late,
            fixed(g.mae, 1),
            sp(g.signed),
            g.late,
            if o.corr.is_finite() {
                fixed(o.corr, 2)
            } else {
                "—".into()
            }
        )
    };
    let group_stat_rows = |rs_all: &[&Row]| -> String {
        let unfl = unflagged(rs_all);
        let mut lines = vec![
            stat_line("All 18 rows", rs_all),
            stat_line(
                &format!("{} rows without a flagged step", unfl.len()),
                &unfl,
            ),
            stat_line(
                "All rows except subcooled LN₂",
                &sel(rs_all, &|p| !is_sub_ln2(p)),
            ),
            stat_line(
                "Rows without a flagged step, except subcooled LN₂",
                &sel(&unfl, &|p| !is_sub_ln2(p)),
            ),
            stat_line(
                &format!("{n_trusted_rows} trusted rows"),
                &trusted_rows(rs_all, &is_trusted),
            ),
        ];
        for g in &GROUPS {
            lines.push(stat_line(
                g.label,
                &sel(rs_all, &|p| {
                    p.fluid == g.fluid && p.inlet_condition == g.cond
                }),
            ));
        }
        lines.join("\n")
    };
    let stat_head = "| Rows | n | OpenFLUME MAE | OpenFLUME signed mean | OpenFLUME late | GFSSP MAE | GFSSP signed mean | GFSSP late | Correlation of errors |\n| ---- | - | ------------- | --------------------- | -------------- | --------- | ----------------- | --------- | --------------------- |";
    let trend_facts = {
        let (mut pairs, mut ok) = (0, 0);
        let mut wrong: Vec<String> = Vec::new();
        for g in &GROUPS {
            let mut rs: Vec<&Row> = r_p3
                .iter()
                .filter(|r| r.p.fluid == g.fluid && r.p.inlet_condition == g.cond)
                .collect();
            rs.sort_by(|a, b| {
                a.p.driving_pressure
                    .psia
                    .partial_cmp(&b.p.driving_pressure.psia)
                    .unwrap()
            });
            for i in 1..rs.len() {
                pairs += 1;
                if rs[i].t.unwrap_or(f64::NAN) < rs[i - 1].t.unwrap_or(f64::NAN) {
                    ok += 1;
                } else {
                    wrong.push(format!(
                        "{} {}→{} psia",
                        g.label,
                        psia(rs[i - 1].p),
                        psia(rs[i].p)
                    ));
                }
            }
        }
        let (mut s_pairs, mut s_ok, mut meas_shorter, mut meas_equal) = (0, 0, 0, 0);
        let mut s_wrong: Vec<String> = Vec::new();
        for sat in r_p3
            .iter()
            .filter(|r| r.p.inlet_condition == InletCondition::Saturated)
        {
            let Some(sub) = r_p3.iter().find(|r| {
                r.p.inlet_condition == InletCondition::Subcooled
                    && r.p.fluid == sat.p.fluid
                    && r.p.driving_pressure.psia == sat.p.driving_pressure.psia
            }) else {
                continue;
            };
            s_pairs += 1;
            let (e_s, e_t) = (
                sub.p.experimental_chilldown_time_s,
                sat.p.experimental_chilldown_time_s,
            );
            if e_s < e_t {
                meas_shorter += 1;
            } else if e_s == e_t {
                meas_equal += 1;
            }
            if sub.t.unwrap_or(f64::NAN) < sat.t.unwrap_or(f64::NAN) {
                s_ok += 1;
            } else {
                s_wrong.push(format!(
                    "{} {} psia: saturated {} s, subcooled {} s, measured {} s and {} s",
                    fluid_label(sat.p),
                    psia(sat.p),
                    fmt(sat.t, 1),
                    fmt(sub.t, 1),
                    num(e_t),
                    num(e_s)
                ));
            }
        }
        format!(
            "Chilldown time falls with driving pressure in {ok} of {pairs} adjacent pairs of rows within a group{}. At matched pressure the subcooled time is shorter than the saturated one in {}, where the measured subcooled time is the shorter in {meas_shorter} of the {s_pairs} pairs{}.",
            if wrong.is_empty() {
                String::new()
            } else {
                format!(" (exceptions: {})", wrong.join("; "))
            },
            if s_ok == 0 {
                format!("none of the {s_pairs} pairs ({})", s_wrong.join("; "))
            } else {
                format!(
                    "{s_ok} of {s_pairs} pairs{}",
                    if s_wrong.is_empty() {
                        String::new()
                    } else {
                        format!("; the exceptions are {}", s_wrong.join("; "))
                    }
                )
            },
            if meas_equal > 0 {
                format!(" and equal in {meas_equal}")
            } else {
                String::new()
            }
        )
    };
    let grid_refs = |n: usize| refs(&r_grid[&n]);
    let subset_g = gf(&grid_refs(PRIMARY_N));
    let mut subset_stat_rows: Vec<String> = GRID_NS
        .iter()
        .map(|n| {
            let o = our(&grid_refs(*n));
            format!(
                "| OpenFLUME, N = {n} | {} | {} % | {} | {} | {} |",
                o.n,
                fixed(o.mae, 1),
                sp(o.signed),
                o.late,
                range_pct(&r_grid[n].iter().map(|r| r.err).collect::<Vec<_>>())
            )
        })
        .collect();
    subset_stat_rows.push(format!(
        "| GFSSP (30 segments), published | {} | {} % | {} | {} | {} |",
        subset_g.n,
        fixed(subset_g.mae, 1),
        sp(subset_g.signed),
        subset_g.late,
        range_pct(&reps.iter().map(|p| gfssp_err(p)).collect::<Vec<_>>())
    ));
    let grid_table = join(
        reps.iter().map(|p| {
            format!(
                "| {} {} | {} | {} | {} ({}) | {} |",
                fluid_label(p),
                cond_str(p),
                psia(p),
                num(p.experimental_chilldown_time_s),
                num(p.gfssp_predicted_chilldown_time_s),
                sp(gfssp_err(p)),
                join(GRID_NS.iter().map(|n| cell(Some(rep_row(*n, p)))), " | ")
            )
        }),
        "\n",
    );
    let layout_rows = join(
        all.iter().map(|p| {
            let a3 = r_l3.iter().find(|r| r.p.id == p.id).unwrap();
            let b3 = r_p3.iter().find(|r| r.p.id == p.id).unwrap();
            format!(
                "| {} {} | {} | {} | {} | {} |",
                fluid_label(p),
                cond_str(p),
                psia(p),
                num(p.experimental_chilldown_time_s),
                cell(Some(a3)),
                cell(Some(b3))
            )
        }),
        "\n",
    );
    let layout_s3 = our(&refs(&r_l3));
    let unfl_p3 = unflagged(&p3);
    let (s_u, g_u) = (our(&unfl_p3), gf(&unfl_p3));
    let no_sub = sel(&unfl_p3, &|p| !is_sub_ln2(p));
    let (s_nosub, g_nosub) = (our(&no_sub), gf(&no_sub));
    let flagged_names = |rs: &[&Row]| -> Vec<String> {
        rs.iter()
            .filter(|r| !r.ok)
            .map(|r| format!("{} {} {} psia", fluid_label(r.p), cond_str(r.p), psia(r.p)))
            .collect()
    };
    let n_flagged = r_p3.iter().filter(|r| !r.ok).count();
    let noi_s3 = our(&refs(&r_noi3));
    let noi_s3x = our(&sel(&refs(&r_noi3), &|p| !is_sub_ln2(p)));
    let p_s3x = our(&sel(&p3, &|p| !is_sub_ln2(p)));
    let inertia_rows = join(
        reps.iter().map(|p| {
            let a3 = row_for(&r_noi3, p);
            let b3 = row_for(&r_p3, p);
            let a30 = row_for(&r_noi30, p);
            let b30 = rep_row(PRIMARY_N, p);
            format!(
                "| {} {} | {} | {} | {} | {} | {} | {} | {} |",
                fluid_label(p),
                cond_str(p),
                psia(p),
                num(p.experimental_chilldown_time_s),
                num(p.gfssp_predicted_chilldown_time_s),
                cell(Some(&a3)),
                cell(Some(&b3)),
                cell(Some(&a30)),
                cell(Some(b30))
            )
        }),
        "\n",
    );
    let inertia_shift3: Vec<f64> = r_p3
        .iter()
        .enumerate()
        .map(|(i, r)| r.t.unwrap_or(f64::NAN) - r_noi3[i].t.unwrap_or(f64::NAN))
        .collect();
    let k_rows = join(
        reps.iter().map(|p| {
            let mut cells = vec![row_for(&r_nok3, p)];
            cells.push(row_for(&r_k[0].1, p));
            cells.push(row_for(&r_p3, p));
            cells.push(row_for(&r_k[1].1, p));
            format!(
                "| {} {} | {} | {} | {} |",
                fluid_label(p),
                cond_str(p),
                psia(p),
                num(p.experimental_chilldown_time_s),
                join(
                    cells.iter().map(|r| format!(
                        "{}{}",
                        cell(Some(r)),
                        if r.stalled > 0 {
                            format!(" [{}]", r.stalled)
                        } else {
                            String::new()
                        }
                    )),
                    " | "
                )
            )
        }),
        "\n",
    );
    let k_order = [k_sens[0], NBS_INLET_RESTRICTION_K, k_sens[1]];
    let k_spread: Vec<String> = reps
        .iter()
        .map(|p| {
            let mut ts: Vec<f64> = vec![row_for(&r_p3, p).t].into_iter().flatten().collect();
            for (_, rs) in &r_k {
                if let Some(t) = row_for(rs, p).t {
                    ts.push(t);
                }
            }
            format!(
                "{} s ({} {})",
                fmt(Some(max_of(&ts) - min_of(&ts)), 1),
                fluid_label(p),
                cond_str(p)
            )
        })
        .collect();
    let n_flagged_nok = r_nok3.iter().filter(|r| !r.ok).count();
    let n_flagged_noi = r_noi3.iter().filter(|r| !r.ok).count();
    let s30 = our(&grid_refs(PRIMARY_N));
    let subset30_cases = if s30.n == reps.len() {
        format!("all {} cases", s30.n)
    } else {
        format!("the {} cases whose station 4 reaches the knee", s30.n)
    };
    let flagged30 = flagged_names(
        &grid_refs(PRIMARY_N)
            .into_iter()
            .filter(|r| r.err.is_finite())
            .collect::<Vec<_>>(),
    );
    let flagged30_note = if flagged30.is_empty() {
        String::new()
    } else {
        format!(
            " ({} with steps that did not converge)",
            flagged30.join("; ")
        )
    };
    let flagged_abstract = if n_flagged > 0 {
        render(
            T0,
            &[
                n_flagged.to_string(),
                s_u.n.to_string(),
                fixed(s_u.mae, 1),
                fixed(g_u.mae, 1),
                fixed(s_nosub.mae, 1),
                s_nosub.n.to_string(),
                fixed(g_nosub.mae, 1),
            ],
        )
    } else {
        format!(
            "No row accepted a step\nthat did not converge; without the subcooled LN₂ rows the mean absolute error is\n{} % over {} rows (GFSSP {} %).",
            fixed(s_nosub.mae, 1),
            s_nosub.n,
            fixed(g_nosub.mae, 1)
        )
    };
    let flagged_conclusion = if n_flagged > 0 {
        format!(
            "Without the {n_flagged} flagged rows it is {} % (GFSSP {} %), and\nwithout the subcooled LN₂ rows as well {} % over {} rows (GFSSP {} %).",
            fixed(s_u.mae, 1),
            fixed(g_u.mae, 1),
            fixed(s_nosub.mae, 1),
            s_nosub.n,
            fixed(g_nosub.mae, 1)
        )
    } else {
        format!(
            "No row is flagged; without the subcooled LN₂ rows it is\n{} % over {} rows (GFSSP {} %).",
            fixed(s_nosub.mae, 1),
            s_nosub.n,
            fixed(g_nosub.mae, 1)
        )
    };
    let p83_rows = join(
        reps.iter().map(|p| {
            format!(
                "| {} {} | {} | {} | {} | {} | {} |",
                fluid_label(p),
                cond_str(p),
                psia(p),
                num(p.experimental_chilldown_time_s),
                num(p.gfssp_predicted_chilldown_time_s),
                cell(Some(&row_for(&r_p3, p))),
                cell(Some(&row_for(&r_p83, p)))
            )
        }),
        "\n",
    );
    struct OutletNode {
        first_liquid_s: Option<f64>,
        last_phase: String,
        tail_max_q: Option<f64>,
        tail_min_q: Option<f64>,
        end_s: f64,
    }
    let outlet_node_of = |o: &SolveOut| -> Option<OutletNode> {
        let d = o.diag.as_ref()?;
        if !usable(o) {
            return None;
        }
        let n = o.times_s.len();
        let tail = (0.9 * n as f64).floor() as usize;
        let q: Vec<f64> = d.end_node.quality[tail..]
            .iter()
            .flatten()
            .copied()
            .collect();
        Some(OutletNode {
            first_liquid_s: (0..n)
                .find(|k| d.end_node.phase[*k] == "liquid")
                .map(|k| o.times_s[k]),
            last_phase: d.end_node.phase[n - 1].clone(),
            tail_max_q: if q.is_empty() { None } else { Some(max_of(&q)) },
            tail_min_q: if q.is_empty() { None } else { Some(min_of(&q)) },
            end_s: o.times_s[n - 1],
        })
    };
    let line_area = (std::f64::consts::PI / 4.0) * 0.015875f64.dpowi(2);
    let mach_of = |o: &SolveOut| -> Option<(f64, Option<f64>, Option<f64>)> {
        let d = o.diag.as_ref()?;
        if !usable(o) {
            return None;
        }
        let f = fluid_for(spec_conditions(&o.spec).ok()?.fluid_name);
        let (mut max, mut first, mut last): (f64, Option<f64>, Option<f64>) = (0.0, None, None);
        for k in 1..o.times_s.len() {
            if d.end_node.phase[k] != "vapor" {
                continue;
            }
            let (p, t) = (d.end_node.pressure_pa[k], d.end_node.temperature_k[k]);
            let m = d.mdot_out_kg_s[k]
                / (f.density(p, t).ok()? * line_area)
                / f.speed_of_sound(p, t).ok()?;
            if !m.is_finite() {
                continue;
            }
            max = max.max(m);
            if m > 1.0 {
                first.get_or_insert(o.times_s[k]);
                last = Some(o.times_s[k]);
            }
        }
        Some((max, first, last))
    };
    let mach_cell = |o: &SolveOut| -> String {
        match mach_of(o) {
            None => "—".into(),
            Some((max, first, last)) => format!(
                "{}{}",
                fmt(Some(max), 2),
                match first {
                    Some(f) => format!(" (> 1 for t = {}–{} s)", fmt(Some(f), 0), fmt(last, 0)),
                    None => String::new(),
                }
            ),
        }
    };
    let mach_rows = join(
        reps.iter().map(|p| {
            let a = out(&jkey("t6", &p.id, PRIMARY_N, "NOI", None)).unwrap();
            let b = out(&jkey("t6", &p.id, PRIMARY_N, "P", None)).unwrap();
            format!(
                "| {} {} | {} | {} | {} |",
                fluid_label(p),
                cond_str(p),
                psia(p),
                mach_cell(a),
                mach_cell(b)
            )
        }),
        "\n",
    );
    let pout_rows = join(
        [CI_N, PRIMARY_N]
            .iter()
            .flat_map(|n| ["P", "P83"].iter().map(move |v| (*n, *v)))
            .map(|(n, v)| {
                let o = out(&jkey("t6", P83_CASE, n, v, None)).unwrap();
                let t = time_of(o, &knee15);
                let on = outlet_node_of(o);
                format!(
                    "| {} | {} | {}{} | {} | {}{} |",
                    n,
                    if v == "P83" {
                        "83.08 (12.05 psia)"
                    } else {
                        "101.325"
                    },
                    match t {
                        None =>
                            format!("not reached in {} s", fmt(on.as_ref().map(|o| o.end_s), 0)),
                        Some(t) => format!(
                            "{} ({})",
                            fmt(Some(t), 1),
                            sp(err_pct(Some(t), p83_case.experimental_chilldown_time_s))
                        ),
                    },
                    mark_of(o),
                    match on.as_ref().and_then(|o| o.first_liquid_s) {
                        None => "never".to_string(),
                        Some(t) => fmt(Some(t), 1),
                    },
                    on.as_ref()
                        .map(|o| o.last_phase.clone())
                        .unwrap_or_else(|| "—".into()),
                    match on.as_ref().filter(|o| o.tail_max_q.is_some()) {
                        Some(o) => format!(", x = {}", fmt_span(o.tail_min_q, o.tail_max_q, 3)),
                        None => String::new(),
                    }
                )
            }),
        "\n",
    );
    let pout30 = join(
        ["P", "P83"].iter().map(|v| {
            let o = out(&jkey("t6", P83_CASE, PRIMARY_N, v, None)).unwrap();
            let t = time_of(o, &knee15);
            let st = o.stalled_steps.len();
            let cl = closure_of(o);
            let what = if let Some(f) = &o.failed {
                format!("the solve failed ({f})")
            } else if let Some(t) = t {
                format!("station 4 reaches the knee at {} s ({})", fmt(Some(t), 1), sp(err_pct(Some(t), p83_case.experimental_chilldown_time_s)))
            } else if let Some(s) = o.stopped_at_s {
                format!("the solve was stopped at the time limit at t = {} s, before station 4 reached the knee", fmt(Some(s), 0))
            } else {
                "station 4 does not reach the knee within the horizon".into()
            };
            let stalled = if st > 0 {
                format!(", with {st} stalled step{}", if st == 1 { "" } else { "s" })
            } else if o.failed.is_some() {
                String::new()
            } else if o.converged {
                ", without stalled steps".into()
            } else {
                format!(", with {}", non_converged_note(o))
            };
            format!(
                "with the outlet at {} kPa {what}{stalled}{}",
                if *v == "P83" { "83.08" } else { "101.325" },
                match cl {
                    None => String::new(),
                    Some(c) => format!(" (energy closure {} %)", fmt(Some(c), 0)),
                }
            )
        }),
        "; ",
    );
    let init_rows = join(
        all.iter().map(|p| {
            let ini = initial_wall_temperature_for_point(p);
            let a3 = row_for(&r_t3, p);
            let b3 = row_for(&r_p3, p);
            format!(
                "| {} {} | {} | {}{} | {} | {} | {} |",
                fluid_label(p),
                cond_str(p),
                psia(p),
                fmt(Some(ini.k), 1),
                if matches!(ini.source, InitialTemperatureSource::Trace { .. }) {
                    ""
                } else {
                    "ᵃ"
                },
                cell(Some(&a3)),
                cell(Some(&b3)),
                signed_sec(b3.t.unwrap_or(f64::NAN) - a3.t.unwrap_or(f64::NAN), 1)
            )
        }),
        "\n",
    );
    let init_s300 = our(&refs(&r_t3));
    let init_shift_s: Vec<f64> = r_p3
        .iter()
        .enumerate()
        .map(|(i, r)| r.t.unwrap_or(f64::NAN) - r_t3[i].t.unwrap_or(f64::NAN))
        .filter(|x| x.is_finite())
        .collect();
    struct Bracket {
        p: Point,
        lo: Option<f64>,
        hi: Option<f64>,
        mid: Option<f64>,
    }
    let bracket_rows: Vec<Bracket> = no_trace
        .iter()
        .map(|p| {
            let lo = out(&jkey("t6", &p.id, CI_N, "TLO", None)).unwrap();
            let hi = out(&jkey("t6", &p.id, CI_N, "THI", None)).unwrap();
            Bracket {
                p,
                lo: time_of(lo, &knee15),
                hi: time_of(hi, &knee15),
                mid: row_for(&r_p3, p).t,
            }
        })
        .collect();
    let bracket_table = join(
        bracket_rows.iter().map(|b| {
            format!(
                "| {} {} | {} | {} | {} | {} | {} |",
                fluid_label(b.p),
                cond_str(b.p),
                psia(b.p),
                fmt(b.lo, 1),
                fmt(b.mid, 1),
                fmt(b.hi, 1),
                fmt(Some(b.hi.unwrap_or(f64::NAN) - b.lo.unwrap_or(f64::NAN)), 1)
            )
        }),
        "\n",
    );
    let bracket_spread: Vec<f64> = bracket_rows
        .iter()
        .map(|b| b.hi.unwrap_or(f64::NAN) - b.lo.unwrap_or(f64::NAN))
        .filter(|x| x.is_finite())
        .collect();
    let run_init_rows = join(
        nbs_trace_runs().iter().map(|r| {
            let i = run_initial_wall_temperature(r);
            format!(
                "| {} | {} {} | {} | {} |",
                r.figure,
                ser_str(&r.fluid),
                ser_str(&r.inlet_condition),
                join(i.per_station_k.iter().map(|x| fmt(Some(*x), 1)), " / "),
                fmt(Some(i.median_k), 1)
            )
        }),
        "\n",
    );
    let knee_sens_table = join(
        knee_sens.iter().map(|k| {
            format!(
                "| {} {} | {} | {} | {} | {} | {} | {} | {} |",
                fluid_label(k.p),
                cond_str(k.p),
                psia(k.p),
                fmt(Some(k.p.experimental_chilldown_time_s), 0),
                fmt(k.p_local_pa.map(|p| p / 6894.757), 2),
                fmt(k.threshold_k, 1),
                fmt(k.t15, 1),
                fmt(k.t30, 1),
                signed_sec(k.shift, 1)
            )
        }),
        "\n",
    );
    let shift_pcts: Vec<f64> = knee_sens
        .iter()
        .map(|k| k.shift_pct)
        .filter(|x| x.is_finite())
        .collect();
    let data_knee_rows = join(
        data_knees.iter().map(|d| {
            let exp = d.p.experimental_chilldown_time_s;
            format!(
                "| {} | {} | {} | {} | {} | {} ({}) | {} |",
                d.run.figure,
                psia(d.p),
                num(exp),
                fmt(Some(d.threshold_k), 1),
                match d.data_knee_s {
                    None => format!("not reached (minimum {} K)", fmt(Some(d.min_k), 0)),
                    Some(k) => format!("{} ({})", fmt(Some(k), 1), sp(err_pct(Some(k), exp))),
                },
                fmt(d.model_s, 1),
                sp(err_pct(d.model_s, exp)),
                match d.inlet_ref_knee_s {
                    None => "not reached".to_string(),
                    Some(k) => format!("{} ({})", fmt(Some(k), 1), sp(err_pct(Some(k), exp))),
                }
            )
        }),
        "\n",
    );
    let dk_avail: Vec<&DataKnee> = data_knees
        .iter()
        .filter(|d| d.data_knee_s.is_some())
        .collect();
    let dk_err: Vec<f64> = dk_avail
        .iter()
        .map(|d| err_pct(d.data_knee_s, d.p.experimental_chilldown_time_s))
        .collect();
    let dt_max_resid = |n: usize| {
        max_of(
            &dt_rows
                .iter()
                .filter(|r| r.n == n)
                .map(|r| dt_resid(r, idt, idt + 1))
                .filter(|x| x.is_finite())
                .collect::<Vec<_>>(),
        )
    };
    let mut dt_failed: Vec<String> = Vec::new();
    for r in &dt_rows {
        for i in 0..dt_levels.len() {
            if r.failed[i].is_some() || !r.converged[i] {
                dt_failed.push(format!(
                    "{} {} {} psia, N = {}, Δt = {} s: {}",
                    fluid_label(r.p),
                    cond_str(r.p),
                    psia(r.p),
                    r.n,
                    fmt(Some(r.dts[i]), 3),
                    if let Some(f) = &r.failed[i] {
                        f.clone()
                    } else if let Some(s) = r.outs[i].as_ref().and_then(|o| o.stopped_at_s) {
                        format!("stopped at the time limit at t = {} s", fmt(Some(s), 1))
                    } else {
                        r.outs[i]
                            .as_ref()
                            .map_or_else(|| "0 stalled steps".into(), non_converged_note)
                    }
                ));
            }
        }
    }
    let dt_cell = |r: &DtRow, i: usize| -> String {
        if r.not_run[i] {
            "not run".into()
        } else if let Some(f) = &r.failed[i] {
            format!("failed† ({f})")
        } else {
            format!(
                "{}{}",
                fmt(r.times[i], 1),
                r.outs[i].as_ref().map(mark_of).unwrap_or("")
            )
        }
    };
    let dt_table = join(
        dt_rows.iter().map(|r| {
            format!(
                "| {} {} {} | {} | {} | {} | {} |",
                fluid_label(r.p),
                cond_str(r.p),
                psia(r.p),
                r.n,
                join((0..dt_levels.len()).map(|i| dt_cell(r, i)), " | "),
                fmt(Some(dt_resid(r, idt, idt + 1)), 1),
                fmt(Some(dt_resid(r, idt + 1, idt + 2)), 1)
            )
        }),
        "\n",
    );
    let dt_head = "| Case | N | Δt × 2 | Δt (used) | Δt / 2 | Δt / 4 | |Δt − Δt/2| [s] | |Δt/2 − Δt/4| [s] |\n| ---- | - | ------ | --------- | ------ | ------ | ------------- | --------------- |";
    let diag_row = |c: &DiagCase| -> String {
        let share = |k: &str| fmt(Some(c.wall_share.get(k).copied().unwrap_or(0.0) * 100.0), 0);
        let closure =
            c.o.diag
                .as_ref()
                .map(|d| {
                    format!(
                        "{} %",
                        fixed(
                            (d.fluid_enthalpy_gain_j / d.wall_energy_removed_j - 1.0) * 100.0,
                            1
                        )
                    )
                })
                .unwrap_or_else(|| "—".into());
        format!(
            "| {} | {}{} | {} | {} | {} | {} | {} | {} | {} | {} | {} / {} / {} | {} |",
            c.id,
            c.n,
            mark_of(&c.o),
            num(NBS_TIME_STEP_S.ln2),
            fmt(Some(c.t250), 1),
            fmt(Some(c.t150), 1),
            fmt(c.knee, 1),
            match c.t_knee_liquid {
                None => "never".to_string(),
                Some(t) => fmt(Some(t), 1),
            },
            match c.min_quality {
                None => "—".to_string(),
                Some(q) => fmt(Some(q), 3),
            },
            fmt(c.shelf_min_h, 0),
            match c.h_liquid {
                None => "—".to_string(),
                Some(h) => fmt(Some(h), 0),
            },
            share("vapor"),
            share("twoPhase"),
            share("liquid"),
            closure
        )
    };
    let diag_rows = join(
        diag_cases.iter().filter(|c| usable(&c.o)).map(diag_row),
        "\n",
    );
    let d_sub_all: Vec<&DiagCase> = DIAG_NS
        .iter()
        .map(|n| diag_of("subLN2-P61.74", *n))
        .filter(|c| usable(&c.o))
        .collect();
    let d_sub: Vec<&DiagCase> = d_sub_all
        .iter()
        .copied()
        .filter(|c| c.o.converged)
        .collect();
    let d_sat: Vec<&DiagCase> = DIAG_NS
        .iter()
        .map(|n| diag_of("satLN2-P86.73", *n))
        .filter(|c| usable(&c.o))
        .collect();
    let min_max = |xs: &[f64], d: usize| -> String {
        if xs.is_empty() {
            "—".into()
        } else if fixed(min_of(xs), d) == fixed(max_of(xs), d) {
            fixed(min_of(xs), d)
        } else {
            format!("{}–{}", fixed(min_of(xs), d), fixed(max_of(xs), d))
        }
    };
    let fin = |xs: Vec<Option<f64>>| -> Vec<f64> {
        xs.into_iter().flatten().filter(|x| x.is_finite()).collect()
    };
    let sub_min_h = fin(d_sub.iter().map(|c| c.shelf_min_h).collect());
    let sat_min_h = fin(d_sat.iter().map(|c| c.shelf_min_h).collect());
    let sub_h_liq = fin(d_sub.iter().map(|c| c.h_liquid).collect());
    let sub_min_q = fin(d_sub.iter().map(|c| c.min_quality).collect());
    let sat_min_q = fin(d_sat.iter().map(|c| c.min_quality).collect());
    let shelf_interval = |c: &DiagCase| c.knee.unwrap_or(f64::NAN) - c.t150;
    let diag_prose = if d_sub.is_empty() {
        "No subcooled diagnostic solve converged.".to_string()
    } else {
        format!(
            "On the converged subcooled solves (N = {}) the outlet node's two-phase quality falls to\n   {} while the outlet wall is below 150 K (saturated case: {}). The Miropolskii coefficient\n   falls with quality (`crates/core/src/correlations/miropolskii.rs`): its minimum is {} W/m²K on the subcooled\n   shelf against {} W/m²K in the saturated case. When the outlet node turns single-phase liquid the\n   conductor switches to Dittus–Boelter and h is {} W/m²K at the first liquid step, which comes {} relative to the station-4 knee of these solves.",
            join(d_sub.iter().map(|c| c.n), ", "),
            min_max(&sub_min_q, 3),
            min_max(&sat_min_q, 2),
            min_max(&sub_min_h, 0),
            min_max(&sat_min_h, 0),
            min_max(&sub_h_liq, 0),
            join(
                d_sub.iter().map(|c| format!(
                    "{} (N = {})",
                    signed_sec(
                        c.t_knee_liquid.unwrap_or(f64::NAN) - c.knee.unwrap_or(f64::NAN),
                        0
                    ),
                    c.n
                )),
                ", "
            )
        )
    };
    let _ = &diag_prose;
    // Trace-section numbers
    let trace_station_rows = |set: &[TraceSolve]| -> String {
        join(
            set.iter().map(|ts| {
                join(
                    ts.cmp.stations.iter().map(|s| {
                        let st = s.station.id() as usize;
                        let k = station_knee(ts, st);
                        let a = arrival150(ts, st);
                        format!(
                            "| {} | {} | {} | {} | {} | {} | {} | {} | {} |",
                            ts.run.figure,
                            st,
                            fmt(Some(s.knee_threshold_k), 1),
                            fmt(Some(a.data), 1),
                            fmt(Some(a.model), 1),
                            fmt(Some(k.data), 1),
                            fmt(Some(k.model), 1),
                            if k.lag.is_finite() {
                                signed_sec(k.lag, 1)
                            } else {
                                "—".into()
                            },
                            fmt(s.metrics.rmse_k, 1)
                        )
                    }),
                    "\n",
                )
            }),
            "\n",
        )
    };
    let pooled_row = |ts: &TraceSolve| -> String {
        let c = spec_conditions(&ts.o.spec).unwrap();
        format!(
            "| {} | {} {}, {} atm | {}, N = {}, Δt = {} s, T₀ = {} K | {} | {} | {} |",
            ts.run.figure,
            ser_str(&ts.run.inlet_condition),
            ser_str(&ts.run.fluid),
            num(ts.run.driving_pressure.atm),
            c.fluid_name,
            ts.n,
            num(ts.o.spec.dt_s),
            fmt(Some(ts.o.spec.initial_k.unwrap_or(300.0)), 1),
            if ts.o.converged { "yes" } else { "no" },
            fmt(ts.cmp.pooled.rmse_k, 1),
            fmt(ts.cmp.pooled.mae_k, 1)
        )
    };
    let rmse_of = |set: &[TraceSolve], cond: &str| -> Vec<f64> {
        set.iter()
            .filter(|t| ser_str(&t.run.inlet_condition) == cond)
            .map(|t| t.cmp.pooled.rmse_k.unwrap_or(f64::NAN))
            .collect()
    };
    let k_range = |xs: &[f64]| format!("{}–{} K", fixed(min_of(xs), 1), fixed(max_of(xs), 1));
    let lags_at = |set: &[TraceSolve], f: &dyn Fn(&TraceSolve) -> f64| -> Vec<f64> {
        set.iter().map(f).filter(|x| x.is_finite()).collect()
    };
    let count_sign = |xs: &[f64]| {
        (
            xs.iter().filter(|x| **x > 0.0).count(),
            xs.iter().filter(|x| **x < 0.0).count(),
            xs.len(),
        )
    };
    let lag_range = |xs: &[f64]| range(xs, 1, &signed_sec);
    let trace_findings = |set: &[TraceSolve], label: &str| -> String {
        let k1: Vec<Lag> = set.iter().map(|t| station_knee(t, 1)).collect();
        let k4: Vec<Lag> = set.iter().map(|t| station_knee(t, 4)).collect();
        let k1_lag: Vec<f64> = k1.iter().map(|x| x.lag).filter(|x| x.is_finite()).collect();
        let k4_lag: Vec<f64> = k4.iter().map(|x| x.lag).filter(|x| x.is_finite()).collect();
        let reach1 = k1.iter().filter(|x| x.model.is_finite()).count();
        let data_reach1 = k1.iter().filter(|x| x.data.is_finite()).count();
        let a1 = lags_at(set, &|t| arrival150(t, 1).lag);
        let a234: Vec<f64> = [2usize, 3, 4]
            .iter()
            .flat_map(|st| lags_at(set, &|t| arrival150(t, *st).lag))
            .collect();
        let e1 = lags_at(set, &|t| edge_lag(t, 1).lag);
        let e4 = lags_at(set, &|t| edge_lag(t, 4).lag);
        let fw: Vec<(Option<f64>, Option<f64>)> = set.iter().map(|t| front_width(t)).collect();
        let ratios: Vec<f64> = fw
            .iter()
            .filter_map(|(m, d)| Some(m.as_ref()? / d.as_ref()?))
            .collect();
        let sg = count_sign(&a234);
        let (c1, c4) = (count_sign(&k1_lag), count_sign(&k4_lag));
        let mut lines: Vec<String> = Vec::new();
        lines.push(format!(
            "- **Station 1 (6.1 m, {label}).** The modeled wall reaches the unified knee threshold inside the record in {reach1} of {} runs (the data trace does in {data_reach1}). Where both knees exist the model's is {} from the measured one ({} later, {} earlier of {}). The 150 K arrival at station 1 differs by {}; the first 30 K of cooling (the leading edge) by {}.",
            set.len(), lag_range(&k1_lag), c1.0, c1.1, k1_lag.len(), lag_range(&a1), lag_range(&e1)
        ));
        lines.push(format!(
            "- **Station 4 (60.35 m).** Where both knees exist the model's is {} from the measured one ({} later, {} earlier of {}); the leading edge differs by {}.",
            lag_range(&k4_lag), c4.0, c4.1, k4_lag.len(), lag_range(&e4)
        ));
        lines.push(format!(
            "- **150 K arrivals at stations 2–4.** The modeled arrival is later than the measured one in {} and earlier in {} of {} station pairs (range {}). The model and the data order the stations' arrivals identically in {} of {} runs.",
            sg.0, sg.1, sg.2, lag_range(&a234), set.iter().filter(|t| t.cmp.front150.discordant_pairs == 0).count(), set.len()
        ));
        lines.push(format!(
            "- **Front width at station 4** (time from 250 K to the knee threshold): model {} s against data {} s (— : not available, the data trace's cold tail is QC-excluded or a threshold is not reached). Where both exist the model/data ratio is {}.",
            join(fw.iter().map(|f| fmt(f.0, 1)), ", "),
            join(fw.iter().map(|f| fmt(f.1, 1)), ", "),
            if ratios.is_empty() { "—".to_string() } else { format!("{}–{}", fixed(min_of(&ratios), 1), fixed(max_of(&ratios), 1)) }
        ));
        lines.join("\n")
    };
    let failed_list: Vec<String> = solved
        .iter()
        .filter(|(_, o)| o.failed.is_some())
        .map(|(k, o)| format!("- `{k}`: {}", o.failed.clone().unwrap()))
        .collect();
    let non_conv_list: Vec<String> = not_converged
        .iter()
        .map(|(k, o)| {
            format!(
                "- `{k}`: {}{}",
                match o.stopped_at_s {
                    Some(t) => format!(
                        "stopped at the {} s limit at t = {} s, ",
                        num(SOLVE_TIMEOUT_S - 30.0),
                        fmt(Some(t), 1)
                    ),
                    None => String::new(),
                },
                non_converged_note(o)
            )
        })
        .collect();
    let ln2_rows_sub: Vec<f64> = sel(&p3, &is_sub_ln2).iter().map(|r| r.err).collect();
    let rig = &NBS_CHILLDOWN_RIG;
    let nbs_ds = crate::nbs_trace_corpus::nbs_trace_dataset();
    let diag_figs = diag_runs
        .iter()
        .map(|r| r.figure.replace("Fig. ", ""))
        .collect::<Vec<_>>()
        .join(", ");

    let slots: Vec<String> = vec![
        fixed(s3.mae, 1),                                                        // 0
        sp(s3.signed),                                                           // 1
        s3.late.to_string(),                                                     // 2
        fixed(g18.mae, 1),                                                       // 3
        sp(g18.signed),                                                          // 4
        g18.late.to_string(),                                                    // 5
        flagged_abstract,                                                        // 6
        range_pct(&ln2_rows_sub),                                                // 7
        fixed(our(&grid_refs(3)).mae, 1),                                        // 8
        subset30_cases,                                                          // 9
        PRIMARY_N.to_string(),                                                   // 10
        flagged30_note,                                                          // 11
        fixed(s30.mae, 1),                                                       // 12
        fixed(subset_g.mae, 1),                                                  // 13
        num(rig.length_m / 0.3048),                                              // 14
        num(rig.length_m),                                                       // 15
        join(rig.stations.iter().map(|s| format!("{} ft", num(s.x_ft))), ", "),  // 16
        join(rig.stations.iter().map(|s| format!("{} m", fixed(s.x_m, 2))), ", "), // 17
        CI_N.to_string(),                                                        // 18
        fmt(Some(corpus.min_k), 1),                                              // 19
        fmt(Some(corpus.max_k), 1),                                              // 20
        fmt(Some(corpus.mean_k), 1),                                             // 21
        run_init_rows,                                                           // 22
        corpus_traces.to_string(),                                               // 23
        nbs_ds.total_samples.to_string(),                                        // 24
        run_rows,                                                                // 25
        trusted_runs.len().to_string(),                                          // 26
        trusted_traces.to_string(),                                              // 27
        cold_tail_usable.to_string(),                                            // 28
        diag_runs.len().to_string(),                                             // 29
        diag_figs,                                                               // 30
        num(NBS_INLET_RESTRICTION_K),                                            // 31
        join(k_sens.iter().map(|k| num(*k)), " and "),                           // 32
        num(NBS_OUTLET_PRESSURE_PA),                                             // 33
        num(NBS_TIME_STEP_S.ln2),                                                // 34
        num(NBS_TIME_STEP_S.lh2),                                                // 35
        t6_rows,                                                                 // 36
        stat_head.to_string(),                                                   // 37
        group_stat_rows(&p3),                                                    // 38
        if n_flagged > 0 {
            format!("Flagged rows ({}) are excluded\nfrom the second and fourth lines.", flagged_names(&p3).join("; "))
        } else {
            "No row is flagged, so the second and fourth lines equal the first and third.".into()
        },                                                                       // 39
        trend_facts,                                                             // 40
        if failed_list.is_empty() && non_conv_list.is_empty() {
            "All solves of the report converged.".into()
        } else {
            "Solves that failed or did not converge are listed at the end of this section.".into()
        },                                                                       // 41
        fig_link(1, &format!("Predicted against measured station-4 chilldown time for all eighteen Table-6 rows: GFSSP's published predictions and OpenFLUME (N = {CI_N}; the four representative rows also at N = {PRIMARY_N}).")), // 42
        join(GRID_NS.iter(), ", "),                                              // 43
        join(GRID_NS.iter().map(|n| format!("N = {n}")), " | "),                 // 44
        join(GRID_NS.iter().map(|_| "---"), " | "),                              // 45
        grid_table,                                                              // 46
        subset_stat_rows.join("\n"),                                             // 47
        fig_link(2, "Predicted over measured station-4 chilldown time of the four representative cases against the number of axial segments."), // 48
        num(SOLVE_TIMEOUT_S - 30.0),                                             // 49
        dt_head.to_string(),                                                     // 50
        dt_table,                                                                // 51
        fmt(Some(dt_max_resid(CI_N)), 1),                                        // 52
        fmt(Some(dt_max_resid(PRIMARY_N)), 1),                                   // 53
        if dt_failed.is_empty() { String::new() } else { format!("\n\nNot completed or not converged:\n\n{}", join(dt_failed.iter().map(|x| format!("- {x}")), "\n")) }, // 54
        inertia_rows,                                                            // 55
        mach_rows,                                                               // 56
        fixed(noi_s3.mae, 1),                                                    // 57
        fixed(noi_s3x.mae, 1),                                                   // 58
        fixed(p_s3x.mae, 1),                                                     // 59
        range(&inertia_shift3, 1, &signed_sec),                                  // 60
        rows_are(n_flagged_noi),                                                 // 61
        num(k_order[0]),                                                         // 62
        num(k_order[1]),                                                         // 63
        num(k_order[2]),                                                         // 64
        k_rows,                                                                  // 65
        k_spread.join(", "),                                                     // 66
        if n_flagged_nok == 0 && n_flagged == 0 {
            "no row is flagged with or without the restriction".to_string()
        } else {
            format!("{} flagged without the restriction and {} with K = {}", rows_are(n_flagged_nok), n_flagged, num(NBS_INLET_RESTRICTION_K))
        },                                                                       // 67
        if n_flagged_nok > n_flagged {
            ", and the Newton iteration stalls".to_string()
        } else if n_flagged_nok == 0 {
            format!(". With it, no row at N = {CI_N} is flagged")
        } else {
            String::new()
        },                                                                       // 68
        p83_rows,                                                                // 69
        psia(p83_case),                                                          // 70
        pout_rows,                                                               // 71
        num(p83_case.subcooled_at_temperature.as_ref().unwrap().k),              // 72
        fmt(Some(real_fluid("Nitrogen", REFERENCE_BACKEND)?.saturation_pressure(p83_case.subcooled_at_temperature.as_ref().unwrap().k)? / 1000.0), 1), // 73
        pout30,                                                                  // 74
        fig_link(fig_pout, &format!("Subcooled LN₂ at {} psia: station-4 wall temperature at N = {CI_N} and N = {PRIMARY_N} with the outlet at 101.325 kPa (solid) and 83.08 kPa (dashed), no exit restriction, against the digitized trace.", psia(p83_case))), // 75
        data_knee_rows,                                                          // 76
        dk_avail.len().to_string(),                                              // 77
        data_knees.len().to_string(),                                            // 78
        range_pct(&dk_err),                                                      // 79
        knee_sens_table,                                                         // 80
        range(&knee_sens.iter().map(|k| k.shift).collect::<Vec<_>>(), 1, &signed_sec), // 81
        range_pct(&shift_pcts),                                                  // 82
        init_rows,                                                               // 83
        fixed(init_s300.mae, 1),                                                 // 84
        sp(init_s300.signed),                                                    // 85
        range(&init_shift_s, 1, &signed_sec),                                    // 86
        bracket_table,                                                           // 87
        range(&bracket_spread, 1, &|x, _| format!("{} s", fixed(x, 1))),         // 88
        layout_rows,                                                             // 89
        fixed(layout_s3.mae, 1),                                                 // 90
        sp(layout_s3.signed),                                                    // 91
        join(GRID_NS.iter().map(|n| format!("{} at N = {n}", cell(Some(rep_row(*n, reps[1]))))), ", "), // 92
        sp(gfssp_err(reps[1])),                                                  // 93
        diag_rows,                                                               // 94
        fig_link(fig_end, &format!("Subcooled LN₂ at 61.74 psia: station-4 wall temperature of the model at N = {} against the digitized Fig. 13 trace.", join(DIAG_NS.iter(), ", "))), // 95
        diag_prose,                                                              // 96
        join(d_sub_all.iter().map(|c| format!("{} s{} (N = {})", fmt(c.knee, 1), mark_of(&c.o), c.n)), ", "), // 97
        join(d_sat.iter().map(|c| format!("{} s{} (N = {})", fmt(c.knee, 1), mark_of(&c.o), c.n)), ", "), // 98
        join(d_sub.iter().map(|c| format!("{} s (N = {})", fmt(Some(shelf_interval(c)), 1), c.n)), ", "), // 99
        join(d_sat.iter().map(|c| format!("{} s", fmt(Some(shelf_interval(c)), 1))), ", "), // 100
        TRACE_N.to_string(),                                                     // 101
        join(ts_n6.iter().map(pooled_row), "\n"),                                // 102
        trace_station_rows(&ts_n6),                                              // 103
        k_range(&rmse_of(&ts_n6, "saturated")),                                  // 104
        k_range(&rmse_of(&ts_n6, "subcooled")),                                  // 105
        trace_findings(&ts_n6, &format!("N = {TRACE_N}, all trusted runs")),     // 106
        join(
            ts_n6.iter().enumerate().map(|(k, ts)| {
                fig_link(
                    trace_fig0 + k,
                    &format!(
                        "{} of NBS 9264 ({} {}, {} atm): digitized wall temperature (markers) and the OpenFLUME solve (lines, N = {}, Δt = {} s, T₀ = {} K) at the four stations.",
                        ts.run.figure, ser_str(&ts.run.inlet_condition), ser_str(&ts.run.fluid).replace('2', "₂"),
                        num(ts.run.driving_pressure.atm), ts.n, num(ts.o.spec.dt_s), fmt(Some(ts.o.spec.initial_k.unwrap_or(300.0)), 1)
                    ),
                )
            }),
            "\n\n",
        ),                                                                       // 107
        if !failed_list.is_empty() || !non_conv_list.is_empty() {
            format!("### Solves that failed or did not converge\n\n{}\n", failed_list.iter().chain(non_conv_list.iter()).cloned().collect::<Vec<_>>().join("\n"))
        } else {
            String::new()
        },                                                                       // 108
        n_trusted_rows.to_string(),                                              // 109
        (18 - n_trusted_rows).to_string(),                                       // 110
        n_flagged.to_string(),                                                   // 111
        flagged_conclusion,                                                      // 112
        fmt(
            Some(
                r_p3.iter()
                    .filter(|r| !is_sub_ln2(r.p))
                    .filter_map(|r| r.closure_pct)
                    .fold(0.0_f64, |a, c| a.max(c.abs())),
            ),
            1,
        ),                                                                       // 113
    ];
    ctx.write_report("chilldown-report.md", &render(T1, &slots))?;
    let report = std::fs::read_to_string(ctx.opts.out_dir.join("chilldown-report.md"))
        .map_err(|e| Error::Data(e.to_string()))?;
    let mut missing = Vec::new();
    let mut rest = report.as_str();
    while let Some(i) = rest.find("](figures/chilldown/") {
        let tail = &rest[i + 2..];
        let end = tail.find(')').unwrap_or(0);
        let f = &tail[..end];
        if !ctx.opts.out_dir.join(f).exists() {
            missing.push(f.to_string());
        }
        rest = &tail[end..];
    }
    if !missing.is_empty() {
        return Err(Error::Data(format!(
            "MISSING FIGURES: {}",
            missing.join(", ")
        )));
    }
    Ok(())
}
