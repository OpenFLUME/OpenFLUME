//! User-logic runtime shape checks (`logic_runtime`): register initial
//! values must be finite numbers, and each `LogicRule`'s `when`/`set` are
//! parse-checked (never executed) expressions.  The hook event (`on`) and
//! `stop`/`reason` types are closed in the typed schema.

use std::collections::HashSet;

use super::expressions::check_expression;
use super::issue::{IssueField, IssueList, ValidationIssue};
use crate::schema::ResolvedNetworkConfig;

pub fn validate_registers_and_logic(config: &ResolvedNetworkConfig) -> Vec<ValidationIssue> {
    let mut errors: Vec<ValidationIssue> = Vec::new();
    if let Some(registers) = &config.registers {
        for (name, value) in registers {
            if !value.is_finite() {
                errors.push_field(
                    IssueField::Registers,
                    format!("Register \"{name}\" must be a finite number"),
                );
            }
        }
    }
    if let Some(logic) = &config.logic {
        let mut logic_ids: HashSet<&str> = HashSet::new();
        for rule in logic {
            if !logic_ids.insert(&rule.id) {
                errors.push_other(format!("Duplicate logic rule id: {}", rule.id));
            }
            if let Some(e) =
                check_expression(Some(&rule.when), &format!("Logic rule {} when", rule.id))
            {
                errors.push_field(IssueField::Logic, e);
            }
            for (reg, expr) in rule.set.iter().flatten() {
                if let Some(e) =
                    check_expression(Some(expr), &format!("Logic rule {} set \"{reg}\"", rule.id))
                {
                    errors.push_field(IssueField::Logic, e);
                }
            }
        }
    }
    errors
}
