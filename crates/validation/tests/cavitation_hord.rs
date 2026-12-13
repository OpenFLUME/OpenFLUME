//! Hord, Anderson & Hall (NASA CR-2054, 1972) liquid-hydrogen venturi
//! cavitation data against the cavitatingVenturi throat-pressure assumption
//! (scientific tier — see `vitest.fast.config.ts`; port of
//! `cavitationHord.test.ts`).  Defined once in `cavitation_hord` and rendered
//! by the choked-flow report.  Bands are regression sentinels around the
//! measured values, not accuracy claims.
//!
//! The assertions that need a closure solve (`converged`, the closure mass
//! flux) are `#[ignore]`d until the steady solver is ported; every quantity
//! that does not (`P_v`, `p_c`, the port saturation ratios) is asserted now,
//! and cross-checked against the TypeScript values
//! (`golden/builder_configs.json`).

mod support;

use openflume_validation::cavitation_hord::*;
use serde_json::json;
use support::{assert_json_close, config_json, golden, solve_steady};

fn prepared() -> Vec<(HordRun, HordPrepared)> {
    hord_runs()
        .unwrap()
        .into_iter()
        .map(|r| {
            let p = prepare_hord(&r).unwrap();
            (r, p)
        })
        .collect()
}

#[test]
fn transcribes_all_32_developed_cavity_runs() {
    assert_eq!(hord_runs().unwrap().len(), 32);
}

#[test]
#[ignore = "pending: solver port"]
fn every_closure_solve_converges() {
    let results: Vec<HordResult> = hord_runs()
        .unwrap()
        .iter()
        .map(|r| evaluate_hord(&solve_steady, r).unwrap())
        .collect();
    assert_eq!(results.len(), 32);
    assert!(results.iter().all(|r| r.converged));
}

#[test]
fn para_hydrogen_vapor_pressure_matches_the_tabulated_pv_t0_within_1_percent() {
    for (run, prep) in prepared() {
        assert!(
            (prep.pv - run.pv_tab).abs() / run.pv_tab < 0.01,
            "run {}",
            run.run
        );
    }
}

#[test]
fn the_cavity_leading_edge_sits_at_saturation_at_its_own_cooled_temperature() {
    for (run, prep) in prepared() {
        assert!(prep.port_saturation_ratios[0] > 0.85, "run {}", run.run);
        assert!(prep.port_saturation_ratios[0] < 1.2, "run {}", run.run);
    }
}

#[test]
fn measured_cavity_pressure_lies_below_pv_t0() {
    for (run, prep) in prepared() {
        assert!(prep.p_c < prep.pv, "run {}", run.run);
    }
}

#[test]
#[ignore = "pending: solver port"]
fn the_closure_under_predicts_a_choked_flux_by_10_to_41_percent() {
    for r in hord_runs().unwrap() {
        let res = evaluate_hord(&solve_steady, &r).unwrap();
        assert!(res.p_c < res.pv);
        let ratio = res.g_closure / res.g_at_pc;
        assert!(ratio > 0.58, "run {}: {ratio}", r.run);
        assert!(ratio < 0.91, "run {}: {ratio}", r.run);
    }
}

// ---- cross-check against the TypeScript implementation ----------------------------

/// EOS-derived numbers agree with `RealFluid` over CoolProp to ~1e-12 relative
/// (`tests/real_fluid_golden.rs` of `openflume-core`); 1e-9 leaves margin for
/// the saturation-curve derivative amplification.
const EOS_REL: f64 = 1e-9;

#[test]
fn reference_quantities_equal_the_typescript_ones_for_all_32_runs() {
    let g = golden("builder_configs.json");
    let prep = prepared();
    let want = g["hordAll"].as_array().unwrap();
    assert_eq!(prep.len(), want.len());
    for ((run, p), w) in prep.iter().zip(want) {
        assert_eq!(w["run"].as_str().unwrap(), run.run);
        assert_json_close(
            &json!({
                "pv": p.pv, "pC": p.p_c, "pMin": p.p_min, "pMinPort": p.p_min_port,
                "portSaturationRatios": p.port_saturation_ratios,
            }),
            &json!({
                "pv": w["pv"], "pC": w["pC"], "pMin": w["pMin"], "pMinPort": w["pMinPort"],
                "portSaturationRatios": w["portSaturationRatios"],
            }),
            EOS_REL,
            &format!("run {}", run.run),
        );
    }
}

#[test]
fn closure_networks_equal_the_typescript_ones() {
    let g = golden("builder_configs.json");
    let runs = hord_runs().unwrap();
    for case in g["hord"].as_array().unwrap() {
        let i = case["index"].as_u64().unwrap() as usize;
        let prep = prepare_hord(&runs[i]).unwrap();
        assert_json_close(
            &config_json(&prep.config),
            &case["steady"][0],
            EOS_REL,
            &format!("hord run {}", runs[i].run),
        );
    }
}

#[test]
#[ignore = "pending: solver port"]
fn closure_flux_equals_the_typescript_solve() {
    let g = golden("builder_configs.json");
    let runs = hord_runs().unwrap();
    for case in g["hord"].as_array().unwrap() {
        let i = case["index"].as_u64().unwrap() as usize;
        let res = evaluate_hord(&solve_steady, &runs[i]).unwrap();
        let want = &case["result"];
        assert_eq!(res.converged, want["converged"].as_bool().unwrap());
        for (have, key) in [(res.g_closure, "Gclosure"), (res.g_at_pc, "GatPc")] {
            let w = want[key].as_f64().unwrap();
            assert!(
                (have - w).abs() <= 1e-5 * w.abs(),
                "{} {key}: {have} vs {w}",
                runs[i].run
            );
        }
    }
}

#[test]
fn run_table_equals_the_typescript_transcription() {
    let g = golden("pure_cases.json");
    let runs = hord_runs().unwrap();
    let want = g["hordRuns"].as_array().unwrap();
    assert_eq!(runs.len(), want.len());
    for (r, w) in runs.iter().zip(want) {
        assert_json_close(
            &json!({
                "run": r.run, "T0": r.t0, "P0": r.p0, "pvTab": r.pv_tab, "cavityLengthCm": r.cavity_length_cm,
                "Kv": r.kv,
                "ports": r.ports.iter().map(|p| {
                    let mut o = json!({"port": p.port, "p": p.p, "T": p.t});
                    o["pTop"] = p.p_top.map_or(serde_json::Value::Null, |v| json!(v));
                    o
                }).collect::<Vec<_>>(),
            }),
            w,
            0.0,
            &format!("run {}", r.run),
        );
    }
}
