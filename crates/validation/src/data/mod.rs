//! Digitized experimental data (`validation/data/digitized/**`).
//!
//! The TypeScript tree generated committed data modules from the CSVs
//! (`scripts/build-experimental-data.ts`, `scripts/build-nbs-trace-corpus.ts`)
//! because a plain TS module imports identically in Node, tsx, vitest, Vite
//! and the browser.  Rust has the same property for free: the CSVs are
//! embedded with `include_str!` and parsed lazily by the code below, which
//! ports the generators' parsers and integrity checks one for one.  There is
//! no generated code to keep in sync, hence no `--check` mode; the source
//! hash (SHA-256 over the sorted file names and bytes, as in the generators)
//! is computed from the embedded bytes, and `tests/experimental_data.rs`
//! pins it — and every transcribed number — against the TypeScript
//! generator output (`tests/golden/experimental_data.json`).

mod experimental;
mod nbs_trace;

use sha2::{Digest, Sha256};

pub use experimental::*;
pub use nbs_trace::*;

/// `Number(s)` for the strings the generators feed it: `""` → 0, otherwise
/// a decimal literal (the CSVs contain nothing JS would read as hex/binary),
/// `NaN` when unparsable.
pub(crate) fn js_number(s: &str) -> f64 {
    let t = js_trim(s);
    if t.is_empty() {
        return 0.0;
    }
    match t {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    // Rust accepts "inf"/"nan"/"infinity" spellings that JS reads as NaN.
    if t.bytes()
        .any(|b| b.is_ascii_alphabetic() && b != b'e' && b != b'E')
    {
        return f64::NAN;
    }
    t.parse::<f64>().unwrap_or(f64::NAN)
}

/// `String.prototype.trim`: Unicode whitespace plus the BOM.
pub(crate) fn js_trim(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
}

/// SHA-256 over the sorted `(file, bytes)` pairs, `file \0 bytes \0` each —
/// the source-content hash of both generators.
pub(crate) fn source_hash(files: &[(&str, &str)]) -> String {
    let mut sorted: Vec<&(&str, &str)> = files.iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(b.0));
    let mut h = Sha256::new();
    for (name, text) in sorted {
        h.update(name.as_bytes());
        h.update([0u8]);
        h.update(text.as_bytes());
        h.update([0u8]);
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

macro_rules! digitized {
    ($rel:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../validation/data/digitized/",
            $rel
        ))
    };
}
pub(crate) use digitized;

/// Directory of the digitized CSVs (tests re-read the files from disk to
/// check the embedded copies and the blocked sources).
pub fn digitized_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../validation/data/digitized")
}
