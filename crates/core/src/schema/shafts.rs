//! Shafts: rigid rotors linking pump, turbine and compressor branches.

use serde::{Deserialize, Serialize};

use super::ids::BranchId;
use super::param::{Pair, Param};

/// One machine on a shaft.  The machine turns at `gearRatio` times the shaft
/// speed and its torque reaches the shaft multiplied by the same ratio.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ShaftMember {
    /// A `pump` (with `ratedSpeed`), `turbine` or `compressor` branch.
    pub branch: BranchId,
    /// Machine speed over shaft speed. Default 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gear_ratio: Option<f64>,
}

/// A rigid shaft.  Its speed ω is a state:
///
/// `I dω/dt = Σ gᵢ τᵢ + τ_motor − τ_friction − c ω`
///
/// in transient solves; steady solves find the speed where the right-hand
/// side is zero.  The shaft writes the speed of every member before each
/// solve.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ShaftConfig {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub members: Vec<ShaftMember>,
    /// Initial speed (transient) and starting guess (steady) \[rpm\].
    pub speed: Param,
    /// Polar moment of inertia of the rotor \[kg·m²\]. Required in transient
    /// solves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inertia: Option<Param>,
    /// Bearing friction torque \[N·m\], opposing rotation.  At rest it holds
    /// the shaft until the drive exceeds it. Default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub friction_torque: Option<Param>,
    /// Viscous loss coefficient c \[N·m·s/rad\]. Default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub damping: Option<Param>,
    /// Motor (or starter) torque \[N·m\], positive in the direction of
    /// rotation; negative for a generator load. Default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub motor_torque: Option<Param>,
    /// `[t, τ]` schedule of the motor torque (transient); replaces
    /// `motorTorque` when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub motor_torque_schedule: Option<Vec<Pair>>,
}

/// The formula-bindable fields of a shaft, by persisted name.
pub const BINDABLE_SHAFT_FIELDS: [&str; 5] = [
    "speed",
    "inertia",
    "frictionTorque",
    "damping",
    "motorTorque",
];
