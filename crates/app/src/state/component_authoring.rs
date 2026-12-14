//! Structured authoring of a user component (port of `componentAuthoring.ts`;
//! inventory §3.10).
//!
//! The form collects metadata, parameter definitions and the *bodies* of
//! `pressure_drop(args)` and the optional `heat(args)`; this module generates
//! the Rhai source from them without exposing the boilerplate, and validates
//! it without executing a body.  Bodies are checked by compiling a wrapper
//! function (no evaluation); the finished source is then parsed exactly as the
//! library would parse it, so what the form accepts the library accepts.

use std::fmt::Write as _;

use openflume_core::schema::ComponentSourceFormat;
use openflume_core::usercode::sandbox::check_user_code_syntax;
use serde_json::Value;

use super::component_library::{COMPONENT_SUFFIX, parse_local_component};

/// What the dialog edits.  `params` is the JSON text of the parameter array.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComponentDraft {
    pub name: String,
    pub label: String,
    pub description: String,
    pub version: String,
    pub params: String,
    pub pressure_drop_body: String,
    pub heat_body: String,
}

/// The dialog's starting point: "My K-factor", a quadratic loss with a loss
/// coefficient.
pub fn default_draft() -> ComponentDraft {
    ComponentDraft {
        name: "my-k-factor".into(),
        label: "My K-factor".into(),
        description: "Quadratic pressure loss using a configurable loss coefficient.".into(),
        version: "1.0.0".into(),
        params: "[\n  { \"name\": \"K\", \"label\": \"Loss coefficient\", \"default\": 1, \"min\": 0 }\n]"
            .into(),
        pressure_drop_body: "let area = if args.area == () { 1.0 } else { args.area };\n\
                             args.params.K * args.mdot * abs(args.mdot) / (2.0 * args.rho * area * area)"
            .into(),
        heat_body: String::new(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DraftField {
    Name,
    Params,
    PressureDropBody,
    HeatBody,
}

/// One parameter definition (the schema's `UserComponentParamSpec`, validated).
#[derive(Debug, Clone, PartialEq)]
pub struct ParamDef {
    pub name: String,
    pub label: Option<String>,
    pub unit: Option<String>,
    pub default: f64,
    pub min: Option<f64>,
    pub max: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DraftValidation {
    /// Per-field messages, in field order.
    pub errors: Vec<(DraftField, String)>,
    pub params: Option<Vec<ParamDef>>,
    /// The generated source, only when the whole draft is valid.
    pub source: Option<String>,
}

impl DraftValidation {
    pub fn error(&self, field: DraftField) -> Option<&str> {
        self.errors
            .iter()
            .find(|(f, _)| *f == field)
            .map(|(_, m)| m.as_str())
    }
}

const PARAM_KEYS: [&str; 6] = ["name", "label", "unit", "default", "min", "max"];

/// Letters, digits, dots, underscores and hyphens.
fn is_safe_key(key: &str) -> bool {
    !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// The library file stem for a component name: lower-case letters and digits
/// joined by single hyphens, at most 64 characters (the companion server's
/// slug rule), never empty.
pub fn suggested_component_file_stem(name: &str) -> String {
    let mut slug = String::new();
    let mut pending_hyphen = false;
    for c in name.trim().to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if pending_hyphen && !slug.is_empty() {
                slug.push('-');
            }
            pending_hyphen = false;
            slug.push(c);
        } else {
            pending_hyphen = true;
        }
    }
    slug.truncate(64);
    let slug = slug.trim_end_matches('-');
    if slug.is_empty() {
        "component".into()
    } else {
        slug.into()
    }
}

pub fn suggested_component_file_name(name: &str) -> String {
    format!("{}{COMPONENT_SUFFIX}", suggested_component_file_stem(name))
}

fn finite(value: &Value) -> Option<f64> {
    value.as_f64().filter(|v| v.is_finite())
}

fn parse_params(text: &str) -> Result<Vec<ParamDef>, String> {
    let parsed: Value = serde_json::from_str(if text.trim().is_empty() { "[]" } else { text })
        .map_err(|e| format!("Parameters must be valid JSON: {e}"))?;
    let Value::Array(items) = parsed else {
        return Err("Parameters must be a JSON array.".into());
    };
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let n = index + 1;
        let Value::Object(candidate) = item else {
            return Err(format!("Parameter {n} must be an object."));
        };
        if let Some(unknown) = candidate.keys().find(|k| !PARAM_KEYS.contains(&k.as_str())) {
            return Err(format!("Parameter {n} has unknown field \"{unknown}\"."));
        }
        let name = match candidate.get("name") {
            Some(Value::String(s)) if is_safe_key(s) => s.clone(),
            _ => {
                return Err(format!(
                    "Parameter {n} name must use only letters, numbers, dots, underscores, or hyphens."
                ));
            }
        };
        if !seen.insert(name.clone()) {
            return Err(format!("Parameter name \"{name}\" is duplicated."));
        }
        let text_field = |key: &str| -> Result<Option<String>, String> {
            match candidate.get(key) {
                None => Ok(None),
                Some(Value::String(s)) => Ok(Some(s.clone())),
                Some(_) => Err(format!("Parameter \"{name}\" {key} must be a string.")),
            }
        };
        let label = text_field("label")?;
        let unit = text_field("unit")?;
        if !candidate.contains_key("default") {
            return Err(format!(
                "Parameter \"{name}\" requires a finite numeric default."
            ));
        }
        let number = |key: &str| -> Result<Option<f64>, String> {
            match candidate.get(key) {
                None => Ok(None),
                Some(v) => finite(v)
                    .map(Some)
                    .ok_or_else(|| format!("Parameter \"{name}\" {key} must be a finite number.")),
            }
        };
        let default = number("default")?.expect("default is present");
        let (min, max) = (number("min")?, number("max")?);
        if let (Some(lo), Some(hi)) = (min, max)
            && lo > hi
        {
            return Err(format!("Parameter \"{name}\" min cannot exceed max."));
        }
        if min.is_some_and(|lo| default < lo) || max.is_some_and(|hi| default > hi) {
            return Err(format!(
                "Parameter \"{name}\" default must be within its bounds."
            ));
        }
        out.push(ParamDef {
            name,
            label,
            unit,
            default,
            min,
            max,
        });
    }
    Ok(out)
}

/// A Rhai string literal.
fn rhai_string(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{{{:x}}}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A Rhai float literal.  Floats are always written as floats (`2.0`, not `2`):
/// Rhai does not mix `int` and `float` arithmetic silently.
fn rhai_float(value: f64) -> String {
    let text = format!("{value:?}");
    match text.split_once('e') {
        Some((mantissa, exp)) if !mantissa.contains('.') => format!("{mantissa}.0e{exp}"),
        Some(_) => text,
        None if text.contains('.') => text,
        None => format!("{text}.0"),
    }
}

fn indented_body(body: &str) -> String {
    body.trim()
        .split('\n')
        .map(|line| format!("    {}", line.trim_end()))
        .collect::<Vec<_>>()
        .join("\n")
}

fn function_source(name: &str, body: &str) -> String {
    format!("fn {name}(args) {{\n{}\n}}\n", indented_body(body))
}

/// The component's Rhai source.  Deterministic and readable.
pub fn generate_component_source(draft: &ComponentDraft, params: &[ParamDef]) -> String {
    let mut out = String::from("const metadata = #{\n");
    let _ = writeln!(out, "    name: {},", rhai_string(draft.name.trim()));
    for (key, value) in [
        ("label", &draft.label),
        ("description", &draft.description),
        ("version", &draft.version),
    ] {
        if !value.trim().is_empty() {
            let _ = writeln!(out, "    {key}: {},", rhai_string(value.trim()));
        }
    }
    if !params.is_empty() {
        out.push_str("    params: [\n");
        for p in params {
            let mut fields = vec![format!("name: {}", rhai_string(&p.name))];
            if let Some(label) = &p.label {
                fields.push(format!("label: {}", rhai_string(label)));
            }
            if let Some(unit) = &p.unit {
                fields.push(format!("unit: {}", rhai_string(unit)));
            }
            // `default` is a reserved word in Rhai: the key must be quoted.
            fields.push(format!("\"default\": {}", rhai_float(p.default)));
            if let Some(min) = p.min {
                fields.push(format!("min: {}", rhai_float(min)));
            }
            if let Some(max) = p.max {
                fields.push(format!("max: {}", rhai_float(max)));
            }
            let _ = writeln!(out, "        #{{ {} }},", fields.join(", "));
        }
        out.push_str("    ],\n");
    }
    out.push_str("};\n\n");
    out.push_str(&function_source("pressure_drop", &draft.pressure_drop_body));
    if !draft.heat_body.trim().is_empty() {
        out.push('\n');
        out.push_str(&function_source("heat", &draft.heat_body));
    }
    out
}

/// The same source for a draft whose parameters are not valid yet.
pub fn preview_component_source(draft: &ComponentDraft) -> Result<String, String> {
    parse_params(&draft.params).map(|p| generate_component_source(draft, &p))
}

/// Rhai reports `(line N, position M)`; the wrapper adds one header line, so
/// shift N to be relative to the body the user typed.
fn shift_error_lines(message: &str, by: usize) -> String {
    let Some(at) = message.find("(line ") else {
        return message.to_string();
    };
    let digits_at = at + "(line ".len();
    let digits: String = message[digits_at..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    match digits.parse::<usize>() {
        Ok(line) if line > by => format!(
            "{}{}{}",
            &message[..digits_at],
            line - by,
            &message[digits_at + digits.len()..]
        ),
        _ => message.to_string(),
    }
}

fn check_body(name: &str, body: &str) -> Option<String> {
    let wrapper = format!("fn {name}(args) {{\n{body}\n}}\n");
    check_user_code_syntax(&wrapper, ComponentSourceFormat::DefineComponent)
        .map(|e| format!("Invalid function body: {}", shift_error_lines(&e, 1)))
}

pub fn validate_component_draft(draft: &ComponentDraft) -> DraftValidation {
    let mut errors: Vec<(DraftField, String)> = Vec::new();
    let name = draft.name.trim();
    if name.is_empty() {
        errors.push((DraftField::Name, "Component key is required.".into()));
    } else if !is_safe_key(name) {
        errors.push((
            DraftField::Name,
            "Use only letters, numbers, dots, underscores, or hyphens.".into(),
        ));
    }
    let params = match parse_params(&draft.params) {
        Ok(p) => Some(p),
        Err(e) => {
            errors.push((DraftField::Params, e));
            None
        }
    };
    if draft.pressure_drop_body.trim().is_empty() {
        errors.push((
            DraftField::PressureDropBody,
            "Pressure-drop body is required.".into(),
        ));
    } else if let Some(e) = check_body("pressure_drop", &draft.pressure_drop_body) {
        errors.push((DraftField::PressureDropBody, e));
    }
    if !draft.heat_body.trim().is_empty()
        && let Some(e) = check_body("heat", &draft.heat_body)
    {
        errors.push((DraftField::HeatBody, e));
    }

    if errors.is_empty()
        && let Some(params) = &params
    {
        let source = generate_component_source(draft, params);
        // The library parses the file exactly like this; accept nothing it
        // would reject (a body that closes the function early, a missing
        // `pressure_drop`, …).
        match parse_local_component(&suggested_component_file_name(name), &source, None) {
            Ok(_) => {
                return DraftValidation {
                    errors,
                    params: Some(params.clone()),
                    source: Some(source),
                };
            }
            Err(e) => errors.push((DraftField::PressureDropBody, e)),
        }
    }
    DraftValidation {
        errors,
        params,
        source: None,
    }
}
