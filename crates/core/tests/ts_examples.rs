//! Every example network the TypeScript build ships (serialised by the
//! TypeScript text projection into `tests/fixtures/examples/*.fn`) loads
//! unchanged through the Rust decoder and survives a lossless text round trip.

use std::fs;
use std::path::PathBuf;

use openflume_core::text::{parse_text_with_validator, serialize_text};
use openflume_core::validate::references::validate_references;

fn fixtures() -> Vec<(String, String)> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/examples");
    let mut out: Vec<(String, String)> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "fn"))
        .map(|p| {
            (
                p.file_name().unwrap().to_string_lossy().into_owned(),
                fs::read_to_string(&p).unwrap(),
            )
        })
        .collect();
    out.sort();
    out
}

#[test]
fn has_the_expected_corpus() {
    assert!(fixtures().len() >= 25, "example corpus went missing");
}

#[test]
fn every_ts_example_decodes_and_round_trips() {
    for (name, text) in fixtures() {
        // The semantic validator is not ported yet; referential integrity is
        // the part of it this crate owns.
        let parsed = parse_text_with_validator(&text, &validate_references);
        assert!(parsed.errors.is_empty(), "{name}: {:?}", parsed.errors);
        let config = parsed.config.expect(&name);
        assert_eq!(parsed.document.as_ref(), Some(&config), "{name}");

        let rewritten = serialize_text(&config);
        let reparsed = parse_text_with_validator(&rewritten, &validate_references);
        assert!(reparsed.errors.is_empty(), "{name}: {:?}", reparsed.errors);
        assert_eq!(reparsed.config.as_ref(), Some(&config), "{name}: lossless");
        assert_eq!(serialize_text(&config), rewritten, "{name}: stable");
    }
}
