//! SP-125 A-1 stage engine balance report (`scripts/engine-balance-report.ts`);
//! the comparison choices are fixed in `docs/validation/engine-balance-protocol.md`.

use super::charts::{BarChart, BarSeries, Legend, LineChart, MarkerShape, Series, colors as C};
use super::jsfmt::{exponential, fixed};
use super::{Ctx, join, max_of, render, solve_steady};
use crate::a1_engine::{
    A1, A1Balance, A1Options, BOOK, FT, FreeParameter, LB, a1_metrics, balance_a1, solve_a1,
    turbine_power_hp,
};
use crate::error::Result;

const T0: &str = include_str!("templates/engine-balance-report/t0.tmpl");

fn f(x: f64, d: usize) -> String {
    fixed(x, d)
}
fn pct(model: f64, book: f64, d: usize) -> String {
    let v = 100.0 * (model / book - 1.0);
    format!("{}{}", if v >= 0.0 { "+" } else { "" }, fixed(v, d))
}
fn sci(x: f64) -> String {
    exponential(x, 1)
}

#[derive(Clone)]
struct Row {
    name: String,
    unit: String,
    book: f64,
    base: f64,
    bal: f64,
    tol_pct: f64,
    basis: String,
    digits: usize,
}

fn row(
    name: &str,
    unit: &str,
    book: f64,
    base: f64,
    bal: f64,
    tol: f64,
    basis: &str,
    digits: usize,
) -> Row {
    Row {
        name: name.into(),
        unit: unit.into(),
        book,
        base,
        bal,
        tol_pct: tol,
        basis: basis.into(),
        digits,
    }
}

fn table(list: &[Row], with_tol: bool) -> String {
    let head = if with_tol {
        "| Quantity | Unit | Book | At 7000 rpm | % | Balanced | % | Expected tolerance % | Within | Basis |\n| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |"
    } else {
        "| Quantity | Unit | Book | At 7000 rpm | % | Balanced | % | Basis |\n| --- | --- | --- | --- | --- | --- | --- | --- |"
    };
    let body: Vec<String> = list
        .iter()
        .map(|r| {
            let d = r.digits;
            let pb = 100.0 * (r.base / r.book - 1.0).abs();
            let pl = 100.0 * (r.bal / r.book - 1.0).abs();
            let within = if pl <= r.tol_pct && pb <= r.tol_pct {
                "yes"
            } else {
                "no"
            };
            let common = format!(
                "| {} | {} | {} | {} | {} | {} | {} |",
                r.name,
                r.unit,
                f(r.book, d),
                f(r.base, d),
                pct(r.base, r.book, 2),
                f(r.bal, d),
                pct(r.bal, r.book, 2)
            );
            if with_tol {
                format!(
                    "{common} {} | {within} | {} |",
                    super::jsfmt::num(r.tol_pct),
                    r.basis
                )
            } else {
                format!("{common} {} |", r.basis)
            }
        })
        .collect();
    format!("{head}\n{}", body.join("\n"))
}

fn hist_table(h: &A1Balance, x_name: &str) -> String {
    format!(
        "| Iteration | {x_name} | Residual [bhp] |\n| --- | --- | --- |\n{}",
        join(
            h.history.iter().enumerate().map(|(i, e)| format!(
                "| {i} | {} | {} |",
                f(e.x, 6),
                f(e.residual_hp, 3)
            )),
            "\n"
        )
    )
}

pub fn generate(ctx: &Ctx) -> Result<()> {
    let solver = |c: &openflume_core::schema::NetworkConfig| solve_steady(c);
    let opt0 = A1Options::default();
    ctx.log("Baseline solve at 7000 rpm...");
    let base_pt = solve_a1(&solver, &opt0)?;
    let base = a1_metrics(&base_pt)?;
    ctx.log("Balance on shaft speed...");
    let bal = balance_a1(&solver, FreeParameter::Speed, &opt0)?;
    let bal_m = &bal.metrics;
    ctx.log("Cross-check balance on the gas generator orifice scale...");
    let alt = balance_a1(&solver, FreeParameter::GgOrificeScale, &opt0)?;
    let alt_m = &alt.metrics;
    ctx.log("Sensitivities...");
    let sens_cases: Vec<(&str, A1Options)> = vec![
        (
            "Pump shut-off ratio 1.1",
            A1Options {
                shutoff: Some(1.1),
                ..opt0
            },
        ),
        (
            "Pump shut-off ratio 1.3",
            A1Options {
                shutoff: Some(1.3),
                ..opt0
            },
        ),
        (
            "Turbine R from cp and gamma (56.0 against the printed 53.6)",
            A1Options {
                turbine_r: Some((A1.turbine_cp * (A1.turbine_gamma - 1.0)) / A1.turbine_gamma),
                ..opt0
            },
        ),
        (
            "Combustor drop scaled with the gas generator flow squared",
            A1Options {
                scale_combustor_drop: Some(true),
                ..opt0
            },
        ),
    ];
    let mut sens: Vec<(&str, A1Balance)> = Vec::new();
    for (label, o) in &sens_cases {
        sens.push((label, balance_a1(&solver, FreeParameter::Speed, o)?));
    }

    // Book internal consistency (arithmetic on the printed values)
    let rho_lox_ft = 71.38;
    let rho_fuel_ft = 50.45;
    let budgets = (
        1505.0 - 25.0 - 35.0 - 150.0 - 200.0,
        1720.0 - 10.0 - 15.0 - 110.0 - 290.0 - 200.0,
        1505.0 - 25.0 - 25.0 - 615.0 - 10.0 - 120.0,
        1720.0 - 25.0 - 25.0 - 800.0 - 20.0 - 140.0,
    );
    let head_lox_from_p = ((1505.0 - 55.0) * 144.0) / rho_lox_ft;
    let head_fuel_from_p = ((1720.0 - 45.0) * 144.0) / rho_fuel_ft;
    let hp_lox_from_p = ((1971.0 / rho_lox_ft) * (1505.0 - 55.0) * 144.0) / 550.0 / A1.eta_lox_pump;
    let hp_fuel_from_p =
        ((892.0 / rho_fuel_ft) * (1720.0 - 45.0) * 144.0) / 550.0 / A1.eta_fuel_pump;
    let turb_hp_book = turbine_power_hp(92.0 * LB, 640.0 / 27.0, None);
    let turb_hp_torque = (BOOK.torque * 2.0 * std::f64::consts::PI * 7000.0) / 33000.0;
    let cp_from_r = ((1.124 / 0.124) * 53.6) / 778.17;
    let r_from_cp = (0.653 * 0.124 * 778.17) / 1.124;

    // Comparison tables
    let mut rows: Vec<Row> = Vec::new();
    let solved = "solved";
    let sized = "sized, shifted by the solve";
    rows.push(row(
        "Chamber oxidizer flow",
        "lb/s",
        BOOK.mdot_ox,
        base.mdot_ox,
        bal_m.mdot_ox,
        2.0,
        solved,
        1,
    ));
    rows.push(row(
        "Chamber fuel flow",
        "lb/s",
        BOOK.mdot_fuel,
        base.mdot_fuel,
        bal_m.mdot_fuel,
        2.0,
        solved,
        1,
    ));
    rows.push(row(
        "Chamber O/F",
        "",
        BOOK.of,
        base.of,
        bal_m.of,
        2.0,
        solved,
        3,
    ));
    rows.push(row(
        "Gas generator oxidizer flow",
        "lb/s",
        BOOK.gg_ox,
        base.gg_ox,
        bal_m.gg_ox,
        2.0,
        sized,
        2,
    ));
    rows.push(row(
        "Gas generator fuel flow",
        "lb/s",
        BOOK.gg_fuel,
        base.gg_fuel,
        bal_m.gg_fuel,
        2.0,
        sized,
        2,
    ));
    rows.push(row(
        "Gas generator O/F",
        "",
        BOOK.gg_of,
        base.gg_of,
        bal_m.gg_of,
        2.0,
        sized,
        3,
    ));
    rows.push(row(
        "Turbine flow",
        "lb/s",
        BOOK.turbine_mdot,
        base.turbine_mdot,
        bal_m.turbine_mdot,
        2.0,
        sized,
        2,
    ));
    rows.push(row(
        "LOX pump flow",
        "lb/s",
        BOOK.lox_pump_mdot,
        base.lox_pump_mdot,
        bal_m.lox_pump_mdot,
        2.0,
        solved,
        1,
    ));
    rows.push(row(
        "Fuel pump flow",
        "lb/s",
        BOOK.fuel_pump_mdot,
        base.fuel_pump_mdot,
        bal_m.fuel_pump_mdot,
        2.0,
        solved,
        1,
    ));

    let mut stations: Vec<Row> = Vec::new();
    let mut add_st = |name: &str, book: f64, b: f64, l: f64| {
        stations.push(Row {
            name: name.into(),
            unit: "psia".into(),
            book,
            base: b,
            bal: l,
            tol_pct: 1.0,
            basis: "solved".into(),
            digits: 1,
        })
    };
    let (bl, bf) = (&base.lox, &base.fuel);
    let (ml, mf) = (&bal_m.lox, &bal_m.fuel);
    add_st("LOX pump discharge", 1505.0, bl["pump"], ml["pump"]);
    add_st("LOX after line", 1480.0, bl["line"], ml["line"]);
    add_st("LOX after main valve", 1445.0, bl["valve"], ml["valve"]);
    add_st("LOX after torus dome", 1295.0, bl["dome"], ml["dome"]);
    add_st("Fuel pump discharge", 1720.0, bf["pump"], mf["pump"]);
    add_st("Fuel after line", 1710.0, bf["line"], mf["line"]);
    add_st("Fuel after main valve", 1695.0, bf["valve"], mf["valve"]);
    add_st(
        "Fuel after calibration orifice",
        1585.0,
        bf["calibration"],
        mf["calibration"],
    );
    add_st(
        "Fuel after jacket and manifold",
        1295.0,
        bf["jacket"],
        mf["jacket"],
    );
    add_st(
        "Injector end (both sides)",
        BOOK.injector_end,
        base.injector_end,
        bal_m.injector_end,
    );
    add_st(
        "Gas generator injector end",
        BOOK.gg_injector_end,
        base.gg_injector_end,
        bal_m.gg_injector_end,
    );
    add_st(
        "Turbine inlet",
        BOOK.turbine_inlet,
        base.turbine_inlet,
        bal_m.turbine_inlet,
    );

    let chamber = vec![
        row(
            "Nozzle stagnation pressure Pc",
            "psia",
            BOOK.pc,
            base.pc,
            bal_m.pc,
            3.0,
            "solved (CEA table)",
            1,
        ),
        row(
            "c*",
            "ft/s",
            BOOK.cstar,
            base.cstar,
            bal_m.cstar,
            3.0,
            "solved (CEA table)",
            0,
        ),
        row(
            "Turbine pressure ratio",
            "",
            BOOK.turbine_pr,
            base.turbine_pr,
            bal_m.turbine_pr,
            2.0,
            "post-processed",
            2,
        ),
        row(
            "LOX pump head",
            "ft",
            BOOK.lox_head,
            base.lox_head,
            bal_m.lox_head,
            3.0,
            "post-processed",
            0,
        ),
        row(
            "Fuel pump head",
            "ft",
            BOOK.fuel_head,
            base.fuel_head,
            bal_m.fuel_head,
            3.0,
            "post-processed",
            0,
        ),
    ];
    let power = vec![
        row(
            "LOX pump power",
            "bhp",
            BOOK.lox_hp,
            base.lox_hp,
            bal_m.lox_hp,
            3.0,
            "post-processed",
            0,
        ),
        row(
            "Fuel pump power",
            "bhp",
            BOOK.fuel_hp,
            base.fuel_hp,
            bal_m.fuel_hp,
            3.0,
            "post-processed",
            0,
        ),
        row(
            "Auxiliary drive",
            "bhp",
            BOOK.aux_hp,
            A1.aux_hp,
            A1.aux_hp,
            3.0,
            "imposed",
            0,
        ),
        row(
            "Turbine power",
            "bhp",
            BOOK.turbine_hp,
            base.turbine_hp,
            bal_m.turbine_hp,
            5.0,
            "post-processed",
            0,
        ),
        row(
            "Turbine torque",
            "ft lbf",
            BOOK.torque,
            base.torque,
            bal_m.torque,
            5.0,
            "post-processed",
            0,
        ),
        row(
            "Shaft speed",
            "rpm",
            BOOK.rpm,
            base.rpm,
            bal_m.rpm,
            3.0,
            "free parameter, solved by the outer balance",
            0,
        ),
    ];

    // Figures
    let power_fig = BarChart {
        headroom: Some(1.3),
        ..BarChart::new(
            "Power balance, book and model",
            "Shaft power item",
            "Shaft power [bhp]",
            [
                "Fuel pump",
                "LOX pump",
                "Auxiliary",
                "Pumps + aux",
                "Turbine",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect(),
            vec![
                BarSeries {
                    label: "SP-125 Table 3-2".into(),
                    values: vec![
                        BOOK.fuel_hp,
                        BOOK.lox_hp,
                        BOOK.aux_hp,
                        BOOK.fuel_hp + BOOK.lox_hp + BOOK.aux_hp,
                        BOOK.turbine_hp,
                    ],
                    color: C::REF,
                },
                BarSeries {
                    label: "Model at 7000 rpm".into(),
                    values: vec![
                        base.fuel_hp,
                        base.lox_hp,
                        A1.aux_hp,
                        base.fuel_hp + base.lox_hp + A1.aux_hp,
                        base.turbine_hp,
                    ],
                    color: C::BLUE,
                },
                BarSeries {
                    label: "Model balanced".into(),
                    values: vec![
                        bal_m.fuel_hp,
                        bal_m.lox_hp,
                        A1.aux_hp,
                        bal_m.fuel_hp + bal_m.lox_hp + A1.aux_hp,
                        bal_m.turbine_hp,
                    ],
                    color: C::RED,
                },
            ],
        )
    };
    ctx.write_figure(
        "engine-balance",
        "fig02-power-balance.svg",
        &power_fig.render(),
    )?;

    let idx = |ps: &[f64]| -> Vec<(f64, f64)> {
        ps.iter().enumerate().map(|(i, p)| (i as f64, *p)).collect()
    };
    let pressure_fig = LineChart::new(
        "Pressure budget from pump discharge to injector end",
        "Station along the feed line (0 is the pump discharge)",
        "Pressure [psia]",
        vec![
            Series::line(
                "LOX, book",
                idx(&[1505.0, 1480.0, 1445.0, 1295.0, 1095.0]),
                C::REF,
            ),
            Series::markers(
                "LOX, model at 7000 rpm",
                idx(&[
                    bl["pump"],
                    bl["line"],
                    bl["valve"],
                    bl["dome"],
                    bl["injector"],
                ]),
                C::BLUE,
            )
            .marker(MarkerShape::Circle),
            Series::line(
                "Fuel, book",
                idx(&[1720.0, 1710.0, 1695.0, 1585.0, 1295.0, 1095.0]),
                C::GREY,
            )
            .dash("5 3"),
            Series::markers(
                "Fuel, model at 7000 rpm",
                idx(&[
                    bf["pump"],
                    bf["line"],
                    bf["valve"],
                    bf["calibration"],
                    bf["jacket"],
                    bf["injector"],
                ]),
                C::RED,
            )
            .marker(MarkerShape::Square),
        ],
    )
    .legend(Legend::BottomLeft);
    ctx.write_figure(
        "engine-balance",
        "fig01-pressure-budget.svg",
        &pressure_fig.render(),
    )?;

    // Helpers for prose
    let scored: Vec<&Row> = rows
        .iter()
        .chain(&stations)
        .chain(&chamber)
        .chain(&power)
        .filter(|r| r.basis != "imposed")
        .collect();
    let out_base: Vec<&&Row> = scored
        .iter()
        .filter(|r| 100.0 * (r.base / r.book - 1.0).abs() > r.tol_pct)
        .collect();
    let out_bal: Vec<&&Row> = scored
        .iter()
        .filter(|r| 100.0 * (r.bal / r.book - 1.0).abs() > r.tol_pct)
        .collect();
    let names = |l: &[&&Row]| join(l.iter().map(|r| r.name.to_lowercase()), ", ");
    let outside_text = if out_base.is_empty() && out_bal.is_empty() {
        "Every compared quantity is inside its expected tolerance.".to_string()
    } else {
        format!(
            "At 7000 rpm {} compared {} outside the tolerance set in the protocol{}. At the balanced shaft speed {} {} outside it{}. They are discussed below and nothing was adjusted.",
            out_base.len(),
            if out_base.len() == 1 {
                "quantity is"
            } else {
                "quantities are"
            },
            if out_base.is_empty() {
                String::new()
            } else {
                format!(" ({})", names(&out_base))
            },
            out_bal.len(),
            if out_bal.len() == 1 { "is" } else { "are" },
            if out_bal.is_empty() {
                String::new()
            } else {
                format!(" ({})", names(&out_bal))
            },
        )
    };

    let cstar_ideal_ft = base.ox_star.cstar_cea / FT;
    let cstar_book_ideal = BOOK.cstar / A1.cstar_eff;
    let total_flow_book = BOOK.mdot_ox + BOOK.mdot_fuel;

    let sens_table = format!(
        "| Case | Shaft speed [rpm] | Turbine power [bhp] | Pc [psia] | Residual at 7000 rpm [bhp] |\n| --- | --- | --- | --- | --- |\n{}",
        join(
            std::iter::once(("Baseline (shut-off ratio 1.2)", &bal))
                .chain(sens.iter().map(|(l, b)| (*l, b)))
                .map(|(label, b)| {
                    let m = &b.metrics;
                    let r0 = b.history[0].residual_hp;
                    format!(
                        "| {label} | {} | {} | {} | {} |",
                        f(m.rpm, 0),
                        f(m.turbine_hp, 0),
                        f(m.pc, 1),
                        f(r0, 1)
                    )
                }),
            "\n"
        )
    );
    let inner_solve_count = bal.solves
        + alt.solves
        + sens.iter().map(|(_, b)| b.solves).sum::<usize>()
        + base_pt.inner_solves;

    let n_nodes = base_pt.result.nodes.len();
    let n_branches = base_pt.result.branches.len();
    let sens_rpm_spread = max_of(
        &sens[..2]
            .iter()
            .map(|(_, s)| (s.metrics.rpm - bal_m.rpm).abs())
            .collect::<Vec<_>>(),
    );

    let slots: Vec<String> = vec![
        f(base.turbine_hp, 0),                                          // 0
        f(base.lox_hp + base.fuel_hp + A1.aux_hp, 0),                   // 1
        f(base.residual_hp, 0),                                         // 2
        f(100.0 * base.residual_fraction, 2),                           // 3
        sci(bal_m.residual_fraction.abs()),                             // 4
        f(bal_m.rpm, 0),                                                // 5
        pct(bal_m.rpm, BOOK.rpm, 2),                                    // 6
        f(base.pc, 1),                                                  // 7
        pct(base.pc, BOOK.pc, 2),                                       // 8
        f(base.cstar, 0),                                               // 9
        pct(base.cstar, BOOK.cstar, 2),                                 // 10
        pct(cstar_ideal_ft, cstar_book_ideal, 2),                       // 11
        outside_text,                                                   // 12
        super::jsfmt::num(budgets.0),                                   // 13
        super::jsfmt::num(budgets.1),                                   // 14
        super::jsfmt::num(budgets.2),                                   // 15
        super::jsfmt::num(budgets.3),                                   // 16
        n_nodes.to_string(),                                            // 17
        n_branches.to_string(),                                         // 18
        base_pt.inner_solves.to_string(),                               // 19
        sci(base_pt.inner_residual.abs()),                              // 20
        f(head_lox_from_p, 0),                                          // 21
        pct(head_lox_from_p, 2930.0, 2),                                // 22
        f(head_fuel_from_p, 0),                                         // 23
        pct(head_fuel_from_p, 4790.0, 2),                               // 24
        f(hp_lox_from_p, 0),                                            // 25
        pct(hp_lox_from_p, 14850.0, 2),                                 // 26
        f(hp_fuel_from_p, 0),                                           // 27
        pct(hp_fuel_from_p, 11790.0, 2),                                // 28
        f(turb_hp_book, 0),                                             // 29
        pct(turb_hp_book, 27140.0, 2),                                  // 30
        f(turb_hp_torque, 0),                                           // 31
        pct(turb_hp_torque, 27140.0, 2),                                // 32
        f(1941.0 + 26.7 + 3.0, 1),                                      // 33
        pct(1941.0 + 26.7 + 3.0, 1971.0, 2),                            // 34
        f(827.0 + 65.3, 1),                                             // 35
        pct(827.0 + 65.3, 892.0, 2),                                    // 36
        f(26.7 / 65.3, 3),                                              // 37
        pct(26.7 / 65.3, 0.408, 2),                                     // 38
        f(cp_from_r, 3),                                                // 39
        pct(cp_from_r, 0.653, 2),                                       // 40
        f(r_from_cp, 1),                                                // 41
        pct(r_from_cp, 53.6, 2),                                        // 42
        table(&rows, true),                                             // 43
        table(&stations, true),                                         // 44
        table(&chamber, true),                                          // 45
        f(cstar_ideal_ft, 0),                                           // 46
        f(cstar_book_ideal, 0),                                         // 47
        f((1000.0 * 487.0 * 32.174) / total_flow_book, 0),              // 48
        f(base.ox_star.gamma, 3),                                       // 49
        f(base.ox_star.t0, 0),                                          // 50
        table(&power, true),                                            // 51
        f(base.residual_hp, 1),                                         // 52
        pct(base.turbine_hp, BOOK.turbine_hp, 2),                       // 53
        pct(base.lox_hp + base.fuel_hp, BOOK.lox_hp + BOOK.fuel_hp, 2), // 54
        f(
            (100.0 * (base.lox_pump_mdot / BOOK.lox_pump_mdot - 1.0)).abs(),
            2,
        ), // 55
        f(
            (100.0 * (base.fuel_pump_mdot / BOOK.fuel_pump_mdot - 1.0)).abs(),
            2,
        ), // 56
        pct(base.turbine_mdot, BOOK.turbine_mdot, 2),                   // 57
        bal.iterations.to_string(),                                     // 58
        bal.solves.to_string(),                                         // 59
        hist_table(&bal, "Speed over design"),                          // 60
        f(bal_m.rpm, 1),                                                // 61
        f(bal_m.turbine_hp, 0),                                         // 62
        pct(bal_m.turbine_hp, BOOK.turbine_hp, 2),                      // 63
        sci(bal_m.residual_hp),                                         // 64
        hist_table(&alt, "Orifice scale"),                              // 65
        f(alt.value, 5),                                                // 66
        f(alt_m.turbine_hp, 0),                                         // 67
        f(alt_m.turbine_mdot, 2),                                       // 68
        f(alt_m.gg_injector_end, 1),                                    // 69
        f(alt_m.pc, 1),                                                 // 70
        f((bal_m.turbine_hp - alt_m.turbine_hp).abs(), 0),              // 71
        f((bal_m.pc - alt_m.pc).abs(), 1),                              // 72
        sens_table,                                                     // 73
        f(sens_rpm_spread, 1),                                          // 74
        f(base.injector_end, 1),                                        // 75
        pct(base.injector_end, BOOK.injector_end, 2),                   // 76
        pct(bl["pump"], 1505.0, 2),                                     // 77
        f(2.0 * 100.0 * (bal_m.rpm / BOOK.rpm - 1.0), 2),               // 78
        f((100.0 * (base.mdot_ox / BOOK.mdot_ox - 1.0)).abs(), 2),      // 79
        f(base.of, 3),                                                  // 80
        pct(base.gg_injector_end, BOOK.gg_injector_end, 2),             // 81
        pct(base.lox_hp, BOOK.lox_hp, 2),                               // 82
        pct(base.fuel_hp, BOOK.fuel_hp, 2),                             // 83
        pct(cp_from_r, 0.653, 1),                                       // 84
        inner_solve_count.to_string(),                                  // 85
    ];
    ctx.write_report("engine-balance-report.md", &render(T0, &slots))
}
