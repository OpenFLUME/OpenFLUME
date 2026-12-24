//! Mixture-tank verification report: helium pressurization of a He–N₂
//! ullage that expels a liquid across a massless diaphragm, against an RK4
//! integration of the lumped ODE on the same Dalton model
//! (`crate::mixture_tank`).

use openflume_core::math::DetMath;

use super::charts::{ChartStyle, LineChart, MarkerShape, Series, colors as C};
use super::jsfmt::{exponential, fixed, num};
use super::{Ctx, join, max_of, render};
use crate::error::Result;
use crate::mixture_tank::{
    DIAPHRAGM_CASE, UllageTrace, diaphragm_reference, solve_diaphragm, trace_errors,
};

const T0: &str = include_str!("templates/mixture-tank-validation-report/t0.tmpl");

/// The working step \[s\] and the halved and doubled steps of the order
/// study.
const STEPS: [f64; 4] = [0.04, 0.02, 0.01, 0.005];
const WORKING_DT: f64 = 0.01;
/// The RK4 step \[s\]: halving it changes the reference by < 2e-13
/// relative.
const REFERENCE_DT: f64 = 1e-3;
/// The pass bar at the working step: relative, the tank-transient report's
/// class (design §1.8).
const BAR: f64 = 1e-3;

fn pts(tr: &UllageTrace, v: &[f64], every: usize) -> Vec<(f64, f64)> {
    tr.times
        .iter()
        .zip(v)
        .enumerate()
        .filter(|(i, _)| i % every == 0)
        .map(|(_, (t, y))| (*t, *y))
        .collect()
}

pub fn generate(ctx: &Ctx) -> Result<()> {
    ctx.log("Generating mixture tank report…");
    let c = DIAPHRAGM_CASE;
    let reference = diaphragm_reference(&c, REFERENCE_DT)?;
    let coarse_ref = diaphragm_reference(&c, 2.0 * REFERENCE_DT)?;
    let ref_conv = max_of(&trace_errors(&coarse_ref, &reference)?);
    let mut runs = Vec::new();
    for dt in STEPS {
        let tr = solve_diaphragm(&|cfg| ctx.solve_transient(cfg), &c, dt)?;
        let err = trace_errors(&tr, &reference)?;
        ctx.log(format!(
            "  dt = {} s: P {}, T {}, V {}, Y {}, ṁ {}",
            num(dt),
            exponential(err[0], 2),
            exponential(err[1], 2),
            exponential(err[2], 2),
            exponential(err[3], 2),
            exponential(err[4], 2)
        ));
        runs.push((dt, tr, err));
    }
    let working = runs
        .iter()
        .find(|(dt, ..)| *dt == WORKING_DT)
        .expect("the working step is one of STEPS");
    let worst = max_of(&working.2);
    let orders: Vec<f64> = runs
        .windows(2)
        .map(|w| (w[0].2[0] / w[1].2[0]).dlog2())
        .collect();

    let rows = join(
        runs.iter().map(|(dt, _, e)| {
            format!(
                "| {} | {} | {} | {} | {} | {} |",
                num(*dt),
                exponential(e[0], 2),
                exponential(e[1], 2),
                exponential(e[2], 2),
                exponential(e[3], 1),
                exponential(e[4], 2)
            )
        }),
        "\n",
    );

    let tr = &working.1;
    let every = 50;
    let ref_every = 10;
    let bar = |v: &[f64]| v.iter().map(|p| p / 1e5).collect::<Vec<_>>();
    let fig_p = "fig01-pressure.svg";
    ctx.write_figure(
        "mixture-tank",
        fig_p,
        &LineChart::new(
            "Diaphragm ullage: pressure",
            "Time t [s]",
            "Ullage pressure [bar]",
            vec![
                Series::line(
                    "Lumped ODE (RK4)",
                    pts(&reference, &bar(&reference.pressure), ref_every),
                    C::REF,
                ),
                Series::markers(
                    "OpenFLUME, dt = 0.01 s",
                    pts(tr, &bar(&tr.pressure), every),
                    C::BLUE,
                )
                .marker(MarkerShape::Circle),
            ],
        )
        .style(ChartStyle::Local)
        .render(),
    )?;
    let fig_t = "fig02-temperature.svg";
    ctx.write_figure(
        "mixture-tank",
        fig_t,
        &LineChart::new(
            "Diaphragm ullage: temperature",
            "Time t [s]",
            "Ullage temperature [K]",
            vec![
                Series::line(
                    "Lumped ODE (RK4)",
                    pts(&reference, &reference.temperature, ref_every),
                    C::REF,
                ),
                Series::markers(
                    "OpenFLUME, dt = 0.01 s",
                    pts(tr, &tr.temperature, every),
                    C::BLUE,
                )
                .marker(MarkerShape::Circle),
            ],
        )
        .style(ChartStyle::Local)
        .render(),
    )?;

    let n = reference.times.len() - 1;
    let slots = vec![
        exponential(worst, 1),
        exponential(BAR, 0),
        fixed(c.p0 / 1e5, 0),
        num(c.t0),
        num(c.y_he0),
        num(c.v_ullage * 1e3),
        num(c.mdot_in * 1e3),
        fixed(c.p_bottle / 1e5, 0),
        num(c.area),
        num(c.collapse_dp / 1e3),
        num(c.v_liquid * 1e3),
        num(c.rho_liquid),
        exponential(c.cd_a, 0),
        fixed(c.p_back / 1e5, 0),
        num(c.end_time),
        num(REFERENCE_DT),
        exponential(ref_conv, 0),
        fixed(reference.pressure[n] / 1e5, 2),
        fixed(reference.temperature[n], 2),
        fixed(reference.volume[n] * 1e3, 3),
        fixed(reference.y_he[n], 4),
        rows,
        join(orders.iter().map(|o| fixed(*o, 2)), ", "),
        num(WORKING_DT),
        if worst < BAR {
            "passes".into()
        } else {
            "fails".into()
        },
        fig_p.into(),
        fig_t.into(),
    ];
    ctx.write_report("mixture-tank-report.md", &render(T0, &slots))
}
