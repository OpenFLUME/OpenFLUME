//! Network fixtures shared by the sweep test files (the `baseConfig`,
//! `thermalConfig` and `richConfig` helpers of `sweepVariants`, `sweepStore`,
//! `sweepTargets` and `sweepUi`.test.ts).
#![allow(dead_code)]

use openflume_core::schema::NetworkConfig;
use serde_json::{Value, json};

use super::decode;

/// Minimal valid steady network (passes `validate_network`): the store and
/// variants fixture.
pub fn base_json(name: &str) -> Value {
    json!({
        "meta": { "name": name, "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-8, "maxIterations": 200 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "in", "type": "boundary", "x": 0, "y": 0, "pressure": 2e5, "temperature": 300 },
            { "id": "out", "type": "boundary", "x": 100, "y": 0, "pressure": 1e5, "temperature": 300 }
        ],
        "branches": [
            { "id": "b1", "from": "in", "to": "out",
              "component": { "type": "valve", "area": 1e-4, "cd": 0.6, "position": 0.5 } }
        ]
    })
}

pub fn base_config(name: &str) -> NetworkConfig {
    decode(base_json(name))
}

/// Valid network with a wall and a correlation-driven convection conductor: it
/// carries the categorical axes (cp material, heat-transfer model) and, by
/// omitting `axialPosition`, makes some correlation models legal and others not.
pub fn thermal_json(name: &str) -> Value {
    json!({
        "meta": { "name": name, "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-8, "maxIterations": 200 },
        "fluid": { "model": "realFluid", "params": { "fluidName": "Nitrogen" } },
        "nodes": [
            { "id": "in", "type": "boundary", "x": 0, "y": 0, "pressure": 2e5, "temperature": 300 },
            { "id": "mid", "type": "internal", "x": 50, "y": 0, "pressure": 1.5e5,
              "temperature": 300, "volume": 1e-3 },
            { "id": "out", "type": "boundary", "x": 100, "y": 0, "pressure": 1e5, "temperature": 300 }
        ],
        "branches": [
            { "id": "b1", "from": "in", "to": "mid",
              "component": { "type": "pipe", "length": 1, "diameter": 0.02, "roughness": 1e-5 } },
            { "id": "b2", "from": "mid", "to": "out",
              "component": { "type": "pipe", "length": 1, "diameter": 0.02, "roughness": 1e-5 } }
        ],
        "solidNodes": [
            { "id": "wall", "type": "solid", "x": 50, "y": 40, "temperature": 300, "mass": 2, "cp": 385 },
            { "id": "amb", "type": "ambient", "x": 0, "y": 40, "temperature": 293 }
        ],
        "conductors": [
            { "id": "cwall", "from": "mid", "to": "wall",
              "type": { "kind": "convection", "area": 0.05,
                        "correlation": { "model": "dittusBoelter", "diameter": 0.02 } } },
            { "id": "cout", "from": "wall", "to": "amb",
              "type": { "kind": "conduction", "k": 400, "area": 0.01, "length": 0.1 } }
        ]
    })
}

pub fn thermal_config(name: &str) -> NetworkConfig {
    decode(thermal_json(name))
}

/// Representative network exercising every target family: transient settings,
/// fluid nodes (one fully specified, one sparse), solid nodes (numeric cp, table
/// cp, ambient), one branch per practical component type, and conductors of every
/// kind.  `list_sweep_targets` / `resolve_sweep_target` do not require the config
/// to pass `validate_network`.
pub fn rich_json() -> Value {
    json!({
        "meta": { "name": "SweepTargets", "version": 2 },
        "settings": { "mode": "transient", "dt": 0.1, "endTime": 10, "tolerance": 1e-8,
                      "maxIterations": 200, "relaxation": 0.8 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "in", "label": "Inlet", "type": "boundary", "x": 0, "y": 0,
              "pressure": 2e5, "temperature": 300, "volume": 1e-3, "heatInput": 5 },
            // Sparse node: only pressure set — volume / heatInput must NOT be offered.
            { "id": "out", "type": "boundary", "x": 100, "y": 0, "pressure": 1e5 },
            { "id": "n1", "type": "internal", "x": 50, "y": 0, "pressure": 1.5e5,
              "temperature": 310, "volume": 2e-3, "heatInput": 0 }
        ],
        "solidNodes": [
            { "id": "wall", "type": "solid", "x": 50, "y": 20, "temperature": 350,
              "mass": 2, "cp": 385, "heatInput": 0 },
            // Table cp: not sweepable.
            { "id": "wallTable", "type": "solid", "x": 60, "y": 20, "temperature": 340,
              "mass": 1, "cp": { "table": [[100, 200], [300, 400]] } },
            // Ambient: temperature sweepable, mass / cp not applicable.
            { "id": "amb", "type": "ambient", "x": 0, "y": 20, "temperature": 293 }
        ],
        "branches": [
            { "id": "bpipe", "from": "in", "to": "n1",
              "component": { "type": "pipe", "length": 1, "diameter": 0.02,
                             "roughness": 1e-5, "elevationChange": 0.5 } },
            { "id": "borifice", "from": "in", "to": "n1",
              "component": { "type": "orifice", "area": 1e-4, "cd": 0.6 } },
            { "id": "bventuri", "from": "in", "to": "n1",
              "component": { "type": "cavitatingVenturi", "throatArea": 5e-6, "cd": 0.84,
                             "recoveryFactor": 0.5 } },
            { "id": "bres", "from": "in", "to": "n1",
              "component": { "type": "resistance", "k": 2, "area": 1e-4 } },
            { "id": "bvalve", "from": "in", "to": "n1",
              "component": { "type": "valve", "area": 1e-4, "cd": 0.6, "position": 0.7,
                             "positionSchedule": [[0, 0.7], [10, 1]] } },
            { "id": "bcheck", "from": "in", "to": "n1",
              "component": { "type": "checkValve", "area": 1e-4, "cd": 0.6 } },
            { "id": "brelief", "from": "in", "to": "n1",
              "component": { "type": "reliefValve", "crackPressure": 1.5e5,
                             "fullOpenPressure": 2e5, "area": 1e-4, "cd": 0.6 } },
            { "id": "bpump", "from": "in", "to": "n1",
              "component": { "type": "pump", "curve": [[0, 1e5], [0.1, 0]] } },
            { "id": "bbend", "from": "in", "to": "n1",
              "component": { "type": "bend", "diameter": 0.02, "angle": 90, "rOverD": 1.5,
                             "roughness": 1e-5 } },
            { "id": "barea", "from": "in", "to": "n1",
              "component": { "type": "areaChange", "areaIn": 1e-4, "areaOut": 2e-4 } },
            { "id": "bflow", "from": "in", "to": "n1",
              "component": { "type": "flowSource", "massFlow": 0.1,
                             "massFlowSchedule": [[0, 0.1], [10, 0.2]] } },
            { "id": "breg", "from": "in", "to": "n1",
              "component": { "type": "regulator", "setPressure": 1.5e5, "maxCdA": 1e-4 } },
            { "id": "bheat", "from": "in", "to": "n1",
              "component": { "type": "heatedPipe", "length": 2, "diameter": 0.02,
                             "roughness": 1e-5, "elevationChange": 1, "ua": 25,
                             "wallTemperature": 400, "boilingModel": "miropolskii" } },
            { "id": "bdp", "from": "in", "to": "n1",
              "component": { "type": "dpTable", "points": [[0, 0], [1, 1000]],
                             "extrapolate": "clamp" } },
            { "id": "bcustom", "from": "in", "to": "n1",
              "component": { "type": "customResistance", "k": 3, "area": 1e-4, "diameter": 0.02 } },
            // kTable form: k itself is NOT sweepable, but area is (diameter absent).
            { "id": "bcustomT", "from": "in", "to": "n1",
              "component": { "type": "customResistance",
                             "k": { "kTable": [[1e4, 2], [1e5, 1]] }, "area": 2e-4 } },
            { "id": "buser", "from": "in", "to": "n1",
              "component": { "type": "userComponent", "component": "mine",
                             "params": { "gain": 2 }, "area": 1e-4 } }
        ],
        "conductors": [
            { "id": "ccond", "from": "wall", "to": "wallTable",
              "type": { "kind": "conduction", "k": 400, "area": 0.01, "length": 0.1 } },
            // Material-form k: not sweepable (area / length still are).
            { "id": "ccondMat", "from": "wall", "to": "amb",
              "type": { "kind": "conduction", "k": { "material": "ofhc-copper" },
                        "area": 0.02, "length": 0.2 } },
            { "id": "cconv", "from": "n1", "to": "wall",
              "type": { "kind": "convection", "h": 500, "area": 0.05 } },
            { "id": "ccorr", "from": "n1", "to": "wall",
              "type": { "kind": "convection", "area": 0.06,
                        "correlation": { "model": "dittusBoelter", "diameter": 0.02,
                                         "flowArea": 3e-4, "axialPosition": 1.2,
                                         "inletLiquidReynolds": 5e4 } } },
            { "id": "crad", "from": "wall", "to": "amb",
              "type": { "kind": "radiation", "emissivity": 0.8, "area": 0.03, "viewFactor": 0.5 } }
        ]
    })
}

pub fn rich_config() -> NetworkConfig {
    decode(rich_json())
}
