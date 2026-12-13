//! Shared parse-only expression check (`validate/expressions.ts`).

use crate::usercode::expression::parse_expression;

/// JS `String.prototype.trim` whitespace set (`compile_expression` uses the
/// same approximation: Unicode White_Space plus U+FEFF).
fn js_trim_is_empty(s: &str) -> bool {
    s.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
        .is_empty()
}

/// Parse-check an expression string without evaluating it.  `None` source
/// stands for a missing / non-string value.
pub fn check_expression(source: Option<&str>, label: &str) -> Option<String> {
    let Some(source) = source.filter(|s| !js_trim_is_empty(s)) else {
        return Some(format!("{label} must be a non-empty expression string"));
    };
    match parse_expression(source) {
        Ok(_) => None,
        Err(e) => Some(format!("{label}: {}", e.message)),
    }
}
