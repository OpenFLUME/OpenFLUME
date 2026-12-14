//! Flashes at a pressure bit-equal to `p_critical()` (the superancillary's
//! numerical critical point) against coolprop-wasm
//! (`tools/typescript-reference/overlay/scripts/rust-port/heos-critical-edge.mjs` →
//! `tests/reference/critical_edge.json.gz`; MethylOleate is absent because
//! coolprop-wasm aborts on it).
//!
//! The port deliberately routes p == pc to CoolProp's supercritical branch
//! (see `p_phase_determination` in `src/flash.rs`).  CoolProp's saturation
//! branch decides those states from a 0/0 quality whose sign depends on
//! rounding, so it refuses some (H|S|U, p) round trips that the port solves.
//! Acceptance:
//!
//! - both succeed: T, ρ, h, s, u and the phase agree (1e-9 relative for PT,
//!   1e-8 for the flashes; p within 1e-6, the stale-iterate pressure CoolProp
//!   reports, see `common/mod.rs`);
//! - CoolProp refuses an (H|S|U, p) round trip and the port succeeds: the
//!   port must return the source state's temperature to 1e-8;
//! - CoolProp refuses a PT or PQ input: the port must refuse it too;
//! - the critical point itself (T = Tc): ρ, h, s, u are unbounded-slope
//!   functions of T there; PT states agree to 1e-7, round trips compare T
//!   only (1e-5) and the port may refuse them;
//! - phase labels may differ by the p > pc test only (see [`same_side`]);
//! - PQ at pc: ρ within 1e-7 (superancillary at T = Tc).

use flate2::read::GzDecoder;
use openflume_heos::{Fluid, HeosState, InputPair};
use serde_json::Value;
use std::io::Read;

fn load() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/reference/critical_edge.json.gz"
    );
    let mut s = String::new();
    GzDecoder::new(std::fs::File::open(path).unwrap())
        .read_to_string(&mut s)
        .unwrap();
    serde_json::from_str(&s).unwrap()
}

fn pair(s: &str) -> InputPair {
    match s {
        "PT" => InputPair::PT,
        "HmassP" => InputPair::HmassP,
        "PSmass" => InputPair::PSmass,
        "PUmass" => InputPair::PUmass,
        "PQ" => InputPair::PQ,
        _ => panic!("{s}"),
    }
}

/// CoolProp's `recalculate_singlephase_phase` labels a state from the
/// reported pressure, which after a flash is the last density iterate's
/// pressure; at p = pc that is pc ± rounding, so `Supercritical` (1) and
/// `SupercriticalGas` (2) — or `SupercriticalLiquid` (3) and `Liquid`/`Gas`
/// (0/5) — are interchangeable.  The T side of Tc must agree.
fn same_side(a: u8, b: u8) -> bool {
    let hot = |x: u8| matches!(x, 1 | 2);
    a == b || (hot(a) == hot(b) && a != 6 && b != 6 && a != 4 && b != 4)
}

fn rel(a: f64, b: f64) -> f64 {
    if a == b { 0.0 } else { (a - b).abs() / b.abs() }
}

#[test]
fn flashes_at_exactly_the_critical_pressure() {
    let doc = load();
    let mut failures = Vec::new();
    let (mut compared, mut port_only, mut critical_refused) = (0, 0, 0);
    for (name, fc) in doc["fluids"].as_object().unwrap() {
        let f = Fluid::by_name(name).unwrap();
        let pc = fc["p_critical"].as_f64().unwrap();
        assert_eq!(f.p_critical(), pc, "{name}: p_critical");
        let tc = f.t_critical();
        // Temperature of the PT state each round trip started from.
        let mut source_t = f64::NAN;
        for row in fc["rows"].as_array().unwrap() {
            let row = row.as_array().unwrap();
            let p = row[0].as_str().unwrap();
            let (v1, v2) = (row[1].as_f64().unwrap(), row[2].as_f64().unwrap());
            match p {
                "PT" => source_t = v2,
                "PQ" => source_t = f64::NAN,
                _ => {}
            }
            // Round trips from the critical point itself (T = Tc, p = pc).
            let critical_point = source_t == tc;
            let ctx = format!("{name} {p}({v1:e}, {v2:e})");
            let mut s = HeosState::new(f.clone());
            let got = s.update(pair(p), v1, v2);
            let reference_ok = row[3].is_number();
            if row[3].as_str().is_some_and(|m| m.contains("bad_alloc")) {
                continue; // coolprop-wasm out of memory (MD3M), see common/mod.rs
            }
            let round_trip = matches!(p, "HmassP" | "PSmass" | "PUmass");
            match (reference_ok, &got) {
                (true, Ok(())) if critical_point && p == "PT" => {
                    compared += 1;
                    // ρ(T) has unbounded slope at the critical point.
                    let vals = [
                        ("Dmass", s.rhomass()),
                        ("Hmass", s.hmass().unwrap()),
                        ("Smass", s.smass().unwrap()),
                    ];
                    for (j, (col, g)) in vals.into_iter().enumerate() {
                        let r = row[5 + j].as_f64().unwrap();
                        if rel(g, r) > 1e-7 {
                            failures.push(format!("{ctx} {col}: ref {r:e} got {g:e}"));
                        }
                    }
                }
                (true, Ok(())) if critical_point => {
                    compared += 1;
                    let r = row[3].as_f64().unwrap();
                    if rel(s.t(), r) > 1e-5 {
                        failures.push(format!("{ctx} T: ref {r:e} got {:e}", s.t()));
                    }
                }
                (true, Ok(())) => {
                    compared += 1;
                    let tol = if p == "PT" { 1e-9 } else { 1e-8 };
                    // PQ at pc: ρL and ρV both evaluate the superancillary at
                    // T(pc) = Tc, where dρ/dT is unbounded.
                    let tol_rho = if p == "PQ" { 1e-7 } else { tol };
                    let vals = [
                        ("T", s.t(), tol),
                        ("P", s.p(), 1e-6),
                        ("Dmass", s.rhomass(), tol_rho),
                        ("Hmass", s.hmass().unwrap(), tol),
                        ("Smass", s.smass().unwrap(), tol),
                        ("Umass", s.umass().unwrap(), tol),
                    ];
                    for (j, (col, g, tol)) in vals.into_iter().enumerate() {
                        let r = row[3 + j].as_f64().unwrap();
                        if rel(g, r) > tol {
                            failures.push(format!("{ctx} {col}: ref {r:e} got {g:e}"));
                        }
                    }
                    let r = row[9].as_f64().unwrap() as u8;
                    if !same_side(r, s.phase().index()) {
                        failures.push(format!("{ctx} phase: ref {r} got {:?}", s.phase()));
                    }
                }
                (false, Ok(())) if round_trip => {
                    port_only += 1;
                    if rel(s.t(), source_t) > 1e-8 {
                        failures.push(format!(
                            "{ctx}: CoolProp refused, port T {} != source {source_t}",
                            s.t()
                        ));
                    }
                }
                (false, Ok(())) => failures.push(format!(
                    "{ctx}: CoolProp refused ({}), port succeeded",
                    row[3]
                )),
                (false, Err(_)) => {}
                (true, Err(_)) if critical_point && round_trip => critical_refused += 1,
                (true, Err(e)) => {
                    let ref_t = row[3].as_f64().unwrap();
                    failures.push(format!("{ctx}: port refused ({e}), CoolProp T = {ref_t}"));
                }
            }
        }
    }
    eprintln!(
        "critical edge: {compared} rows compared, {port_only} solved by the port where CoolProp refuses, \
         {critical_refused} critical-point round trips refused by the port only"
    );
    assert!(
        failures.is_empty(),
        "{} mismatches:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
