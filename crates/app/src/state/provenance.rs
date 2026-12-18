//! Report / export provenance.
//!
//! Every exported artifact carries a self-describing block: model name, ISO
//! generation timestamp, solve mode, key solver settings and a content hash of
//! the exact config that produced the numbers.  The hash is the audit trail
//! (and the staleness key of run history), so it is reproduced bit-for-bit:
//! numbers are rendered the way `JSON.stringify` renders them
//! ([`js_number_to_string`]) and object keys are ordered by UTF-16 code unit,
//! like `Array.prototype.sort()`.  A hash computed here therefore equals the
//! one OpenFLUME 0.4 recorded for the same model.
//!
//! The hashed view excludes canvas annotations (see [`hashable_config`]): the
//! hash identifies what produced the numbers, not the prose written beside it.
//!
//! Hash labels: a real SHA-256 is labelled `config_sha256`; the synchronous
//! 64-bit FNV-1a is labelled `config_hash`, never "SHA".  Run records use the
//! FNV hash so record-keeping never has to be expensive.

use std::cmp::Ordering;
use std::fmt::Write as _;

use openflume_core::js_compat::js_number_to_string;
use openflume_core::schema::{NetworkConfig, SolveMode};
use serde_json::Value;
use sha2::{Digest, Sha256};

/// Compare like JavaScript's default string sort (UTF-16 code units), which
/// differs from byte order only for supplementary-plane characters.
pub fn js_str_cmp(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

/// JSON with object keys sorted recursively: stable across key order.
/// `null` renders as `null`; `-0` as `0`; numbers keep full precision.
pub fn stable_stringify(value: &Value) -> String {
    let mut out = String::new();
    write_stable(value, &mut out);
    out
}

fn write_stable(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => {
            // A non-finite number cannot occur in a `Value`; JSON.stringify
            // would print `null` for one.
            out.push_str(&n.as_f64().map_or_else(
                || "null".to_string(),
                |f| {
                    if f.is_finite() {
                        js_number_to_string(f)
                    } else {
                        "null".to_string()
                    }
                },
            ));
        }
        Value::String(s) => out.push_str(&serde_json::to_string(s).expect("a string serializes")),
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_stable(item, out);
            }
            out.push(']');
        }
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort_by(|a, b| js_str_cmp(a, b));
            out.push('{');
            for (i, key) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(key).expect("a key serializes"));
                out.push(':');
                write_stable(&map[key.as_str()], out);
            }
            out.push('}');
        }
    }
}

/// 64-bit FNV-1a over the UTF-8 bytes, 16 hex digits.  Deterministic and
/// fast: NOT a cryptographic hash.
pub fn fnv1a64_hex(text: &str) -> String {
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.bytes() {
        h ^= u64::from(byte);
        h = h.wrapping_mul(PRIME);
    }
    format!("{h:016x}")
}

/// Lower-case hex SHA-256 of the exact bytes.
pub fn sha256_hex(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());
    let mut out = String::with_capacity(64);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Entity arrays whose ORDER is presentation, not physics.
const ORDERED_ENTITY_KEYS: [&str; 6] = [
    "nodes",
    "branches",
    "solidNodes",
    "conductors",
    "interfaces",
    "groups",
];

/// The config as it matters to the numbers.
///
/// Two things are canonicalised away:
///
/// * `notes` are stripped.  The hash claims "these settings produced these
///   numbers", and a note the solver never reads cannot change them, so
///   documenting a model must not invalidate a pinned baseline.
/// * entity arrays are sorted by id.  Two configs that differ only in the order
///   elements are listed describe the same network (the solver solves the same
///   equations and publishes the same id-keyed results), so reordering the
///   project outline must not mark results stale either.  Array order still
///   round-trips through the `.fn` text; it is simply not part of the model's
///   identity.
pub fn hashable_config(config: &NetworkConfig) -> Value {
    let mut value = serde_json::to_value(config).unwrap_or(Value::Null);
    if let Value::Object(map) = &mut value {
        map.remove("notes");
        for key in ORDERED_ENTITY_KEYS {
            if let Some(Value::Array(list)) = map.get_mut(key) {
                list.sort_by(|a, b| js_str_cmp(entity_id(a), entity_id(b)));
            }
        }
    }
    value
}

fn entity_id(value: &Value) -> &str {
    value.get("id").and_then(Value::as_str).unwrap_or("")
}

fn canonical_config_string(config: &NetworkConfig) -> String {
    stable_stringify(&hashable_config(config))
}

/// Synchronous stable config hash (FNV-1a/64).  Used for run-record labels.
pub fn config_hash(config: &NetworkConfig) -> String {
    fnv1a64_hex(&canonical_config_string(config))
}

/// Real SHA-256 of the canonical config string.
pub fn config_sha256(config: &NetworkConfig) -> String {
    sha256_hex(&canonical_config_string(config))
}

/// Compact solver-settings summary, e.g. `tol=1e-8; maxIter=500; dt=2s; end=200s`.
pub fn settings_summary(config: &NetworkConfig) -> String {
    let s = &config.settings;
    let mut parts = vec![
        format!("tol={}", js_number_to_string(s.tolerance)),
        format!("maxIter={}", js_number_to_string(s.max_iterations as f64)),
    ];
    if let Some(relax) = s.relaxation {
        parts.push(format!("relax={}", js_number_to_string(relax)));
    }
    if s.mode == SolveMode::Transient {
        let stepping = s
            .time_stepping
            .and_then(|t| serde_json::to_value(t).ok())
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_else(|| "fixed".to_string());
        parts.push(format!("stepping={stepping}"));
        if let Some(dt) = s.dt {
            parts.push(format!("dt={}s", js_number_to_string(dt)));
        }
        if let Some(end) = s.end_time {
            parts.push(format!("end={}s", js_number_to_string(end)));
        }
    }
    parts.join("; ")
}

fn mode_name(config: &NetworkConfig) -> &'static str {
    match config.settings.mode {
        SolveMode::Steady => "steady",
        SolveMode::Transient => "transient",
    }
}

/// `YYYY-MM-DDTHH:MM:SS.mmmZ` for a Unix time in milliseconds (the shape of
/// `Date.prototype.toISOString`).
pub fn iso_timestamp(unix_millis: i64) -> String {
    let secs = unix_millis.div_euclid(1000);
    let millis = unix_millis.rem_euclid(1000);
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    // Howard Hinnant's civil-from-days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { year + 1 } else { year };
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{millis:03}Z",
        sod / 3600,
        (sod % 3600) / 60,
        sod % 60
    )
}

/// The current wall-clock time as an ISO string.
pub fn iso_now() -> String {
    let ms = web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64);
    iso_timestamp(ms)
}

/// One-line human provenance footer for chart exports.
pub fn provenance_footer(config: &NetworkConfig, generated: &str) -> String {
    let name = &config.meta.name;
    let name: String = if name.encode_utf16().count() > 64 {
        // JS slices by UTF-16 unit; this keeps whole characters.
        let head: String = name.chars().take(61).collect();
        format!("{head}…")
    } else {
        name.clone()
    };
    format!(
        "{name} · {generated} · mode={} · {} · sha256:{}",
        mode_name(config),
        settings_summary(config),
        &config_sha256(config)[..12]
    )
}

/// CSV comment header lines (`# key=value`), Excel-compatible (they import as
/// ordinary single-cell rows above the header row).
pub fn provenance_comment_lines(config: &NetworkConfig, generated: &str) -> Vec<String> {
    vec![
        format!("# model={}", config.meta.name),
        format!("# generated={generated}"),
        format!("# mode={}", mode_name(config)),
        format!("# settings={}", settings_summary(config)),
        format!("# config_sha256={}", config_sha256(config)),
    ]
}
