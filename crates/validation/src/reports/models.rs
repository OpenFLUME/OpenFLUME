//! The shipped example models and parameterised-builder configurations the
//! report scripts import from `src/ui/examples.ts`.
//!
//! The TypeScript builders (`buildLeeMartin`, `buildChilldown…`) were exported
//! to `.fn` files together with the TS solver goldens
//! (`crates/core/tests/golden/builders`, `examples/`); the reports load the
//! option sets they use from there, so a report solves exactly the model the
//! TypeScript script built.

use openflume_core::schema::NetworkConfig;
use openflume_core::text::parse_text;

use crate::error::{Error, Result};

macro_rules! builder {
    ($($id:literal),* $(,)?) => {
        fn builder_text(id: &str) -> Option<&'static str> {
            match id {
                $($id => Some(include_str!(concat!(
                    "../../../core/tests/golden/builders/", $id, ".fn"
                ))),)*
                _ => None,
            }
        }
    };
}

builder!(
    "gfssp-ex13-conduction-rod",
    "gfssp-n2-n2-counterflow-hx",
    "gfssp-ex5-water-water-hx",
    "lee-martin-default",
    "lee-martin-dt0.003-end4",
);

macro_rules! example {
    ($($id:literal),* $(,)?) => {
        fn example_text(id: &str) -> Option<&'static str> {
            match id {
                $($id => Some(include_str!(concat!("../../../../examples/", $id, ".fn"))),)*
                _ => None,
            }
        }
    };
}

example!(
    "lh2-tank-no-vent-fill",
    "entrapped-air-line",
    "water-water-counterflow-heat-exchanger",
    "lox-rp-1-thruster-combustor",
    "lox-rp-1-thruster-transient-startup",
    "tank-blowdown",
    "three-pipe-junction",
    "water-distribution-network",
    "sanity-orifice-hand-calc",
    "capillary-circuit-stop-plus-trigger-valve",
);

fn parse(id: &str, text: &str) -> Result<NetworkConfig> {
    let parsed = parse_text(text);
    if !parsed.errors.is_empty() {
        return Err(Error::Network(format!(
            "{id}: {}",
            parsed
                .errors
                .iter()
                .map(|e| e.message.clone())
                .collect::<Vec<_>>()
                .join("; ")
        )));
    }
    parsed
        .config
        .ok_or_else(|| Error::Network(format!("{id}: no config")))
}

/// A builder configuration of the TypeScript test/report option sets
/// (`tests/golden/builders/<id>.fn`).
pub fn builder(id: &str) -> Result<NetworkConfig> {
    let text = builder_text(id).ok_or_else(|| Error::Invalid(format!("unknown builder {id}")))?;
    parse(id, text)
}

/// A shipped example (`examples/<slug>.fn`).
pub fn example(slug: &str) -> Result<NetworkConfig> {
    let text =
        example_text(slug).ok_or_else(|| Error::Invalid(format!("unknown example {slug}")))?;
    parse(slug, text)
}
