//! Fluid labels and naming for the Setup → Fluids section.

use openflume_core::fluids::incompressible::{
    INCOMP_CONCENTRATION_PARAM, INCOMP_NAME_PARAM, basis_label, incomp_coolant_catalogue,
};
use openflume_core::fluids::{FUEL_AIR_RATIO_PARAM, IncompCoolant, TpgParams};
use openflume_core::schema::{
    FluidModelKind, FluidParamValue, FluidPreset, FluidSpec, NetworkConfig,
};
use openflume_core::validate::incomp::incomp_spec_errors;

fn preset_name(p: FluidPreset) -> &'static str {
    match p {
        FluidPreset::Water => "water",
        FluidPreset::Air => "air",
        FluidPreset::WaterExpandable => "waterExpandable",
    }
}

/// Short display label for a fluid spec (model / preset / CoolProp name).
pub fn fluid_spec_label(spec: &FluidSpec) -> String {
    if spec.model == FluidModelKind::IncompCoolant {
        return match IncompCoolant::from_params(spec.params.as_ref()) {
            Ok(f) => f.canonical_name().to_string(),
            Err(_) => spec
                .params
                .as_ref()
                .and_then(|p| p.get("fluidName"))
                .and_then(|v| v.as_text())
                .filter(|n| !n.is_empty())
                .unwrap_or("incompCoolant")
                .to_string(),
        };
    }
    if spec.model == FluidModelKind::ThermallyPerfectGas {
        return tpg_label(spec);
    }
    if spec.model == FluidModelKind::RealFluid {
        let name = spec
            .params
            .as_ref()
            .and_then(|p| p.get("fluidName"))
            .and_then(|v| v.as_text());
        return name
            .filter(|n| !n.is_empty())
            .unwrap_or("realFluid")
            .to_string();
    }
    match spec.preset {
        Some(p) => preset_name(p).to_string(),
        None => spec.model.as_str().to_string(),
    }
}

/// `"air (thermally perfect)"` or `"jetA products, FAR 0.03"`.
fn tpg_label(spec: &FluidSpec) -> String {
    let tpg = TpgParams::read(spec.params.as_ref());
    match (tpg.far(), tpg.fuel()) {
        (Ok(far), Ok(fuel)) if far > 0.0 => {
            format!(
                "{} products, FAR {}",
                fuel.as_str(),
                crate::state::units::format_number(far)
            )
        }
        (Ok(_), Ok(_)) => "air (thermally perfect)".to_string(),
        _ => FluidModelKind::ThermallyPerfectGas.as_str().to_string(),
    }
}

pub fn named_fluid_names(config: &NetworkConfig) -> Vec<String> {
    config
        .fluids
        .iter()
        .flat_map(|f| f.keys().cloned())
        .collect()
}

pub fn default_fluid_label(config: &NetworkConfig) -> String {
    format!("Default ({})", fluid_spec_label(&config.fluid))
}

/// First unused `fluid2`, `fluid3`, … name.
pub fn next_named_fluid_name(config: &NetworkConfig) -> String {
    let taken = named_fluid_names(config);
    let mut i = 2;
    while taken.contains(&format!("fluid{i}")) {
        i += 1;
    }
    format!("fluid{i}")
}

/// Results-panel summary: default plus named fluids actually assigned.
pub fn fluids_summary(config: &NetworkConfig) -> String {
    let names = named_fluid_names(config);
    if names.is_empty() {
        return fluid_spec_label(&config.fluid);
    }
    let used: std::collections::HashSet<&str> = config
        .nodes
        .iter()
        .filter_map(|n| n.fluid.as_deref())
        .collect();
    let mut parts = vec![fluid_spec_label(&config.fluid)];
    parts.extend(names.into_iter().filter(|n| used.contains(n.as_str())));
    parts.join(", ")
}

/// One editable / displayed constant of an analytic fluid.
#[derive(Debug, Clone, PartialEq)]
pub struct FluidParamDef {
    pub key: &'static str,
    pub label: &'static str,
    pub step: f64,
}

/// The one built-in preset each analytic model offers (`None` for real fluids,
/// whose substance comes from the CoolProp catalogue).
pub fn model_preset(model: FluidModelKind) -> Option<(FluidPreset, &'static str)> {
    match model {
        FluidModelKind::Incompressible => Some((FluidPreset::Water, "Water")),
        FluidModelKind::IdealGas => Some((FluidPreset::Air, "Air")),
        FluidModelKind::ExpandableLiquid => {
            Some((FluidPreset::WaterExpandable, "Water expandable"))
        }
        FluidModelKind::RealFluid
        | FluidModelKind::IncompCoolant
        | FluidModelKind::ThermallyPerfectGas
        | FluidModelKind::RealMixture => None,
    }
}

/// The coolant a fresh `incompCoolant` spec starts from: 40 % (mass)
/// propylene glycol–water, the common low-toxicity loop coolant.
pub const DEFAULT_COOLANT: (&str, f64) = ("MPG", 0.4);

/// A fresh spec for `model`: the preset where one exists, MPG-40 % for an
/// INCOMP coolant, else Nitrogen.
pub fn spec_for_model(model: FluidModelKind) -> FluidSpec {
    if model == FluidModelKind::IncompCoolant {
        return coolant_spec(DEFAULT_COOLANT.0, Some(DEFAULT_COOLANT.1));
    }
    if model == FluidModelKind::ThermallyPerfectGas {
        return tpg_spec(0.0);
    }
    if model == FluidModelKind::RealMixture {
        return mixture_spec(Vec::new());
    }
    match model_preset(model) {
        Some((preset, _)) => FluidSpec {
            model,
            preset: Some(preset),
            params: None,
        },
        None => FluidSpec {
            model,
            preset: None,
            params: Some(
                [(
                    "fluidName".to_string(),
                    FluidParamValue::Text("Nitrogen".into()),
                )]
                .into_iter()
                .collect(),
            ),
        },
    }
}

/// Editable numeric parameters of an analytic model, in constructor order.
pub fn fluid_param_defs(model: FluidModelKind) -> Vec<FluidParamDef> {
    let d = |key, label, step| FluidParamDef { key, label, step };
    match model {
        FluidModelKind::ExpandableLiquid => vec![
            d("rho0", "Ref density rho0", 0.1),
            d("beta", "Thermal expansion beta", 1e-6),
            d("T0", "Ref temperature T0", 1.0),
            d("mu", "Viscosity mu", 1e-5),
            d("cp", "Specific heat cp", 1.0),
        ],
        FluidModelKind::IdealGas => vec![
            d("R", "Gas constant R", 0.1),
            d("gamma", "Heat ratio gamma", 0.01),
            d("mu", "Viscosity mu", 1e-6),
            d("cp", "Specific heat cp", 1.0),
        ],
        _ => vec![
            d("rho", "Density rho", 0.1),
            d("mu", "Viscosity mu", 1e-5),
            d("cp", "Specific heat cp", 1.0),
        ],
    }
}

/// The canonical constants of a named preset (shown read-only), `(key, label,
/// value)`, pulled from the core fluid classes so they cannot drift.
pub fn preset_params(
    model: FluidModelKind,
    preset: Option<FluidPreset>,
) -> Vec<(&'static str, &'static str, f64)> {
    use openflume_core::fluids::analytic::{ExpandableLiquid, IdealGas, IncompressibleLiquid};
    use openflume_core::fluids::{FluidModel, FluidModelExt};
    let cp = |m: &dyn FluidModel| m.cp(101325.0, 293.0).unwrap_or(f64::NAN);
    match (model, preset) {
        (FluidModelKind::Incompressible, Some(FluidPreset::Water)) => {
            let w = IncompressibleLiquid::water();
            vec![
                ("rho", "Density rho", w.rho),
                ("mu", "Viscosity mu", w.mu),
                ("cp", "Specific heat cp", cp(&w)),
            ]
        }
        (FluidModelKind::IdealGas, Some(FluidPreset::Air)) => {
            let a = IdealGas::air();
            vec![
                ("R", "Gas constant R", a.r),
                ("gamma", "Heat ratio gamma", a.gamma),
                ("mu", "Viscosity mu", a.mu),
                ("cp", "Specific heat cp", cp(&a)),
            ]
        }
        (FluidModelKind::ExpandableLiquid, Some(FluidPreset::WaterExpandable)) => {
            let w = ExpandableLiquid::water_expandable();
            vec![
                ("rho0", "Ref density rho0", w.rho0),
                ("beta", "Thermal expansion beta", w.beta),
                ("T0", "Ref temperature T0", w.t0),
                ("mu", "Viscosity mu", w.mu),
                ("cp", "Specific heat cp", cp(&w)),
            ]
        }
        _ => vec![],
    }
}

/// A `thermallyPerfectGas` spec: dry air at `far = 0`, else Jet-A
/// products at fuel–air ratio `far`.
pub fn tpg_spec(far: f64) -> FluidSpec {
    let mut params = indexmap::IndexMap::new();
    params.insert(
        FUEL_AIR_RATIO_PARAM.to_string(),
        FluidParamValue::Number(far),
    );
    FluidSpec {
        model: FluidModelKind::ThermallyPerfectGas,
        preset: None,
        params: Some(params),
    }
}

/// An `incompCoolant` spec.
/// A `realMixture` spec of the named fluids `components`, in that order.
pub fn mixture_spec(components: Vec<String>) -> FluidSpec {
    let mut params = indexmap::IndexMap::new();
    params.insert(
        openflume_core::fluids::COMPONENTS_PARAM.to_string(),
        FluidParamValue::Names(components),
    );
    FluidSpec {
        model: FluidModelKind::RealMixture,
        preset: None,
        params: Some(params),
    }
}

pub fn coolant_spec(name: &str, concentration: Option<f64>) -> FluidSpec {
    let mut params = indexmap::IndexMap::new();
    params.insert(
        INCOMP_NAME_PARAM.to_string(),
        FluidParamValue::Text(name.to_string()),
    );
    if let Some(x) = concentration {
        params.insert(
            INCOMP_CONCENTRATION_PARAM.to_string(),
            FluidParamValue::Number(x),
        );
    }
    FluidSpec {
        model: FluidModelKind::IncompCoolant,
        preset: None,
        params: Some(params),
    }
}

/// One row of the coolant picker.
#[derive(Debug, Clone, PartialEq)]
pub struct CoolantRow {
    pub name: &'static str,
    pub description: &'static str,
    /// `None` for a pure fluid.
    pub basis: Option<&'static str>,
    pub t_range: (f64, f64),
    pub x_range: Option<(f64, f64)>,
}

impl CoolantRow {
    /// `"mass fraction 0–0.6"` / `"pure"`, the picker's range hint.
    pub fn concentration_hint(&self) -> String {
        match (self.basis, self.x_range) {
            (Some(b), Some((lo, hi))) => format!(
                "{b} {}–{}",
                crate::state::units::format_number(lo),
                crate::state::units::format_number(hi)
            ),
            _ => "pure fluid".to_string(),
        }
    }
}

/// The INCOMP coolants matching `query` (case-insensitive substring of the
/// name or the description; empty matches all), solutions first, then pure
/// heat-transfer fluids, each alphabetical.  CoolProp's `Example*` entries
/// are hidden.
pub fn coolant_rows(query: &str) -> Vec<CoolantRow> {
    let q = query.trim().to_lowercase();
    let mut rows: Vec<CoolantRow> = incomp_coolant_catalogue()
        .filter(|e| {
            q.is_empty()
                || e.name.to_lowercase().contains(&q)
                || e.description.to_lowercase().contains(&q)
        })
        .map(|e| {
            let pure = e.basis.as_str() == "pure";
            CoolantRow {
                name: e.name,
                description: e.description,
                basis: (!pure).then(|| basis_label(e.basis)),
                t_range: (e.t_min, e.t_max),
                x_range: (!pure).then_some((e.x_min, e.x_max)),
            }
        })
        .collect();
    rows.sort_by_key(|r| (r.basis.is_none(), r.name));
    rows
}

/// The library row of a spec's `fluidName` (any CoolProp spelling).
pub fn coolant_row_of(spec: &FluidSpec) -> Option<CoolantRow> {
    let name = spec.params.as_ref()?.get(INCOMP_NAME_PARAM)?.as_text()?;
    let base = name.strip_prefix("INCOMP::").unwrap_or(name);
    let base = base.split(['[', '-']).next().unwrap_or(base);
    coolant_rows("").into_iter().find(|r| r.name == base)
}

/// The spec after picking `row`: a pure fluid drops its concentration; a
/// solution keeps the current one when it is inside the new fit range,
/// otherwise starts from the default 0.4 or the middle of the range.
pub fn pick_coolant(spec: &FluidSpec, row: &CoolantRow) -> FluidSpec {
    let Some((lo, hi)) = row.x_range else {
        return coolant_spec(row.name, None);
    };
    let current = spec
        .params
        .as_ref()
        .and_then(|p| p.get(INCOMP_CONCENTRATION_PARAM))
        .and_then(FluidParamValue::as_number);
    let inside = |x: f64| x >= lo && x <= hi;
    let x = match current {
        Some(x) if inside(x) => x,
        _ if inside(DEFAULT_COOLANT.1) => DEFAULT_COOLANT.1,
        _ => 0.5 * (lo + hi),
    };
    coolant_spec(row.name, Some(x))
}

/// Validation messages of an `incompCoolant` spec for the Setup card
/// (the same text `validate_network` reports, without the fluid label).
pub fn coolant_spec_issues(spec: &FluidSpec) -> Vec<String> {
    incomp_spec_errors(spec, None)
        .into_iter()
        .map(|m| {
            m.strip_prefix("Default fluid: ")
                .map(str::to_string)
                .unwrap_or(m)
        })
        .collect()
}
