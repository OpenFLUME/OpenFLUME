//! Fluid nodes and physical coordinates.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use super::ids::NodeId;
use super::param::{Pair, Param};

/// Gravity acceleration vector [m/s²] in the network's physical (x, y, z)
/// coordinates — schema version 2 `settings` field.  The solver's elevation
/// term still uses pipe/heatedPipe `elevationChange` with the magnitude of
/// this default (9.80665 m/s² along −z); it does not yet read a custom
/// vector (`g · Δr` is a follow-on).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GravityVector {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

/// Standard-gravity magnitude [m/s²] (z-up lab frame).
pub const STANDARD_GRAVITY_MAGNITUDE: f64 = 9.80665;

/// Standard gravity along −z (z-up).
pub const DEFAULT_GRAVITY: GravityVector = GravityVector {
    x: 0.0,
    y: 0.0,
    z: -STANDARD_GRAVITY_MAGNITUDE,
};

/// Optional physical coordinates \[m\] in the z-up lab frame.  Canvas `x`/`y`
/// stay pixels and are never solver input.  Partial is allowed: a 1-D line
/// may set only `x`; hydrostatics may set only `z`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PhysicalPosition {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<Param>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<Param>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub z: Option<Param>,
}

/// A physical-position axis (z up).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Axis {
    X,
    Y,
    Z,
}

impl Axis {
    /// Every axis, in persisted order.
    pub const ALL: [Axis; 3] = [Axis::X, Axis::Y, Axis::Z];

    /// The persisted field name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Axis::X => "x",
            Axis::Y => "y",
            Axis::Z => "z",
        }
    }
}

impl PhysicalPosition {
    /// The value on `axis`.
    pub fn axis(&self, axis: Axis) -> &Option<Param> {
        match axis {
            Axis::X => &self.x,
            Axis::Y => &self.y,
            Axis::Z => &self.z,
        }
    }

    /// The value on `axis`, mutably.
    pub fn axis_mut(&mut self, axis: Axis) -> &mut Option<Param> {
        match axis {
            Axis::X => &mut self.x,
            Axis::Y => &mut self.y,
            Axis::Z => &mut self.z,
        }
    }

    /// True when no axis is set.
    pub fn is_empty(&self) -> bool {
        self.x.is_none() && self.y.is_none() && self.z.is_none()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NodeKind {
    #[default]
    Internal,
    Boundary,
}

impl NodeKind {
    /// Every node kind, in schema order.
    pub const ALL: [NodeKind; 2] = [NodeKind::Internal, NodeKind::Boundary];

    /// The persisted `type` string.
    pub fn as_str(self) -> &'static str {
        match self {
            NodeKind::Internal => "internal",
            NodeKind::Boundary => "boundary",
        }
    }

    /// The kind with persisted name `name`.
    pub fn from_name(name: &str) -> Option<NodeKind> {
        NodeKind::ALL.into_iter().find(|k| k.as_str() == name)
    }
}

/// Gas cushion of an internal node (polytropic).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GasCushion {
    pub initial_gas_volume: Param,
    pub polytropic_index: Param,
}

/// A fluid node.
///
/// Persisted legacy: a top-level `z` is accepted by the decoder and copied to
/// `position.z`; it has no field here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FluidNode {
    pub id: NodeId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Serialised as `type`.
    #[serde(rename = "type")]
    pub node_type: NodeKind,
    pub x: f64,
    pub y: f64,
    /// Physical coordinates \[m\] (z-up).  Canvas `x`/`y` remain schematic
    /// pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<PhysicalPosition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pressure: Option<Param>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<Param>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<f64>,
    /// Node fluid volume \[m³\] — formula-bindable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<Param>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heat_input: Option<Param>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pressure_schedule: Option<Vec<Pair>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature_schedule: Option<Vec<Pair>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gas_cushion: Option<GasCushion>,
    /// Wall compliance dV/dP \[m³/Pa\] of a flexible tank or line: the node
    /// volume is `volume + compliance·(P − pressure)`, with `pressure` the
    /// initial pressure.  Internal nodes, transient storage only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compliance: Option<f64>,
    /// Composition: species mass fractions (`species`), or the mass
    /// fractions of a `realMixture` node keyed by its component names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mass_fractions: Option<IndexMap<String, f64>>,
    /// Initial composition of a `realMixture` node as component partial
    /// pressures \[Pa\], keyed by component name, with `temperature`; the
    /// node pressure is their sum, so `pressure` and `massFractions` are
    /// absent (Dalton's law, `DaltonMixture::from_partial_pressures`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partial_pressures: Option<IndexMap<String, f64>>,
    /// Named fluid from `fluids`. Absent means the network default
    /// (`config.fluid`). A branch may connect two nodes only when they
    /// resolve to the same fluid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fluid: Option<String>,
    /// Cryogenic-front boundary input value a_bnd ∈ \[0,1\] — BOUNDARY nodes
    /// only, and only meaningful when at least one ttWf conductor opts into
    /// the fluid-front model (`correlation.fluidFront: true`).  1 marks a
    /// cryogenic inlet: flow ENTERING the domain through this node carries
    /// front fraction a = 1 (pure cryogenic-inlet fluid); 0/absent marks a
    /// warm/ordinary boundary.  Outflow through the boundary always carries
    /// the internal upwind node's a.  See docs/fluid-front-transport.md.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fluid_front_inlet: Option<f64>,
    /// Initial wetness for capillary networks (nodes touched by a
    /// capillaryChannel): true = liquid present at t = 0 (a loaded inlet
    /// reservoir), false = gas (a dry junction or an air vent).  Default:
    /// dry when every branch at the node is a capillaryChannel, wet
    /// otherwise.  Ignored for nodes without capillary channels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initially_wet: Option<bool>,
}
