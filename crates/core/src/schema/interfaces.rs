//! Moving-boundary interfaces between two fluid nodes.
//!
//! An interface is a piston, a bellows or a diaphragm (bladder) that
//! separates two control volumes and moves with their pressure difference.
//! It transfers no mass: the two sides may hold different fluids (a gas
//! pressurant over a liquid propellant).  Its displacement `x` sweeps volume
//! `A·x` out of the `to` side and into the `from` side, so the sum of the two
//! volumes is constant.  This is the SINDA/FLUINT `IFACE` element and the
//! ESPSS membrane of a tank or accumulator.

use serde::{Deserialize, Serialize};

use super::ids::{InterfaceId, NodeId};

/// The mechanical type of an interface.  All three share one force law; the
/// type decides which terms apply (`validate::interfaces`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InterfaceKind {
    /// A rigid piston: mass, area, friction, optional spring and preload.
    #[default]
    Piston,
    /// A metal bellows or spring-loaded diaphragm: stiffness and an
    /// effective area, mass optional.
    Bellows,
    /// A massless, zero-stiffness diaphragm or bladder: it equalizes the two
    /// pressures, less an optional pressure difference.
    Diaphragm,
}

impl InterfaceKind {
    /// Every interface kind, in schema order.
    pub const ALL: [InterfaceKind; 3] = [
        InterfaceKind::Piston,
        InterfaceKind::Bellows,
        InterfaceKind::Diaphragm,
    ];

    /// The persisted `type` string.
    pub const fn as_str(self) -> &'static str {
        match self {
            InterfaceKind::Piston => "piston",
            InterfaceKind::Bellows => "bellows",
            InterfaceKind::Diaphragm => "diaphragm",
        }
    }

    /// The kind with persisted name `name`.
    pub fn from_name(name: &str) -> Option<InterfaceKind> {
        InterfaceKind::ALL.into_iter().find(|k| k.as_str() == name)
    }

    /// Whether an interface of this kind accepts the optional field `field`
    /// (persisted name).  A diaphragm is massless and has no spring; only a
    /// piston has seal friction; only a diaphragm holds a fixed ΔP.
    pub fn accepts(self, field: &str) -> bool {
        match self {
            InterfaceKind::Piston => field != "pressureDifference",
            InterfaceKind::Bellows => !matches!(
                field,
                "pressureDifference" | "frictionForce" | "frictionVelocity"
            ),
            InterfaceKind::Diaphragm => matches!(field, "pressureDifference" | "initialPosition"),
        }
    }
}

/// A moving boundary between fluid nodes `from` and `to`.
///
/// Positive displacement moves the boundary into `to`: the `from` volume
/// grows by `area·(x − initialPosition)` and the `to` volume shrinks by the
/// same amount.  The node `volume` of each side is its volume at
/// `initialPosition`.
///
/// Net force on the boundary in +x \[N\]:
///
/// ```text
/// F = (P_from − P_to − ΔP)·A − F_preload − k·(x − x₀) − c·v − F_c·v/√(v² + v_s²)
/// ```
///
/// with the hard stops `minPosition ≤ x ≤ maxPosition`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Interface {
    pub id: InterfaceId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Serialised as `type`.
    #[serde(rename = "type")]
    pub kind: InterfaceKind,
    pub from: NodeId,
    pub to: NodeId,
    /// Effective area A \[m²\]: swept volume per unit displacement.
    pub area: f64,
    /// Moving mass m \[kg\] (piston, bellows).  Absent or 0 makes the force
    /// balance algebraic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mass: Option<f64>,
    /// Spring rate k \[N/m\] (piston, bellows).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spring_rate: Option<f64>,
    /// Spring force at `initialPosition` \[N\], resisting +x when positive
    /// (piston, bellows).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preload: Option<f64>,
    /// Pressure difference P_from − P_to the boundary holds without moving
    /// \[Pa\] (diaphragm: the bladder's collapse pressure).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pressure_difference: Option<f64>,
    /// Viscous damping coefficient c \[N·s/m\] (piston, bellows).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub damping: Option<f64>,
    /// Coulomb (seal) friction force F_c \[N\] (piston).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub friction_force: Option<f64>,
    /// Velocity v_s \[m/s\] over which the Coulomb friction builds up to F_c
    /// (default 1e-3 m/s).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub friction_velocity: Option<f64>,
    /// Displacement x₀ at t = 0 \[m\] (default 0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_position: Option<f64>,
    /// Velocity at t = 0 \[m/s\] (default 0; massive interfaces only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_velocity: Option<f64>,
    /// Hard stops \[m\]: the boundary bottoms out at these displacements.
    pub min_position: f64,
    pub max_position: f64,
    /// Canvas position of the interface glyph in pixels; absent means the
    /// midpoint of its two nodes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<f64>,
}

impl Interface {
    /// Moving mass \[kg\] (0 when absent).
    pub fn mass_or_zero(&self) -> f64 {
        self.mass.unwrap_or(0.0)
    }

    /// x₀ \[m\] (0 when absent).
    pub fn initial_position_or_zero(&self) -> f64 {
        self.initial_position.unwrap_or(0.0)
    }
}
