//! The channel data core: one numeric quantity of one network element as it
//! appears in a solver result — the pressure series of node `n1` in a transient
//! run, the scalar `mdot` of branch `b1` in a steady one.  This is the single
//! source of truth for plotting, canvas colouring, tables and CSV export.
//!
//! * [`ChannelId`] is `(entity, id, field)`, plus the mixture component of
//!   a composition field (mass and mole fraction, partial pressure,
//!   condensate fraction), one channel per component a node's result
//!   carries.  Non-numeric fields (phase, regime, step residuals, stats) are
//!   deliberately not channels.
//! * [`channel_key`] / [`parse_channel_key`] are a reversible, collision-free
//!   string encoding (`ch1.` + base64url of the JSON `[entity, id, field]`):
//!   element ids are arbitrary user text, so the payload is never split on
//!   separators.  The keys are the ones OpenFLUME 0.4 writes, so its saved
//!   plots open; a composition channel appends its component
//!   (`[entity, id, field, component]`).
//! * [`list_channels`] inventories the channels actually present in a result
//!   (absent optional fields are skipped); [`resolve_channel`] /
//!   [`resolve_channel_at`] never panic and apply one non-finite policy:
//!   series pairs with a non-finite member are dropped, a non-finite steady
//!   scalar resolves to `None`.
//!
//! Signing: quantities that encode a direction (mdot, velocity, volumetric
//! flow, mass flux, dP, heat rate, heat flux) are `signed`; dynamic pressure,
//! Reynolds and Mach are magnitudes.

use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::{Arc, Weak};

use indexmap::IndexMap;
use openflume_core::schema::{
    NetworkConfig, SteadyNodeResult, SteadyResult, TransientNodeResult, TransientResult,
};
use serde_json::json;

use super::selection::Selection;
use super::solve::SolveOutput;
use super::units::QuantityKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ChannelEntity {
    Node,
    Branch,
    SolidNode,
    Conductor,
    Interface,
    Shaft,
    Tank,
}

pub const ENTITY_KINDS: [ChannelEntity; 7] = [
    ChannelEntity::Node,
    ChannelEntity::Branch,
    ChannelEntity::SolidNode,
    ChannelEntity::Conductor,
    ChannelEntity::Interface,
    ChannelEntity::Shaft,
    ChannelEntity::Tank,
];

impl ChannelEntity {
    pub fn as_str(self) -> &'static str {
        match self {
            ChannelEntity::Node => "node",
            ChannelEntity::Branch => "branch",
            ChannelEntity::SolidNode => "solidNode",
            ChannelEntity::Conductor => "conductor",
            ChannelEntity::Interface => "interface",
            ChannelEntity::Shaft => "shaft",
            ChannelEntity::Tank => "tank",
        }
    }

    pub fn parse(s: &str) -> Option<ChannelEntity> {
        ENTITY_KINDS.into_iter().find(|e| e.as_str() == s)
    }

    /// The canonical primary field of the entity.
    pub fn primary_field(self) -> ChannelField {
        match self {
            ChannelEntity::Node => ChannelField::Pressure,
            ChannelEntity::Branch => ChannelField::Mdot,
            ChannelEntity::SolidNode => ChannelField::Temperature,
            ChannelEntity::Conductor => ChannelField::HeatRate,
            ChannelEntity::Interface => ChannelField::Position,
            ChannelEntity::Shaft => ChannelField::ShaftSpeed,
            ChannelEntity::Tank => ChannelField::FillFraction,
        }
    }

    /// Human group name ("Fluid nodes", …).
    pub fn group_label(self) -> &'static str {
        match self {
            ChannelEntity::Node => "Fluid nodes",
            ChannelEntity::Branch => "Branches",
            ChannelEntity::SolidNode => "Solid nodes",
            ChannelEntity::Conductor => "Conductors",
            ChannelEntity::Interface => "Interfaces",
            ChannelEntity::Shaft => "Shafts",
            ChannelEntity::Tank => "Tanks",
        }
    }

    pub fn selection(self, id: &str) -> Selection {
        match self {
            ChannelEntity::Node => Selection::Node(id.into()),
            ChannelEntity::Branch => Selection::Branch(id.into()),
            ChannelEntity::SolidNode => Selection::SolidNode(id.into()),
            ChannelEntity::Conductor => Selection::Conductor(id.into()),
            ChannelEntity::Interface => Selection::Interface(id.into()),
            ChannelEntity::Shaft => Selection::Shaft(id.into()),
            ChannelEntity::Tank => Selection::Tank(id.into()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ChannelField {
    // nodes
    Pressure,
    Temperature,
    Density,
    Enthalpy,
    InternalEnergy,
    Entropy,
    SpecificHeat,
    Viscosity,
    ThermalConductivity,
    SpeedOfSound,
    GasVolume,
    Quality,
    FluidFront,
    CapillaryWet,
    // branches
    Mdot,
    DP,
    Velocity,
    VolumetricFlow,
    MassFlux,
    DynamicPressure,
    DrawnEnthalpy,
    DrawnQuality,
    Reynolds,
    Mach,
    CapillaryFill,
    Thrust,
    SpecificImpulse,
    // conductors
    HeatRate,
    HeatFlux,
    HeatTransferCoeff,
    FWet,
    // phase-change solids
    MeltFraction,
    // heat pipes
    LimitHeatRate,
    LimitMargin,
    VaporTemperature,
    // thermoelectric modules
    Current,
    HeatRejected,
    ElectricPower,
    Cop,
    // moving-boundary interfaces
    Position,
    VolumeFrom,
    VolumeTo,
    InterfaceForce,
    StopForce,
    BottomedOut,
    // shafts (and the power a machine branch puts into its shaft)
    ShaftSpeed,
    MotorTorque,
    LossTorque,
    NetTorque,
    ShaftPower,
    // two-zone tanks
    FillFraction,
    Level,
    InterfaceArea,
    SurfaceTemperature,
    SurfaceVaporPressure,
    EvaporationRate,
    SeparationRate,
    RainOutRate,
    GasIngestionRate,
    QLiquidSide,
    QVaporSide,
    TankAcceleration,
    LiquidHead,
    WallCondensationRate,
    WallFilmHeat,
    LiquidDepleted,
    LiquidFull,
    // heat exchangers (on the exchanger branch)
    HxDuty,
    HxEffectiveness,
    HxNtu,
    HxApproach,
    // mixture composition, one channel per component
    MassFraction,
    MoleFraction,
    PartialPressure,
    CondensateFraction,
}

impl ChannelField {
    /// The camelCase name used in keys and files.
    pub fn as_str(self) -> &'static str {
        use ChannelField::*;
        match self {
            Pressure => "pressure",
            Temperature => "temperature",
            Density => "density",
            Enthalpy => "enthalpy",
            InternalEnergy => "internalEnergy",
            Entropy => "entropy",
            SpecificHeat => "specificHeat",
            Viscosity => "viscosity",
            ThermalConductivity => "thermalConductivity",
            SpeedOfSound => "speedOfSound",
            GasVolume => "gasVolume",
            Quality => "quality",
            FluidFront => "fluidFront",
            CapillaryWet => "capillaryWet",
            Mdot => "mdot",
            DP => "dP",
            Velocity => "velocity",
            VolumetricFlow => "volumetricFlow",
            MassFlux => "massFlux",
            DynamicPressure => "dynamicPressure",
            DrawnEnthalpy => "drawnEnthalpy",
            DrawnQuality => "drawnQuality",
            Reynolds => "reynolds",
            Mach => "mach",
            CapillaryFill => "capillaryFill",
            Thrust => "thrust",
            SpecificImpulse => "specificImpulse",
            HeatRate => "heatRate",
            HeatFlux => "heatFlux",
            HeatTransferCoeff => "heatTransferCoeff",
            FWet => "fWet",
            MeltFraction => "meltFraction",
            LimitHeatRate => "limitHeatRate",
            LimitMargin => "limitMargin",
            VaporTemperature => "vaporTemperature",
            Current => "current",
            HeatRejected => "heatRejected",
            ElectricPower => "power",
            Cop => "cop",
            Position => "position",
            VolumeFrom => "volumeFrom",
            VolumeTo => "volumeTo",
            InterfaceForce => "force",
            StopForce => "stopForce",
            BottomedOut => "bottomedOut",
            ShaftSpeed => "speed",
            MotorTorque => "motorTorque",
            LossTorque => "lossTorque",
            NetTorque => "netTorque",
            ShaftPower => "shaftPower",
            FillFraction => "fillFraction",
            Level => "level",
            InterfaceArea => "interfaceArea",
            SurfaceTemperature => "surfaceTemperature",
            SurfaceVaporPressure => "surfaceVaporPressure",
            EvaporationRate => "evaporationRate",
            SeparationRate => "separationRate",
            RainOutRate => "rainOutRate",
            GasIngestionRate => "gasIngestionRate",
            QLiquidSide => "qLiquidSide",
            QVaporSide => "qVaporSide",
            TankAcceleration => "acceleration",
            LiquidHead => "liquidHead",
            WallCondensationRate => "wallCondensationRate",
            WallFilmHeat => "wallFilmHeat",
            LiquidDepleted => "liquidDepleted",
            LiquidFull => "liquidFull",
            HxDuty => "duty",
            HxEffectiveness => "effectiveness",
            HxNtu => "ntu",
            HxApproach => "approachTemperature",
            MassFraction => "massFraction",
            MoleFraction => "moleFraction",
            PartialPressure => "partialPressure",
            CondensateFraction => "condensateFraction",
        }
    }

    /// A per-component quantity of a mixture node: its channels carry the
    /// component.
    pub fn is_composition(self) -> bool {
        matches!(
            self,
            F::MassFraction | F::MoleFraction | F::PartialPressure | F::CondensateFraction
        )
    }

    pub fn parse(s: &str) -> Option<ChannelField> {
        ALL_FIELDS.iter().copied().find(|f| f.as_str() == s)
    }
}

use ChannelField as F;

const ALL_FIELDS: [ChannelField; 75] = [
    F::Pressure,
    F::Temperature,
    F::Density,
    F::Enthalpy,
    F::InternalEnergy,
    F::Entropy,
    F::SpecificHeat,
    F::Viscosity,
    F::ThermalConductivity,
    F::SpeedOfSound,
    F::GasVolume,
    F::Quality,
    F::FluidFront,
    F::CapillaryWet,
    F::Mdot,
    F::DP,
    F::Velocity,
    F::VolumetricFlow,
    F::MassFlux,
    F::DynamicPressure,
    F::DrawnEnthalpy,
    F::DrawnQuality,
    F::Reynolds,
    F::Mach,
    F::CapillaryFill,
    F::Thrust,
    F::SpecificImpulse,
    F::HeatRate,
    F::HeatFlux,
    F::HeatTransferCoeff,
    F::FWet,
    F::MeltFraction,
    F::LimitHeatRate,
    F::LimitMargin,
    F::VaporTemperature,
    F::Current,
    F::HeatRejected,
    F::ElectricPower,
    F::Cop,
    F::Position,
    F::VolumeFrom,
    F::VolumeTo,
    F::InterfaceForce,
    F::StopForce,
    F::BottomedOut,
    F::ShaftSpeed,
    F::MotorTorque,
    F::LossTorque,
    F::NetTorque,
    F::ShaftPower,
    F::FillFraction,
    F::Level,
    F::InterfaceArea,
    F::SurfaceTemperature,
    F::SurfaceVaporPressure,
    F::EvaporationRate,
    F::SeparationRate,
    F::RainOutRate,
    F::GasIngestionRate,
    F::QLiquidSide,
    F::QVaporSide,
    F::TankAcceleration,
    F::LiquidHead,
    F::WallCondensationRate,
    F::WallFilmHeat,
    F::LiquidDepleted,
    F::LiquidFull,
    F::HxDuty,
    F::HxEffectiveness,
    F::HxNtu,
    F::HxApproach,
    F::MassFraction,
    F::MoleFraction,
    F::PartialPressure,
    F::CondensateFraction,
];

/// Which result mode(s) can carry the channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelAvailability {
    Steady,
    Transient,
    Both,
}

/// Per-field metadata: the single source of truth for listing and labels.
#[derive(Debug, Clone, Copy)]
pub struct FieldMeta {
    pub label: &'static str,
    pub quantity: QuantityKind,
    pub availability: ChannelAvailability,
    pub signed: bool,
}

const fn meta(
    label: &'static str,
    quantity: QuantityKind,
    availability: ChannelAvailability,
    signed: bool,
) -> FieldMeta {
    FieldMeta {
        label,
        quantity,
        availability,
        signed,
    }
}

use ChannelAvailability::{Both, Steady, Transient};
use QuantityKind as Q;

/// Per-entity field declaration order = the canonical listing order.
const NODE_FIELDS: [(ChannelField, FieldMeta); 14] = [
    (F::Pressure, meta("Pressure", Q::Pressure, Both, false)),
    (
        F::Temperature,
        meta("Temperature", Q::Temperature, Both, false),
    ),
    (F::Density, meta("Density", Q::Density, Both, false)),
    (
        F::Enthalpy,
        meta("Enthalpy", Q::SpecificEnergy, Both, false),
    ),
    (
        F::InternalEnergy,
        meta("Internal energy", Q::SpecificEnergy, Both, false),
    ),
    (F::Entropy, meta("Entropy", Q::SpecificEntropy, Both, false)),
    (
        F::SpecificHeat,
        meta("Specific heat", Q::SpecificHeat, Both, false),
    ),
    (F::Viscosity, meta("Viscosity", Q::Viscosity, Both, false)),
    (
        F::ThermalConductivity,
        meta("Thermal conductivity", Q::ThermalConductivity, Both, false),
    ),
    (
        F::SpeedOfSound,
        meta("Speed of sound", Q::Velocity, Both, false),
    ),
    (
        F::GasVolume,
        meta("Gas volume", Q::Volume, Transient, false),
    ),
    (F::Quality, meta("Quality", Q::Dimensionless, Both, false)),
    (
        F::FluidFront,
        meta("Front fraction", Q::Dimensionless, Transient, false),
    ),
    (
        F::CapillaryWet,
        meta("Wetted (0/1)", Q::Dimensionless, Both, false),
    ),
];

const BRANCH_FIELDS: [(ChannelField, FieldMeta); 18] = [
    (F::Mdot, meta("Mass flow", Q::MassFlow, Both, true)),
    (F::DP, meta("Pressure drop", Q::Pressure, Both, true)),
    (F::Velocity, meta("Velocity", Q::Velocity, Both, true)),
    (
        F::VolumetricFlow,
        meta("Volumetric flow", Q::VolumetricFlow, Both, true),
    ),
    (F::MassFlux, meta("Mass flux", Q::MassFlux, Both, true)),
    (
        F::DynamicPressure,
        meta("Dynamic pressure", Q::Pressure, Both, false),
    ),
    (
        F::DrawnEnthalpy,
        meta("Drawn enthalpy", Q::SpecificEnergy, Transient, false),
    ),
    (
        F::DrawnQuality,
        meta("Drawn quality", Q::Dimensionless, Transient, false),
    ),
    (F::Reynolds, meta("Reynolds", Q::Dimensionless, Both, false)),
    (F::Mach, meta("Mach", Q::Dimensionless, Both, false)),
    (
        F::CapillaryFill,
        meta("Liquid fill", Q::Dimensionless, Both, false),
    ),
    // No force quantity in the unit system: SI newtons and seconds.
    (
        F::Thrust,
        meta("Nozzle thrust (N)", Q::Dimensionless, Both, false),
    ),
    (
        F::SpecificImpulse,
        meta("Specific impulse (s)", Q::Dimensionless, Both, false),
    ),
    // A machine on a shaft: torque on the shaft × shaft speed (positive
    // drives the shaft).
    (F::ShaftPower, meta("Shaft power", Q::Power, Both, true)),
    // A heat exchanger, from its own branch: the duty hot to cold and the
    // terminal approach (a temperature difference: kelvin in every unit
    // system).  Steady results only; a transient records no exchanger state.
    (F::HxDuty, meta("Exchanger duty", Q::Power, Steady, false)),
    (
        F::HxEffectiveness,
        meta("Effectiveness", Q::Dimensionless, Steady, false),
    ),
    (F::HxNtu, meta("NTU", Q::Dimensionless, Steady, false)),
    (
        F::HxApproach,
        meta("Approach (K)", Q::Dimensionless, Steady, false),
    ),
];

const SOLID_FIELDS: [(ChannelField, FieldMeta); 2] = [
    (
        F::Temperature,
        meta("Temperature", Q::Temperature, Both, false),
    ),
    (
        F::MeltFraction,
        meta("Melt fraction", Q::Dimensionless, Both, false),
    ),
];

const CONDUCTOR_FIELDS: [(ChannelField, FieldMeta); 11] = [
    (F::HeatRate, meta("Heat rate", Q::Power, Both, true)),
    (F::HeatFlux, meta("Heat flux", Q::HeatFlux, Both, true)),
    (
        F::HeatTransferCoeff,
        meta("Heat transfer coeff", Q::HeatTransferCoeff, Both, false),
    ),
    (
        F::FWet,
        meta("Wetted fraction", Q::Dimensionless, Transient, false),
    ),
    (
        F::LimitHeatRate,
        meta("Transport limit", Q::Power, Both, false),
    ),
    (
        F::LimitMargin,
        meta("Limit margin", Q::Dimensionless, Both, false),
    ),
    (
        F::VaporTemperature,
        meta("Vapor temperature", Q::Temperature, Both, false),
    ),
    (
        F::Current,
        meta("Current (A)", Q::Dimensionless, Both, true),
    ),
    (F::HeatRejected, meta("Heat rejected", Q::Power, Both, true)),
    (
        F::ElectricPower,
        meta("Electrical power", Q::Power, Both, true),
    ),
    (F::Cop, meta("COP", Q::Dimensionless, Both, true)),
];

// No force quantity in the unit system: SI newtons.
const INTERFACE_FIELDS: [(ChannelField, FieldMeta); 7] = [
    (F::Position, meta("Position", Q::Length, Both, true)),
    (F::Velocity, meta("Velocity", Q::Velocity, Both, true)),
    (F::VolumeFrom, meta("Volume (from)", Q::Volume, Both, false)),
    (F::VolumeTo, meta("Volume (to)", Q::Volume, Both, false)),
    (
        F::InterfaceForce,
        meta("Pressure force (N)", Q::Dimensionless, Both, true),
    ),
    (
        F::StopForce,
        meta("Stop force (N)", Q::Dimensionless, Both, true),
    ),
    (
        F::BottomedOut,
        meta("Bottomed out (0/1)", Q::Dimensionless, Both, false),
    ),
];

// No torque or rotational-speed quantity in the unit system: rpm and N·m.
const SHAFT_FIELDS: [(ChannelField, FieldMeta); 4] = [
    (
        F::ShaftSpeed,
        meta("Speed (rpm)", Q::Dimensionless, Both, true),
    ),
    (
        F::MotorTorque,
        meta("Motor torque (N·m)", Q::Dimensionless, Both, true),
    ),
    (
        F::LossTorque,
        meta("Loss torque (N·m)", Q::Dimensionless, Both, false),
    ),
    (
        F::NetTorque,
        meta("Net torque (N·m)", Q::Dimensionless, Both, true),
    ),
];

// Tanks are transient only (`TankTransientResult`).  No acceleration
// quantity in the unit system: m/s².
const TANK_FIELDS: [(ChannelField, FieldMeta); 17] = [
    (
        F::FillFraction,
        meta("Fill fraction", Q::Dimensionless, Transient, false),
    ),
    (F::Level, meta("Liquid level", Q::Length, Transient, false)),
    (
        F::InterfaceArea,
        meta("Liquid surface area", Q::Area, Transient, false),
    ),
    (
        F::SurfaceTemperature,
        meta("Surface temperature", Q::Temperature, Transient, false),
    ),
    (
        F::SurfaceVaporPressure,
        meta("Surface vapor pressure", Q::Pressure, Transient, false),
    ),
    (
        F::EvaporationRate,
        meta("Evaporation rate", Q::MassFlow, Transient, true),
    ),
    (
        F::SeparationRate,
        meta("Separation rate", Q::MassFlow, Transient, false),
    ),
    (
        F::RainOutRate,
        meta("Rain-out rate", Q::MassFlow, Transient, false),
    ),
    (
        F::GasIngestionRate,
        meta("Gas ingestion rate", Q::MassFlow, Transient, false),
    ),
    (
        F::QLiquidSide,
        meta("Liquid-side heat", Q::Power, Transient, true),
    ),
    (
        F::QVaporSide,
        meta("Vapor-side heat", Q::Power, Transient, true),
    ),
    (
        F::TankAcceleration,
        meta("Acceleration (m/s²)", Q::Dimensionless, Transient, true),
    ),
    (
        F::LiquidHead,
        meta("Liquid head", Q::Pressure, Transient, false),
    ),
    (
        F::WallCondensationRate,
        meta("Wall condensation rate", Q::MassFlow, Transient, false),
    ),
    (
        F::WallFilmHeat,
        meta("Wall film heat", Q::Power, Transient, true),
    ),
    (
        F::LiquidDepleted,
        meta("Liquid depleted (0/1)", Q::Dimensionless, Transient, false),
    ),
    (
        F::LiquidFull,
        meta("Liquid full (0/1)", Q::Dimensionless, Transient, false),
    ),
];

/// The composition of a node, one channel per component its result carries
/// (a realMixture node, or a node of a multi-species network for the mass
/// fraction).  These are not in `NODE_FIELDS`: a field without its
/// component names no value, so the per-field lists (color, tables) leave
/// them out.
pub const COMPOSITION_FIELDS: [(ChannelField, FieldMeta); 4] = [
    (
        F::MassFraction,
        meta("Mass fraction", Q::Dimensionless, Both, false),
    ),
    (
        F::MoleFraction,
        meta("Mole fraction", Q::Dimensionless, Both, false),
    ),
    (
        F::PartialPressure,
        meta("Partial pressure", Q::Pressure, Both, false),
    ),
    (
        F::CondensateFraction,
        meta("Condensate fraction", Q::Dimensionless, Both, false),
    ),
];

/// The declared fields of an entity, in canonical order.
pub fn entity_fields(entity: ChannelEntity) -> &'static [(ChannelField, FieldMeta)] {
    match entity {
        ChannelEntity::Node => &NODE_FIELDS,
        ChannelEntity::Branch => &BRANCH_FIELDS,
        ChannelEntity::SolidNode => &SOLID_FIELDS,
        ChannelEntity::Conductor => &CONDUCTOR_FIELDS,
        ChannelEntity::Interface => &INTERFACE_FIELDS,
        ChannelEntity::Shaft => &SHAFT_FIELDS,
        ChannelEntity::Tank => &TANK_FIELDS,
    }
}

/// The metadata of `field` on `entity`, composition fields included.
pub fn field_meta(entity: ChannelEntity, field: ChannelField) -> Option<FieldMeta> {
    let composition: &[(ChannelField, FieldMeta)] = match entity {
        ChannelEntity::Node => &COMPOSITION_FIELDS,
        _ => &[],
    };
    entity_fields(entity)
        .iter()
        .chain(composition)
        .find(|(f, _)| *f == field)
        .map(|(_, m)| *m)
}

/// One publishable quantity, independent of which element carries it.
#[derive(Debug, Clone, PartialEq)]
pub struct ChannelFieldInfo {
    pub field: ChannelField,
    pub label: &'static str,
    pub quantity: QuantityKind,
    pub availability: ChannelAvailability,
    pub signed: bool,
    pub entities: Vec<ChannelEntity>,
}

/// Every distinct field across all entity kinds (entity order, then declared
/// order).  `temperature` is shared by fluid and solid nodes.
pub fn list_channel_fields() -> Vec<ChannelFieldInfo> {
    let mut out: Vec<ChannelFieldInfo> = Vec::new();
    for entity in ENTITY_KINDS {
        for (field, m) in entity_fields(entity) {
            if let Some(existing) = out.iter_mut().find(|i| i.field == *field) {
                existing.entities.push(entity);
            } else {
                out.push(ChannelFieldInfo {
                    field: *field,
                    label: m.label,
                    quantity: m.quantity,
                    availability: m.availability,
                    signed: m.signed,
                    entities: vec![entity],
                });
            }
        }
    }
    out
}

pub fn channel_field_info(field: &str) -> Option<ChannelFieldInfo> {
    list_channel_fields()
        .into_iter()
        .find(|f| f.field.as_str() == field)
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ChannelId {
    pub entity: ChannelEntity,
    pub id: String,
    pub field: ChannelField,
    /// The mixture component of a composition field, `None` for every other
    /// field.
    pub component: Option<String>,
}

/// Validated factory: `None` when the field is not valid for the entity or
/// is a composition field (which needs its component).
pub fn make_channel_id(entity: ChannelEntity, id: &str, field: &str) -> Option<ChannelId> {
    let field = ChannelField::parse(field)?;
    field_meta(entity, field)?;
    (!field.is_composition()).then(|| ChannelId::new(entity, id, field))
}

/// Validated factory of a composition channel: `None` when the field is not
/// a composition field of the entity.
pub fn make_component_channel_id(
    entity: ChannelEntity,
    id: &str,
    field: &str,
    component: &str,
) -> Option<ChannelId> {
    let field = ChannelField::parse(field)?;
    field_meta(entity, field)?;
    field
        .is_composition()
        .then(|| ChannelId::of_component(entity, id, field, component))
}

impl ChannelId {
    pub fn new(entity: ChannelEntity, id: &str, field: ChannelField) -> ChannelId {
        ChannelId {
            entity,
            id: id.to_string(),
            field,
            component: None,
        }
    }

    /// The channel of one component of a composition field.
    pub fn of_component(
        entity: ChannelEntity,
        id: &str,
        field: ChannelField,
        component: &str,
    ) -> ChannelId {
        ChannelId {
            entity,
            id: id.to_string(),
            field,
            component: Some(component.to_string()),
        }
    }

    pub fn meta(&self) -> FieldMeta {
        field_meta(self.entity, self.field).expect("a ChannelId is always valid for its entity")
    }

    /// The quantity's name, with the component of a composition channel:
    /// "Partial pressure (he)".
    pub fn label(&self) -> Cow<'static, str> {
        let base = self.meta().label;
        match &self.component {
            Some(c) => Cow::Owned(format!("{base} ({c})")),
            None => Cow::Borrowed(base),
        }
    }

    /// The field's name, with the component of a composition channel:
    /// `partialPressure[he]`.
    pub fn field_name(&self) -> Cow<'static, str> {
        let base = self.field.as_str();
        match &self.component {
            Some(c) => Cow::Owned(format!("{base}[{c}]")),
            None => Cow::Borrowed(base),
        }
    }

    pub fn key(&self) -> String {
        channel_key(self)
    }
}

/* ---------------- keys ---------------- */

const KEY_PREFIX: &str = "ch1.";
const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

fn b64url_encode(bytes: &[u8]) -> String {
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        if chunk.len() > 1 {
            out.push(B64[(n >> 6) as usize & 63] as char);
        }
        if chunk.len() > 2 {
            out.push(B64[n as usize & 63] as char);
        }
    }
    out
}

fn b64url_decode(text: &str) -> Option<Vec<u8>> {
    let mut vals = Vec::with_capacity(text.len());
    for c in text.bytes() {
        vals.push(B64.iter().position(|b| *b == c)? as u32);
    }
    if vals.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::new();
    for chunk in vals.chunks(4) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |acc, (i, v)| acc | (v << (18 - 6 * i as u32)));
        out.push((n >> 16) as u8);
        if chunk.len() > 2 {
            out.push((n >> 8) as u8);
        }
        if chunk.len() > 3 {
            out.push(n as u8);
        }
    }
    Some(out)
}

/// Encode a [`ChannelId`] as a reversible, URL-safe key; supports arbitrary
/// element ids (punctuation, whitespace, unicode, empty strings).
pub fn channel_key(channel: &ChannelId) -> String {
    let (entity, field) = (channel.entity.as_str(), channel.field.as_str());
    let payload = match &channel.component {
        Some(c) => json!([entity, channel.id, field, c]),
        None => json!([entity, channel.id, field]),
    }
    .to_string();
    format!("{KEY_PREFIX}{}", b64url_encode(payload.as_bytes()))
}

/// Inverse of [`channel_key`]; `None` (never a panic) for any malformed key.
pub fn parse_channel_key(key: &str) -> Option<ChannelId> {
    let body = key.strip_prefix(KEY_PREFIX)?;
    let bytes = b64url_decode(body)?;
    let text = String::from_utf8(bytes).ok()?;
    let parsed: serde_json::Value = serde_json::from_str(&text).ok()?;
    let arr = parsed.as_array()?;
    let entity = ChannelEntity::parse(arr.first()?.as_str()?)?;
    let (id, field) = (arr.get(1)?.as_str()?, arr.get(2)?.as_str()?);
    match arr.len() {
        3 => make_channel_id(entity, id, field),
        4 => make_component_channel_id(entity, id, field, arr.get(3)?.as_str()?),
        _ => None,
    }
}

/* ---------------- descriptors and listing ---------------- */

#[derive(Debug, Clone, PartialEq)]
pub struct ChannelDescriptor {
    pub channel: ChannelId,
    pub key: String,
    /// `"<element> · <field>"`.
    pub label: String,
    pub element_label: String,
    pub quantity: QuantityKind,
    pub availability: ChannelAvailability,
    pub signed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResultMode {
    Steady,
    Transient,
}

pub fn result_mode(result: &SolveOutput) -> ResultMode {
    match result {
        SolveOutput::Steady(_) => ResultMode::Steady,
        SolveOutput::Transient(_) => ResultMode::Transient,
    }
}

/// The raw values of a channel: a steady scalar or a transient series.
enum Source<'a> {
    Scalar(Option<f64>),
    Series(Option<Cow<'a, [f64]>>),
}

fn steady_source(
    r: &SteadyResult,
    entity: ChannelEntity,
    id: &str,
    field: ChannelField,
) -> Option<f64> {
    if field == F::CapillaryFill {
        return (entity == ChannelEntity::Branch)
            .then(|| r.capillary.as_ref()?.branches.get(id).map(|b| b.fill))
            .flatten();
    }
    if field == F::CapillaryWet {
        return (entity == ChannelEntity::Node)
            .then(|| {
                r.capillary
                    .as_ref()?
                    .nodes
                    .get(id)
                    .map(|n| if n.wet { 1.0 } else { 0.0 })
            })
            .flatten();
    }
    if field == F::ShaftPower {
        return (entity == ChannelEntity::Branch)
            .then(|| {
                r.shafts.as_ref()?.values().find_map(|s| {
                    s.member_torques
                        .get(id)
                        .map(|t| t * s.speed * std::f64::consts::TAU / 60.0)
                })
            })
            .flatten();
    }
    if matches!(
        field,
        F::HxDuty | F::HxEffectiveness | F::HxNtu | F::HxApproach
    ) {
        if entity != ChannelEntity::Branch {
            return None;
        }
        let hx = r.heat_exchangers.as_ref()?.get(id)?;
        return match field {
            F::HxDuty => Some(hx.duty),
            F::HxEffectiveness => Some(hx.effectiveness),
            F::HxNtu => Some(hx.ntu),
            _ => hx.approach_temperature,
        };
    }
    match entity {
        ChannelEntity::Node => {
            let n = r.nodes.get(id)?;
            let p = &n.properties;
            match field {
                F::Pressure => Some(n.pressure),
                F::Temperature => Some(n.temperature),
                F::Density => Some(n.density),
                F::Enthalpy => p.enthalpy,
                F::InternalEnergy => p.internal_energy,
                F::Entropy => p.entropy,
                F::SpecificHeat => p.specific_heat,
                F::Viscosity => p.viscosity,
                F::ThermalConductivity => p.thermal_conductivity,
                F::SpeedOfSound => p.speed_of_sound,
                F::Quality => n.quality,
                _ => None,
            }
        }
        ChannelEntity::Branch => {
            let b = r.branches.get(id)?;
            match field {
                F::Mdot => Some(b.mdot),
                F::DP => Some(b.d_p),
                F::Velocity => Some(b.velocity),
                F::Reynolds => Some(b.reynolds),
                F::VolumetricFlow => b.volumetric_flow,
                F::MassFlux => b.mass_flux,
                F::DynamicPressure => b.dynamic_pressure,
                F::Mach => b.mach,
                F::Thrust => b.nozzle?.thrust,
                F::SpecificImpulse => b.nozzle?.specific_impulse,
                _ => None,
            }
        }
        ChannelEntity::SolidNode => {
            let s = r.solid_nodes.as_ref()?.get(id)?;
            match field {
                F::Temperature => Some(s.temperature),
                F::MeltFraction => s.melt_fraction,
                _ => None,
            }
        }
        ChannelEntity::Conductor => {
            let c = r.conductors.as_ref()?.get(id)?;
            let hp = c.heat_pipe.as_ref();
            let te = c.thermoelectric.as_ref();
            match field {
                F::HeatRate => Some(c.heat_rate),
                F::HeatFlux => c.heat_flux,
                F::HeatTransferCoeff => c.heat_transfer_coeff,
                F::LimitHeatRate => hp.map(|h| h.limit_heat_rate),
                F::LimitMargin => hp.map(|h| h.limit_margin),
                F::VaporTemperature => hp.map(|h| h.vapor_temperature),
                F::Current => te.map(|t| t.current),
                F::HeatRejected => te.map(|t| t.heat_rejected),
                F::ElectricPower => te.map(|t| t.power),
                F::Cop => te.map(|t| t.cop),
                _ => None,
            }
        }
        ChannelEntity::Interface => {
            let i = r.interfaces.as_ref()?.get(id)?;
            match field {
                F::Position => Some(i.position),
                F::Velocity => Some(i.velocity),
                F::VolumeFrom => i.volume_from,
                F::VolumeTo => i.volume_to,
                F::InterfaceForce => Some(i.force),
                F::StopForce => Some(i.stop_force),
                F::BottomedOut => Some(if i.bottomed_out { 1.0 } else { 0.0 }),
                _ => None,
            }
        }
        ChannelEntity::Shaft => {
            let s = r.shafts.as_ref()?.get(id)?;
            match field {
                F::ShaftSpeed => Some(s.speed),
                F::MotorTorque => Some(s.motor_torque),
                F::LossTorque => Some(s.loss_torque),
                F::NetTorque => Some(s.net_torque),
                _ => None,
            }
        }
        // Tanks are transient only: a steady result carries none.
        ChannelEntity::Tank => None,
    }
}

fn some_slice(v: &Option<Vec<f64>>) -> Option<Cow<'_, [f64]>> {
    v.as_deref().map(Cow::Borrowed)
}

fn transient_source<'a>(
    r: &'a TransientResult,
    entity: ChannelEntity,
    id: &str,
    field: ChannelField,
) -> Option<Cow<'a, [f64]>> {
    if field == F::FluidFront {
        return (entity == ChannelEntity::Node)
            .then(|| {
                r.fluid_front
                    .as_ref()?
                    .get(id)
                    .map(|f| Cow::Borrowed(f.fraction.as_slice()))
            })
            .flatten();
    }
    if field == F::FWet {
        return (entity == ChannelEntity::Conductor)
            .then(|| {
                r.tt_wf
                    .as_ref()?
                    .get(id)
                    .map(|f| Cow::Borrowed(f.f_wet.as_slice()))
            })
            .flatten();
    }
    if field == F::CapillaryFill {
        return (entity == ChannelEntity::Branch)
            .then(|| {
                r.capillary
                    .as_ref()?
                    .branches
                    .get(id)
                    .map(|b| Cow::Borrowed(b.fill.as_slice()))
            })
            .flatten();
    }
    if field == F::CapillaryWet {
        return (entity == ChannelEntity::Node)
            .then(|| {
                r.capillary.as_ref()?.nodes.get(id).map(|n| {
                    Cow::Owned(
                        n.wet
                            .iter()
                            .map(|w| if *w { 1.0 } else { 0.0 })
                            .collect::<Vec<f64>>(),
                    )
                })
            })
            .flatten();
    }
    if field == F::ShaftPower {
        return (entity == ChannelEntity::Branch)
            .then(|| {
                r.shafts.as_ref()?.values().find_map(|s| {
                    s.member_torques.get(id).map(|t| {
                        Cow::Owned(
                            t.iter()
                                .zip(&s.speed)
                                .map(|(t, n)| t * n * std::f64::consts::TAU / 60.0)
                                .collect::<Vec<f64>>(),
                        )
                    })
                })
            })
            .flatten();
    }
    match entity {
        ChannelEntity::Node => {
            let n = r.nodes.get(id)?;
            let p = &n.properties;
            match field {
                F::Pressure => Some(Cow::Borrowed(n.pressure.as_slice())),
                F::Temperature => Some(Cow::Borrowed(n.temperature.as_slice())),
                F::Density => Some(Cow::Borrowed(n.density.as_slice())),
                F::Enthalpy => some_slice(&p.enthalpy),
                F::InternalEnergy => some_slice(&p.internal_energy),
                F::Entropy => some_slice(&p.entropy),
                F::SpecificHeat => some_slice(&p.specific_heat),
                F::Viscosity => some_slice(&p.viscosity),
                F::ThermalConductivity => some_slice(&p.thermal_conductivity),
                F::SpeedOfSound => some_slice(&p.speed_of_sound),
                F::GasVolume => some_slice(&n.gas_volume),
                F::Quality => some_slice(&n.quality),
                _ => None,
            }
        }
        ChannelEntity::Branch => {
            let b = r.branches.get(id)?;
            match field {
                F::Mdot => Some(Cow::Borrowed(b.mdot.as_slice())),
                F::DP => some_slice(&b.flow.d_p),
                F::Velocity => some_slice(&b.flow.velocity),
                F::Reynolds => some_slice(&b.flow.reynolds),
                F::VolumetricFlow => some_slice(&b.flow.volumetric_flow),
                F::MassFlux => some_slice(&b.flow.mass_flux),
                F::DynamicPressure => some_slice(&b.flow.dynamic_pressure),
                F::DrawnEnthalpy => some_slice(&b.flow.drawn_enthalpy),
                F::DrawnQuality => some_slice(&b.flow.drawn_quality),
                F::Mach => some_slice(&b.flow.mach),
                F::Thrust => b
                    .flow
                    .nozzle
                    .as_ref()
                    .map(|n| Cow::Borrowed(n.thrust.as_slice())),
                F::SpecificImpulse => b
                    .flow
                    .nozzle
                    .as_ref()
                    .map(|n| Cow::Borrowed(n.specific_impulse.as_slice())),
                _ => None,
            }
        }
        ChannelEntity::SolidNode => {
            let s = r.solid_nodes.as_ref()?.get(id)?;
            match field {
                F::Temperature => Some(Cow::Borrowed(s.temperature.as_slice())),
                F::MeltFraction => some_slice(&s.melt_fraction),
                _ => None,
            }
        }
        ChannelEntity::Conductor => {
            let c = r.conductors.as_ref()?.get(id)?;
            let hp = c.heat_pipe.as_ref();
            let te = c.thermoelectric.as_ref();
            let slice = |v: &'a Vec<f64>| Cow::Borrowed(v.as_slice());
            match field {
                F::HeatRate => Some(Cow::Borrowed(c.heat_rate.as_slice())),
                F::HeatFlux => some_slice(&c.heat_flux),
                F::HeatTransferCoeff => some_slice(&c.heat_transfer_coeff),
                F::LimitHeatRate => hp.map(|h| slice(&h.limit_heat_rate)),
                F::LimitMargin => hp.map(|h| slice(&h.limit_margin)),
                F::VaporTemperature => hp.map(|h| slice(&h.vapor_temperature)),
                F::Current => te.map(|t| slice(&t.current)),
                F::HeatRejected => te.map(|t| slice(&t.heat_rejected)),
                F::ElectricPower => te.map(|t| slice(&t.power)),
                F::Cop => te.map(|t| slice(&t.cop)),
                _ => None,
            }
        }
        ChannelEntity::Interface => {
            let i = r.interfaces.as_ref()?.get(id)?;
            // A boundary node's volume is NaN throughout: not a channel.
            let volume = |v: &'a Vec<f64>| {
                v.iter()
                    .any(|x| x.is_finite())
                    .then_some(Cow::Borrowed(v.as_slice()))
            };
            match field {
                F::Position => Some(Cow::Borrowed(i.position.as_slice())),
                F::Velocity => Some(Cow::Borrowed(i.velocity.as_slice())),
                F::VolumeFrom => volume(&i.volume_from),
                F::VolumeTo => volume(&i.volume_to),
                F::InterfaceForce => Some(Cow::Borrowed(i.force.as_slice())),
                F::StopForce => Some(Cow::Borrowed(i.stop_force.as_slice())),
                F::BottomedOut => Some(Cow::Owned(
                    i.bottomed_out
                        .iter()
                        .map(|b| if *b { 1.0 } else { 0.0 })
                        .collect::<Vec<f64>>(),
                )),
                _ => None,
            }
        }
        ChannelEntity::Tank => {
            let t = r.tanks.as_ref()?.get(id)?;
            let flag = |v: &[bool]| {
                Cow::Owned(
                    v.iter()
                        .map(|b| if *b { 1.0 } else { 0.0 })
                        .collect::<Vec<f64>>(),
                )
            };
            match field {
                F::FillFraction => Some(Cow::Borrowed(t.fill_fraction.as_slice())),
                F::Level => Some(Cow::Borrowed(t.level.as_slice())),
                F::InterfaceArea => Some(Cow::Borrowed(t.interface_area.as_slice())),
                F::SurfaceTemperature => Some(Cow::Borrowed(t.surface_temperature.as_slice())),
                F::SurfaceVaporPressure => t.surface_vapor_pressure.as_deref().map(Cow::Borrowed),
                F::EvaporationRate => Some(Cow::Borrowed(t.evaporation_rate.as_slice())),
                F::SeparationRate => Some(Cow::Borrowed(t.separation_rate.as_slice())),
                F::RainOutRate => Some(Cow::Borrowed(t.rain_out_rate.as_slice())),
                F::GasIngestionRate => Some(Cow::Borrowed(t.gas_ingestion_rate.as_slice())),
                F::QLiquidSide => Some(Cow::Borrowed(t.q_liquid_side.as_slice())),
                F::QVaporSide => Some(Cow::Borrowed(t.q_vapor_side.as_slice())),
                F::TankAcceleration => Some(Cow::Borrowed(t.acceleration.as_slice())),
                F::LiquidHead => Some(Cow::Borrowed(t.liquid_head.as_slice())),
                F::WallCondensationRate => Some(Cow::Borrowed(t.wall_condensation_rate.as_slice())),
                F::WallFilmHeat => Some(Cow::Borrowed(t.wall_film_heat.as_slice())),
                F::LiquidDepleted => Some(flag(&t.liquid_depleted)),
                F::LiquidFull => Some(flag(&t.liquid_full)),
                _ => None,
            }
        }
        ChannelEntity::Shaft => {
            let s = r.shafts.as_ref()?.get(id)?;
            match field {
                F::ShaftSpeed => Some(Cow::Borrowed(s.speed.as_slice())),
                F::MotorTorque => Some(Cow::Borrowed(s.motor_torque.as_slice())),
                F::LossTorque => Some(Cow::Borrowed(s.loss_torque.as_slice())),
                F::NetTorque => Some(Cow::Borrowed(s.net_torque.as_slice())),
                _ => None,
            }
        }
    }
}

/// The component maps a node's steady result carries for `field`.
fn steady_composition(n: &SteadyNodeResult, field: ChannelField) -> Option<&IndexMap<String, f64>> {
    match field {
        F::MassFraction => n.mass_fractions.as_ref(),
        F::MoleFraction => n.mole_fractions.as_ref(),
        F::PartialPressure => n.partial_pressures.as_ref(),
        F::CondensateFraction => n.condensate_fractions.as_ref(),
        _ => None,
    }
}

fn transient_composition(
    n: &TransientNodeResult,
    field: ChannelField,
) -> Option<&IndexMap<String, Vec<f64>>> {
    match field {
        F::MassFraction => n.mass_fractions.as_ref(),
        F::MoleFraction => n.mole_fractions.as_ref(),
        F::PartialPressure => n.partial_pressures.as_ref(),
        F::CondensateFraction => n.condensate_fractions.as_ref(),
        _ => None,
    }
}

/// The components of node `id` that carry `field`, in the result's order.
fn composition_components<'a>(
    result: &'a SolveOutput,
    id: &str,
    field: ChannelField,
) -> Vec<&'a str> {
    match result {
        SolveOutput::Steady(r) => r
            .nodes
            .get(id)
            .and_then(|n| steady_composition(n, field))
            .map_or_else(Vec::new, |m| m.keys().map(String::as_str).collect()),
        SolveOutput::Transient(r) => r
            .nodes
            .get(id)
            .and_then(|n| transient_composition(n, field))
            .map_or_else(Vec::new, |m| m.keys().map(String::as_str).collect()),
    }
}

/// The components any node of `result` carries for the composition field
/// `field`, each once, in the order the nodes list them.
pub fn result_components(result: &SolveOutput, field: ChannelField) -> Vec<String> {
    let ids: Vec<&str> = match result {
        SolveOutput::Steady(r) => r.nodes.keys().map(|k| k.as_str()).collect(),
        SolveOutput::Transient(r) => r.nodes.keys().map(|k| k.as_str()).collect(),
    };
    let mut out: Vec<String> = Vec::new();
    for id in ids {
        for c in composition_components(result, id, field) {
            if !out.iter().any(|o| o == c) {
                out.push(c.to_string());
            }
        }
    }
    out
}

/// A composition channel's values.  The component comes from a saved key,
/// so it is looked up, never indexed.
fn composition_source<'a>(result: &'a SolveOutput, channel: &ChannelId) -> Source<'a> {
    let node = (channel.entity == ChannelEntity::Node).then_some(channel.id.as_str());
    let component = channel.component.as_deref();
    match result {
        SolveOutput::Steady(r) => Source::Scalar(node.zip(component).and_then(|(id, c)| {
            steady_composition(r.nodes.get(id)?, channel.field)?
                .get(c)
                .copied()
        })),
        SolveOutput::Transient(r) => Source::Series(node.zip(component).and_then(|(id, c)| {
            transient_composition(r.nodes.get(id)?, channel.field)?
                .get(c)
                .map(|v| Cow::Borrowed(v.as_slice()))
        })),
    }
}

fn source_value<'a>(result: &'a SolveOutput, channel: &ChannelId) -> Source<'a> {
    let (entity, id, field) = (channel.entity, channel.id.as_str(), channel.field);
    if field.is_composition() {
        return composition_source(result, channel);
    }
    let valid = channel.component.is_none();
    match result {
        SolveOutput::Steady(r) => {
            Source::Scalar(valid.then(|| steady_source(r, entity, id, field)).flatten())
        }
        SolveOutput::Transient(r) => Source::Series(
            valid
                .then(|| transient_source(r, entity, id, field))
                .flatten(),
        ),
    }
}

fn element_ids(config: &NetworkConfig) -> Vec<(ChannelEntity, String)> {
    let mut out = Vec::new();
    out.extend(
        config
            .nodes
            .iter()
            .map(|n| (ChannelEntity::Node, n.id.to_string())),
    );
    out.extend(
        config
            .branches
            .iter()
            .map(|b| (ChannelEntity::Branch, b.id.to_string())),
    );
    out.extend(
        config
            .solid_nodes
            .iter()
            .flatten()
            .map(|s| (ChannelEntity::SolidNode, s.id.to_string())),
    );
    out.extend(
        config
            .conductors
            .iter()
            .flatten()
            .map(|c| (ChannelEntity::Conductor, c.id.to_string())),
    );
    out.extend(
        config
            .interfaces
            .iter()
            .flatten()
            .map(|i| (ChannelEntity::Interface, i.id.to_string())),
    );
    out.extend(
        config
            .shafts
            .iter()
            .flatten()
            .map(|s| (ChannelEntity::Shaft, s.id.clone())),
    );
    out.extend(
        config
            .tanks
            .iter()
            .flatten()
            .map(|t| (ChannelEntity::Tank, t.id.to_string())),
    );
    out
}

/// Element labels by `(entity, id)`: a non-empty label, else the id.
pub fn build_label_map(
    config: &NetworkConfig,
) -> std::collections::HashMap<(ChannelEntity, String), String> {
    let mut map = std::collections::HashMap::new();
    let mut put = |e: ChannelEntity, id: &str, label: Option<&str>| {
        map.insert(
            (e, id.to_string()),
            label.filter(|l| !l.is_empty()).unwrap_or(id).to_string(),
        );
    };
    for n in &config.nodes {
        put(ChannelEntity::Node, n.id.as_str(), n.label.as_deref());
    }
    for b in &config.branches {
        put(ChannelEntity::Branch, b.id.as_str(), b.label.as_deref());
    }
    for s in config.solid_nodes.iter().flatten() {
        put(ChannelEntity::SolidNode, s.id.as_str(), s.label.as_deref());
    }
    for c in config.conductors.iter().flatten() {
        put(ChannelEntity::Conductor, c.id.as_str(), c.label.as_deref());
    }
    for i in config.interfaces.iter().flatten() {
        put(ChannelEntity::Interface, i.id.as_str(), i.label.as_deref());
    }
    for s in config.shafts.iter().flatten() {
        put(ChannelEntity::Shaft, &s.id, s.label.as_deref());
    }
    for t in config.tanks.iter().flatten() {
        put(ChannelEntity::Tank, t.id.as_str(), t.label.as_deref());
    }
    map
}

fn result_elements(result: &SolveOutput) -> Vec<(ChannelEntity, String)> {
    let mut out = Vec::new();
    match result {
        SolveOutput::Steady(r) => {
            out.extend(r.nodes.keys().map(|k| (ChannelEntity::Node, k.to_string())));
            out.extend(
                r.branches
                    .keys()
                    .map(|k| (ChannelEntity::Branch, k.to_string())),
            );
            out.extend(
                r.solid_nodes
                    .iter()
                    .flatten()
                    .map(|(k, _)| (ChannelEntity::SolidNode, k.to_string())),
            );
            out.extend(
                r.conductors
                    .iter()
                    .flatten()
                    .map(|(k, _)| (ChannelEntity::Conductor, k.to_string())),
            );
            out.extend(
                r.interfaces
                    .iter()
                    .flatten()
                    .map(|(k, _)| (ChannelEntity::Interface, k.to_string())),
            );
            out.extend(
                r.shafts
                    .iter()
                    .flatten()
                    .map(|(k, _)| (ChannelEntity::Shaft, k.clone())),
            );
        }
        SolveOutput::Transient(r) => {
            out.extend(r.nodes.keys().map(|k| (ChannelEntity::Node, k.to_string())));
            out.extend(
                r.fluid_front
                    .iter()
                    .flatten()
                    .map(|(k, _)| (ChannelEntity::Node, k.to_string())),
            );
            out.extend(
                r.branches
                    .keys()
                    .map(|k| (ChannelEntity::Branch, k.to_string())),
            );
            out.extend(
                r.solid_nodes
                    .iter()
                    .flatten()
                    .map(|(k, _)| (ChannelEntity::SolidNode, k.to_string())),
            );
            out.extend(
                r.conductors
                    .iter()
                    .flatten()
                    .map(|(k, _)| (ChannelEntity::Conductor, k.to_string())),
            );
            out.extend(
                r.tt_wf
                    .iter()
                    .flatten()
                    .map(|(k, _)| (ChannelEntity::Conductor, k.to_string())),
            );
            out.extend(
                r.interfaces
                    .iter()
                    .flatten()
                    .map(|(k, _)| (ChannelEntity::Interface, k.to_string())),
            );
            out.extend(
                r.shafts
                    .iter()
                    .flatten()
                    .map(|(k, _)| (ChannelEntity::Shaft, k.clone())),
            );
            out.extend(
                r.tanks
                    .iter()
                    .flatten()
                    .map(|(k, _)| (ChannelEntity::Tank, k.to_string())),
            );
        }
    }
    out
}

fn descriptor(
    labels: &std::collections::HashMap<(ChannelEntity, String), String>,
    channel: ChannelId,
    m: FieldMeta,
) -> ChannelDescriptor {
    let element_label = labels
        .get(&(channel.entity, channel.id.clone()))
        .cloned()
        .unwrap_or_else(|| channel.id.clone());
    ChannelDescriptor {
        key: channel_key(&channel),
        label: format!("{element_label} · {}", channel.label()),
        element_label,
        quantity: m.quantity,
        availability: m.availability,
        signed: m.signed,
        channel,
    }
}

/// Deterministic inventory of the numeric channels actually present in
/// `result`: config order (nodes, branches, solid nodes, conductors), then
/// unknown result elements sorted by entity and id, canonical field order per
/// element, then the composition fields of a node, each component in the
/// result's order.  Absent optional fields, fields that do not apply to the
/// mode, and empty transient series are skipped.
pub fn list_channels(
    config: &NetworkConfig,
    result: Option<&SolveOutput>,
) -> Vec<ChannelDescriptor> {
    let Some(result) = result else {
        return Vec::new();
    };
    let mode = result_mode(result);
    let labels = build_label_map(config);
    let mut out = Vec::new();
    let mut emitted: HashSet<(ChannelEntity, String)> = HashSet::new();

    let emit = |entity: ChannelEntity,
                id: &str,
                emitted: &mut HashSet<(ChannelEntity, String)>,
                out: &mut Vec<ChannelDescriptor>| {
        if emitted.contains(&(entity, id.to_string())) {
            return;
        }
        let composition: &[(ChannelField, FieldMeta)] = match entity {
            ChannelEntity::Node => &COMPOSITION_FIELDS,
            _ => &[],
        };
        let candidates = entity_fields(entity)
            .iter()
            .map(|(field, m)| (ChannelId::new(entity, id, *field), *m))
            .chain(composition.iter().flat_map(|(field, m)| {
                composition_components(result, id, *field)
                    .into_iter()
                    .map(|c| (ChannelId::of_component(entity, id, *field, c), *m))
            }));
        let channels: Vec<(ChannelId, FieldMeta)> = candidates
            .filter(|(channel, m)| {
                let ok_mode = matches!(
                    (m.availability, mode),
                    (ChannelAvailability::Both, _)
                        | (ChannelAvailability::Steady, ResultMode::Steady)
                        | (ChannelAvailability::Transient, ResultMode::Transient)
                );
                ok_mode
                    && match source_value(result, channel) {
                        Source::Scalar(v) => v.is_some(),
                        // An empty array is not a channel (the solver may pack
                        // `quality: []` for non-real-fluid runs).
                        Source::Series(v) => v.is_some_and(|s| !s.is_empty()),
                    }
            })
            .collect();
        if channels.is_empty() {
            return;
        }
        emitted.insert((entity, id.to_string()));
        for (channel, m) in channels {
            out.push(descriptor(&labels, channel, m));
        }
    };

    for (entity, id) in element_ids(config) {
        emit(entity, &id, &mut emitted, &mut out);
    }
    let mut extras: Vec<(ChannelEntity, String)> = result_elements(result)
        .into_iter()
        .filter(|(e, id)| !emitted.contains(&(*e, id.clone())))
        .collect();
    extras.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    for (entity, id) in extras {
        emit(entity, &id, &mut emitted, &mut out);
    }
    out
}

/// The channel inventory of the run on display, listed once and reused
/// until the config or the result it was listed from is replaced (the
/// panels ask for it every frame).  The key holds weak references, so a
/// discarded result is not kept alive, and its address cannot be reused by
/// another result while the key exists.
#[derive(Debug, Default)]
pub struct InventoryMemo {
    key: Option<(Weak<NetworkConfig>, Weak<SolveOutput>)>,
    inventory: Arc<[ChannelDescriptor]>,
}

impl InventoryMemo {
    /// `list_channels(config, Some(result))`, from the memo when it matches.
    pub fn get(
        &mut self,
        config: &Arc<NetworkConfig>,
        result: &Arc<SolveOutput>,
    ) -> Arc<[ChannelDescriptor]> {
        let fresh = self.key.as_ref().is_some_and(|(c, r)| {
            std::ptr::eq(c.as_ptr(), Arc::as_ptr(config))
                && std::ptr::eq(r.as_ptr(), Arc::as_ptr(result))
        });
        if !fresh {
            self.inventory = list_channels(config, Some(result)).into();
            self.key = Some((Arc::downgrade(config), Arc::downgrade(result)));
        }
        Arc::clone(&self.inventory)
    }
}

/* ---------------- resolution ---------------- */

/// Resolved channel data.
#[derive(Debug, Clone, PartialEq)]
pub enum ChannelData {
    Scalar(f64),
    Series { times: Vec<f64>, values: Vec<f64> },
}

/// Resolve a channel against a result.  `None` when the channel is absent, does
/// not apply to the mode, or a steady scalar is non-finite.  A transient
/// channel that is present resolves to a (possibly empty) series with every
/// pair containing a non-finite member dropped.
pub fn resolve_channel(result: Option<&SolveOutput>, channel: &ChannelId) -> Option<ChannelData> {
    let result = result?;
    match source_value(result, channel) {
        Source::Scalar(v) => v.filter(|x| x.is_finite()).map(ChannelData::Scalar),
        Source::Series(v) => {
            let SolveOutput::Transient(t) = result else {
                return None;
            };
            let v = v?;
            let n = t.times.len().min(v.len());
            let mut times = Vec::new();
            let mut values = Vec::new();
            for i in 0..n {
                if t.times[i].is_finite() && v[i].is_finite() {
                    times.push(t.times[i]);
                    values.push(v[i]);
                }
            }
            Some(ChannelData::Series { times, values })
        }
    }
}

/// Resolve to one value at `time_index`.  Indexing applies to the raw series
/// truncated to the aligned length BEFORE non-finite filtering, so indices
/// match the result's own sample indexing; `None` selects the last sample and
/// the index is clamped.  Steady scalars ignore the index.
pub fn resolve_channel_at(
    result: Option<&SolveOutput>,
    channel: &ChannelId,
    time_index: Option<usize>,
) -> Option<f64> {
    let result = result?;
    match source_value(result, channel) {
        Source::Scalar(v) => v.filter(|x| x.is_finite()),
        Source::Series(v) => {
            let SolveOutput::Transient(t) = result else {
                return None;
            };
            let v = v?;
            let n = t.times.len().min(v.len());
            if n == 0 {
                return None;
            }
            let idx = time_index.map_or(n - 1, |i| i.min(n - 1));
            Some(v[idx]).filter(|x| x.is_finite())
        }
    }
}

/* ---------------- filtering / grouping / defaults ---------------- */

/// AND-combined criteria; each criterion matches any of its values.
#[derive(Debug, Clone, Default)]
pub struct ChannelFilter {
    pub entity: Option<Vec<ChannelEntity>>,
    pub id: Option<Vec<String>>,
    pub field: Option<Vec<ChannelField>>,
    pub quantity: Option<Vec<QuantityKind>>,
    pub availability: Option<Vec<ChannelAvailability>>,
    pub signed: Option<bool>,
}

pub fn filter_channels<'a>(
    channels: &'a [ChannelDescriptor],
    filter: &ChannelFilter,
) -> Vec<&'a ChannelDescriptor> {
    channels
        .iter()
        .filter(|c| {
            filter
                .entity
                .as_ref()
                .is_none_or(|v| v.contains(&c.channel.entity))
                && filter.id.as_ref().is_none_or(|v| v.contains(&c.channel.id))
                && filter
                    .field
                    .as_ref()
                    .is_none_or(|v| v.contains(&c.channel.field))
                && filter
                    .quantity
                    .as_ref()
                    .is_none_or(|v| v.contains(&c.quantity))
                && filter
                    .availability
                    .as_ref()
                    .is_none_or(|v| v.contains(&c.availability))
                && filter.signed.is_none_or(|s| s == c.signed)
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChannelQuantityGroup<'a> {
    pub quantity: QuantityKind,
    pub channels: Vec<&'a ChannelDescriptor>,
}

/// Group by quantity, preserving the order each quantity first appears.
pub fn group_channels_by_quantity(channels: &[ChannelDescriptor]) -> Vec<ChannelQuantityGroup<'_>> {
    let mut groups: Vec<ChannelQuantityGroup> = Vec::new();
    for c in channels {
        match groups.iter_mut().find(|g| g.quantity == c.quantity) {
            Some(g) => g.channels.push(c),
            None => groups.push(ChannelQuantityGroup {
                quantity: c.quantity,
                channels: vec![c],
            }),
        }
    }
    groups
}

pub const DEFAULT_CHANNEL_LIMIT: usize = 8;

fn selection_entity_id(selection: &Selection) -> Option<(ChannelEntity, &str)> {
    match selection {
        Selection::Node(id) => Some((ChannelEntity::Node, id.as_str())),
        Selection::Branch(id) => Some((ChannelEntity::Branch, id.as_str())),
        Selection::SolidNode(id) => Some((ChannelEntity::SolidNode, id.as_str())),
        Selection::Conductor(id) => Some((ChannelEntity::Conductor, id.as_str())),
        Selection::Interface(id) => Some((ChannelEntity::Interface, id.as_str())),
        Selection::Shaft(id) => Some((ChannelEntity::Shaft, id.as_str())),
        Selection::Tank(id) => Some((ChannelEntity::Tank, id.as_str())),
        _ => None,
    }
}

fn selection_matches(selection: &Selection, c: &ChannelDescriptor) -> bool {
    selection_entity_id(selection)
        .is_some_and(|(e, id)| e == c.channel.entity && id == c.channel.id)
}

/// The primary channel of the selected element: the entity's primary field
/// when present, else the element's first channel.  `None` for non-element
/// selections and for elements without channels.
pub fn primary_channel_for_selection<'a>(
    channels: &'a [ChannelDescriptor],
    selection: &Selection,
) -> Option<&'a ChannelDescriptor> {
    let (entity, id) = selection_entity_id(selection)?;
    let mine: Vec<&ChannelDescriptor> = channels
        .iter()
        .filter(|c| c.channel.entity == entity && c.channel.id == id)
        .collect();
    let primary = entity.primary_field();
    mine.iter()
        .find(|c| c.channel.field == primary)
        .or(mine.first())
        .copied()
}

/// Deterministic default pick: the first `limit` channels, or — with an element
/// selection that has channels — that element's primary channel first, then its
/// remaining channels, then all others.
pub fn default_channels<'a>(
    channels: &'a [ChannelDescriptor],
    selection: Option<&Selection>,
    limit: Option<usize>,
) -> Vec<&'a ChannelDescriptor> {
    let cap = limit.unwrap_or(DEFAULT_CHANNEL_LIMIT);
    if cap == 0 {
        return Vec::new();
    }
    let primary = selection.and_then(|s| primary_channel_for_selection(channels, s));
    let (Some(sel), Some(primary)) = (selection, primary) else {
        return channels.iter().take(cap).collect();
    };
    let selected_rest = channels
        .iter()
        .filter(|c| !std::ptr::eq(*c, primary) && selection_matches(sel, c));
    let others = channels
        .iter()
        .filter(|c| !std::ptr::eq(*c, primary) && !selection_matches(sel, c));
    std::iter::once(primary)
        .chain(selected_rest)
        .chain(others)
        .take(cap)
        .collect()
}

/// UI selection for a channel's element.
pub fn selection_for_channel(channel: &ChannelId) -> Selection {
    channel.entity.selection(&channel.id)
}
