//! The result types deserialise real TypeScript solver output and serialise
//! back to the same JSON.  Fixtures in `tests/fixtures/results` are results
//! of the TypeScript solver on shipped examples (per-step series truncated to
//! the first few samples to keep them small).

use std::fs;
use std::path::PathBuf;

use openflume_core::schema::{SteadyResult, TransientResult};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

fn fixture(name: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/results")
        .join(format!("{name}.json"));
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

/// Structural equality with numbers compared by value (JS has one number type).
fn same(a: &Value, b: &Value, path: &str) {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            assert_eq!(x.as_f64(), y.as_f64(), "{path}");
        }
        (Value::Array(x), Value::Array(y)) => {
            assert_eq!(x.len(), y.len(), "{path}: length");
            for (i, (p, q)) in x.iter().zip(y).enumerate() {
                same(p, q, &format!("{path}[{i}]"));
            }
        }
        (Value::Object(x), Value::Object(y)) => {
            let xk: Vec<_> = x.keys().collect();
            let yk: Vec<_> = y.keys().collect();
            assert_eq!(
                {
                    let mut k = xk.clone();
                    k.sort();
                    k
                },
                {
                    let mut k = yk.clone();
                    k.sort();
                    k
                },
                "{path}: keys"
            );
            for (k, v) in x {
                same(v, &y[k], &format!("{path}.{k}"));
            }
        }
        _ => assert_eq!(a, b, "{path}"),
    }
}

fn round_trip<T: DeserializeOwned + Serialize>(name: &str) -> T {
    let original = fixture(name);
    let typed: T =
        serde_json::from_value(original.clone()).unwrap_or_else(|e| panic!("{name}: {e}"));
    let back = serde_json::to_value(&typed).unwrap();
    same(&back, &original, name);
    typed
}

#[test]
fn steady_results_round_trip() {
    let r: SteadyResult = round_trip("steady_three_pipe");
    assert!(r.converged);
    round_trip::<SteadyResult>("steady_heated_wall");
}

#[test]
fn steady_result_with_reacting_junction_round_trips() {
    let r: SteadyResult = round_trip("steady_lox_rp1");
    let junction = &r.junctions.as_ref().unwrap()["mainCombustor"];
    assert!(junction.pc > 9e5 && junction.of.is_some());
    assert!(junction.mdot_by_role.contains_key("oxidizer"));
}

#[test]
fn steady_result_with_capillary_state_round_trips() {
    let r: SteadyResult = round_trip("steady_capillary");
    assert!(r.capillary.is_some());
}

#[test]
fn transient_results_round_trip() {
    for name in [
        "transient_capillary",
        "transient_pump_startup",
        "transient_vent_control",
        "transient_lox_startup",
    ] {
        let r: TransientResult = round_trip(name);
        assert!(!r.times.is_empty(), "{name}");
    }
}

#[test]
fn transient_result_carries_registers_and_controller_outputs() {
    let r: TransientResult = round_trip("transient_vent_control");
    assert!(r.final_registers.as_ref().unwrap().contains_key("P_low"));
}
