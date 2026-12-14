//! Aggregate channel views (port of the preset half of `channelViews.ts`): a
//! fixed, named, unit-comparable group of channels over the whole network
//! ("all node pressures"), offered by the plot channel picker as "or plot a
//! whole set…".
//!
//! Single-axis presets are quantity-homogeneous; the deliberately mixed ones
//! (branch velocity / ΔP / Reynolds, node transport properties …) are consumed
//! as rows or multi-axis charts.  The TypeScript `rawUnit` guard is dropped:
//! no field carries a raw unit any more (specific enthalpy is a convertible
//! `specificEnergy`).  The transient aggregate-chart composition and the steady
//! aggregate rows of the TypeScript module are not used by the Results UI and
//! are not ported.

use super::channels::{
    ChannelAvailability, ChannelDescriptor, ChannelEntity, ChannelField, ChannelFilter, ResultMode,
    filter_channels,
};
use super::units::QuantityKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChannelViewPresetId {
    NodePressure,
    NodeSolidTemperature,
    BranchMdot,
    ConductorHeatRate,
    NodeDensity,
    BranchFlow,
    BranchCompressible,
    NodeEnergy,
    NodeTransport,
    ConductorHeatFlux,
    ConductorHeatTransferCoeff,
    NodeGasVolume,
    DimensionlessFractions,
}

impl ChannelViewPresetId {
    /// The TypeScript kebab-case id.
    pub fn as_str(self) -> &'static str {
        use ChannelViewPresetId::*;
        match self {
            NodePressure => "node-pressure",
            NodeSolidTemperature => "node-solid-temperature",
            BranchMdot => "branch-mdot",
            ConductorHeatRate => "conductor-heat-rate",
            NodeDensity => "node-density",
            BranchFlow => "branch-flow",
            BranchCompressible => "branch-compressible",
            NodeEnergy => "node-energy",
            NodeTransport => "node-transport",
            ConductorHeatFlux => "conductor-heat-flux",
            ConductorHeatTransferCoeff => "conductor-heat-transfer-coeff",
            NodeGasVolume => "node-gas-volume",
            DimensionlessFractions => "dimensionless-fractions",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ChannelViewPreset {
    pub id: ChannelViewPresetId,
    pub label: &'static str,
    /// `None` = both modes.
    pub mode: Option<ResultMode>,
    pub match_entities: &'static [ChannelEntity],
    pub match_fields: &'static [ChannelField],
    pub match_quantity: Option<QuantityKind>,
    /// Every matched channel shares ONE unit axis.
    pub single_axis: bool,
}

impl ChannelViewPreset {
    fn filter(&self) -> ChannelFilter {
        ChannelFilter {
            entity: (!self.match_entities.is_empty()).then(|| self.match_entities.to_vec()),
            field: Some(self.match_fields.to_vec()),
            quantity: self.match_quantity.map(|q| vec![q]),
            ..Default::default()
        }
    }
}

use ChannelEntity as E;
use ChannelField as F;
use ChannelViewPresetId as P;

const fn preset(
    id: ChannelViewPresetId,
    label: &'static str,
    mode: Option<ResultMode>,
    match_entities: &'static [ChannelEntity],
    match_fields: &'static [ChannelField],
    match_quantity: Option<QuantityKind>,
    single_axis: bool,
) -> ChannelViewPreset {
    ChannelViewPreset {
        id,
        label,
        mode,
        match_entities,
        match_fields,
        match_quantity,
        single_axis,
    }
}

/// The fixed preset registry in canonical UI order.
pub static CHANNEL_VIEW_PRESETS: [ChannelViewPreset; 13] = [
    preset(
        P::NodePressure,
        "Node pressure",
        None,
        &[E::Node],
        &[F::Pressure],
        None,
        true,
    ),
    preset(
        P::NodeSolidTemperature,
        "Node & solid temperature",
        None,
        &[E::Node, E::SolidNode],
        &[F::Temperature],
        None,
        true,
    ),
    preset(
        P::BranchMdot,
        "Branch mass flow",
        None,
        &[E::Branch],
        &[F::Mdot],
        None,
        true,
    ),
    preset(
        P::ConductorHeatRate,
        "Conductor heat rate",
        None,
        &[E::Conductor],
        &[F::HeatRate],
        None,
        true,
    ),
    preset(
        P::NodeDensity,
        "Node density",
        None,
        &[E::Node],
        &[F::Density],
        None,
        true,
    ),
    preset(
        P::BranchFlow,
        "Branch velocity / ΔP / Reynolds",
        None,
        &[E::Branch],
        &[F::Velocity, F::DP, F::Reynolds],
        None,
        false,
    ),
    preset(
        P::BranchCompressible,
        "Branch Mach / mass flux / dynamic pressure",
        None,
        &[E::Branch],
        &[F::Mach, F::MassFlux, F::DynamicPressure],
        None,
        false,
    ),
    preset(
        P::NodeEnergy,
        "Node enthalpy & internal energy",
        None,
        &[E::Node],
        &[F::Enthalpy, F::InternalEnergy],
        None,
        true,
    ),
    preset(
        P::NodeTransport,
        "Node transport & thermodynamic properties",
        None,
        &[E::Node],
        &[
            F::Entropy,
            F::SpecificHeat,
            F::Viscosity,
            F::ThermalConductivity,
            F::SpeedOfSound,
        ],
        None,
        false,
    ),
    preset(
        P::ConductorHeatFlux,
        "Conductor heat flux",
        None,
        &[E::Conductor],
        &[F::HeatFlux],
        None,
        true,
    ),
    preset(
        P::ConductorHeatTransferCoeff,
        "Conductor heat transfer coefficient",
        None,
        &[E::Conductor],
        &[F::HeatTransferCoeff],
        None,
        true,
    ),
    preset(
        P::NodeGasVolume,
        "Node gas volume",
        Some(ResultMode::Transient),
        &[E::Node],
        &[F::GasVolume],
        None,
        true,
    ),
    // quality exists in both modes; fluidFront / fWet are transient-only, so the
    // group shrinks to whatever fraction channels exist.
    preset(
        P::DimensionlessFractions,
        "Quality / front / wetted fractions",
        None,
        &[],
        &[F::Quality, F::FluidFront, F::FWet],
        Some(QuantityKind::Dimensionless),
        true,
    ),
];

pub fn channel_view_preset(id: ChannelViewPresetId) -> Option<&'static ChannelViewPreset> {
    CHANNEL_VIEW_PRESETS.iter().find(|p| p.id == id)
}

/// The current view: a fixed preset, or the user's custom pinned/primary set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelView {
    Preset(ChannelViewPresetId),
    Custom,
}

fn match_preset<'a>(
    channels: &'a [ChannelDescriptor],
    p: &ChannelViewPreset,
) -> Vec<&'a ChannelDescriptor> {
    filter_channels(channels, &p.filter())
}

/// The presets applicable to `mode` with at least one inventory channel, in
/// registry order.
pub fn presets_for_inventory(
    channels: &[ChannelDescriptor],
    mode: ResultMode,
) -> Vec<&'static ChannelViewPreset> {
    CHANNEL_VIEW_PRESETS
        .iter()
        .filter(|p| p.mode.is_none_or(|m| m == mode) && !match_preset(channels, p).is_empty())
        .collect()
}

/// Node pressure when available, else node + solid temperature, else the first.
pub fn default_preset<'a>(available: &[&'a ChannelViewPreset]) -> Option<&'a ChannelViewPreset> {
    available
        .iter()
        .find(|p| p.id == P::NodePressure)
        .or_else(|| available.iter().find(|p| p.id == P::NodeSolidTemperature))
        .or_else(|| available.first())
        .copied()
}

/// Maximum number of series an aggregate view charts (the rest are reported capped).
pub const AGGREGATE_SERIES_CAP: usize = 40;

#[derive(Debug, Clone, PartialEq)]
pub struct PresetChannelSelection<'a> {
    pub channels: Vec<&'a ChannelDescriptor>,
    pub total: usize,
    pub capped: bool,
}

/// The preset's channels in inventory (config) order, capped.
pub fn preset_channels<'a>(
    channels: &'a [ChannelDescriptor],
    preset: &ChannelViewPreset,
    cap: usize,
) -> PresetChannelSelection<'a> {
    let matched = match_preset(channels, preset);
    let total = matched.len();
    let picked: Vec<_> = matched.into_iter().take(cap).collect();
    PresetChannelSelection {
        capped: total > picked.len(),
        channels: picked,
        total,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DisplayChannelSet<'a> {
    pub view: ChannelView,
    pub channels: Vec<&'a ChannelDescriptor>,
    pub total: usize,
    pub capped: bool,
    pub is_preset: bool,
}

/// The display/export set of a view: the capped preset channels, or for the
/// custom view the primary (when present) then the pinned channels, stale keys
/// dropped and duplicates removed by key.
pub fn display_channel_set<'a>(
    view: ChannelView,
    channels: &'a [ChannelDescriptor],
    pinned: &[String],
    primary_key: Option<&str>,
    cap: usize,
) -> DisplayChannelSet<'a> {
    match view {
        ChannelView::Preset(id) => {
            let sel = channel_view_preset(id)
                .map(|p| preset_channels(channels, p, cap))
                .unwrap_or(PresetChannelSelection {
                    channels: vec![],
                    total: 0,
                    capped: false,
                });
            DisplayChannelSet {
                view,
                channels: sel.channels,
                total: sel.total,
                capped: sel.capped,
                is_preset: true,
            }
        }
        ChannelView::Custom => {
            let mut ordered: Vec<&ChannelDescriptor> = Vec::new();
            for key in primary_key
                .into_iter()
                .chain(pinned.iter().map(String::as_str))
            {
                if ordered.iter().any(|c| c.key == key) {
                    continue;
                }
                if let Some(d) = channels.iter().find(|c| c.key == key) {
                    ordered.push(d);
                }
            }
            let total = ordered.len();
            ordered.truncate(cap);
            DisplayChannelSet {
                view,
                capped: total > ordered.len(),
                total,
                channels: ordered,
                is_preset: false,
            }
        }
    }
}

/// True when the channel can exist in the given mode.
pub fn availability_matches(a: ChannelAvailability, mode: ResultMode) -> bool {
    matches!(
        (a, mode),
        (ChannelAvailability::Both, _)
            | (ChannelAvailability::Steady, ResultMode::Steady)
            | (ChannelAvailability::Transient, ResultMode::Transient)
    )
}
