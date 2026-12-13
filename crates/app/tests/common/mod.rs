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
pub struct TestPlatform {
    pub storage: openflume_app::state::persistence::MemoryStorage,
    pub args: openflume_app::platform::StartupArgs,
    pub saved: std::rc::Rc<std::cell::RefCell<Vec<(String, String)>>>,
}

impl Default for TestPlatform {
    fn default() -> Self {
        TestPlatform { storage: Default::default(), args: Default::default(), saved: Default::default() }
    }
}

impl openflume_app::platform::Platform for TestPlatform {
    fn storage(&self) -> Box<dyn openflume_app::state::persistence::Storage> {
        Box::new(self.storage.clone())
    }
    fn save_text(&self, name: &str, contents: &str, _f: &str, _e: &str) -> openflume_app::platform::SaveOutcome {
        self.saved.borrow_mut().push((name.to_string(), contents.to_string()));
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
