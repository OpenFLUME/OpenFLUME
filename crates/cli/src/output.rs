//! Rendering results: JSON, CSV and a human-readable summary.
//!
//! All three work on the core's JSON result object (`Solution::to_value`), so
//! the field names are exactly those of the schema.

use std::fmt::Write as _;

use serde_json::Value;

use crate::run::Solution;

/// The entity tables of a result, in report order, with the singular used in
/// CSV column names.
pub const ENTITY_TABLES: [(&str, &str); 8] = [
    ("nodes", "node"),
    ("branches", "branch"),
    ("solidNodes", "solid"),
    ("conductors", "conductor"),
    ("junctions", "junction"),
    ("shafts", "shaft"),
    ("interfaces", "interface"),
    ("tanks", "tank"),
];

#[must_use]
pub fn to_json(solution: &Solution, compact: bool) -> String {
    value_to_json(&solution.to_value(), compact)
}

/// A JSON value as the CLI prints results (pretty unless `compact`, newline
/// terminated).
#[must_use]
pub fn value_to_json(value: &Value, compact: bool) -> String {
    let mut text = if compact {
        serde_json::to_string(value)
    } else {
        serde_json::to_string_pretty(value)
    }
    .expect("a result value serializes");
    text.push('\n');
    text
}

/// A CSV field: quoted when it contains a delimiter, quote or newline.
#[must_use]
pub fn csv_field(text: &str) -> String {
    if text.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_string()
    }
}

/// Plain scalars as they appear in a CSV cell. `null` (a non-finite number in
/// the result) is written as `nan` so a spreadsheet or pandas reads it as
/// missing rather than as zero.
#[must_use]
pub fn csv_cell(value: &Value) -> String {
    match value {
        Value::Null => "nan".into(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => csv_field(s),
        other => csv_field(&other.to_string()),
    }
}

fn is_scalar(value: &Value) -> bool {
    matches!(
        value,
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_)
    )
}

/// CSV of a result.
///
/// * Steady: long form, one row per scalar — `kind,id,quantity,value`
///   (the energy closure as `result,energyClosure,<field>,<value>`).
/// * Transient: wide form, one row per accepted step — `time` plus one
///   column `kind.id.quantity` for every per-step history.
///
/// Nested values (mass fractions, capillary state, ...) are not flattened;
/// use `--json` for those.
pub fn to_csv(solution: &Solution) -> String {
    let value = solution.to_value();
    let mut out = String::new();
    match solution {
        Solution::Steady(_) => {
            out.push_str("kind,id,quantity,value\n");
            for (table, kind) in ENTITY_TABLES {
                let Some(Value::Object(group)) = value.get(table) else {
                    continue;
                };
                for (id, entity) in group {
                    let Value::Object(fields) = entity else {
                        continue;
                    };
                    for (quantity, v) in flat_fields(fields) {
                        if is_scalar(v) {
                            let _ = writeln!(
                                out,
                                "{kind},{},{},{}",
                                csv_field(id),
                                csv_field(&quantity),
                                csv_cell(v)
                            );
                        }
                    }
                }
            }
            // Result-level scalars of the energy closure, one row each, under
            // kind `result`.
            if let Some(Value::Object(fields)) = value.get("energyClosure") {
                for (quantity, v) in fields {
                    if is_scalar(v) {
                        let _ = writeln!(
                            out,
                            "result,energyClosure,{},{}",
                            csv_field(quantity),
                            csv_cell(v)
                        );
                    }
                }
            }
        }
        Solution::Transient(_) => {
            let times = value
                .get("times")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let mut header = vec!["time".to_string()];
            let mut columns: Vec<&Vec<Value>> = Vec::new();
            for (table, kind) in ENTITY_TABLES {
                let Some(Value::Object(group)) = value.get(table) else {
                    continue;
                };
                for (id, entity) in group {
                    let Value::Object(fields) = entity else {
                        continue;
                    };
                    for (quantity, series) in flat_fields(fields) {
                        if let Value::Array(items) = series
                            && items.len() == times.len()
                            && items.iter().all(is_scalar)
                        {
                            header.push(csv_field(&format!("{kind}.{id}.{quantity}")));
                            columns.push(items);
                        }
                    }
                }
            }
            out.push_str(&header.join(","));
            out.push('\n');
            for (i, t) in times.iter().enumerate() {
                out.push_str(&csv_cell(t));
                for col in &columns {
                    out.push(',');
                    out.push_str(&csv_cell(&col[i]));
                }
                out.push('\n');
            }
        }
    }
    out
}

/// An entity's fields with the nested nozzle and turbomachine performance
/// blocks spread out as `nozzle.<quantity>` and `turbomachine.<quantity>`.
fn flat_fields(fields: &serde_json::Map<String, Value>) -> Vec<(String, &Value)> {
    let mut out = Vec::new();
    for (quantity, v) in fields {
        match v {
            Value::Object(inner)
                if quantity == "nozzle"
                    || quantity == "turbomachine"
                    || quantity == "memberTorques" =>
            {
                for (q, iv) in inner {
                    out.push((format!("{quantity}.{q}"), iv));
                }
            }
            _ => out.push((quantity.clone(), v)),
        }
    }
    out
}

fn num(value: Option<&Value>) -> Option<f64> {
    match value? {
        Value::Number(n) => n.as_f64(),
        _ => None,
    }
}

/// The last element of a history, or the scalar itself.
fn last_or_scalar(value: Option<&Value>) -> Option<f64> {
    match value? {
        Value::Array(items) => num(items.last()),
        v => num(Some(v)),
    }
}

fn fmt_g(v: Option<f64>) -> String {
    match v {
        Some(v) => format!("{v:.6e}"),
        None => "—".to_string(),
    }
}

/// A human-readable summary: status line, then node pressures/temperatures and
/// branch flows (the final state for a transient).
pub fn to_summary(solution: &Solution) -> String {
    let value = solution.to_value();
    let mut out = String::new();
    let converged = solution.converged();
    match solution {
        Solution::Steady(r) => {
            let shaft_solves = r
                .shafts
                .as_ref()
                .and_then(|m| m.values().find_map(|s| s.iterations))
                .map_or(String::new(), |n| format!(" ({n} shaft speed solves)"));
            let _ = writeln!(
                out,
                "steady: {} after {} Newton iterations{shaft_solves}, residual {:.3e}",
                if converged {
                    "converged"
                } else {
                    "NOT converged"
                },
                r.newton_iterations.unwrap_or(0),
                r.residual
            );
            if let Some(c) = &r.energy_closure {
                let _ = writeln!(
                    out,
                    "energy closure: global {:.3e} W ({:.2e}), worst node {} {:.3e} W ({:.2e}) of {:.4e} W throughput; bound {:.0e}",
                    c.global_w,
                    c.global_relative,
                    c.worst_node.as_ref().map_or("-", |n| n.as_str()),
                    c.worst_node_w,
                    c.worst_node_relative,
                    c.scale_w,
                    c.bound,
                );
            }
        }
        Solution::Transient(r) => {
            let steps = r.times.len().saturating_sub(1);
            let t_end = r.times.last().copied().unwrap_or(f64::NAN);
            let _ = writeln!(
                out,
                "transient: {} — {steps} steps to t = {t_end} s (final state below)",
                if converged {
                    "converged"
                } else {
                    "NOT converged"
                },
            );
        }
    }
    if solution.aborted() {
        out.push_str("the solve stopped early (canceled or ended by a stop rule)\n");
    }
    if let Some(Value::Array(warnings)) = value.get("warnings") {
        for w in warnings.iter().filter_map(Value::as_str) {
            let _ = writeln!(out, "warning: {w}");
        }
    }
    let width = |table: &str| -> usize {
        value
            .get(table)
            .and_then(Value::as_object)
            .map(|g| g.keys().map(|k| k.chars().count()).max().unwrap_or(0))
            .unwrap_or(0)
            .max(2)
    };
    if let Some(Value::Object(nodes)) = value.get("nodes") {
        let w = width("nodes");
        let _ = writeln!(
            out,
            "\n{:<w$}  {:>14}  {:>14}  {:>14}",
            "node", "P [Pa]", "T [K]", "rho [kg/m3]"
        );
        for (id, n) in nodes {
            let _ = writeln!(
                out,
                "{id:<w$}  {:>14}  {:>14}  {:>14}",
                fmt_g(last_or_scalar(n.get("pressure"))),
                fmt_g(last_or_scalar(n.get("temperature"))),
                fmt_g(last_or_scalar(n.get("density"))),
            );
        }
    }
    if let Some(Value::Object(branches)) = value.get("branches") {
        let w = width("branches");
        let _ = writeln!(out, "\n{:<w$}  {:>14}", "branch", "mdot [kg/s]");
        for (id, b) in branches {
            let _ = writeln!(
                out,
                "{id:<w$}  {:>14}",
                fmt_g(last_or_scalar(b.get("mdot")))
            );
        }
        let nozzles: Vec<_> = branches
            .iter()
            .filter_map(|(id, b)| Some((id, b.get("nozzle")?)))
            .collect();
        if !nozzles.is_empty() {
            let _ = writeln!(
                out,
                "\n{:<w$}  {:>14}  {:>14}  {:>14}  {:>14}  {:>14}  regime",
                "nozzle", "thrust [N]", "Isp [s]", "c* [m/s]", "exit Mach", "exit P [Pa]"
            );
            for (id, n) in nozzles {
                let regime = match n.get("regime") {
                    Some(Value::Array(a)) => a.last(),
                    other => other,
                };
                let _ = writeln!(
                    out,
                    "{id:<w$}  {:>14}  {:>14}  {:>14}  {:>14}  {:>14}  {}",
                    fmt_g(last_or_scalar(n.get("thrust"))),
                    fmt_g(last_or_scalar(n.get("specificImpulse"))),
                    fmt_g(last_or_scalar(n.get("characteristicVelocity"))),
                    fmt_g(last_or_scalar(n.get("exitMach"))),
                    fmt_g(last_or_scalar(n.get("exitPressure"))),
                    regime.and_then(Value::as_str).unwrap_or("-"),
                );
            }
        }
        let machines: Vec<_> = branches
            .iter()
            .filter_map(|(id, b)| Some((id, b.get("turbomachine")?)))
            .collect();
        if !machines.is_empty() {
            let _ = writeln!(
                out,
                "\n{:<w$}  {:>14}  {:>14}  {:>14}  {:>14}  {:>14}  {:>14}",
                "machine",
                "speed [rpm]",
                "PR",
                "efficiency",
                "power [W]",
                "torque [N m]",
                "outlet T [K]"
            );
            for (id, m) in machines {
                let _ = writeln!(
                    out,
                    "{id:<w$}  {:>14}  {:>14}  {:>14}  {:>14}  {:>14}  {:>14}",
                    fmt_g(last_or_scalar(m.get("speed"))),
                    fmt_g(last_or_scalar(m.get("pressureRatio"))),
                    fmt_g(last_or_scalar(m.get("efficiency"))),
                    fmt_g(last_or_scalar(m.get("power"))),
                    fmt_g(last_or_scalar(m.get("torque"))),
                    fmt_g(last_or_scalar(m.get("outletTemperature"))),
                );
            }
        }
    }
    if let Some(Value::Object(shafts)) = value.get("shafts") {
        let w = shafts.keys().map(|k| k.len()).max().unwrap_or(0).max(5);
        let _ = writeln!(
            out,
            "\n{:<w$}  {:>14}  {:>14}  {:>14}",
            "shaft", "speed [rpm]", "loss [N m]", "net [N m]"
        );
        for (id, s) in shafts {
            let _ = writeln!(
                out,
                "{id:<w$}  {:>14}  {:>14}  {:>14}",
                fmt_g(last_or_scalar(s.get("speed"))),
                fmt_g(last_or_scalar(s.get("lossTorque"))),
                fmt_g(last_or_scalar(s.get("netTorque"))),
            );
        }
    }
    if let Some(Value::Object(interfaces)) = value.get("interfaces") {
        let w = width("interfaces");
        let _ = writeln!(
            out,
            "\n{:<w$}  {:>14}  {:>14}  on stop",
            "interface", "x [m]", "v [m/s]"
        );
        for (id, i) in interfaces {
            let stop = match i.get("bottomedOut") {
                Some(Value::Array(a)) => a.last(),
                other => other,
            };
            let _ = writeln!(
                out,
                "{id:<w$}  {:>14}  {:>14}  {}",
                fmt_g(last_or_scalar(i.get("position"))),
                fmt_g(last_or_scalar(i.get("velocity"))),
                if stop.and_then(Value::as_bool).unwrap_or(false) {
                    "yes"
                } else {
                    "no"
                },
            );
        }
    }
    if let Some(Value::Object(tanks)) = value.get("tanks") {
        let w = width("tanks").max(4);
        // The surface vapor pressure of tanks with a gas in the ullage.
        let with_gas = tanks
            .values()
            .any(|t| t.get("surfaceVaporPressure").is_some());
        let _ = writeln!(
            out,
            "\n{:<w$}  {:>14}  {:>14}  {:>14}{}  {:>14}  on limit",
            "tank",
            "fill [-]",
            "level [m]",
            "T_s [K]",
            if with_gas {
                format!("  {:>14}", "P_s [Pa]")
            } else {
                String::new()
            },
            "evap [kg/s]"
        );
        for (id, t) in tanks {
            let p_s = if with_gas {
                format!(
                    "  {:>14}",
                    fmt_g(last_or_scalar(t.get("surfaceVaporPressure")))
                )
            } else {
                String::new()
            };
            let flag = |key: &str| {
                let v = match t.get(key) {
                    Some(Value::Array(a)) => a.last(),
                    other => other,
                };
                v.and_then(Value::as_bool).unwrap_or(false)
            };
            let _ = writeln!(
                out,
                "{id:<w$}  {:>14}  {:>14}  {:>14}{p_s}  {:>14}  {}",
                fmt_g(last_or_scalar(t.get("fillFraction"))),
                fmt_g(last_or_scalar(t.get("level"))),
                fmt_g(last_or_scalar(t.get("surfaceTemperature"))),
                fmt_g(last_or_scalar(t.get("evaporationRate"))),
                if flag("liquidDepleted") {
                    "lower (liquid depleted)"
                } else if flag("liquidFull") {
                    "upper (liquid full)"
                } else {
                    "no"
                },
            );
        }
    }
    out
}
