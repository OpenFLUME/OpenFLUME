//! Choked cryogenic flow and cavitating-venturi validation report
//! (`scripts/choked-flow-validation-report.ts`): Simoneau & Hendricks
//! nozzles and orifice (NASA TP-1484, TM X-71760) and Hord's LH₂ venturi
//! (NASA CR-2054).

use std::collections::HashMap;

use openflume_core::components::{expansibility_y, orifice_kappa};
use openflume_core::fluids::{FluidModel, RealFluid, RealFluidApi};

use super::charts::{Legend, LineChart, MarkerShape, Series, colors as C};
use super::jsfmt::{fixed, num};
use super::{Ctx, join, max_of, min_of, render, solve_steady};
use crate::cavitation_hord::{evaluate_hord, hord_runs};
use crate::choked_flow::*;
use crate::error::Result;

const T0: &str = include_str!("templates/choked-flow-validation-report/t0.tmpl");

fn pct(x: f64, d: usize) -> String {
    super::pct(x, d)
}
fn f3(x: f64) -> String {
    fixed(x, 3)
}

fn reason_key(s: &str) -> String {
    if s.starts_with("row flagged") {
        return "row flagged by the digitizer (fit failed / fields blank in report)".into();
    }
    // /flagged (ocr|fused|unparsed|ditto|ditto_arrow|dash)/
    for w in ["ocr", "fused", "unparsed", "ditto", "ditto_arrow", "dash"] {
        if s.contains(&format!("flagged {w}")) {
            return "T0, P0 or G flagged OCR-uncertain, fused, unparsed or ditto".into();
        }
    }
    if s.contains("flagged missing") || s.contains("blank") {
        return "T0, P0, G (or Pb, T_b) blank".into();
    }
    if s.starts_with("tabulated Psat") {
        return "tabulated P_v(T0) disagrees with CoolProp by > 5 %".into();
    }
    if s.starts_with("Tb ") {
        return "back temperature ≠ T_sat(P_b) ± 1.5 K (column shift)".into();
    }
    if s.starts_with("tabulated Cd") {
        return "tabulated C_d ≠ G/√(2ρ0(P0 − P_b)) ± 3 %".into();
    }
    s.to_string()
}

fn exclusion_table(rows: &[&ChokedFlowPoint]) -> String {
    let mut order: Vec<String> = Vec::new();
    let mut counts: HashMap<String, usize> = HashMap::new();
    for p in rows {
        if p.usable {
            continue;
        }
        let k = reason_key(&p.excluded[0]);
        if !counts.contains_key(&k) {
            order.push(k.clone());
        }
        *counts.entry(k).or_insert(0) += 1;
    }
    let mut entries: Vec<(String, usize)> = order.into_iter().map(|k| {
        let v = counts[&k];
        (k, v)
    }).collect();
    // Stable sort, descending by count (JS sort is stable).
    entries.sort_by(|a, b| b.1.cmp(&a.1));
    join(entries.iter().map(|(k, v)| format!("| {k} | {v} |")), "\n")
}

struct Stats {
    model: Option<RegimeStats>,
    hem: Option<RegimeStats>,
}

fn pts(v: &[(f64, f64)]) -> Vec<(f64, f64)> {
    v.to_vec()
}

pub fn generate(ctx: &Ctx) -> Result<()> {
    let mut figures: Vec<String> = vec![String::new(); 6];
    let mut write_fig = |n: usize, name: &str, svg: String| -> Result<()> {
        let file = format!("fig{:02}-{name}.svg", n);
        ctx.write_figure("choked-flow", &file, &svg)?;
        figures[n] = file;
        Ok(())
    };

    ctx.log("Generating choked-flow validation report…");
    let n2 = RealFluid::new("Nitrogen")?;
    let ch4 = RealFluid::new("Methane")?;
    let fluid_of = |name: ChokedFluid| -> &RealFluid {
        if name == ChokedFluid::Methane { &ch4 } else { &n2 }
    };

    let noz_rows = nozzle_points()?;
    let ori_rows = orifice_points()?;
    let noz_usable: Vec<&ChokedFlowPoint> = noz_rows.iter().filter(|p| p.usable).collect();
    let ori_usable: Vec<&ChokedFlowPoint> = ori_rows.iter().filter(|p| p.usable).collect();

    let mut nozzle = Vec::new();
    for p in &noz_usable {
        nozzle.push(predict(&solve_steady, p, None)?);
    }
    let mut ori_at_pb = Vec::new();
    for p in &ori_usable {
        ori_at_pb.push(predict(&solve_steady, p, Some(ClosureName::OrificeAtMeasuredPb))?);
    }
    let mut ori_choked = Vec::new();
    for p in &ori_usable {
        ori_choked.push(predict(&solve_steady, p, None)?);
    }
    let all_converged = nozzle
        .iter()
        .chain(&ori_at_pb)
        .chain(&ori_choked)
        .all(|r| r.converged);
    ctx.log(format!(
        "  nozzle points {}/{}, orifice points {}/{}, all converged: {}",
        nozzle.len(),
        noz_rows.len(),
        ori_usable.len(),
        ori_rows.len(),
        all_converged
    ));

    let ratio = |r: &ChokedFlowResult| r.g_model / r.point.g;
    let hem_ratio = |r: &ChokedFlowResult| r.g_hem / r.point.g;
    let pv_over_p0 = |r: &ChokedFlowResult| -> Result<f64> {
        let fl = fluid_of(r.point.fluid);
        Ok(if r.point.t0 < fl.critical_temperature() {
            fl.saturation_pressure(r.point.t0)? / r.point.p0
        } else {
            f64::NAN
        })
    };
    let pv_vec = |rs: &[&ChokedFlowResult]| -> Result<Vec<f64>> {
        rs.iter().map(|r| pv_over_p0(r)).collect()
    };
    let tr = |r: &ChokedFlowResult| r.point.t0 / fluid_of(r.point.fluid).critical_temperature();

    let regime_stats = |rs: &[ChokedFlowResult], reg: InletRegime| Stats {
        model: ratio_stats(
            &rs.iter().filter(|r| r.regime == reg).map(ratio).collect::<Vec<_>>(),
        ),
        hem: ratio_stats(
            &rs.iter().filter(|r| r.regime == reg).map(hem_ratio).collect::<Vec<_>>(),
        ),
    };

    // Per-geometry table
    let geoms = [
        (Geometry::Conical7Deg, ChokedFluid::Nitrogen),
        (Geometry::Conical3p5Deg, ChokedFluid::Nitrogen),
        (Geometry::Elliptical, ChokedFluid::Nitrogen),
        (Geometry::TwoD, ChokedFluid::Nitrogen),
        (Geometry::Elliptical, ChokedFluid::Methane),
    ];
    let mut geom_rows: Vec<String> = Vec::new();
    for (g, fl) in geoms {
        for reg in INLET_REGIMES {
            let sel: Vec<&ChokedFlowResult> = nozzle
                .iter()
                .filter(|r| r.point.geometry == g && r.point.fluid == fl && r.regime == reg)
                .collect();
            let m = ratio_stats(&sel.iter().map(|r| ratio(r)).collect::<Vec<_>>());
            let h = ratio_stats(&sel.iter().map(|r| hem_ratio(r)).collect::<Vec<_>>());
            let (Some(m), Some(h)) = (m, h) else { continue };
            geom_rows.push(format!(
                "| {} | {} | {} | {} | {} | {} | {}–{} | {} | {}–{} |",
                g.as_str(),
                if fl == ChokedFluid::Methane { "CH₄" } else { "N₂" },
                reg.as_str(),
                sel[0].closure.as_str(),
                m.n,
                f3(m.median),
                f3(m.min),
                f3(m.max),
                f3(h.median),
                f3(h.min),
                f3(h.max)
            ));
        }
    }
    let geom_rows = geom_rows.join("\n");

    let summary_row = |label: &str, rs: &[ChokedFlowResult], reg: InletRegime| -> String {
        let st = regime_stats(rs, reg);
        let (Some(model), Some(hem)) = (st.model, st.hem) else {
            return String::new();
        };
        let closure = rs.iter().find(|r| r.regime == reg).unwrap().closure;
        format!(
            "| {label} | {} | {} | {} | {} | {}–{} | {} % | {} | {}–{} |",
            reg.as_str(),
            closure.as_str(),
            model.n,
            f3(model.median),
            f3(model.min),
            f3(model.max),
            fixed(model.mean_abs_dev * 100.0, 1),
            f3(hem.median),
            f3(hem.min),
            f3(hem.max)
        )
    };
    let nozzle_summary = join(
        INLET_REGIMES
            .iter()
            .map(|reg| summary_row("Nozzles (all four)", &nozzle, *reg))
            .filter(|s| !s.is_empty()),
        "\n",
    );
    let orifice_summary = join(
        INLET_REGIMES
            .iter()
            .map(|reg| summary_row("Sharp-edged orifice", &ori_at_pb, *reg))
            .chain(
                INLET_REGIMES
                    .iter()
                    .map(|reg| summary_row("Sharp-edged orifice", &ori_choked, *reg)),
            )
            .filter(|s| !s.is_empty()),
        "\n",
    );

    let s = regime_stats;
    let sub_n = s(&nozzle, INLET_REGIMES[0]);
    let sat_n = s(&nozzle, INLET_REGIMES[1]);
    let sup_n = s(&nozzle, INLET_REGIMES[2]);
    let gas_n = s(&nozzle, INLET_REGIMES[3]);
    let sub_o = s(&ori_at_pb, INLET_REGIMES[0]);
    let sat_o = s(&ori_at_pb, INLET_REGIMES[1]);
    let sub_oc = s(&ori_choked, INLET_REGIMES[0]);
    let sat_oc = s(&ori_choked, INLET_REGIMES[1]);

    // Where in the near-saturated band the large errors sit.
    let near_sat: Vec<&ChokedFlowResult> =
        nozzle.iter().filter(|r| r.regime == INLET_REGIMES[1]).collect();
    let mut near_close = Vec::new();
    let mut near_far = Vec::new();
    for r in &near_sat {
        if pv_over_p0(r)? > 0.9 {
            near_close.push(*r);
        } else {
            near_far.push(*r);
        }
    }
    let close_stats =
        ratio_stats(&near_close.iter().map(|r| ratio(r)).collect::<Vec<_>>()).unwrap();
    let far_stats = ratio_stats(&near_far.iter().map(|r| ratio(r)).collect::<Vec<_>>()).unwrap();
    let close_hem =
        ratio_stats(&near_close.iter().map(|r| hem_ratio(r)).collect::<Vec<_>>()).unwrap();

    // Tabulated discharge coefficients of the usable orifice rows.
    let mut cds = Vec::new();
    for p in &ori_usable {
        cds.push(p.g / (2.0 * n2.density(p.p0, p.t0)? * (p.p0 - p.pb.unwrap_or(f64::NAN))).sqrt());
    }
    let cd_range = (min_of(&cds), max_of(&cds));

    // Expansibility factor at each usable orifice point.
    let mut y_cold = Vec::new();
    let mut y_warm = Vec::new();
    for p in &ori_usable {
        let rho = n2.density(p.p0, p.t0)?;
        let y = expansibility_y(p.pb.unwrap() / p.p0, orifice_kappa(&n2, p.p0, p.t0, rho));
        if p.t0 < 112.0 {
            y_cold.push(y);
        } else {
            y_warm.push(y);
        }
    }

    // Part B — Hord venturi
    let mut hord = Vec::new();
    for r in hord_runs()? {
        hord.push(evaluate_hord(&solve_steady, &r)?);
    }
    let hord_converged = hord.iter().all(|r| r.converged);
    let pv_err: Vec<f64> = hord.iter().map(|r| (r.pv - r.run.pv_tab).abs() / r.run.pv_tab).collect();
    let depression_c: Vec<f64> = hord.iter().map(|r| (r.pv - r.p_c) / r.pv).collect();
    let depression_min: Vec<f64> = hord.iter().map(|r| (r.pv - r.p_min) / r.pv).collect();
    let g_ratio: Vec<f64> = hord.iter().map(|r| r.g_closure / r.g_at_pc).collect();
    let port2_sat: Vec<f64> = hord.iter().map(|r| r.port_saturation_ratios[0]).collect();
    let downstream_sat: Vec<f64> = hord
        .iter()
        .flat_map(|r| r.port_saturation_ratios.iter().skip(3).copied())
        .collect();
    let min_max = |xs: &[f64]| (min_of(xs), max_of(xs));
    ctx.log(format!(
        "  Hord: {} runs, converged {}, closure/G(p_c) {}–{}",
        hord.len(),
        hord_converged,
        f3(min_max(&g_ratio).0),
        f3(min_max(&g_ratio).1)
    ));

    // Figures
    let liquid_noz: Vec<&ChokedFlowResult> = nozzle
        .iter()
        .filter(|r| r.regime == INLET_REGIMES[0] || r.regime == INLET_REGIMES[1])
        .collect();
    let mut liq_hem = Vec::new();
    let mut liq_model = Vec::new();
    for r in &liquid_noz {
        let x = pv_over_p0(r)?;
        liq_hem.push((x, hem_ratio(r)));
        liq_model.push((x, ratio(r)));
    }
    write_fig(
        1,
        "nozzle-liquid-ratio",
        LineChart::new(
            "Nozzles, liquid inlets: predicted / measured mass flux",
            "Inlet saturation ratio Pv(T₀)/P₀",
            "G (model) / G (measured)",
            vec![
                Series::line("y = 1", pts(&[(0.0, 1.0), (1.0, 1.0)]), C::REF),
                Series::markers("HEM reference", liq_hem, C::ORANGE).marker(MarkerShape::Triangle),
                Series::markers("OpenFLUME cavitatingVenturi (choked, Cd = 1)", liq_model, C::BLUE)
                    .marker(MarkerShape::Circle),
                Series::line("P₀/Pv = 2 regime boundary", pts(&[(0.5, 0.0), (0.5, 1.4)]), C::GREY)
                    .dash("4 4"),
            ],
        )
        .legend(Legend::BottomLeft)
        .x_range(0.0, 1.0)
        .y_range(0.0, 1.4)
        .render(),
    )?;

    let hot_noz: Vec<&ChokedFlowResult> = nozzle
        .iter()
        .filter(|r| r.regime == INLET_REGIMES[2] || r.regime == INLET_REGIMES[3])
        .collect();
    let hot_tr: Vec<f64> = hot_noz.iter().map(|r| tr(r)).collect();
    write_fig(
        2,
        "nozzle-supercritical-ratio",
        LineChart::new(
            "Nozzles, supercritical and gaseous inlets",
            "Reduced stagnation temperature T₀/Tc",
            "G (model) / G (measured)",
            vec![
                Series::line("y = 1", pts(&[(min_of(&hot_tr), 1.0), (max_of(&hot_tr), 1.0)]), C::REF),
                Series::markers(
                    "OpenFLUME orifice (κ = c²ρ/P, Cd = 1)",
                    hot_noz.iter().map(|r| (tr(r), ratio(r))).collect(),
                    C::BLUE,
                )
                .marker(MarkerShape::Circle),
                Series::markers(
                    "HEM reference",
                    hot_noz.iter().map(|r| (tr(r), hem_ratio(r))).collect(),
                    C::ORANGE,
                )
                .marker(MarkerShape::Triangle),
            ],
        )
        .legend(Legend::TopRight)
        .y_range(0.8, 1.8)
        .render(),
    )?;

    let g_max = max_of(
        &nozzle
            .iter()
            .map(|r| f64::max(r.point.g, r.g_model))
            .collect::<Vec<_>>(),
    ) / 1e3;
    let top = (g_max / 10.0).ceil() * 10.0;
    let parity_colors = [C::BLUE, C::RED, C::GREEN, C::ORANGE];
    let parity_markers = [
        MarkerShape::Circle,
        MarkerShape::Square,
        MarkerShape::Triangle,
        MarkerShape::Diamond,
    ];
    let mut parity = vec![
        Series::line("y = x", pts(&[(0.0, 0.0), (top, top)]), C::REF),
        Series::line("±10 %", pts(&[(0.0, 0.0), (top, 1.1 * top)]), C::GREY).dash("4 4"),
        Series::line("", pts(&[(0.0, 0.0), (top, 0.9 * top)]), C::GREY).dash("4 4"),
    ];
    for (i, reg) in INLET_REGIMES.iter().enumerate() {
        parity.push(
            Series::markers(
                reg.as_str(),
                nozzle
                    .iter()
                    .filter(|r| r.regime == *reg)
                    .map(|r| (r.point.g / 1e3, r.g_model / 1e3))
                    .collect(),
                parity_colors[i],
            )
            .marker(parity_markers[i]),
        );
    }
    write_fig(
        3,
        "nozzle-parity",
        LineChart::new(
            "Nozzles: OpenFLUME against measured maximum mass flux",
            "Measured G [10³ kg/(m²·s)]",
            "OpenFLUME G [10³ kg/(m²·s)]",
            parity,
        )
        .legend(Legend::OutsideRight)
        .x_range(0.0, top)
        .y_range(0.0, top)
        .render(),
    )?;

    let mut ori_pb_model = Vec::new();
    let mut ori_pb_hem = Vec::new();
    for r in &ori_at_pb {
        let x = pv_over_p0(r)?;
        ori_pb_model.push((x, ratio(r)));
        ori_pb_hem.push((x, hem_ratio(r)));
    }
    let mut ori_ch = Vec::new();
    for r in &ori_choked {
        ori_ch.push((pv_over_p0(r)?, ratio(r)));
    }
    write_fig(
        4,
        "orifice-ratio",
        LineChart::new(
            "Sharp-edged orifice (Cd = 0.61): predicted / measured",
            "Inlet saturation ratio Pv(T₀)/P₀",
            "G (model) / G (measured)",
            vec![
                Series::line("y = 1", pts(&[(0.0, 1.0), (1.0, 1.0)]), C::REF),
                Series::markers("orifice at measured Pb", ori_pb_model, C::BLUE)
                    .marker(MarkerShape::Circle),
                Series::markers("cavitatingVenturi (choked at Pv)", ori_ch, C::RED)
                    .marker(MarkerShape::Square),
                Series::markers("HEM × Cd", ori_pb_hem, C::ORANGE).marker(MarkerShape::Triangle),
            ],
        )
        .legend(Legend::BottomLeft)
        .x_range(0.0, 1.0)
        .y_range(0.0, 1.4)
        .render(),
    )?;

    let mut hord_pv: Vec<(f64, f64)> = hord.iter().map(|r| (r.run.t0, r.pv / 1e3)).collect();
    hord_pv.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    write_fig(
        5,
        "hord-cavity-pressure",
        LineChart::new(
            "Hord LH₂ venturi: cavity pressure against Pv(T₀)",
            "Inlet temperature T₀ [K]",
            "Pressure [kPa]",
            vec![
                Series::line("Pv(T₀), OpenFLUME (closure throat pressure)", hord_pv, C::REF),
                Series::markers(
                    "Pv(T₀), tabulated",
                    hord.iter().map(|r| (r.run.t0, r.run.pv_tab / 1e3)).collect(),
                    C::REF,
                )
                .marker(MarkerShape::Diamond),
                Series::markers(
                    "measured leading-edge cavity pressure pc",
                    hord.iter().map(|r| (r.run.t0, r.p_c / 1e3)).collect(),
                    C::BLUE,
                )
                .marker(MarkerShape::Circle),
                Series::markers(
                    "measured minimum cavity pressure",
                    hord.iter().map(|r| (r.run.t0, r.p_min / 1e3)).collect(),
                    C::RED,
                )
                .marker(MarkerShape::Square),
            ],
        )
        .legend(Legend::TopLeft)
        .render(),
    )?;

    // Report markdown
    let tc_n2 = n2.critical_temperature();
    let pc_n2 = n2.critical_pressure();
    let tc_ch4 = ch4.critical_temperature();
    let nozzle_sources = [
        ("7° conical", "VI"),
        ("3.5° conical", "VII"),
        ("2-D", "VIII"),
        ("elliptical (N₂)", "IX"),
        ("elliptical (CH₄)", "X"),
    ];
    let per_table = join(
        [
            "Simoneau & Hendricks 1979, Table VI",
            "Simoneau & Hendricks 1979, Table VII",
            "Simoneau & Hendricks 1979, Table VIII",
            "Simoneau & Hendricks 1979, Table IX",
            "Simoneau & Hendricks 1979, Table X",
        ]
        .iter()
        .enumerate()
        .map(|(i, src)| {
            let rows: Vec<&ChokedFlowPoint> =
                noz_rows.iter().filter(|p| p.source == *src).collect();
            format!(
                "| {} nozzle | TP-1484 Table {} | {} | {} |",
                nozzle_sources[i].0,
                nozzle_sources[i].1,
                rows.len(),
                rows.iter().filter(|p| p.usable).count()
            )
        }),
        "\n",
    );
    let all_rows: Vec<&ChokedFlowPoint> = noz_rows.iter().chain(ori_rows.iter()).collect();
    let fig = |n: usize, caption: &str| {
        format!(
            "![Figure {n}](figures/choked-flow/{})\n\n*Figure {n}. {caption}*",
            figures[n]
        )
    };

    let m = |st: &Stats| st.model.unwrap();
    let h = |st: &Stats| st.hem.unwrap();
    let mut sorted_pv = pv_err.clone();
    sorted_pv.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let _ = pv_vec;
    let slots: Vec<String> = vec![
        (nozzle.len() + ori_usable.len()).to_string(),                                // 0
        nozzle.len().to_string(),                                                     // 1
        ori_usable.len().to_string(),                                                 // 2
        hord.len().to_string(),                                                       // 3
        f3(m(&sub_n).median),                                                         // 4
        f3(m(&sub_n).min),                                                            // 5
        f3(m(&sub_n).max),                                                            // 6
        f3(m(&gas_n).min),                                                            // 7
        f3(m(&gas_n).max),                                                            // 8
        f3(m(&sat_n).median),                                                         // 9
        f3(m(&sat_n).min),                                                            // 10
        pct(m(&sup_n).median - 1.0, 0),                                               // 11
        pct(m(&sup_n).max - 1.0, 0),                                                  // 12
        f3(h(&sup_n).median),                                                         // 13
        num(CD_SHARP_ORIFICE),                                                        // 14
        pct(m(&sub_o).min - 1.0, 1),                                                  // 15
        pct(m(&sub_o).max - 1.0, 1),                                                  // 16
        fixed(100.0 * min_max(&depression_c).0, 0),                                   // 17
        fixed(100.0 * min_max(&depression_c).1, 0),                                   // 18
        fixed(100.0 * (1.0 - min_max(&g_ratio).1), 0),                                // 19
        fixed(100.0 * (1.0 - min_max(&g_ratio).0), 0),                                // 20
        per_table,                                                                    // 21
        ori_rows.len().to_string(),                                                   // 22
        exclusion_table(&all_rows),                                                   // 23
        f3(cd_range.0),                                                               // 24
        f3(cd_range.1),                                                               // 25
        fixed(tc_n2, 2),                                                              // 26
        fixed(pc_n2 / 1e6, 3),                                                        // 27
        fixed(tc_ch4, 2),                                                             // 28
        INLET_REGIMES[0].as_str().into(),                                             // 29
        INLET_REGIMES[1].as_str().into(),                                             // 30
        INLET_REGIMES[2].as_str().into(),                                             // 31
        INLET_REGIMES[3].as_str().into(),                                             // 32
        num(CD_NOZZLE),                                                               // 33
        if all_converged { "All" } else { "Not all" }.into(),                         // 34
        (nozzle.len() + 2 * ori_usable.len()).to_string(),                            // 35
        nozzle_summary,                                                               // 36
        geom_rows,                                                                    // 37
        pct(m(&sub_n).median - 1.0, 1),                                               // 38
        pct(m(&sub_n).min - 1.0, 1),                                                  // 39
        pct(m(&sub_n).max - 1.0, 1),                                                  // 40
        f3(h(&sub_n).median),                                                         // 41
        f3(far_stats.median),                                                         // 42
        f3(far_stats.min),                                                            // 43
        f3(far_stats.max),                                                            // 44
        far_stats.n.to_string(),                                                      // 45
        f3(close_stats.median),                                                       // 46
        f3(close_stats.min),                                                          // 47
        f3(close_stats.max),                                                          // 48
        close_stats.n.to_string(),                                                    // 49
        f3(close_hem.median),                                                         // 50
        fixed(1.0 / close_stats.min, 1),                                              // 51
        fixed(1.0 / close_hem.min, 1),                                                // 52
        fig(1, "Liquid inlets, all four nozzles: OpenFLUME's choked-liquid closure (C_d = 1) and the HEM reference against measurement, plotted against the inlet saturation ratio P_v(T₀)/P₀. Points right of the dashed line are near-saturated (P₀ < 2P_v)."), // 53
        pct(m(&sup_n).median - 1.0, 1),                                               // 54
        pct(m(&sup_n).min - 1.0, 1),                                                  // 55
        pct(m(&sup_n).max - 1.0, 1),                                                  // 56
        f3(h(&sup_n).min),                                                            // 57
        f3(h(&sup_n).max),                                                            // 58
        pct(m(&gas_n).min - 1.0, 1),                                                  // 59
        pct(m(&gas_n).max - 1.0, 1),                                                  // 60
        fig(2, "Supercritical and gaseous inlets, all nozzles: OpenFLUME's expansibility closure (κ frozen at the inlet state, C_d = 1) and the HEM reference against measurement."), // 61
        fig(3, "All usable nozzle points: OpenFLUME's primary closure against the measured maximum mass flux, by inlet regime (dashed: ±10 %)."), // 62
        orifice_summary,                                                              // 63
        pct(m(&sat_o).min - 1.0, 1),                                                  // 64
        pct(m(&sat_o).max - 1.0, 1),                                                  // 65
        f3(min_of(&y_cold)),                                                          // 66
        f3(max_of(&y_cold)),                                                          // 67
        f3(min_of(&y_warm)),                                                          // 68
        f3(max_of(&y_warm)),                                                          // 69
        f3(m(&sub_oc).median),                                                        // 70
        f3(m(&sat_oc).median),                                                        // 71
        f3(h(&sub_oc).median),                                                        // 72
        f3(h(&sat_oc).median),                                                        // 73
        fig(4, "Sharp-edged orifice, liquid nitrogen: the orifice closure at the measured back pressure, the choked-at-P_v closure and HEM, all with C_d = 0.61, against measurement."), // 74
        if hord_converged { "All" } else { "Not all" }.into(),                        // 75
        fixed(100.0 * max_of(&pv_err), 2),                                            // 76
        fixed(100.0 * sorted_pv[sorted_pv.len() / 2], 2),                             // 77
        fixed(100.0 * min_max(&depression_min).0, 0),                                 // 78
        fixed(100.0 * min_max(&depression_min).1, 0),                                 // 79
        f3(min_max(&port2_sat).0),                                                    // 80
        f3(min_max(&port2_sat).1),                                                    // 81
        f3(min_max(&downstream_sat).1),                                               // 82
        f3(min_max(&g_ratio).0),                                                      // 83
        f3(min_max(&g_ratio).1),                                                      // 84
        fig(5, "Hord's liquid-hydrogen venturi: the closure's throat pressure P_v(T₀) (OpenFLUME and tabulated) against the measured cavity pressure at the leading edge and the minimum over all ports."), // 85
    ];
    ctx.write_report("choked-flow-report.md", &render(T0, &slots))
}
