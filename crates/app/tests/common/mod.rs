//! Shared fixtures for the integration tests.
#![allow(dead_code)]

use openflume_app::state::store::Store;
use openflume_core::config::decode_network_config;
use openflume_core::schema::NetworkConfig;
use serde_json::{Value, json};

pub fn decode(v: Value) -> NetworkConfig {
    decode_network_config(&v).unwrap_or_else(|e| panic!("fixture must decode: {e}"))
}

/// Port of `cfg(name)` from `storeActions.test.ts`: two boundary nodes joined by
/// one pipe.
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
}

impl openflume_app::platform::Platform for TestPlatform {
    fn storage(&self) -> Box<dyn openflume_app::state::persistence::Storage> {
        Box::new(self.storage.clone())
    }
    fn save_text(
        &self,
        name: &str,
        contents: &str,
        _f: &str,
        _e: &str,
    ) -> openflume_app::platform::SaveOutcome {
        self.saved
            .borrow_mut()
            .push((name.to_string(), contents.to_string()));
        openflume_app::platform::SaveOutcome::Saved("memory".into())
    }
    fn request_open_model(&self, _ctx: &egui::Context) {}
    fn take_opened(&self) -> Option<Result<openflume_app::platform::OpenedFile, String>> {
        None
    }
    fn startup_args(&self) -> openflume_app::platform::StartupArgs {
        self.args.clone()
    }
}

/// Result fixtures shared by the results-phase tests (ports of the
/// `steadyResult` / `transientResult` helpers in the TypeScript tests).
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
