//! Fluid labels and naming for the Setup → Fluids section (port of
//! `src/ui/fluidsUi.ts`).

use openflume_core::schema::{FluidModelKind, FluidPreset, FluidSpec, NetworkConfig};

fn preset_name(p: FluidPreset) -> &'static str {
    match p {
        FluidPreset::Water => "water",
        FluidPreset::Air => "air",
        FluidPreset::WaterExpandable => "waterExpandable",
    }
}

/// Short display label for a fluid spec (model / preset / CoolProp name).
pub fn fluid_spec_label(spec: &FluidSpec) -> String {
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
            Some((FluidPreset::WaterExpandable, "Water Expandable"))
        }
        FluidModelKind::RealFluid | FluidModelKind::IncompCoolant => None,
    }
}

/// A fresh spec for `model`: the preset where one exists, else Nitrogen.
pub fn spec_for_model(model: FluidModelKind) -> FluidSpec {
    use openflume_core::schema::FluidParamValue;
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
