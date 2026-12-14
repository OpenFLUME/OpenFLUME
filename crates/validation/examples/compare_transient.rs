//! `cargo run -p openflume-validation --release --example compare_transient -- a.json b.json [--steps N]`
//!
//! Element-wise comparison of two saved `TransientResult` JSON files
//! (`scripts/compare-transient-results.ts`).

use openflume_validation::compare_transient::compare_transient_results;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let files: Vec<&String> = args
        .iter()
        .filter(|a| !a.starts_with("--"))
        .take(2)
        .collect();
    if files.len() < 2 {
        eprintln!("usage: compare_transient a.json b.json [--steps N]");
        std::process::exit(2);
    }
    let steps = args
        .iter()
        .position(|a| a == "--steps")
        .and_then(|i| args.get(i + 1))
        .and_then(|s| s.parse::<usize>().ok());
    let read = |f: &str| -> serde_json::Value {
        let text = std::fs::read_to_string(f).unwrap_or_else(|e| {
            eprintln!("{f}: {e}");
            std::process::exit(2)
        });
        serde_json::from_str(&text).unwrap_or_else(|e| {
            eprintln!("{f}: {e}");
            std::process::exit(2)
        })
    };
    match compare_transient_results(&read(files[0]), &read(files[1]), steps) {
        Ok(c) => print!("{}", c.format()),
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    }
}
