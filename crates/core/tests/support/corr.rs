//! Builders for hand-made correlation contexts/states shared by the
//! correlation-layer tests (the TypeScript tests build the same literals).

use std::collections::HashMap;
use std::sync::Arc;

use openflume_core::components::SharedFluid;
use openflume_core::correlations::{
    ConvectionCorrelation, CorrelationBranch, CorrelationConductor, CorrelationCtx,
    CorrelationNodeKind, CorrelationState,
};
use openflume_core::schema::CorrelationModel;

use super::recorded::Golden;

/// A recorded real fluid (`water`, `nitrogen`, `paraH2`, `r21`) as a shared model.
pub fn recorded(key: &str) -> SharedFluid {
    Arc::new(Golden::fluid(key))
}

/// The live real-fluid model for the `#[ignore = "pending: heos adapter"]`
/// twins.  Fails (and the twin with it) until the adapter is wired into
/// `create_fluid_model`.
pub fn live(fluid_name: &str) -> SharedFluid {
    use openflume_core::fluids::create_fluid_model;
    use openflume_core::schema::{FluidModelKind, FluidParamValue};
    let mut params = indexmap::IndexMap::new();
    params.insert(
        "fluidName".to_string(),
        FluidParamValue::Text(fluid_name.to_string()),
    );
    create_fluid_model(FluidModelKind::RealFluid, None, Some(&params))
        .unwrap_or_else(|e| panic!("live real fluid {fluid_name}: {e}"))
}

pub fn nodes(list: &[(&str, CorrelationNodeKind)]) -> Vec<(String, CorrelationNodeKind)> {
    list.iter().map(|(id, k)| (id.to_string(), *k)).collect()
}

/// `A` (internal) — `B` (boundary), one branch `b1: A → B`, solid `WALL`.
pub fn ctx_ab(fluid: SharedFluid, is_real: bool) -> CorrelationCtx {
    use CorrelationNodeKind::{Boundary, Internal};
    CorrelationCtx::new(
        fluid,
        is_real,
        vec![CorrelationBranch::new("b1", "A", "B")],
        nodes(&[("A", Internal), ("B", Boundary), ("WALL", Boundary)]),
    )
}

/// `F0 → A → F2` series line (two branches), solid `WALL`.
pub fn ctx_series(fluid: SharedFluid) -> CorrelationCtx {
    use CorrelationNodeKind::{Boundary, Internal};
    CorrelationCtx::new(
        fluid,
        true,
        vec![
            CorrelationBranch::new("b1", "F0", "A"),
            CorrelationBranch::new("b2", "A", "F2"),
        ],
        nodes(&[
            ("F0", Boundary),
            ("A", Internal),
            ("F2", Boundary),
            ("WALL", Boundary),
        ]),
    )
}

/// State of the fluid node `id`; `h` is the node enthalpy when carried.
pub fn state(id: &str, p: f64, t: f64, h: Option<f64>, mdots: &[f64]) -> CorrelationState {
    CorrelationState {
        node_p: HashMap::from([(id.to_string(), p)]),
        node_t: HashMap::from([(id.to_string(), t)]),
        node_h: h.map(|h| HashMap::from([(id.to_string(), h)])),
        mdots: mdots.to_vec(),
        ..Default::default()
    }
}

pub fn with_solid(mut s: CorrelationState, id: &str, t: f64) -> CorrelationState {
    s.solid_t
        .get_or_insert_with(HashMap::new)
        .insert(id.to_string(), t);
    s
}

/// `conv0: A → WALL` with the given correlation.
pub fn cond(correlation: ConvectionCorrelation, area: f64) -> CorrelationConductor {
    CorrelationConductor::new("conv0", "A", "WALL", area).with_correlation(correlation)
}

pub fn named(model: CorrelationModel, diameter: f64) -> ConvectionCorrelation {
    ConvectionCorrelation::named(model, diameter)
}

pub fn flow_area(d: f64) -> f64 {
    std::f64::consts::FRAC_PI_4 * d * d
}

pub fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs().max(f64::MIN_POSITIVE)
}
