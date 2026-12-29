//! The built-in example models: `examples/*.fn` embedded with `include_str!`,
//! indexed by `examples/index.json` (the registry the toolbar menu, the
//! `--example <slug>` argument and the New-model templates read).

use openflume_core::schema::NetworkConfig;
use serde::Deserialize;

use super::example_link::example_slug;
use super::store::{ModelFileError, parse_model_file};

const INDEX_JSON: &str = include_str!("../../../../examples/index.json");

/// Every embedded file.  A test asserts this covers the whole index.
const FILES: &[(&str, &str)] = &[
    (
        "sanity-orifice-hand-calc.fn",
        include_str!("../../../../examples/sanity-orifice-hand-calc.fn"),
    ),
    (
        "three-pipe-junction.fn",
        include_str!("../../../../examples/three-pipe-junction.fn"),
    ),
    (
        "tank-blowdown.fn",
        include_str!("../../../../examples/tank-blowdown.fn"),
    ),
    (
        "water-distribution-network.fn",
        include_str!("../../../../examples/water-distribution-network.fn"),
    ),
    (
        "heated-pipe-with-radiating-wall-conjugate-ht.fn",
        include_str!("../../../../examples/heated-pipe-with-radiating-wall-conjugate-ht.fn"),
    ),
    (
        "spacecraft-radiator-panel-ammonia-loop-heat-pipe.fn",
        include_str!("../../../../examples/spacecraft-radiator-panel-ammonia-loop-heat-pipe.fn"),
    ),
    (
        "lox-rp-1-thruster-combustor.fn",
        include_str!("../../../../examples/lox-rp-1-thruster-combustor.fn"),
    ),
    (
        "lox-rp-1-thruster-transient-startup.fn",
        include_str!("../../../../examples/lox-rp-1-thruster-transient-startup.fn"),
    ),
    (
        "messenger-dual-mode-propulsion-mercury-orbit-insertion.fn",
        include_str!(
            "../../../../examples/messenger-dual-mode-propulsion-mercury-orbit-insertion.fn"
        ),
    ),
    (
        "cubesat-cold-gas-thruster.fn",
        include_str!("../../../../examples/cubesat-cold-gas-thruster.fn"),
    ),
    (
        "n2o-self-pressurizing-feed.fn",
        include_str!("../../../../examples/n2o-self-pressurizing-feed.fn"),
    ),
    (
        "electric-pump-feed-speed-ramp.fn",
        include_str!("../../../../examples/electric-pump-feed-speed-ramp.fn"),
    ),
    (
        "cold-gas-turbopump-startup.fn",
        include_str!("../../../../examples/cold-gas-turbopump-startup.fn"),
    ),
    (
        "single-spool-gas-turbine-nasa-t-mats-maps.fn",
        include_str!("../../../../examples/single-spool-gas-turbine-nasa-t-mats-maps.fn"),
    ),
    (
        "capillary-circuit-stop-plus-trigger-valve.fn",
        include_str!("../../../../examples/capillary-circuit-stop-plus-trigger-valve.fn"),
    ),
    (
        "glycol-coolant-loop.fn",
        include_str!("../../../../examples/glycol-coolant-loop.fn"),
    ),
    (
        "coolant-distribution-unit-plate-heat-exchanger.fn",
        include_str!("../../../../examples/coolant-distribution-unit-plate-heat-exchanger.fn"),
    ),
    (
        "ln2-cooled-gas-precooler.fn",
        include_str!("../../../../examples/ln2-cooled-gas-precooler.fn"),
    ),
    (
        "heat-pipe-cold-plate.fn",
        include_str!("../../../../examples/heat-pipe-cold-plate.fn"),
    ),
    (
        "thermoelectric-detector-cooler.fn",
        include_str!("../../../../examples/thermoelectric-detector-cooler.fn"),
    ),
    (
        "phase-change-battery-buffer.fn",
        include_str!("../../../../examples/phase-change-battery-buffer.fn"),
    ),
    (
        "water-hammer-accumulator.fn",
        include_str!("../../../../examples/water-hammer-accumulator.fn"),
    ),
    (
        "piston-tank-blowdown.fn",
        include_str!("../../../../examples/piston-tank-blowdown.fn"),
    ),
    (
        "water-water-counterflow-heat-exchanger.fn",
        include_str!("../../../../examples/water-water-counterflow-heat-exchanger.fn"),
    ),
    (
        "entrapped-air-line.fn",
        include_str!("../../../../examples/entrapped-air-line.fn"),
    ),
    (
        "cryogenic-line-cooldown.fn",
        include_str!("../../../../examples/cryogenic-line-cooldown.fn"),
    ),
    (
        "extension-cryo-tank-vent-control-transient.fn",
        include_str!("../../../../examples/extension-cryo-tank-vent-control-transient.fn"),
    ),
    (
        "lh2-tank-no-vent-fill.fn",
        include_str!("../../../../examples/lh2-tank-no-vent-fill.fn"),
    ),
    (
        "lh2-tank-no-vent-fill-two-zone-tank.fn",
        include_str!("../../../../examples/lh2-tank-no-vent-fill-two-zone-tank.fn"),
    ),
    (
        "n2o-self-pressurizing-feed-two-zone-tank.fn",
        include_str!("../../../../examples/n2o-self-pressurizing-feed-two-zone-tank.fn"),
    ),
    (
        "n2o-helium-pressurized-feed-two-zone-tank.fn",
        include_str!("../../../../examples/n2o-helium-pressurized-feed-two-zone-tank.fn"),
    ),
];

#[derive(Debug, Clone, Deserialize)]
struct RawIndex {
    examples: Vec<RawExample>,
    #[serde(rename = "problemTemplates")]
    problem_templates: Vec<RawTemplate>,
}

#[derive(Debug, Clone, Deserialize)]
struct RawExample {
    slug: String,
    name: String,
    group: String,
    mode: String,
    file: String,
}

#[derive(Debug, Clone, Deserialize)]
struct RawTemplate {
    id: String,
    label: String,
    #[serde(rename = "exampleSlug")]
    example_slug: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Example {
    pub slug: String,
    pub name: String,
    pub group: String,
    pub mode: String,
    pub text: &'static str,
}

impl Example {
    /// Parse the embedded `.fn` (the editing boundary, like opening a file).
    pub fn load(&self) -> Result<NetworkConfig, ModelFileError> {
        parse_model_file(self.text)
    }
}

/// The template list entry of `index.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateRef {
    pub id: String,
    pub label: String,
    pub example_slug: String,
}

fn index() -> RawIndex {
    serde_json::from_str(INDEX_JSON).expect("examples/index.json is valid (checked by a test)")
}

fn file_text(file: &str) -> Option<&'static str> {
    FILES.iter().find(|(f, _)| *f == file).map(|(_, t)| *t)
}

/// Every example, in menu order.
pub fn examples() -> Vec<Example> {
    index()
        .examples
        .into_iter()
        .filter_map(|e| {
            Some(Example {
                text: file_text(&e.file)?,
                slug: e.slug,
                name: e.name,
                group: e.group,
                mode: e.mode,
            })
        })
        .collect()
}

pub fn example_by_slug(slug: &str) -> Option<Example> {
    let wanted = slug.to_lowercase();
    examples()
        .into_iter()
        .find(|e| e.slug == wanted || example_slug(&e.name) == wanted)
}

pub fn example_by_name(name: &str) -> Option<Example> {
    examples().into_iter().find(|e| e.name == name)
}

/// `(group, examples)` in first-appearance order: the grouped dropdown.
pub fn example_groups() -> Vec<(String, Vec<Example>)> {
    let mut groups: Vec<(String, Vec<Example>)> = Vec::new();
    for e in examples() {
        match groups.iter_mut().find(|(g, _)| *g == e.group) {
            Some((_, list)) => list.push(e),
            None => groups.push((e.group.clone(), vec![e])),
        }
    }
    groups
}

pub fn template_refs() -> Vec<TemplateRef> {
    index()
        .problem_templates
        .into_iter()
        .map(|t| TemplateRef {
            id: t.id,
            label: t.label,
            example_slug: t.example_slug,
        })
        .collect()
}
