//! Cross-check of `validate_network` against the TypeScript implementation.
//!
//! `golden/validate_cases.json` records the exact issue list of
//! `validateNetwork` for every shipped model, a few hundred seeded mutations of
//! them (deleted/altered fields, dangling references, duplicate ids,
//! out-of-range values, flipped enums, reversed schedules, removed elements)
//! and a table of targeted cases, one or more per validation rule.  Each case
//! is replayed here — base model, mutation ops, decode, validate — and the
//! message list (wording, order, paths) must match exactly.

use std::fs;
use std::path::PathBuf;

use openflume_core::config::decode_network_config;
use openflume_core::fluid_assignment::set_real_fluid_backend;
use openflume_core::fluids::PropertyBackend;
use openflume_core::text::parse_text_with_validator;
use openflume_core::validate::references::validate_references;
use openflume_core::validate::validate_network;
use serde_json::Value;

/// Messages of validation rules the TypeScript does not have.  They are
/// removed before the TS comparison, and the cases they fire in are pinned
/// below so the deviation stays explicit.
///
/// * The fixed-stepping step-count limit (`transient::MAX_TRANSIENT_STEPS`): an
///   absurd `Math.round(endTime / dt)` is rejected instead of aborting on a
///   failed allocation.
/// * A steady model whose closed valves cut nodes off from every boundary
///   (`validate::valves`): 0.4.1 closed a valve to a 1e-9 m² leak, which
///   fixed their pressure; a closed valve passes no flow.
const RUST_ONLY_RULE_PREFIXES: [&str; 5] = [
    "settings.endTime / settings.dt gives ",
    "settings.endTime and settings.dt must be finite",
    "settings.endTime must be finite",
    "Closed valve ",
    "Closed valves ",
];

/// Corpus cases in which a [`RUST_ONLY_RULE_PREFIXES`] rule fires: a seeded
/// `dt = 1e-12` on a 5 s run (5e12 steps), and the GFR loop switched to
/// steady, whose closed anchor valve seals the loop off from its only
/// boundary.
const RUST_ONLY_RULE_CASES: [&str; 3] = [
    "tests/fixtures/examples/02-tank-blowdown.fn mutation 7",
    "tests/golden/builders/gfr-transient-default.fn mutation 3",
    "tests/golden/builders/gfr-transient-default.fn mutation 8",
];

fn apply_op(root: &mut Value, op: &Value) {
    let path = op["path"].as_array().expect("path");
    let (last, parent) = path.split_last().expect("non-empty path");
    let mut cur = root;
    for key in parent {
        let next = match key {
            Value::String(k) => cur.get_mut(k.as_str()),
            Value::Number(n) => cur.get_mut(n.as_u64().expect("index") as usize),
            _ => None,
        };
        match next {
            Some(v) => cur = v,
            None => return,
        }
    }
    match op["op"].as_str().expect("op") {
        "set" => match (cur, last) {
            (Value::Object(m), Value::String(k)) => {
                m.insert(k.clone(), op["value"].clone());
            }
            (Value::Array(a), Value::Number(n)) => {
                let i = n.as_u64().unwrap() as usize;
                if i < a.len() {
                    a[i] = op["value"].clone();
                }
            }
            _ => {}
        },
        "delete" => match (cur, last) {
            (Value::Object(m), Value::String(k)) => {
                m.shift_remove(k.as_str());
            }
            (Value::Array(a), Value::Number(n)) => {
                let i = n.as_u64().unwrap() as usize;
                if i < a.len() {
                    a.remove(i);
                }
            }
            _ => {}
        },
        "push" => {
            let target = match last {
                Value::String(k) => cur.get_mut(k.as_str()),
                Value::Number(n) => cur.get_mut(n.as_u64().unwrap() as usize),
                _ => None,
            };
            if let Some(Value::Array(a)) = target {
                a.push(op["value"].clone());
            }
        }
        other => panic!("unknown op {other}"),
    }
}

fn model_base(path: &str) -> Value {
    let full = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(path);
    let text = fs::read_to_string(&full).unwrap_or_else(|e| panic!("{path}: {e}"));
    let parsed = parse_text_with_validator(&text, &validate_references);
    let document = parsed
        .document
        .unwrap_or_else(|| panic!("{path} did not parse: {:?}", parsed.errors));
    serde_json::to_value(&document).unwrap()
}

#[test]
fn matches_the_typescript_issue_lists_exactly() {
    let golden: Value = serde_json::from_str(include_str!("golden/validate_cases.json")).unwrap();
    let bases = golden["bases"].as_object().unwrap();
    let cases = golden["cases"].as_array().unwrap();
    assert!(cases.len() >= 900, "golden corpus shrank: {}", cases.len());

    let mut mismatches: Vec<String> = Vec::new();
    let mut undecodable: Vec<String> = Vec::new();
    let mut with_errors = 0usize;
    let mut rust_only: Vec<String> = Vec::new();
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let base = case["base"].as_str().unwrap();
        let mut doc = match base.strip_prefix('@') {
            Some(inline) => bases[inline].clone(),
            None => model_base(base),
        };
        for op in case["ops"].as_array().unwrap() {
            apply_op(&mut doc, op);
        }
        let expected: Vec<String> = case["errors"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e.as_str().unwrap().to_string())
            .collect();
        let mut config = match decode_network_config(&doc) {
            Ok(c) => c,
            Err(e) => {
                undecodable.push(format!("{name}: {}", e.message));
                continue;
            }
        };
        // TypeScript-parity tier: HEOS pinned on every real fluid, as in
        // examples_golden.  Validation evaluates no property, so the issue
        // list is the same on either backend; the pin keeps every
        // TypeScript-parity suite on the backend the goldens were made with.
        set_real_fluid_backend(&mut config, PropertyBackend::Heos);
        let mut got = validate_network(&config);
        let before = got.len();
        got.retain(|m| !RUST_ONLY_RULE_PREFIXES.iter().any(|p| m.starts_with(p)));
        if got.len() != before {
            rust_only.push(name.to_string());
        }
        if !got.is_empty() {
            with_errors += 1;
        }
        if got != expected {
            mismatches.push(format!(
                "{name}\n  expected: {expected:#?}\n  got:      {got:#?}"
            ));
        }
    }
    assert!(
        mismatches.is_empty(),
        "{} of {} cases differ:\n{}",
        mismatches.len(),
        cases.len(),
        mismatches.join("\n")
    );
    assert_eq!(
        rust_only, RUST_ONLY_RULE_CASES,
        "Rust-only validation rules fired in unexpected cases"
    );
    // The Rust decoder is stricter than the TypeScript one (it rejects a
    // missing required field or an unknown field that TypeScript lets
    // through to `validateNetwork`), so some random mutations never reach the
    // validator here.  The targeted cases and the unmutated models must all
    // decode, and the random mutations may lose at most 10 %.
    eprintln!(
        "{} cases decoded and matched ({with_errors} with issues); {} rejected by the stricter Rust decoder",
        cases.len() - undecodable.len(),
        undecodable.len()
    );
    let structural: Vec<_> = undecodable
        .iter()
        .filter(|u| !u.contains(" mutation "))
        .collect();
    assert!(
        structural.is_empty(),
        "targeted/as-is cases must decode: {structural:#?}"
    );
    assert!(
        undecodable.len() * 10 <= cases.len(),
        "too many cases rejected by the Rust decoder:\n{}",
        undecodable.join("\n")
    );
}
