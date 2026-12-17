//! Every character the UI can show has a glyph in the font chain
//! (`theme::apply`): the primary face, the icon font and the fallback faces
//! of `theme::FALLBACK_FONTS`.  A missing glyph renders as a box (`ṁ` did).
//!
//! The text the app shows comes from string and char literals in the app
//! and core crates (labels, help, validation messages, unit symbols,
//! catalogue names), the shipped examples (notes, labels) and the fluid
//! catalogue; the test scans them all.

// Probes the font chain directly, below the type tokens.
#![allow(clippy::disallowed_methods)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The string and char literals of a Rust source file (comments skipped,
/// escapes decoded, raw strings included).
fn literals(src: &str) -> Vec<String> {
    let b: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        let next = b.get(i + 1).copied();
        if c == '/' && next == Some('/') {
            while i < b.len() && b[i] != '\n' {
                i += 1;
            }
        } else if c == '/' && next == Some('*') {
            let mut depth = 0;
            while i < b.len() {
                if b[i] == '/' && b.get(i + 1) == Some(&'*') {
                    depth += 1;
                    i += 2;
                } else if b[i] == '*' && b.get(i + 1) == Some(&'/') {
                    depth -= 1;
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    i += 1;
                }
            }
        } else if c == 'r'
            && (next == Some('"') || next == Some('#'))
            && !b
                .get(i.wrapping_sub(1))
                .is_some_and(|p| p.is_alphanumeric() || *p == '_')
        {
            // raw string r"..." / r#"..."#
            let mut j = i + 1;
            let mut hashes = 0;
            while b.get(j) == Some(&'#') {
                hashes += 1;
                j += 1;
            }
            if b.get(j) != Some(&'"') {
                i += 1;
                continue;
            }
            j += 1;
            let start = j;
            loop {
                if j >= b.len() {
                    break;
                }
                if b[j] == '"' && (0..hashes).all(|k| b.get(j + 1 + k) == Some(&'#')) {
                    break;
                }
                j += 1;
            }
            out.push(b[start..j.min(b.len())].iter().collect());
            i = j + 1 + hashes;
        } else if c == '"' {
            let mut s = String::new();
            i += 1;
            while i < b.len() && b[i] != '"' {
                if b[i] == '\\' {
                    i += 1;
                    match b.get(i) {
                        Some('u') => {
                            let close = (i..b.len()).find(|k| b[*k] == '}').unwrap_or(i);
                            let hex: String = b[i + 2..close].iter().collect();
                            if let Some(ch) =
                                u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32)
                            {
                                s.push(ch);
                            }
                            i = close;
                        }
                        Some('\n') => {
                            while b.get(i + 1).is_some_and(|c| c.is_whitespace()) {
                                i += 1;
                            }
                        }
                        _ => {}
                    }
                } else {
                    s.push(b[i]);
                }
                i += 1;
            }
            out.push(s);
            i += 1;
        } else if c == '\'' {
            // a char literal: 'x', '\n', '\u{..}'; anything else is a lifetime
            if next == Some('\\') {
                if b.get(i + 2) == Some(&'u') {
                    let close = (i..b.len()).find(|k| b[*k] == '}').unwrap_or(i);
                    let hex: String = b[i + 4..close].iter().collect();
                    if let Some(ch) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                        out.push(ch.to_string());
                    }
                    i = close + 2;
                } else {
                    i += 4;
                }
            } else if b.get(i + 2) == Some(&'\'') {
                if let Some(ch) = next {
                    out.push(ch.to_string());
                }
                i += 3;
            } else {
                i += 1;
            }
        } else {
            i += 1;
        }
    }
    out
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            rust_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// Every character of shown text, with one place it comes from.
fn shown_chars() -> BTreeMap<char, String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut chars = BTreeMap::new();
    let mut add = |text: &str, from: &str| {
        for ch in text.chars() {
            // line/paragraph separators and other whitespace are layout,
            // not glyphs
            if !ch.is_control() && !ch.is_whitespace() {
                chars.entry(ch).or_insert_with(|| from.to_string());
            }
        }
    };
    let mut files = Vec::new();
    rust_files(&root.join("crates/app/src"), &mut files);
    rust_files(&root.join("crates/core/src"), &mut files);
    for f in &files {
        let src = std::fs::read_to_string(f).unwrap();
        for lit in literals(&src) {
            add(
                &lit,
                &f.strip_prefix(&root).unwrap_or(f).display().to_string(),
            );
        }
    }
    for e in std::fs::read_dir(root.join("examples")).unwrap().flatten() {
        let p = e.path();
        if p.extension().is_some_and(|x| x == "fn" || x == "json") {
            add(
                &std::fs::read_to_string(&p).unwrap(),
                &p.strip_prefix(&root).unwrap_or(&p).display().to_string(),
            );
        }
    }
    for row in openflume_app::state::fluids_ui::coolant_rows("") {
        add(row.name, "coolant catalogue");
        add(row.description, "coolant catalogue");
    }
    for e in openflume_core::fluids::catalogue::FLUID_CATALOGUE.iter() {
        add(e.name, "fluid catalogue");
        add(e.cas, "fluid catalogue");
        for a in e.aliases {
            add(a, "fluid catalogue");
        }
    }
    chars
}

#[test]
fn every_shown_character_has_a_glyph() {
    let ctx = egui::Context::default();
    openflume_app::ui::theme::apply(&ctx);
    // fonts are (re)built at the start of a pass
    ctx.run_ui(egui::RawInput::default(), |_| {})
        .textures_delta
        .clear();
    let chars = shown_chars();
    let mut missing = Vec::new();
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        let font = egui::FontId::new(12.0, family.clone());
        for (ch, from) in &chars {
            if !ctx.fonts_mut(|f| f.has_glyph(&font, *ch)) {
                missing.push(format!("{family:?} U+{:04X} {ch:?} ({from})", *ch as u32));
            }
        }
    }
    assert!(
        missing.is_empty(),
        "{} characters have no glyph:\n{}",
        missing.len(),
        missing.join("\n")
    );
}

#[test]
fn the_literal_scanner_reads_strings_chars_and_escapes() {
    let src = r##"
        // "comment"
        /* "block" */
        let a = "ṁ\u{2192}"; let b = 'Δ'; let c = r#"raw "q""#; fn f<'a>(x: &'a str) {}
    "##;
    assert_eq!(literals(src), ["ṁ→", "Δ", "raw \"q\""]);
}
