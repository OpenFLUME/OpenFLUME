//! UI-side helpers for formula-capable numeric fields (port of
//! `src/ui/formulaBinding.ts`; `param_bindings` in core is the resolution
//! authority).
//!
//! Pure and egui-free so the parse / preview / error logic is unit-testable.
//! The preview path ALWAYS goes through core's `preview_network_parameters`: it
//! never re-implements the static scope and never mutates the config.
//!
//! UX contract implemented by the formula input widget on top of these:
//! literal text behaves exactly like a unit input (parse on commit, SI
//! conversion in the display unit); expressions are recognised with or without
//! a leading `=` and stored as `{ expr }`; plain finite numbers stay literals;
//! a formula-bound field shows its expression and a resolved preview in the
//! display unit; parse / dependency / range errors render inline WITHOUT
//! deleting the formula; "Use resolved value" reverts to the resolved literal.

use openflume_core::param_bindings::{evaluate_static_expression, preview_network_parameters};
use openflume_core::schema::NetworkConfig;
use openflume_core::usercode::expression::compile_expression;

/// Result of classifying raw input text (BEFORE any unit conversion).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormulaInputParse {
    Empty,
    Literal(String),
    Formula(String),
}

fn is_finite_number_text(s: &str) -> bool {
    // ^[+-]?(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?$ (case-insensitive)
    let b = s.as_bytes();
    let mut i = 0;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    let digits = |i: &mut usize| {
        let start = *i;
        while *i < b.len() && b[*i].is_ascii_digit() {
            *i += 1;
        }
        *i - start
    };
    let int = digits(&mut i);
    let mut frac = 0;
    if i < b.len() && b[i] == b'.' {
        i += 1;
        frac = digits(&mut i);
    }
    if int == 0 && frac == 0 {
        return false;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        i += 1;
        if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
            i += 1;
        }
        if digits(&mut i) == 0 {
            return false;
        }
    }
    i == b.len()
}

fn is_partial_number_text(s: &str) -> bool {
    // ^[+-]?(?:\.|(?:\d+\.?\d*|\.\d+)[eE][+-]?)$  |  ^[+-]$
    if s == "+" || s == "-" {
        return true;
    }
    let body = s.strip_prefix(['+', '-']).unwrap_or(s);
    if body == "." {
        return true;
    }
    let Some(mantissa) = body
        .strip_suffix(['+', '-'])
        .and_then(|m| m.strip_suffix(['e', 'E']))
        .or_else(|| body.strip_suffix(['e', 'E']))
    else {
        return false;
    };
    !mantissa.is_empty() && is_finite_number_text(mantissa)
}

/// Classify raw field text.  A leading `=` remains accepted, but users need not
/// know that convention: any non-numeric text is an expression.  Transitional
/// numeric edits such as `-` stay literal so typing a negative number never
/// flips into formula mode prematurely.
pub fn parse_formula_input(raw: &str) -> FormulaInputParse {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return FormulaInputParse::Empty;
    }
    if let Some(rest) = trimmed.strip_prefix('=') {
        return FormulaInputParse::Formula(rest.trim().to_string());
    }
    if is_finite_number_text(trimmed) || is_partial_number_text(trimmed) {
        return FormulaInputParse::Literal(trimmed.to_string());
    }
    FormulaInputParse::Formula(trimmed.to_string())
}

/// Fast parse-only check of a candidate expression (no model scope).
pub fn expression_parse_error(expr: &str) -> Option<String> {
    compile_expression(expr).err().map(|e| e.message)
}

/// Field-local preview of a COMMITTED formula binding.
#[derive(Debug, Clone, PartialEq)]
pub enum FormulaPreview {
    Ok(f64),
    Error(Vec<String>),
}

const NO_BINDING: &str = "no formula binding is stored here";

fn preview_from_resolution(config: &NetworkConfig, path: &str) -> FormulaPreview {
    match preview_network_parameters(config) {
        Ok(r) => match r.resolved.get(path) {
            Some(v) => FormulaPreview::Ok(*v),
            None => FormulaPreview::Error(vec![format!("{path}: {NO_BINDING}")]),
        },
        Err(errors) => {
            let prefix = format!("Parameter binding {path}: ");
            let own: Vec<String> = errors
                .iter()
                .filter_map(|e| e.strip_prefix(&prefix))
                .map(str::to_string)
                .collect();
            if !own.is_empty() {
                return FormulaPreview::Error(own);
            }
            let cycle_prefix = "Parameter binding cycle: ";
            let cyclic: Vec<String> = errors
                .iter()
                .filter(|e| e.starts_with(cycle_prefix) && e.contains(path))
                .map(|e| e[cycle_prefix.len()..].to_string())
                .collect();
            if !cyclic.is_empty() {
                return FormulaPreview::Error(cyclic);
            }
            // The failure belongs to another field; this field's own value is
            // simply not resolvable until that is fixed.
            FormulaPreview::Error(vec![
                "unresolved while another formula in the model has errors".into(),
            ])
        }
    }
}

/// Preview the formula bound at `path` (e.g. `branch 'seg1'.diameter`) against
/// the static model scope.  Errors are filtered to this field: a broken formula
/// ELSEWHERE must not mask this field's own preview.
///
/// `committed` is the field's stored `{ expr }` when the caller has it: if the
/// snapshot's `resolved` map does not list this path the expression is
/// evaluated against the static scope so the panel shows the value instead of
/// a false "no formula binding is stored here".
pub fn preview_bound_field(
    config: &NetworkConfig,
    path: &str,
    committed: Option<&str>,
) -> FormulaPreview {
    let preview = preview_from_resolution(config, path);
    let FormulaPreview::Error(errors) = &preview else {
        return preview;
    };
    let Some(expr) = committed else {
        return preview;
    };
    if !errors.iter().any(|e| e.ends_with(NO_BINDING)) {
        return preview;
    }
    match evaluate_static_expression(config, expr) {
        Ok(v) => FormulaPreview::Ok(v),
        Err(errors) => FormulaPreview::Error(errors),
    }
}

/// One-line scope reminder shown under formula-capable fields.
pub const FORMULA_SCOPE_HELP: &str = "Browse clickable model values and functions with f(x). Scope: pipe('id').length/.diameter/.area/.volume/.surfaceArea, \
heatedPipe('id').ua, node('id').volume, conductor('id').area/…, reg('name'); helpers circleArea(d), circleDiameter(a), \
cylinderVolume(L,d), cylinderArea(L,d); builtins min/max/sqrt/exp/log/…/pi.";

/// Static-semantics note: resolved once, SI, no solver state.
pub const FORMULA_SEMANTICS_HELP: &str = "Formulas use SI units and are resolved once against the static model before each solve — \
no t, no solver state (P/T/mdot/…), no schedules.";
