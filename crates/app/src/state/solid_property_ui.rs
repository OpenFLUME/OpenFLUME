//! Display helpers for solid-property specs (the pure half of
//! `solidPropertyUi.ts`): human material names and the one-phrase spec summary
//! shown next to a "Current" baseline in the sweep option picker.

use serde_json::Value;

use super::format::format_sig;

/// Human-facing material names (raw registry keys stay the stored value).
pub fn material_label(key: &str) -> &str {
    match key {
        "ofhc-copper" => "OFHC copper",
        "grcop-84" => "GRCop-84",
        "aluminum-6061-t6" => "Aluminum 6061-T6",
        "stainless-steel-304" => "Stainless steel 304",
        "stainless-steel-316" => "Stainless steel 316",
        "inconel-718" => "Inconel 718",
        "ptfe" => "PTFE (Teflon)",
        "g10-cr-normal" => "G-10 CR (normal direction)",
        "g10-cr-warp" => "G-10 CR (warp direction)",
        other => other,
    }
}

/// One-phrase summary of a property spec in its JSON form (a number, `{ expr }`,
/// `{ table }`, `{ material }`, `{ expression }` or `{ timeTable }`); `—` for
/// an absent one.
pub fn spec_summary_short(spec: Option<&Value>) -> String {
    let Some(spec) = spec else {
        return "—".into();
    };
    if let Some(v) = spec.as_f64() {
        return format_sig(v, 4);
    }
    let Some(map) = spec.as_object() else {
        return "—".into();
    };
    if map.contains_key("expr") && !map.contains_key("expression") {
        return "formula".into();
    }
    if let Some(table) = map.get("table").and_then(Value::as_array) {
        return format!("{}-pt table", table.len());
    }
    if let Some(m) = map.get("material").and_then(Value::as_str) {
        return material_label(m).to_string();
    }
    if map.contains_key("expression") {
        return "T equation".into();
    }
    let n = map
        .get("timeTable")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    format!("{n}-pt time table")
}
