//! Liquid-hydrogen tank self-pressurization report
//! (`scripts/tank-pressurization-validation-report.ts`): Hasan, Lin & Van
//! Dresar (NASA TM-103804, 1991) against the lumped real-fluid tank.

use super::charts::{BarChart, BarSeries, colors as C};
use super::jsfmt::{exponential, fixed, num};
use super::{Ctx, join, max_of, min_of, pct, render, solve_transient};
use crate::error::Result;
use crate::tank_self_pressurization::{HASAN_TANK, hasan_cases, hasan_wall_area, solve_hasan};

const T0: &str = include_str!("templates/tank-pressurization-validation-report/t0.tmpl");

fn kpa_hr(pa_per_s: f64) -> f64 {
    (pa_per_s * 3600.0) / 1000.0
}

pub fn generate(ctx: &Ctx) -> Result<()> {
    ctx.log("Generating tank self-pressurization report…");
    let w = hasan_wall_area();
    let (area, scale) = (w.area, w.scale);
    let mut results = Vec::new();
    for c in hasan_cases()? {
        results.push(solve_hasan(&solve_transient, &c)?);
    }
    for r in &results {
        ctx.log(format!(
            "  q = {} W/m²: model {} kPa/h, analytic {}, paper {}, measured {}",
            num(r.case.heat_flux),
            fixed(kpa_hr(r.model), 3),
            fixed(kpa_hr(r.analytic), 3),
            fixed(kpa_hr(r.case.paper_homogeneous), 3),
            fixed(kpa_hr(r.case.measured_steady_boiloff), 3)
        ));
    }

    let fig_file = "fig01-rise-rates.svg";
    let fig = BarChart {
        headroom: Some(1.35),
        ..BarChart::new(
            "K-Site LH₂ tank: self-pressurization rate",
            "Wall heat flux",
            "Pressure rise rate [kPa/h]",
            results
                .iter()
                .map(|r| format!("{} W/m²", num(r.case.heat_flux)))
                .collect(),
            vec![
                BarSeries {
                    label: "Measured (steady boil-off start)".into(),
                    values: results
                        .iter()
                        .map(|r| kpa_hr(r.case.measured_steady_boiloff))
                        .collect(),
                    color: C::REF,
                },
                BarSeries {
                    label: "Homogeneous model (Hasan et al.)".into(),
                    values: results
                        .iter()
                        .map(|r| kpa_hr(r.case.paper_homogeneous))
                        .collect(),
                    color: C::ORANGE,
                },
                BarSeries {
                    label: "OpenFLUME lumped tank".into(),
                    values: results.iter().map(|r| kpa_hr(r.model)).collect(),
                    color: C::BLUE,
                },
            ],
        )
    };
    ctx.write_figure("tank-self-pressurization", fig_file, &fig.render())?;

    let rows = join(
        results.iter().map(|r| {
            let c = &r.case;
            format!(
                "| {} | {}–{} | {} | {} | {} | {} | {} | {} |",
                num(c.heat_flux),
                fixed(c.p_low / 1e3, 0),
                fixed(c.p_high / 1e3, 0),
                fixed(kpa_hr(c.measured_steady_boiloff), 3),
                match c.measured_isothermal {
                    None => "—".to_string(),
                    Some(v) => fixed(kpa_hr(v), 3),
                },
                fixed(kpa_hr(c.paper_homogeneous), 3),
                fixed(kpa_hr(r.analytic), 3),
                fixed(kpa_hr(r.model), 3),
                fixed(c.measured_steady_boiloff / r.model, 2),
            )
        }),
        "\n",
    );
    let vs_analytic: Vec<f64> = results
        .iter()
        .map(|r| (r.model / r.analytic - 1.0).abs())
        .collect();
    let vs_paper: Vec<f64> = results
        .iter()
        .map(|r| r.model / r.case.paper_homogeneous - 1.0)
        .collect();
    let meas_ratio: Vec<f64> = results
        .iter()
        .map(|r| r.case.measured_steady_boiloff / r.model)
        .collect();
    let all_converged = results.iter().all(|r| r.converged);
    let max_leak = max_of(&results.iter().map(|r| r.valve_leak).collect::<Vec<_>>());

    let max_vs_analytic = fixed(100.0 * max_of(&vs_analytic), 2);
    let slots = vec![
        max_vs_analytic,
        pct(min_of(&vs_paper), 1),
        pct(max_of(&vs_paper), 1),
        join(meas_ratio.iter().map(|x| fixed(*x, 2)), ", "),
        num(HASAN_TANK.volume),
        num(HASAN_TANK.major_diameter),
        num(HASAN_TANK.axis_ratio),
        fixed(100.0 * HASAN_TANK.liquid_volume_fraction, 1),
        fixed(area, 2),
        fixed(scale, 4),
        exponential(max_leak, 1),
        if all_converged {
            "All three solves converged.".into()
        } else {
            "Not all solves converged.".into()
        },
        rows,
        fig_file.into(),
        fixed(meas_ratio[0], 2),
        fixed(meas_ratio[meas_ratio.len() - 1], 2),
    ];
    ctx.write_report(
        "tank-self-pressurization-report.md",
        &render(T0, &slots),
    )
}
