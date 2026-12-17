//! Shared fixtures for the integration tests.
#![allow(dead_code)]

use openflume_app::state::store::Store;
use openflume_core::config::decode_network_config;
use openflume_core::schema::NetworkConfig;
pub mod cvd;
pub mod sweep_fixtures;

use serde_json::{Value, json};

pub fn decode(v: Value) -> NetworkConfig {
    decode_network_config(&v).unwrap_or_else(|e| panic!("fixture must decode: {e}"))
}

/// Two boundary nodes joined by one pipe.
pub fn cfg(name: &str) -> NetworkConfig {
    decode(json!({
        "meta": { "name": name, "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 100 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "A", "type": "boundary", "x": 100, "y": 100, "pressure": 2e5, "temperature": 300, "label": "In" },
            { "id": "B", "type": "boundary", "x": 300, "y": 100, "pressure": 1e5, "temperature": 300, "label": "Out" }
        ],
        "branches": [
            { "id": "b1", "from": "A", "to": "B", "label": "Pipe",
              "component": { "type": "pipe", "length": 1, "diameter": 0.02, "roughness": 1e-5 } }
        ]
    }))
}

/// The owner's overlapping-edges report: a fluid node on top (`top`), one at
/// the bottom (`bot`) and three solids (`s1`–`s3`) on the vertical line
/// between them, every connection on that line: a convection conductor from
/// `top` to each solid, conduction `s1`–`s2` and `s2`–`s3`, the orifice
/// branch `top` → `bot` and a convection conductor `s3` → `bot`.  Drawn
/// straight, every edge lies on one line.
pub fn edge_overlap() -> NetworkConfig {
    // One x for every node: load-time layout snaps each centre to the grid
    // (x = 315), and a single column is never stretched.
    decode(json!({
        "meta": { "name": "Overlap", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 100 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "top", "type": "internal", "x": 300, "y": 100, "pressure": 2e5, "temperature": 350, "volume": 0.01, "label": "Top" },
            { "id": "bot", "type": "internal", "x": 300, "y": 500, "pressure": 1e5, "temperature": 300, "volume": 0.01, "label": "Bottom" }
        ],
        "branches": [
            { "id": "orf", "from": "top", "to": "bot", "label": "Orifice",
              "component": { "type": "orifice", "area": 1e-4, "cd": 0.6 } }
        ],
        "solidNodes": [
            { "id": "s1", "type": "solid", "x": 300, "y": 190, "temperature": 300, "mass": 1, "cp": 500, "label": "S1" },
            { "id": "s2", "type": "solid", "x": 300, "y": 290, "temperature": 300, "mass": 1, "cp": 500, "label": "S2" },
            { "id": "s3", "type": "solid", "x": 300, "y": 390, "temperature": 300, "mass": 1, "cp": 500, "label": "S3" }
        ],
        "conductors": [
            { "id": "h1", "from": "top", "to": "s1", "type": { "kind": "convection", "h": 100, "area": 0.01 } },
            { "id": "h2", "from": "top", "to": "s2", "type": { "kind": "convection", "h": 100, "area": 0.01 } },
            { "id": "h3", "from": "top", "to": "s3", "type": { "kind": "convection", "h": 100, "area": 0.01 } },
            { "id": "k12", "from": "s1", "to": "s2", "type": { "kind": "conduction", "k": 400, "area": 1e-4, "length": 0.01 } },
            { "id": "k23", "from": "s2", "to": "s3", "type": { "kind": "conduction", "k": 400, "area": 1e-4, "length": 0.01 } },
            { "id": "h4", "from": "s3", "to": "bot", "type": { "kind": "convection", "h": 100, "area": 0.01 } }
        ]
    }))
}

/// A store holding `config` as a clean, saved document.
pub fn store_with(config: NetworkConfig) -> Store {
    Store::in_memory_with(config)
}

pub fn store() -> Store {
    store_with(cfg("Test"))
}

/// Check the store invariants after an action.
#[track_caller]
pub fn ok(s: &Store) {
    if let Err(e) = s.check_invariants() {
        panic!("store invariant violated: {e}");
    }
}

/// A platform backed by memory: no dialogs, no files.
#[derive(Default)]
pub struct TestPlatform {
    pub storage: openflume_app::state::persistence::MemoryStorage,
    pub args: openflume_app::platform::StartupArgs,
    pub saved: std::rc::Rc<std::cell::RefCell<Vec<(String, String)>>>,
    /// What `startup_file` answers (the model named on the command line).
    pub startup_file: Option<Result<openflume_app::platform::OpenedFile, String>>,
    /// What `take_opened_files` hands over (the macOS Finder), once.
    pub opened_files: std::cell::RefCell<Vec<Result<openflume_app::platform::OpenedFile, String>>>,
}

impl openflume_app::platform::Platform for TestPlatform {
    fn storage(&self) -> Box<dyn openflume_app::state::persistence::Storage> {
        Box::new(self.storage.clone())
    }
    /// Saves land in `saved` (answered at once, so the shell sees them on
    /// its next frame); every other dialog is cancelled.
    fn open_dialog(
        &self,
        request: openflume_app::platform::FileRequest,
        reply: openflume_app::platform::DialogReply,
    ) {
        use openflume_app::platform::{FileReply, FileRequest};
        match request {
            FileRequest::Save {
                suggested_name,
                contents,
                ..
            } => {
                self.saved.borrow_mut().push((suggested_name, contents));
                reply.send(FileReply::Saved(Ok("memory".into())));
            }
            _ => reply.send(FileReply::Cancelled),
        }
    }
    fn startup_args(&self) -> openflume_app::platform::StartupArgs {
        self.args.clone()
    }
    fn startup_file(&self) -> Option<Result<openflume_app::platform::OpenedFile, String>> {
        self.startup_file.clone()
    }
    fn take_opened_files(&self) -> Vec<Result<openflume_app::platform::OpenedFile, String>> {
        self.opened_files.take()
    }
}

/// Result fixtures shared by the results-phase tests.
pub mod results {
    use openflume_core::schema::{NetworkConfig, SteadyResult, TransientResult};
    use serde_json::{Value, json};

    /// Two boundary nodes joined by one pipe, named "Diary".
    pub fn diary_config(mode: &str) -> NetworkConfig {
        let settings = if mode == "transient" {
            json!({ "mode": "transient", "tolerance": 1e-6, "maxIterations": 100,
                    "dt": 1, "endTime": 100, "timeStepping": "fixed" })
        } else {
            json!({ "mode": "steady", "tolerance": 1e-6, "maxIterations": 100 })
        };
        super::decode(json!({
            "meta": { "name": "Diary", "version": 2 },
            "settings": settings,
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": [
                { "id": "in", "type": "boundary", "x": 0, "y": 0, "pressure": 2e5, "temperature": 300 },
                { "id": "out", "type": "boundary", "x": 100, "y": 0, "pressure": 1e5, "temperature": 300 }
            ],
            "branches": [
                { "id": "b1", "from": "in", "to": "out",
                  "component": { "type": "pipe", "length": 1, "diameter": 0.02, "roughness": 1e-5 } }
            ]
        }))
    }

    pub fn adaptive_config() -> NetworkConfig {
        let mut c = diary_config("transient");
        c.settings.time_stepping = Some(openflume_core::schema::TimeStepping::Adaptive);
        c
    }

    fn merge(mut base: Value, over: Value) -> Value {
        if let (Some(b), Some(o)) = (base.as_object_mut(), over.as_object()) {
            for (k, v) in o {
                b.insert(k.clone(), v.clone());
            }
        }
        base
    }

    pub fn steady_result(over: Value) -> SteadyResult {
        serde_json::from_value(merge(
            json!({
                "converged": true, "iterations": 7, "residual": 1e-9,
                "nodes": {
                    "in": { "pressure": 2e5, "temperature": 300, "density": 1000 },
                    "out": { "pressure": 1e5, "temperature": 300, "density": 1000 }
                },
                "branches": { "b1": { "mdot": 0.5, "velocity": 1, "dP": 1000, "reynolds": 10000 } }
            }),
            over,
        ))
        .expect("steady result fixture")
    }

    pub fn transient_result(over: Value) -> TransientResult {
        serde_json::from_value(merge(
            json!({
                "converged": true, "times": [0, 50, 100],
                "nodes": {
                    "in": { "pressure": [2e5, 2e5, 2e5], "temperature": [300, 300, 300], "density": [1000, 1000, 1000] },
                    "out": { "pressure": [1e5, 1e5, 1e5], "temperature": [300, 300, 300], "density": [1000, 1000, 1000] }
                },
                "branches": { "b1": { "mdot": [0.5, 0.5, 0.5] } }
            }),
            over,
        ))
        .expect("transient result fixture")
    }
}

/// Two fluid nodes, a pipe, a solid and a conducting wall, with a rich steady
/// and transient result.
pub mod channel_fixture {
    use openflume_app::state::solve::SolveOutput;
    use openflume_core::schema::NetworkConfig;
    use serde_json::{Value, json};

    pub fn config() -> NetworkConfig {
        super::decode(json!({
            "meta": { "name": "channels-fixture", "version": 2 },
            "settings": { "mode": "steady", "tolerance": 1e-8, "maxIterations": 60 },
            "fluid": { "model": "incompressible", "params": { "rho": 1000 } },
            "nodes": [
                { "id": "n1", "label": "Feed Tank", "type": "boundary", "x": 0, "y": 0, "pressure": 101325, "temperature": 300 },
                { "id": "n2", "type": "internal", "x": 100, "y": 0, "volume": 0.01 }
            ],
            "branches": [
                { "id": "b1", "label": "Main Pipe", "from": "n1", "to": "n2",
                  "component": { "type": "pipe", "length": 2, "diameter": 0.05, "roughness": 1e-5 } }
            ],
            "solidNodes": [ { "id": "s1", "label": "Wall", "type": "solid", "x": 50, "y": 60, "temperature": 300 } ],
            "conductors": [ { "id": "c1", "from": "n2", "to": "s1",
                "type": { "kind": "conduction", "k": 400, "area": 0.5, "length": 0.005 } } ]
        }))
    }

    pub fn steady_json() -> Value {
        json!({
            "converged": true, "iterations": 5, "residual": 1e-9,
            "nodes": {
                "n1": { "pressure": 101325, "temperature": 300, "density": 1000 },
                "n2": { "pressure": 100000, "temperature": 299, "density": 1001, "quality": 0.5,
                        "enthalpy": 125e3, "internalEnergy": 124e3, "entropy": 430, "specificHeat": 4182,
                        "viscosity": 8.5e-4, "thermalConductivity": 0.6, "speedOfSound": 1500 }
            },
            "branches": { "b1": { "mdot": 0.5, "velocity": 0.06, "dP": 1325, "reynolds": 6000, "mach": 4e-5,
                "volumetricFlow": 5e-4, "massFlux": 255, "dynamicPressure": 1.8 } },
            "solidNodes": { "s1": { "temperature": 310 } },
            "conductors": { "c1": { "heatRate": 42, "heatTransferCoeff": 120, "heatFlux": 84 } }
        })
    }

    pub fn steady() -> SolveOutput {
        SolveOutput::Steady(Box::new(serde_json::from_value(steady_json()).unwrap()))
    }

    pub fn transient_json() -> Value {
        json!({
            "converged": true, "times": [0, 0.5, 1],
            "nodes": {
                "n1": { "pressure": [101325, 101300, 101250], "temperature": [300, 301, 302],
                        "density": [1000, 999, 998], "gasVolume": [0.1, 0.2, 0.3],
                        "enthalpy": [100e3, 101e3, 102e3], "viscosity": [9e-4, 8.8e-4, 8.6e-4] },
                "n2": { "pressure": [100000, 100100, 100200], "temperature": [299, 299.5, 300],
                        "density": [1001, 1002, 1003], "quality": [0, 0.5, 1] }
            },
            "branches": { "b1": { "mdot": [0.1, 0.2, 0.3], "velocity": [0.01, 0.02, 0.03],
                                  "dP": [100, 200, 300], "reynolds": [1000, 2000, 3000] } },
            "solidNodes": { "s1": { "temperature": [300, 305, 310] } },
            "conductors": { "c1": { "heatRate": [10, 20, 30], "heatTransferCoeff": [100, 110, 120],
                                    "heatFlux": [20, 40, 60] } },
            "ttWf": { "c1": { "fWet": [0, 0.5, 1], "rewetLatched": [false, false, true], "regime": ["FB", "NB", "NB"] } },
            "fluidFront": { "n2": { "fraction": [0, 0.4, 0.8] } }
        })
    }

    pub fn transient() -> SolveOutput {
        SolveOutput::Transient(Box::new(serde_json::from_value(transient_json()).unwrap()))
    }
}
