//! Species/chemistry validation: array-length consistency, reaction
//! stoichiometry, mass-fraction ranges, and the idealGas/single-fluid
//! restriction species transport is currently limited to.

use indexmap::IndexSet;

use super::issue::{IssueField, IssueList, ValidationIssue};
use crate::fluid_assignment::network_has_named_fluid_assignment;
use crate::js_compat::js_number_to_string;
use crate::schema::{FluidModelKind, ResolvedNetworkConfig, SpeciesConfig};

/// The array-shape problems of a species roster: every per-species array
/// must be non-empty and as long as `species.names`.  Attributed to the
/// `species` field, and safe to call on an unvalidated (decoded but
/// untrusted) roster: editors call it before indexing the arrays.
#[must_use]
pub fn species_shape_issues(s: &SpeciesConfig) -> Vec<ValidationIssue> {
    let mut errors: Vec<ValidationIssue> = Vec::new();
    let field = IssueField::Species;
    if s.names.is_empty() {
        errors.push_field(field, "species.names must be a non-empty array");
    }
    if s.molecular_weights.is_empty() {
        errors.push_field(field, "species.molecularWeights must be a non-empty array");
    }
    if s.names.len() != s.molecular_weights.len() {
        errors.push_field(
            field,
            "species.names and species.molecularWeights must have the same length",
        );
    }
    for (key, col) in [
        ("cp", &s.cp),
        ("formationEnthalpy", &s.formation_enthalpy),
        ("viscosity", &s.viscosity),
    ] {
        if col.as_ref().is_some_and(|v| v.len() != s.names.len()) {
            errors.push_field(
                field,
                format!("species.{key} must have the same length as species.names"),
            );
        }
    }
    errors
}

pub fn validate_species(config: &ResolvedNetworkConfig) -> Vec<ValidationIssue> {
    let mut errors: Vec<ValidationIssue> = Vec::new();
    let Some(s) = &config.species else {
        return errors;
    };

    errors.extend(species_shape_issues(s));
    if s.molecular_weights.iter().any(|mw| *mw <= 0.0) {
        errors.push_other("species.molecularWeights must be positive".to_string());
    }
    let species_set: IndexSet<&str> = s.names.iter().map(String::as_str).collect();

    for (ri, rxn) in s.reactions.iter().flatten().enumerate() {
        // `Object.keys({ ...reactants, ...products })`: reactant keys first,
        // then the product keys not already present.
        let mut keys: IndexSet<&str> = rxn.reactants.keys().map(String::as_str).collect();
        keys.extend(rxn.products.keys().map(String::as_str));
        for sp in keys {
            if !species_set.contains(sp) {
                errors.push_field(
                    IssueField::Species,
                    format!("Reaction {ri} references unknown species \"{sp}\""),
                );
            }
        }
        for (side, map) in [("reactant", &rxn.reactants), ("product", &rxn.products)] {
            for (sp, stoich) in map {
                if *stoich <= 0.0 {
                    errors.push_field(IssueField::Species, format!(
                        "Reaction {ri}: {side} \"{sp}\" stoichiometry must be positive (got {})",
                        js_number_to_string(*stoich)
                    ));
                }
            }
        }
        if rxn.a < 0.0 {
            errors.push_field(
                IssueField::Species,
                format!("Reaction {ri}: A must be non-negative"),
            );
        }
    }
    // Species transport is only supported for a single ideal-gas continuum.
    if config.fluid.model != FluidModelKind::IdealGas {
        errors.push_field(
            IssueField::Species,
            "Species transport is only supported for idealGas fluid model in this release"
                .to_string(),
        );
    }
    if network_has_named_fluid_assignment(config) {
        errors.push_field(IssueField::Species,
            "Species transport is not supported in multi-fluid networks (species is composition within one ideal gas)"
                .to_string(),
        );
    }
    for node in &config.nodes {
        if let Some(fractions) = &node.mass_fractions {
            let mut sum = 0.0;
            for (sp, y) in fractions {
                if !species_set.contains(sp.as_str()) {
                    errors.push_other(format!(
                        "Node {} references unknown species \"{sp}\"",
                        node.id
                    ));
                }
                if *y < 0.0 || *y > 1.0 {
                    errors.push_other(format!(
                        "Node {} mass fraction for \"{sp}\" must be in [0,1]",
                        node.id
                    ));
                }
                sum += y;
            }
            if (sum - 1.0).abs() > 1e-6 {
                errors.push_other(format!(
                    "Node {} mass fractions must sum to 1 (got {})",
                    node.id,
                    js_number_to_string(sum)
                ));
            }
        }
    }

    errors
}
