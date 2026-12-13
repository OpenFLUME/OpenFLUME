//! Choked cryogenic flow through nozzles and a sharp-edged orifice against
//! NASA TP-1484 and TM X-71760 measurements (scientific tier — excluded from
//! the fast PR gate in `vitest.fast.config.ts`; port of `chokedFlow.test.ts`).
//!
//! Cases, QC and models are defined once in `choked_flow` and rendered by the
//! choked-flow report.  The bands below are regression sentinels around the
//! measured agreement (median and range of `G_model/G_measured` per inlet
//! regime), not accuracy claims; the two regimes where a closure is known to
//! be inapplicable (near-saturated liquid, dense supercritical inlets through
//! the expansibility closure) are pinned as documented disagreements so that a
//! change in either direction is noticed.
//!
//! The closure solves (`predict`) are `#[ignore]`d until the steady solver is
//! ported; transcription QC, the regime split and the HEM reference run now.

mod support;

use openflume_validation::choked_flow::*;
use serde_json::{Value, json};
use support::{assert_json_close, config_json, golden, solve_steady};

fn usable_nozzle() -> Vec<ChokedFlowPoint> {
    nozzle_points()
        .unwrap()
        .into_iter()
        .filter(|p| p.usable)
        .collect()
}

fn usable_orifice() -> Vec<ChokedFlowPoint> {
    orifice_points()
        .unwrap()
        .into_iter()
        .filter(|p| p.usable)
        .collect()
}

fn regime_of(p: &ChokedFlowPoint) -> InletRegime {
    inlet_regime(p).unwrap()
}

fn stats(rs: &[ChokedFlowResult], regime: InletRegime) -> RegimeStats {
    let ratios: Vec<f64> = rs
        .iter()
        .filter(|r| r.regime == regime)
        .map(|r| r.g_model / r.point.g)
        .collect();
    ratio_stats(&ratios).expect("regime has points")
}

// ---- transcription QC ---------------------------------------------------------------

#[test]
fn keeps_the_expected_number_of_usable_rows() {
    let n = nozzle_points().unwrap();
    let o = orifice_points().unwrap();
    assert_eq!(n.len(), 447);
    assert_eq!(n.iter().filter(|p| p.usable).count(), 326);
    assert_eq!(o.len(), 109);
    assert_eq!(o.iter().filter(|p| p.usable).count(), 26);
    for p in n.iter().chain(&o) {
        assert_eq!(p.usable, p.excluded.is_empty());
    }
}

#[test]
fn the_inlet_regime_split_of_the_usable_points() {
    // The regime counts the TypeScript test asserts after `predict` (the
    // regime is a property of the point, not of the solve).
    let count =
        |pts: &[ChokedFlowPoint], r: InletRegime| pts.iter().filter(|p| regime_of(p) == r).count();
    let nozzle = usable_nozzle();
    assert_eq!(count(&nozzle, INLET_REGIMES[0]), 115);
    assert_eq!(count(&nozzle, INLET_REGIMES[1]), 124);
    assert_eq!(count(&nozzle, INLET_REGIMES[2]), 81);
    assert_eq!(count(&nozzle, INLET_REGIMES[3]), 6);
    assert_eq!(count(&usable_orifice(), INLET_REGIMES[0]), 13);
}

// ---- HEM reference ----------------------------------------------------------------------

#[test]
fn hem_reduces_to_the_ideal_gas_critical_flux_for_nitrogen_gas_at_300_k() {
    let p0 = 5e5;
    let t0 = 300.0;
    let r = 8.314462618 / 0.0280134;
    let g = 1.4_f64;
    let ideal = p0 * (g / (r * t0)).sqrt() * (2.0 / (g + 1.0)).powf((g + 1.0) / (2.0 * (g - 1.0)));
    let hem = hem_critical_flux("Nitrogen", p0, t0).unwrap();
    assert!((hem.g - ideal).abs() / ideal < 0.005);
    assert!((hem.pstar / p0 - 0.5283).abs() < 0.005);
}

#[test]
fn hem_reference_agrees_with_supercritical_and_gaseous_data_within_4_percent_median() {
    // `predict` multiplies the HEM flux by C_d = 1 for the nozzles; the HEM
    // flux needs no network solve.
    for reg in [INLET_REGIMES[2], INLET_REGIMES[3]] {
        let ratios: Vec<f64> = usable_nozzle()
            .iter()
            .filter(|p| regime_of(p) == reg)
            .map(|p| CD_NOZZLE * hem_critical_flux(p.fluid.name(), p.p0, p.t0).unwrap().g / p.g)
            .collect();
        let h = ratio_stats(&ratios).unwrap();
        assert!(
            (h.median - 1.0).abs() < 0.04,
            "{}: {}",
            reg.as_str(),
            h.median
        );
    }
}

// ---- closure solves (pending the steady solver) ------------------------------------------

fn predict_all(pts: &[ChokedFlowPoint], closure: Option<ClosureName>) -> Vec<ChokedFlowResult> {
    pts.iter()
        .map(|p| predict(&solve_steady, p, closure).unwrap())
        .collect()
}

#[test]
#[ignore = "pending: solver port"]
fn nozzles_every_solve_converges() {
    let nozzle = predict_all(&usable_nozzle(), None);
    assert_eq!(nozzle.len(), 326);
    assert!(nozzle.iter().all(|r| r.converged));
}

#[test]
#[ignore = "pending: solver port"]
fn nozzles_subcooled_liquid_choked_liquid_venturi_closure_within_4_5_percent_median() {
    let s = stats(&predict_all(&usable_nozzle(), None), INLET_REGIMES[0]);
    assert_eq!(s.n, 115);
    assert!(s.median > 1.02);
    assert!(s.median < 1.07);
    assert!(s.min > 0.95);
    assert!(s.max < 1.2);
}

#[test]
#[ignore = "pending: solver port"]
fn nozzles_near_saturated_liquid_under_predicts_documented_non_equilibrium_disagreement() {
    let s = stats(&predict_all(&usable_nozzle(), None), INLET_REGIMES[1]);
    assert_eq!(s.n, 124);
    assert!(s.median > 0.84);
    assert!(s.median < 0.92);
    assert!(s.min < 0.5);
}

#[test]
#[ignore = "pending: solver port"]
fn nozzles_supercritical_expansibility_closure_over_predicts_documented_disagreement() {
    let s = stats(&predict_all(&usable_nozzle(), None), INLET_REGIMES[2]);
    assert_eq!(s.n, 81);
    assert!(s.median > 1.25);
    assert!(s.median < 1.36);
    assert!(s.min > 1.05);
}

#[test]
#[ignore = "pending: solver port"]
fn nozzles_gas_expansibility_closure_within_6_percent() {
    let s = stats(&predict_all(&usable_nozzle(), None), INLET_REGIMES[3]);
    assert_eq!(s.n, 6);
    assert!(s.min > 0.94);
    assert!(s.max < 1.06);
}

#[test]
#[ignore = "pending: solver port"]
fn orifice_closure_at_the_measured_back_pressure_minus_7_to_plus_3_percent_for_subcooled_inlets() {
    let at_pb = predict_all(&usable_orifice(), Some(ClosureName::OrificeAtMeasuredPb));
    assert!(at_pb.iter().all(|r| r.converged));
    let s = stats(&at_pb, INLET_REGIMES[0]);
    assert_eq!(s.n, 13);
    assert!(s.min > 0.93);
    assert!(s.max < 1.03);
}

#[test]
#[ignore = "pending: solver port"]
fn orifice_choked_liquid_closure_under_predicts_the_jet_does_not_flash_at_pv_inside_the_orifice() {
    let choked = predict_all(&usable_orifice(), None);
    let sub = stats(&choked, INLET_REGIMES[0]);
    let sat = stats(&choked, INLET_REGIMES[1]);
    assert!(sub.median < 0.92);
    assert!(sat.median < 0.7);
}

#[test]
fn ratio_stats_median_range_and_mean_absolute_deviation() {
    let s = ratio_stats(&[1.2, 0.9, 1.05, 0.7]).unwrap();
    assert_eq!(s.n, 4);
    assert!((s.median - 0.975).abs() < 1e-15);
    assert_eq!((s.min, s.max), (0.7, 1.2));
    assert!((s.mean_abs_dev - (0.2 + 0.1 + 0.05 + 0.3) / 4.0).abs() < 1e-15);
    assert!(ratio_stats(&[]).is_none());
}

// ---- cross-check against the TypeScript implementation -------------------------------------

fn point_json(p: &ChokedFlowPoint) -> Value {
    let mut o = json!({
        "source": p.source, "geometry": p.geometry.as_str(), "fluid": p.fluid.name(), "reading": p.reading,
        "T0": p.t0, "P0": p.p0, "G": p.g, "usable": p.usable, "excluded": p.excluded,
    });
    // `null` where blank (the TypeScript `number | null`); NaN is also `null` in JSON.
    o["Pb"] = p.pb.map_or(Value::Null, |v| json!(v));
    o["psatT0"] = p.psat_t0.map_or(Value::Null, |v| json!(v));
    o["Tb"] = p.tb.map_or(Value::Null, |v| json!(v));
    o
}

#[test]
fn transcription_qc_equals_the_typescript_for_every_row() {
    let g = golden("pure_cases.json");
    let pts = &g["chokedPoints"];
    // psat checks decide on a 5 % band of EOS values: any difference would
    // show up as a different exclusion list, so exact equality is the test.
    let have_n: Vec<Value> = nozzle_points().unwrap().iter().map(point_json).collect();
    let have_o: Vec<Value> = orifice_points().unwrap().iter().map(point_json).collect();
    assert_json_close(&Value::Array(have_n), &pts["nozzle"], 0.0, "nozzle");
    assert_json_close(&Value::Array(have_o), &pts["orifice"], 0.0, "orifice");
}

#[test]
fn inlet_regimes_and_hem_equal_the_typescript_values() {
    let g = golden("pure_cases.json");
    let mut all = nozzle_points().unwrap();
    all.extend(orifice_points().unwrap());
    let regimes: Vec<&str> = all
        .iter()
        .filter(|p| p.usable)
        .map(|p| regime_of(p).as_str())
        .collect();
    let want: Vec<&str> = g["regimes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(regimes, want);
    for c in g["hem"].as_array().unwrap() {
        let (f, p0, t0) = (
            c["f"].as_str().unwrap(),
            c["P0"].as_f64().unwrap(),
            c["T0"].as_f64().unwrap(),
        );
        let hem = hem_critical_flux(f, p0, t0).unwrap();
        // 400-point scan + 60 golden-section steps over EOS flashes.
        assert!(
            (hem.g - c["G"].as_f64().unwrap()).abs() <= 1e-9 * hem.g,
            "{f} {p0} {t0}: G"
        );
        assert!(
            (hem.pstar - c["Pstar"].as_f64().unwrap()).abs() <= 1e-6 * hem.pstar,
            "{f} {p0} {t0}: P*"
        );
    }
    let have = [
        ratio_stats(&[1.2, 0.9, 1.05, 0.7]),
        ratio_stats(&[1.0, 2.0, 3.0]),
        ratio_stats(&[]),
    ];
    let json_of = |s: &Option<RegimeStats>| {
        s.map_or(Value::Null, |s| {
            json!({"n": s.n, "median": s.median, "min": s.min, "max": s.max, "meanAbsDev": s.mean_abs_dev})
        })
    };
    let have: Vec<Value> = have.iter().map(json_of).collect();
    assert_json_close(&Value::Array(have), &g["ratioStats"], 0.0, "ratioStats");
}

#[test]
fn closure_networks_and_hem_ratios_equal_the_typescript_ones() {
    let g = golden("builder_configs.json");
    for case in g["choked"].as_array().unwrap() {
        let p = &case["point"];
        let find = |pts: Vec<ChokedFlowPoint>| {
            pts.into_iter().find(|q| {
                q.reading == p["reading"].as_str().unwrap()
                    && q.source == p["source"].as_str().unwrap()
                    && q.t0 == p["T0"].as_f64().unwrap()
            })
        };
        let point = find(nozzle_points().unwrap())
            .or_else(|| find(orifice_points().unwrap()))
            .expect("point of the golden case");
        let closure = match case["closure"].as_str().unwrap() {
            "orifice at measured Pb" => Some(ClosureName::OrificeAtMeasuredPb),
            _ => None,
        };
        let (cfg, which, cd) = predict_config(&point, closure).unwrap();
        assert_eq!(which.as_str(), case["closure"].as_str().unwrap());
        assert_eq!(cd, case["cd"].as_f64().unwrap());
        assert_eq!(regime_of(&point).as_str(), case["regime"].as_str().unwrap());
        // EOS-derived values (ρ0, P_v, the mdot guess): ~1e-12 relative.
        assert_json_close(
            &config_json(&cfg),
            &case["steady"][0],
            1e-9,
            &format!("choked {}", point.reading),
        );
        let hem = hem_critical_flux(point.fluid.name(), point.p0, point.t0).unwrap();
        assert!((cd * hem.g - case["Ghem"].as_f64().unwrap()).abs() <= 1e-9 * hem.g);
        assert!((hem.pstar / point.p0 - case["hemPressureRatio"].as_f64().unwrap()).abs() <= 1e-6);
    }
}
