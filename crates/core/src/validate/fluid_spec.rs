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
use crate::fluids::{FUEL_AIR_RATIO_PARAM, TpgFuel, TpgParams};
use crate::fluids::{
    PropertyBackend, RealFluidParams, get_fluid_catalogue_entry, is_curated_real_fluid,
};
use crate::js_compat::js_number_to_string;
use crate::schema::{FluidModelKind, FluidParamValue, FluidSpec, ResolvedNetworkConfig};

/// Catalogue / model checks for one `FluidSpec`.  `named = None` is the network
/// default.  The model is a closed enum, so there is no "unknown model" case.
fn validate_fluid_spec(spec: &FluidSpec, named: Option<&str>) -> Vec<String> {
    let mut errors = Vec::new();
    let label = match named {
        None => "Default fluid".to_string(),
        Some(n) => format!("Named fluid \"{n}\""),
    };
    if spec.model == FluidModelKind::IncompCoolant {
        return super::incomp::incomp_spec_errors(spec, named);
    }
    if spec.model == FluidModelKind::ThermallyPerfectGas {
        return tpg_spec_errors(spec, &label);
    }
    if spec.model != FluidModelKind::RealFluid {
        return errors;
    }
    let real = RealFluidParams::read(spec.params.as_ref());
    let fluid_name = match real.name_text() {
        Some(s) if !s.is_empty() => s,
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
    let transport = real.transport;
    let external = real.declares_external_transport();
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
    if let Err(e) = &real.backend {
        errors.push(format!("{label}: params.{}: {e}", PropertyBackend::PARAM));
    }
    errors
}

/// `thermallyPerfectGas`: only its own parameters, a known fuel and a
/// fuel–air ratio in `[0, f_stoich]` (lean products of complete combustion).
fn tpg_spec_errors(spec: &FluidSpec, label: &str) -> Vec<String> {
    let mut errors = Vec::new();
    for key in spec.params.iter().flat_map(|p| p.keys()) {
        if !TpgParams::KEYS.contains(&key.as_str()) {
            errors.push(format!(
                "{label}: params.{key} is not a thermallyPerfectGas parameter (expected {})",
                TpgParams::KEYS.join(", ")
            ));
        }
    }
    let tpg = TpgParams::read(spec.params.as_ref());
    let fuel = match tpg.fuel() {
        Ok(f) => Some(f),
        Err(e) => {
            errors.push(format!("{label}: {e}"));
            None
        }
    };
    match tpg.far() {
        Err(e) => errors.push(format!("{label}: {e}")),
        Ok(far) => {
            let stoich = fuel.map_or(f64::INFINITY, TpgFuel::stoichiometric_far);
            if !(far >= 0.0 && far <= stoich) {
                errors.push(format!(
                    "{label}: params.{FUEL_AIR_RATIO_PARAM} must be in [0, {}] (lean products; {} is stoichiometric), got {}",
                    js_number_to_string(stoich),
                    js_number_to_string(stoich),
                    js_number_to_string(far)
                ));
            }
        }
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
