//! Provenance guard for the embedded experimental tables (port of
//! `experimentalData.test.ts`): the embedded SHA-256 matches the CSVs on
//! disk, every table carries its source citation and its full row count.
//! Plus the cross-check that the Rust parser transcribes exactly what the
//! TypeScript generator wrote (`golden/experimental_data.json`).

mod support;

use std::fs;

use openflume_validation::data::{
    Cell, EXPERIMENTAL_DATASET_VERSION, experimental_source_files, experimental_source_hash_sha256,
    experimental_source_text, experimental_tables,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use support::{assert_json_close, digitized_dir, golden};

fn cell_json(c: &Cell) -> Value {
    match c {
        Cell::Num(v) => json!(v),
        Cell::Str(s) => json!(s),
        Cell::Null => Value::Null,
    }
}

#[test]
fn embedded_sha256_matches_the_source_csvs_on_disk() {
    let mut hash = Sha256::new();
    let mut files = experimental_source_files();
    files.sort_unstable();
    for f in &files {
        hash.update(f.as_bytes());
        hash.update([0u8]);
        hash.update(fs::read(digitized_dir().join(f)).unwrap());
        hash.update([0u8]);
    }
    let disk: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(disk, experimental_source_hash_sha256());
    // and the embedded copies are the files on disk, byte for byte.
    for f in &files {
        assert_eq!(
            experimental_source_text(f).unwrap().as_bytes(),
            fs::read(digitized_dir().join(f)).unwrap().as_slice(),
            "{f}"
        );
    }
}

#[test]
fn every_source_file_is_transcribed_with_its_citation_and_full_row_count() {
    let tables = experimental_tables();
    let mut got: Vec<&str> = tables.iter().map(|(_, t)| t.file).collect();
    got.sort_unstable();
    assert_eq!(got, experimental_source_files());
    for (name, t) in &tables {
        let prov = t.provenance.join("\n");
        assert!(
            ["NASA", "NBS", "National Bureau"]
                .iter()
                .any(|k| prov.contains(k)),
            "{name}: provenance lacks a source citation"
        );
        let text = fs::read_to_string(digitized_dir().join(t.file)).unwrap();
        let csv_rows = text
            .split('\n')
            .map(|l| l.strip_suffix('\r').unwrap_or(l))
            .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
            .count();
        assert_eq!(t.rows.len(), csv_rows - 1, "{name}");
        for r in &t.rows {
            assert_eq!(r.len(), t.columns.len(), "{name}");
        }
    }
}

#[test]
fn transcription_equals_the_typescript_generator_output() {
    let g = golden("experimental_data.json");
    assert_eq!(g["version"], EXPERIMENTAL_DATASET_VERSION);
    // The TypeScript hash is the pin: the Rust hash over the same bytes.
    assert_eq!(
        g["sourceHash"].as_str().unwrap(),
        experimental_source_hash_sha256()
    );
    let want_files: Vec<&str> = g["sourceFiles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f.as_str().unwrap())
        .collect();
    assert_eq!(want_files, experimental_source_files());

    let tables = experimental_tables();
    let gt = g["tables"].as_object().unwrap();
    assert_eq!(tables.len(), gt.len());
    for (name, t) in tables {
        let want = &gt[name];
        let have = json!({
            "file": t.file,
            "provenance": t.provenance,
            "columns": t.columns,
            "rows": t.rows.iter().map(|r| r.iter().map(cell_json).collect::<Vec<_>>()).collect::<Vec<_>>(),
        });
        assert_json_close(&have, want, 0.0, name);
    }
}
