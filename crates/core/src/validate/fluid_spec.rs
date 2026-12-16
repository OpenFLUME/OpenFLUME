//! Fluid-model / catalogue checks: the default `config.fluid` plus every
//! named entry in `config.fluids` (see `fluid_assignment` for how nodes pick
//! between them).

use super::external_transport::EXTERNAL_TRANSPORT;
use super::issue::{IssueField, IssueList, ValidationIssue};
use super::json_string;
use crate::fluids::{
    FLUID_CATALOGUE_COUNT, SUPPORTED_REAL_FLUIDS, canonicalize_fluid_name,
    fluid_has_conductivity_model, fluid_has_viscosity_model,
};
use crate::fluids::{PropertyBackend, get_fluid_catalogue_entry, is_curated_real_fluid};
use crate::js_compat::js_number_to_string;
use crate::schema::{FluidModelKind, FluidParamValue, FluidSpec, ResolvedNetworkConfig};

/// Catalogue / model checks for one `FluidSpec`.  `named = None` is the
/// network default.  (The TypeScript "unknown model" arm cannot occur: the
/// model is a closed enum.)
fn validate_fluid_spec(spec: &FluidSpec, named: Option<&str>) -> Vec<String> {
    let mut errors = Vec::new();
    let label = match named {
        None => "Default fluid".to_string(),
        Some(n) => format!("Named fluid \"{n}\""),
    };
    if spec.model == FluidModelKind::IncompCoolant {
        return super::incomp::incomp_spec_errors(spec, named);
    }
    if spec.model != FluidModelKind::RealFluid {
        return errors;
    }
    let params = spec.params.as_ref();
    let fluid_name = match params.and_then(|p| p.get("fluidName")) {
        Some(FluidParamValue::Text(s)) if !s.is_empty() => s.as_str(),
        _ => {
            errors.push(if named.is_none() {
                "Real fluid model requires fluid.params.fluidName".to_string()
            } else {
                format!("{label} requires params.fluidName")
            });
            return errors;
        }
    };
    let canonical = canonicalize_fluid_name(fluid_name);
    let shown = canonical.unwrap_or(fluid_name);
    let subject = if named.is_none() {
        format!("Real fluid \"{shown}\"")
    } else {
        format!("{label}: real fluid \"{shown}\"")
    };
    let transport = params.and_then(|p| p.get("transport"));
    let external = matches!(transport, Some(FluidParamValue::Text(t)) if t == EXTERNAL_TRANSPORT);
    match canonical {
        None => {
            let who = if named.is_none() {
                format!("Real fluid \"{fluid_name}\"")
            } else {
                format!("{label}: real fluid \"{fluid_name}\"")
            };
            errors.push(format!(
                "{who} is not a CoolProp HEOS fluid. \
                 The generated catalogue lists {FLUID_CATALOGUE_COUNT} fluids \
                 (favorites: {}); registered aliases such as \"N2\" or \"R718\" are accepted.",
                SUPPORTED_REAL_FLUIDS.join(", ")
            ));
        }
        Some(canonical)
            if !fluid_has_viscosity_model(canonical)
                && !is_curated_real_fluid(canonical)
                && !external =>
        {
            let entry = get_fluid_catalogue_entry(canonical);
            let cond_note = if entry.is_some() && !fluid_has_conductivity_model(canonical) {
                " or thermal-conductivity"
            } else {
                ""
            };
            errors.push(format!(
                "{subject} has no viscosity{cond_note} model in the shipped CoolProp HEOS build, \
                 so a solve would silently use zero transport (no friction / no convection). \
                 Pick a fluid with transport models in Settings (no-transport fluids are marked with ⚠). \
                 A flowSource-driven thermal network that carries its own viscosity and conductivity in a \
                 custom convection expression may declare params.transport = \"{EXTERNAL_TRANSPORT}\" instead."
            ));
        }
        Some(_) => {}
    }
    if let Some(t) = transport
        && !external
    {
        let got = match t {
            FluidParamValue::Text(s) => json_string(s),
            FluidParamValue::Number(n) => js_number_to_string(*n),
        };
        errors.push(format!(
            "{label}: params.transport must be \"{EXTERNAL_TRANSPORT}\" when present, got {got}"
        ));
    }
    if let Err(e) = PropertyBackend::from_params(params) {
        errors.push(format!("{label}: params.{}: {e}", PropertyBackend::PARAM));
    }
    errors
}

/// Validate `config.fluid` and every entry of `config.fluids`.
pub fn validate_fluids(config: &ResolvedNetworkConfig) -> Vec<ValidationIssue> {
    let mut errors: Vec<ValidationIssue> = validate_fluid_spec(&config.fluid, None)
        .into_iter()
        .map(ValidationIssue::Other)
        .collect();
    if let Some(fluids) = &config.fluids {
        for (name, spec) in fluids {
            if name.is_empty() {
                errors.push_field(IssueField::Fluids, "Named fluid keys must be non-empty");
                continue;
            }
            // Every message about a named fluid opens with its label.
            for message in validate_fluid_spec(spec, Some(name)) {
                errors.push_field(IssueField::Fluids, message);
            }
        }
    }
    errors
}
