//! Declarative component-library shape checks.  Code bodies are
//! COMPILE-CHECKED here (never executed) — the solver's context builder
//! compiles the referenced entries for real.  The entry `format` is a closed
//! enum here.

use super::issue::{IssueField, IssueList, ValidationIssue};
use crate::schema::{ComponentSourceFormat, ResolvedNetworkConfig};
use crate::usercode::sandbox::check_user_code_syntax;

pub fn validate_component_library(config: &ResolvedNetworkConfig) -> Vec<ValidationIssue> {
    let mut errors: Vec<ValidationIssue> = Vec::new();
    let Some(library) = &config.component_library else {
        return errors;
    };
    for (name, entry) in library {
        let format = entry
            .format
            .unwrap_or(ComponentSourceFormat::DefineComponent);
        if let Some(syntax_err) = check_user_code_syntax(&entry.code, format) {
            errors.push_field(
                IssueField::ComponentLibrary,
                format!("Component library \"{name}\" code does not compile: {syntax_err}"),
            );
        }
    }
    errors
}
