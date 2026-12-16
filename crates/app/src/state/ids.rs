//! Id minting, file-name hygiene and placement of new canvas elements
//! (the pure half of `src/ui/utils.ts`).

use std::borrow::Borrow;
use std::collections::HashSet;
use std::hash::Hash;

/// First free `<prefix><n>` (n from 1), of the same id type as `existing`
/// (a `NodeId` among node ids, a `String` for notes and groups).
pub fn create_id<T>(prefix: &str, existing: &HashSet<T>) -> T
where
    T: Borrow<str> + Hash + Eq + From<String>,
{
    let mut i = 1;
    while existing.contains(format!("{prefix}{i}").as_str()) {
        i += 1;
    }
    T::from(format!("{prefix}{i}"))
}

/// Filesystem-safe file name stem: keeps word chars / dots / dashes, collapses
/// the rest to `_`.
pub fn safe_filename(name: &str) -> String {
    let mut out = String::new();
    let mut pending_sep = false;
    for ch in name.trim().chars() {
        if ch.is_alphanumeric() && ch.is_ascii() || ch == '_' || ch == '.' || ch == '-' {
            if pending_sep {
                out.push('_');
                pending_sep = false;
            }
            out.push(ch);
        } else {
            pending_sep = true;
        }
    }
    if pending_sep {
        out.push('_');
    }
    let collapsed = collapse_underscores(&out);
    let trimmed = collapsed.trim_matches('_');
    if trimmed.is_empty() {
        "network".into()
    } else {
        trimmed.to_string()
    }
}

fn collapse_underscores(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev = false;
    for ch in s.chars() {
        if ch == '_' {
            if !prev {
                out.push(ch);
            }
            prev = true;
        } else {
            out.push(ch);
            prev = false;
        }
    }
    out
}

/// File extension of the canonical text-projection save format.
pub const MODEL_FILE_EXTENSION: &str = ".fn";

/// Default save name: filesystem-safe stem from the network name + `.fn`.
pub fn model_file_name(network_name: &str) -> String {
    format!("{}{MODEL_FILE_EXTENSION}", safe_filename(network_name))
}

/// Axis-aligned rectangle in flow coordinates (blocked placement regions).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlowRect {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

/// Pick a drop position for a new canvas element: start at `(cx, cy)` (usually
/// the viewport centre) and spiral outward until the spot does not overlap any
/// existing position or fall inside a blocked rect.  Snaps to the 15 px grid.
pub fn find_free_position(
    taken: &[(f64, f64)],
    cx: f64,
    cy: f64,
    blocked: &[FlowRect],
) -> (f64, f64) {
    use openflume_core::js_compat::js_round;
    const SPACING: f64 = 110.0;
    let snap = |v: f64| js_round(v / 15.0) * 15.0;
    let in_blocked = |x: f64, y: f64| {
        blocked
            .iter()
            .any(|r| x >= r.x0 && x <= r.x1 && y >= r.y0 && y <= r.y1)
    };
    let collides = |x: f64, y: f64| {
        in_blocked(x, y)
            || taken
                .iter()
                .any(|p| (p.0 - x).hypot(p.1 - y) < SPACING * 0.9)
    };
    if !collides(cx, cy) {
        return (snap(cx), snap(cy));
    }
    for ring in 1..=12 {
        let steps = ring * 8;
        for i in 0..steps {
            let angle = (i as f64 / steps as f64) * std::f64::consts::PI * 2.0;
            let x = cx + angle.cos() * SPACING * ring as f64;
            let y = cy + angle.sin() * SPACING * ring as f64;
            if !collides(x, y) {
                return (snap(x), snap(y));
            }
        }
    }
    (snap(cx + SPACING * 13.0), snap(cy))
}

/// Identity of a model SESSION, as opposed to its content: minted whenever a
/// model is replaced wholesale and kept across edits.  `now_millis` and
/// `entropy` are injected so the policy stays deterministic in tests.
pub fn new_document_token(now_millis: u64, entropy: u64) -> String {
    format!(
        "doc-{}-{}",
        base36(now_millis),
        base36(entropy % 36u64.pow(8))
    )
}

fn base36(mut n: u64) -> String {
    if n == 0 {
        return "0".into();
    }
    let mut digits = Vec::new();
    while n > 0 {
        digits.push(std::char::from_digit((n % 36) as u32, 36).unwrap());
        n /= 36;
    }
    digits.iter().rev().collect()
}
