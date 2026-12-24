//! The built-in example models: `examples/*.fn` embedded with `include_str!`
//! and indexed by `examples/index.json`.

use std::sync::OnceLock;

use openflume_core::schema::NetworkConfig;
use serde::{Deserialize, Serialize};

use crate::error::ModelError;
use crate::model::{Format, load_str};

const INDEX_JSON: &str = include_str!("../../../examples/index.json");

/// Every embedded file; `index_covers_every_file` keeps this in step with the
/// index.
const FILES: &[(&str, &str)] = &[
    (
        "sanity-orifice-hand-calc.fn",
        include_str!("../../../examples/sanity-orifice-hand-calc.fn"),
    ),
    (
        "three-pipe-junction.fn",
        include_str!("../../../examples/three-pipe-junction.fn"),
    ),
    (
        "tank-blowdown.fn",
        include_str!("../../../examples/tank-blowdown.fn"),
    ),
    (
        "water-distribution-network.fn",
        include_str!("../../../examples/water-distribution-network.fn"),
    ),
    (
        "heated-pipe-with-radiating-wall-conjugate-ht.fn",
        include_str!("../../../examples/heated-pipe-with-radiating-wall-conjugate-ht.fn"),
    ),
    (
        "spacecraft-radiator-panel-ammonia-loop-heat-pipe.fn",
        include_str!("../../../examples/spacecraft-radiator-panel-ammonia-loop-heat-pipe.fn"),
    ),
    (
        "lox-rp-1-thruster-combustor.fn",
        include_str!("../../../examples/lox-rp-1-thruster-combustor.fn"),
    ),
    (
        "lox-rp-1-thruster-transient-startup.fn",
        include_str!("../../../examples/lox-rp-1-thruster-transient-startup.fn"),
    ),
    (
        "messenger-dual-mode-propulsion-mercury-orbit-insertion.fn",
        include_str!("../../../examples/messenger-dual-mode-propulsion-mercury-orbit-insertion.fn"),
    ),
    (
        "cubesat-cold-gas-thruster.fn",
        include_str!("../../../examples/cubesat-cold-gas-thruster.fn"),
    ),
    (
        "n2o-self-pressurizing-feed.fn",
        include_str!("../../../examples/n2o-self-pressurizing-feed.fn"),
    ),
    (
        "electric-pump-feed-speed-ramp.fn",
        include_str!("../../../examples/electric-pump-feed-speed-ramp.fn"),
    ),
    (
        "cold-gas-turbopump-startup.fn",
        include_str!("../../../examples/cold-gas-turbopump-startup.fn"),
    ),
    (
        "single-spool-gas-turbine-nasa-t-mats-maps.fn",
        include_str!("../../../examples/single-spool-gas-turbine-nasa-t-mats-maps.fn"),
    ),
    (
        "capillary-circuit-stop-plus-trigger-valve.fn",
        include_str!("../../../examples/capillary-circuit-stop-plus-trigger-valve.fn"),
    ),
    (
        "glycol-coolant-loop.fn",
        include_str!("../../../examples/glycol-coolant-loop.fn"),
    ),
    (
        "coolant-distribution-unit-plate-heat-exchanger.fn",
        include_str!("../../../examples/coolant-distribution-unit-plate-heat-exchanger.fn"),
    ),
    (
        "ln2-cooled-gas-precooler.fn",
        include_str!("../../../examples/ln2-cooled-gas-precooler.fn"),
    ),
    (
        "heat-pipe-cold-plate.fn",
        include_str!("../../../examples/heat-pipe-cold-plate.fn"),
    ),
    (
        "thermoelectric-detector-cooler.fn",
        include_str!("../../../examples/thermoelectric-detector-cooler.fn"),
    ),
    (
        "phase-change-battery-buffer.fn",
        include_str!("../../../examples/phase-change-battery-buffer.fn"),
    ),
    (
        "water-hammer-accumulator.fn",
        include_str!("../../../examples/water-hammer-accumulator.fn"),
    ),
    (
        "piston-tank-blowdown.fn",
        include_str!("../../../examples/piston-tank-blowdown.fn"),
    ),
    (
        "water-water-counterflow-heat-exchanger.fn",
        include_str!("../../../examples/water-water-counterflow-heat-exchanger.fn"),
    ),
    (
        "entrapped-air-line.fn",
        include_str!("../../../examples/entrapped-air-line.fn"),
    ),
    (
        "cryogenic-line-cooldown.fn",
        include_str!("../../../examples/cryogenic-line-cooldown.fn"),
    ),
    (
        "extension-cryo-tank-vent-control-transient.fn",
        include_str!("../../../examples/extension-cryo-tank-vent-control-transient.fn"),
    ),
    (
        "lh2-tank-no-vent-fill.fn",
        include_str!("../../../examples/lh2-tank-no-vent-fill.fn"),
    ),
    (
        "lh2-tank-no-vent-fill-two-zone-tank.fn",
        include_str!("../../../examples/lh2-tank-no-vent-fill-two-zone-tank.fn"),
    ),
    (
        "n2o-self-pressurizing-feed-two-zone-tank.fn",
        include_str!("../../../examples/n2o-self-pressurizing-feed-two-zone-tank.fn"),
    ),
    (
        "n2o-helium-pressurized-feed-two-zone-tank.fn",
        include_str!("../../../examples/n2o-helium-pressurized-feed-two-zone-tank.fn"),
    ),
];

/// One entry of `examples/index.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExampleInfo {
    pub slug: String,
    pub name: String,
    pub group: String,
    /// `"steady"` or `"transient"`.
    pub mode: String,
    pub file: String,
}

#[derive(Deserialize)]
struct RawIndex {
    examples: Vec<ExampleInfo>,
}

/// The examples in index order.
pub fn list() -> &'static [ExampleInfo] {
    static LIST: OnceLock<Vec<ExampleInfo>> = OnceLock::new();
    LIST.get_or_init(|| {
        serde_json::from_str::<RawIndex>(INDEX_JSON)
            .expect("examples/index.json is valid")
            .examples
    })
}

/// Look an example up by slug or display name.
#[must_use]
pub fn find(key: &str) -> Option<&'static ExampleInfo> {
    list().iter().find(|e| e.slug == key || e.name == key)
}

/// The `.fn` source of an example.
#[must_use]
pub fn source(info: &ExampleInfo) -> &'static str {
    FILES
        .iter()
        .find(|(file, _)| *file == info.file)
        .map(|(_, text)| *text)
        .expect("every indexed example is embedded")
}

/// Decode an example (its text always parses; it may carry validation issues
/// only if the shipped file is broken, which the tests rule out).
pub fn load(info: &ExampleInfo) -> Result<NetworkConfig, ModelError> {
    load_str(source(info), Format::Fn).map(|m| m.config)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_covers_every_file() {
        assert_eq!(list().len(), FILES.len());
        for e in list() {
            let _ = source(e);
        }
    }

    #[test]
    fn every_example_loads_without_issues() {
        for e in list() {
            let model =
                load_str(source(e), Format::Fn).unwrap_or_else(|err| panic!("{}: {err}", e.slug));
            assert!(model.issues.is_empty(), "{}: {:?}", e.slug, model.issues);
        }
    }

    #[test]
    fn lookup_by_slug_and_name() {
        assert_eq!(find("tank-blowdown").unwrap().name, "Tank blowdown");
        assert_eq!(find("Tank blowdown").unwrap().slug, "tank-blowdown");
        assert!(find("nope").is_none());
    }
}
