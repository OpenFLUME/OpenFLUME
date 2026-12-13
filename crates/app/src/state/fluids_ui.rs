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
        let name = spec.params.as_ref().and_then(|p| p.get("fluidName")).and_then(|v| v.as_text());
        return name.filter(|n| !n.is_empty()).unwrap_or("realFluid").to_string();
    }
    match spec.preset {
        Some(p) => preset_name(p).to_string(),
        None => spec.model.as_str().to_string(),
    }
}

pub fn named_fluid_names(config: &NetworkConfig) -> Vec<String> {
    config.fluids.iter().flat_map(|f| f.keys().cloned()).collect()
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
    let used: std::collections::HashSet<&str> = config.nodes.iter().filter_map(|n| n.fluid.as_deref()).collect();
    let mut parts = vec![fluid_spec_label(&config.fluid)];
    parts.extend(names.into_iter().filter(|n| used.contains(n.as_str())));
    parts.join(", ")
}
