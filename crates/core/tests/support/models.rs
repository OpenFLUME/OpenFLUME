//! Loaders for the model files the TypeScript UI suites imported from
//! `src/ui/examples.ts`: the shipped examples (`examples/<slug>.fn`) and the
//! test-only builder option sets (`tests/golden/builders/<id>.fn`).  Configs are
//! also exposed as JSON so a port can read fields the way the TS tests did
//! (`config.nodes.find(...)`).

use std::fs;

use openflume_core::schema::NetworkConfig;
use openflume_core::text::parse_text;
use serde_json::Value;

use super::golden::root;

fn load(path: std::path::PathBuf) -> NetworkConfig {
    let text = fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path:?}: {e}"));
    let parsed = parse_text(&text);
    assert!(parsed.errors.is_empty(), "{path:?}: {:?}", parsed.errors);
    parsed.config.unwrap()
}

/// A shipped example by its `#example=` slug.
pub fn example(slug: &str) -> NetworkConfig {
    load(root().join(format!("../../examples/{slug}.fn")))
}

/// A parameterised-builder / test-only model by id.
pub fn builder(id: &str) -> NetworkConfig {
    load(root().join(format!("tests/golden/builders/{id}.fn")))
}

pub fn json<T: serde::Serialize>(v: &T) -> Value {
    serde_json::to_value(v).unwrap()
}

/// The element of `arr` (a JSON array) whose `id` is `id`.
pub fn by_id<'a>(arr: &'a Value, id: &str) -> &'a Value {
    arr.as_array()
        .unwrap_or_else(|| panic!("not an array: {arr}"))
        .iter()
        .find(|e| e["id"] == id)
        .unwrap_or_else(|| panic!("no element with id {id}"))
}

pub fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or_else(|| panic!("not a number: {v}"))
}

pub fn series(v: &Value) -> Vec<f64> {
    v.as_array()
        .unwrap_or_else(|| panic!("not an array: {v}"))
        .iter()
        .map(num)
        .collect()
}

/// `createFluidModel(config.fluid.model, preset, params)`.
pub fn fluid_of(cfg: &NetworkConfig) -> std::sync::Arc<dyn openflume_core::fluids::FluidModel> {
    openflume_core::fluids::create_fluid_model_from_spec(&cfg.fluid).expect("fluid model")
}
