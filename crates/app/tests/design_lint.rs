//! The design-token lint clippy cannot express: numeric literals passed to
//! `add_space`, `item_spacing`, `.size(`, `corner_radius(`, and raw colours
//! (`Color32::from_*`, `Color32::WHITE`, …) or `FontId` constructors, anywhere
//! in `crates/app/src` outside `ui/tokens.rs` (see docs/dev/design-system.md).
//!
//! Opt-in until the screens are migrated: `the_app_uses_tokens_only` runs
//! with `--features design-lint` and fails with `file:line` for every hit.
//! `OPENFLUME_DESIGN_LINT_REPORT=1 cargo test -p openflume-app --test
//! design_lint -- --nocapture` prints the count per file without failing.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The one file allowed to define values.
const TOKENS: &str = "ui/tokens.rs";

/// A rule: its name, and whether `code` (one line, comments stripped)
/// breaks it.
type Rule = (&'static str, fn(&str) -> bool);

fn rules() -> Vec<Rule> {
    /// A non-zero number literal right after `pat` (zero, "no gap", is not
    /// a design value).
    fn literal_after(code: &str, pat: &str) -> bool {
        code.match_indices(pat).any(|(i, _)| {
            let rest = code[i + pat.len()..].trim_start();
            let rest = rest.strip_prefix('-').unwrap_or(rest).trim_start();
            let num: String = rest
                .chars()
                .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '_')
                .collect();
            num.starts_with(|c: char| c.is_ascii_digit())
                && num
                    .trim_end_matches('.')
                    .parse::<f64>()
                    .is_ok_and(|v| v != 0.0)
        })
    }
    vec![
        ("add_space(<number>)", |c| literal_after(c, "add_space(")),
        ("item_spacing = <number>", |c| {
            c.contains("item_spacing")
                && (literal_after(c, "vec2(")
                    || literal_after(c, ".x =")
                    || literal_after(c, ".y ="))
        }),
        (".size(<number>)", |c| literal_after(c, ".size(")),
        ("corner_radius(<number>)", |c| {
            literal_after(c, "corner_radius(") || literal_after(c, "CornerRadius::same(")
        }),
        ("raw colour", |c| {
            c.contains("Color32::from_")
                || c.match_indices("Color32::").any(|(i, m)| {
                    let rest = &c[i + m.len()..];
                    rest.starts_with(|ch: char| ch.is_ascii_uppercase())
                })
        }),
        ("FontId constructor", |c| {
            [
                "FontId::new(",
                "FontId::proportional(",
                "FontId::monospace(",
            ]
            .iter()
            .any(|p| c.contains(p))
        }),
    ]
}

/// The code part of a line (`//` comments dropped; good enough for this
/// code base, which keeps `//` out of string literals on lines it lints).
fn code_of(line: &str) -> &str {
    match line.find("//") {
        Some(i) if !line[..i].contains('"') => &line[..i],
        _ => line,
    }
}

fn violations_in(text: &str) -> Vec<(usize, &'static str)> {
    let rules = rules();
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let code = code_of(line);
        if code.trim_start().starts_with("//") {
            continue;
        }
        for (name, broken) in &rules {
            if broken(code) {
                out.push((n + 1, *name));
            }
        }
    }
    out
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            rust_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// Every violation in `src/`: (path relative to `src`, line, rule).
fn scan() -> Vec<(String, usize, &'static str)> {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&src, &mut files);
    files.sort();
    let mut out = Vec::new();
    for f in files {
        let rel = f
            .strip_prefix(&src)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if rel == TOKENS {
            continue;
        }
        let text = std::fs::read_to_string(&f).unwrap();
        for (line, rule) in violations_in(&text) {
            out.push((rel.clone(), line, rule));
        }
    }
    out
}

#[test]
fn the_scanner_finds_each_rule_and_ignores_tokens_and_comments() {
    let hits = violations_in(
        "ui.add_space(6.0);\n\
         ui.spacing_mut().item_spacing = egui::vec2(8.0, 4.0);\n\
         ui.spacing_mut().item_spacing.x = 3.0;\n\
         RichText::new(t).size(11.0);\n\
         frame.corner_radius(4);\n\
         let c = Color32::from_rgb(1, 2, 3);\n\
         let w = Color32::WHITE;\n\
         let f = FontId::proportional(14.0);\n\
         // ui.add_space(6.0) in a comment\n\
         ui.add_space(space::S03);\n\
         let x = 2.0; // add_space(4.0)\n\
         let c = Color32::TRANSPARENT_ISH_NOT;\n\
         ui.spacing_mut().item_spacing.x = 0.0;",
    );
    let lines: Vec<usize> = hits.iter().map(|h| h.0).collect();
    assert_eq!(lines, [1, 2, 3, 4, 5, 6, 7, 8, 12], "{hits:?}");
}

#[test]
fn the_tokens_module_is_the_exempt_file() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    assert!(src.join(TOKENS).is_file());
    assert!(
        scan().iter().all(|(f, _, _)| f != TOKENS),
        "the tokens module is never reported"
    );
}

#[test]
fn report_violations_per_file() {
    if std::env::var_os("OPENFLUME_DESIGN_LINT_REPORT").is_none() {
        return;
    }
    let mut per_file: BTreeMap<String, BTreeMap<&str, usize>> = BTreeMap::new();
    let all = scan();
    for (f, _, rule) in &all {
        *per_file
            .entry(f.clone())
            .or_default()
            .entry(rule)
            .or_default() += 1;
    }
    let mut rows: Vec<_> = per_file.iter().collect();
    rows.sort_by_key(|(_, r)| std::cmp::Reverse(r.values().sum::<usize>()));
    println!("{} violations in {} files", all.len(), rows.len());
    for (f, r) in rows {
        let total: usize = r.values().sum();
        println!("{total:>4}  {f}  {r:?}");
    }
}

/// Files already on the design system: checked on every run, not only with
/// `--features design-lint` (`src/ui/setup/mod.rs` and `src/ui/form.rs`
/// also deny clippy's token bans unconditionally).
const MIGRATED: [&str; 2] = ["ui/setup/", "ui/form.rs"];

#[test]
fn the_setup_pages_use_tokens_only() {
    let hits: Vec<String> = scan()
        .into_iter()
        .filter(|(f, _, _)| MIGRATED.iter().any(|m| f.starts_with(m)))
        .map(|(f, l, r)| format!("crates/app/src/{f}:{l}: {r}"))
        .collect();
    assert!(
        hits.is_empty(),
        "{} design-token violations in migrated files (use ui::tokens):\n{}",
        hits.len(),
        hits.join("\n")
    );
}

#[cfg(feature = "design-lint")]
#[test]
fn the_app_uses_tokens_only() {
    let all = scan();
    let list: Vec<String> = all
        .iter()
        .map(|(f, l, r)| format!("crates/app/src/{f}:{l}: {r}"))
        .collect();
    assert!(
        list.is_empty(),
        "{} design-token violations (use ui::tokens):\n{}",
        list.len(),
        list.join("\n")
    );
}
