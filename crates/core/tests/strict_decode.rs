//! Every persisted object rejects a key it does not define, so a misspelt
//! optional field fails the load instead of taking its default.  The check
//! adds one unknown key to each JSON object of every shipped example and
//! test fixture in turn; only the open string-keyed maps may accept it.

mod support;

use std::path::Path;

use openflume_core::config::decode_network_config;
use serde_json::Value;

/// Objects that are maps by design: register values, the fluid `params`
/// bags, whose keys validation checks per model, and a node's composition
/// keyed by species or component.
fn is_open_map(pointer: &str) -> bool {
    pointer == "/registers"
        || pointer.ends_with("/partialPressures")
        || pointer.ends_with("/massFractions")
        || pointer
            .strip_suffix("/params")
            .is_some_and(|spec| spec == "/fluid" || spec.starts_with("/fluids/"))
}

fn object_pointers(v: &Value, pointer: String, out: &mut Vec<String>) {
    match v {
        Value::Object(m) => {
            out.push(pointer.clone());
            for (k, c) in m {
                object_pointers(c, format!("{pointer}/{k}"), out);
            }
        }
        Value::Array(a) => {
            for (i, c) in a.iter().enumerate() {
                object_pointers(c, format!("{pointer}/{i}"), out);
            }
        }
        _ => {}
    }
}

fn fn_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{dir:?}: {e}")) {
        let path = entry.unwrap().path();
        if path.is_dir() {
            fn_files(&path, out);
        } else if path.extension().and_then(|s| s.to_str()) == Some("fn") {
            out.push(path);
        }
    }
}

#[test]
fn every_persisted_object_of_every_model_file_rejects_an_unknown_key() {
    let root = support::golden::root();
    let mut files = Vec::new();
    for dir in ["../../examples", "tests/fixtures", "tests/golden/builders"] {
        fn_files(&root.join(dir), &mut files);
    }
    assert!(files.len() > 60, "found {} model files", files.len());
    let mut lenient = Vec::new();
    for path in &files {
        let text = std::fs::read_to_string(path).unwrap();
        let parsed = openflume_core::text::parse_text(&text);
        let Some(config) = parsed.config else {
            panic!("{path:?}: {:?}", parsed.errors)
        };
        let doc = serde_json::to_value(&config).unwrap();
        decode_network_config(&doc).unwrap_or_else(|e| panic!("{path:?}: {e}"));
        let mut pointers = Vec::new();
        object_pointers(&doc, String::new(), &mut pointers);
        for pointer in pointers {
            if is_open_map(&pointer) {
                continue;
            }
            let mut probe = doc.clone();
            probe
                .pointer_mut(&pointer)
                .and_then(Value::as_object_mut)
                .unwrap()
                .insert("zzUnknownKey".into(), Value::from(1.0));
            if decode_network_config(&probe).is_ok() {
                lenient.push(format!("{}: {pointer}", path.display()));
            }
        }
    }
    assert!(
        lenient.is_empty(),
        "accepted an unknown key:\n{}",
        lenient.join("\n")
    );
}
