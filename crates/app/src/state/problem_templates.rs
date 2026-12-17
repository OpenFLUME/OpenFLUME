//! Problem-type templates for the New-model flow (port of
//! `src/ui/problemTemplates.ts`).
//!
//! Each template seeds a runnable starting point for a class of problem (fluid,
//! solver mode and numerics, physics flags, a starter topology), so the user
//! begins from "adjust the numbers", not from a blank canvas.  Deterministic:
//! templates are built from the bundled examples (already validated and
//! solver-tuned), cloned and renamed.  The `seeds` strings surface WHAT the
//! template configures, mirroring how the settings advisor shows a rationale.

use openflume_core::schema::NetworkConfig;

use super::examples::{example_by_slug, template_refs};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProblemTemplate {
    pub id: String,
    pub label: String,
    /// One-line problem description shown under the label.
    pub description: &'static str,
    /// What the template pre-configures.
    pub seeds: &'static [&'static str],
    /// Bundled example the starter model is cloned from.
    pub example_slug: String,
}

fn blurb(id: &str) -> (&'static str, &'static [&'static str]) {
    match id {
        "liquid-network" => (
            "Steady flow splits and pressure drops through a piping network.",
            &[
                "Water (incompressible)",
                "Steady solve",
                "Pipe/junction starter",
            ],
        ),
        "gas-blowdown" => (
            "A pressurized volume vents through an orifice over time.",
            &[
                "Ideal gas",
                "Transient solve with tuned dt/end time",
                "Orifice (Y-factor, choking included)",
            ],
        ),
        "conjugate-ht" => (
            "Fluid stream coupled to a solid wall with convection and radiation.",
            &[
                "Solid wall nodes + conductors",
                "Convection correlation preselected",
                "Steady solve",
            ],
        ),
        "heat-exchanger" => (
            "Two streams exchanging heat through a separating wall.",
            &[
                "Two named fluid continua",
                "Wall conductors between streams",
                "Steady solve",
            ],
        ),
        "cryo-chilldown" => (
            "Cryogen quenching a warm line: two-phase transients and wall chilldown.",
            &[
                "Real fluid (CoolProp nitrogen)",
                "Transient solve, adaptive-friendly numerics",
                "Wall thermal mass + boiling-aware convection",
            ],
        ),
        "thruster-feed" => (
            "Propellant feed lines into a reacting junction with a nozzle.",
            &[
                "LOX/RP-1 real fluids",
                "Reacting junction (CEA products)",
                "Steady solve with momentum flux + kinetic energy",
            ],
        ),
        _ => ("", &[]),
    }
}

/// The templates, in dialog order.
pub fn problem_templates() -> Vec<ProblemTemplate> {
    template_refs()
        .into_iter()
        .map(|t| {
            let (description, seeds) = blurb(&t.id);
            ProblemTemplate {
                id: t.id,
                label: t.label,
                description,
                seeds,
                example_slug: t.example_slug,
            }
        })
        .collect()
}

/// Build the starter config for a template (a fresh deep copy), renamed to the
/// template label so the user's file is not called by the example's name.
pub fn build_template_config(template: &ProblemTemplate) -> Result<NetworkConfig, String> {
    let example = example_by_slug(&template.example_slug).ok_or_else(|| {
        format!(
            "Problem template \"{}\" references unknown example \"{}\"",
            template.id, template.example_slug
        )
    })?;
    let mut cfg = example.load().map_err(|e| e.to_string())?;
    cfg.meta.name = template.label.clone();
    Ok(cfg)
}
