//! Helpers shared by the network builders of the validation cases.
//!
//! The TypeScript builders return plain object literals typed as
//! `NetworkConfig`.  Here each builder assembles the same literal as JSON
//! and decodes it through the core decoder, so a mistyped field or a value
//! outside the schema is a build error rather than a silent default, and the
//! persisted form is exactly the user-facing contract (`docs/user-manual.md`
//! §3) that the TypeScript builders produced.

use openflume_core::config::decode_network_config_owned;
use openflume_core::schema::NetworkConfig;
use serde_json::{Value, json};

use crate::error::{Error, Result};

/// Decode a builder's JSON literal into a [`NetworkConfig`].
pub fn decode_config(name: &str, value: Value) -> Result<NetworkConfig> {
    decode_network_config_owned(value).map_err(|e| {
        Error::Network(format!(
            "{name}: builder produced an undecodable config: {e}"
        ))
    })
}

/// `{x, y: 0, z: 0}` — the `m` helper of the TypeScript builders (a physical
/// position along the x axis).
pub fn pos_x(x: f64) -> Value {
    json!({ "x": x, "y": 0, "z": 0 })
}

/// Reject a network that fails semantic validation (the
/// `validateNetwork(cfg)` + `throw` pair of the TypeScript solves).
pub fn require_valid(name: &str, config: &NetworkConfig) -> Result<()> {
    let errors = openflume_core::validate::validate_network(config);
    if errors.is_empty() {
        Ok(())
    } else {
        Err(Error::Network(format!("{name}: {}", errors.join("; "))))
    }
}
