//! Ports of `channelViews.test.ts` (registry, availability, preset channels,
//! display sets; the aggregate chart/rows halves are not ported with the code)
//! and `channelExplorer.test.ts`.
mod common;

use common::channel_fixture::{config, steady, transient};
use openflume_app::state::channel_explorer::*;
use openflume_app::state::channel_views::*;
use openflume_app::state::channels::*;
use openflume_app::state::units::{QuantityKind, UnitPreferences, si_preset};

fn ids(ps: &[&ChannelViewPreset]) -> Vec<&'static str> {
    ps.iter().map(|p| p.id.as_str()).collect()
}

#[test]
fn registry_is_fixed_in_canonical_order_with_unique_ids() {
    let all: Vec<&str> = CHANNEL_VIEW_PRESETS.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(
        all,
        [
            "node-pressure",
            "node-solid-temperature",
            "branch-mdot",
            "conductor-heat-rate",
            "node-density",
            "branch-flow",
            "branch-compressible",
            "node-energy",
            "node-transport",
            "conductor-heat-flux",
            "conductor-heat-transfer-coeff",
            "node-gas-volume",
            "dimensionless-fractions",
        ]
    );
    let uniq: std::collections::HashSet<_> = all.iter().collect();
    assert_eq!(uniq.len(), 13);
}

#[test]
fn lookup_mode_and_single_axis_declarations() {
    assert_eq!(
        channel_view_preset(ChannelViewPresetId::BranchMdot)
            .unwrap()
            .label,
        "Branch mass flow"
    );
    let gas = channel_view_preset(ChannelViewPresetId::NodeGasVolume).unwrap();
    assert_eq!(gas.mode, Some(ResultMode::Transient));
    for p in CHANNEL_VIEW_PRESETS
        .iter()
        .filter(|p| p.id != ChannelViewPresetId::NodeGasVolume)
    {
        assert_eq!(p.mode, None, "{}", p.id.as_str());
    }
    let mixed: Vec<&str> = CHANNEL_VIEW_PRESETS
        .iter()
        .filter(|p| !p.single_axis)
        .map(|p| p.id.as_str())
        .collect();
    assert_eq!(
        mixed,
        ["branch-flow", "branch-compressible", "node-transport"]
    );
}

#[test]
fn steady_presets_follow_the_inventory_in_registry_order() {
    let inv = list_channels(&config(), Some(&steady()));
    let got = ids(&presets_for_inventory(&inv, ResultMode::Steady));
    assert_eq!(
        got,
        [
            "node-pressure",
            "node-solid-temperature",
            "branch-mdot",
            "conductor-heat-rate",
            "node-density",
            "branch-flow",
            "branch-compressible",
            "node-energy",
            "node-transport",
            "conductor-heat-flux",
            "conductor-heat-transfer-coeff",
            "dimensionless-fractions",
        ]
    );
}

#[test]
fn transient_adds_the_transient_only_preset() {
    let inv = list_channels(&config(), Some(&transient()));
    let got = ids(&presets_for_inventory(&inv, ResultMode::Transient));
    assert!(got.contains(&"node-gas-volume"));
    assert!(got.contains(&"dimensionless-fractions"));
    // gas volume is not offered for a steady mode even if the inventory had it
    assert!(!ids(&presets_for_inventory(&inv, ResultMode::Steady)).contains(&"node-gas-volume"));
}

#[test]
fn sparse_and_empty_inventories_exclude_empty_presets() {
    assert!(presets_for_inventory(&[], ResultMode::Steady).is_empty());
    let inv = list_channels(&config(), Some(&steady()));
    let only_p: Vec<ChannelDescriptor> = inv
        .iter()
        .filter(|c| c.channel.field == ChannelField::Pressure)
        .cloned()
        .collect();
    assert_eq!(
        ids(&presets_for_inventory(&only_p, ResultMode::Steady)),
        ["node-pressure"]
    );
}

#[test]
fn default_preset_prefers_pressure_then_temperature_then_first() {
    let inv = list_channels(&config(), Some(&steady()));
    let all = presets_for_inventory(&inv, ResultMode::Steady);
    assert_eq!(
        default_preset(&all).unwrap().id,
        ChannelViewPresetId::NodePressure
    );
    let no_p: Vec<&ChannelViewPreset> = all
        .iter()
        .copied()
        .filter(|p| p.id != ChannelViewPresetId::NodePressure)
        .collect();
    assert_eq!(
        default_preset(&no_p).unwrap().id,
        ChannelViewPresetId::NodeSolidTemperature
    );
    let rest: Vec<&ChannelViewPreset> = no_p
        .iter()
        .copied()
        .filter(|p| p.id != ChannelViewPresetId::NodeSolidTemperature)
        .collect();
    assert_eq!(
        default_preset(&rest).unwrap().id,
        ChannelViewPresetId::BranchMdot
    );
    assert!(default_preset(&[]).is_none());
}

#[test]
fn preset_channels_match_in_inventory_order() {
    let inv = list_channels(&config(), Some(&steady()));
    let pick = |id| {
        let p = channel_view_preset(id).unwrap();
        preset_channels(&inv, p, AGGREGATE_SERIES_CAP)
            .channels
            .iter()
            .map(|c| format!("{}:{}", c.channel.id, c.channel.field.as_str()))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        pick(ChannelViewPresetId::NodePressure),
        ["n1:pressure", "n2:pressure"]
    );
    assert_eq!(
        pick(ChannelViewPresetId::NodeSolidTemperature),
        ["n1:temperature", "n2:temperature", "s1:temperature"]
    );
    assert_eq!(
        pick(ChannelViewPresetId::BranchFlow),
        ["b1:dP", "b1:velocity", "b1:reynolds"]
    );
    assert_eq!(
        pick(ChannelViewPresetId::NodeEnergy),
        ["n2:enthalpy", "n2:internalEnergy"]
    );
    assert_eq!(
        pick(ChannelViewPresetId::DimensionlessFractions),
        ["n2:quality"]
    );
    assert_eq!(
        pick(ChannelViewPresetId::ConductorHeatFlux),
        ["c1:heatFlux"]
    );
}

#[test]
fn preset_counts_and_caps() {
    let inv = list_channels(&config(), Some(&steady()));
    let p = channel_view_preset(ChannelViewPresetId::NodeSolidTemperature).unwrap();
    let sel = preset_channels(&inv, p, 2);
    assert_eq!((sel.channels.len(), sel.total, sel.capped), (2, 3, true));
    let sel = preset_channels(&inv, p, 0);
    assert_eq!((sel.channels.len(), sel.total, sel.capped), (0, 3, true));
    let sel = preset_channels(&inv, p, 3);
    assert!(!sel.capped);
}

#[test]
fn fractions_group_only_admits_plain_dimensionless_channels() {
    let inv = list_channels(&config(), Some(&transient()));
    let p = channel_view_preset(ChannelViewPresetId::DimensionlessFractions).unwrap();
    let sel = preset_channels(&inv, p, 100);
    assert!(
        sel.channels
            .iter()
            .all(|c| c.quantity == QuantityKind::Dimensionless)
    );
    let fields: Vec<_> = sel
        .channels
        .iter()
        .map(|c| c.channel.field.as_str())
        .collect();
    assert_eq!(fields, ["quality", "fluidFront", "fWet"]);
    // enthalpy is specific energy, never in the fractions axis
    assert!(!fields.contains(&"enthalpy"));
}

#[test]
fn display_set_for_presets_and_custom_views() {
    let inv = list_channels(&config(), Some(&steady()));
    let n1p = channel_key(&ChannelId::new(
        ChannelEntity::Node,
        "n1",
        ChannelField::Pressure,
    ));
    let n2p = channel_key(&ChannelId::new(
        ChannelEntity::Node,
        "n2",
        ChannelField::Pressure,
    ));
    let preset = display_channel_set(
        ChannelView::Preset(ChannelViewPresetId::NodePressure),
        &inv,
        &[],
        None,
        40,
    );
    assert!(preset.is_preset);
    assert_eq!(preset.channels.len(), 2);
    let custom = display_channel_set(
        ChannelView::Custom,
        &inv,
        &[n2p.clone(), n1p.clone(), "stale".into(), n2p.clone()],
        Some(&n1p),
        40,
    );
    assert!(!custom.is_preset);
    assert_eq!(
        custom
            .channels
            .iter()
            .map(|c| c.key.clone())
            .collect::<Vec<_>>(),
        [n1p.clone(), n2p.clone()]
    );
    let no_primary = display_channel_set(
        ChannelView::Custom,
        &inv,
        &[n2p.clone(), n1p.clone()],
        None,
        40,
    );
    assert_eq!(no_primary.channels[0].key, n2p);
    assert!(
        display_channel_set(ChannelView::Custom, &inv, &[], None, 40)
            .channels
            .is_empty()
    );
    let capped = display_channel_set(ChannelView::Custom, &inv, &[n2p, n1p], None, 1);
    assert_eq!(
        (capped.channels.len(), capped.total, capped.capped),
        (1, 2, true)
    );
}

// ── channelExplorer ─────────────────────────────────────────────────────

fn kpa() -> UnitPreferences {
    let mut p = si_preset();
    p.set(QuantityKind::Pressure, "kPa");
    p
}

#[test]
fn formats_values_in_preferred_units() {
    assert_eq!(
        format_channel_value(200000.0, QuantityKind::Pressure, Some(&kpa()), 4),
        "200 kPa"
    );
    // specific energy auto-scales in SI
    assert_eq!(
        format_channel_value(100000.0, QuantityKind::SpecificEnergy, None, 4),
        "100 kJ/kg"
    );
}

#[test]
fn formats_deltas_with_sign_and_clamps_noise_to_plus_zero() {
    let p = kpa();
    assert_eq!(
        format_channel_delta(201000.0, 200000.0, QuantityKind::Pressure, Some(&p), 4),
        "+1 kPa"
    );
    assert_eq!(
        format_channel_delta(200000.0, 201000.0, QuantityKind::Pressure, Some(&p), 4),
        "-1 kPa"
    );
    let mut k = si_preset();
    k.set(QuantityKind::Temperature, "K");
    assert_eq!(
        format_channel_delta(
            300.0,
            300.00000000000006,
            QuantityKind::Temperature,
            Some(&k),
            4
        ),
        "+0 K"
    );
}

#[test]
fn search_matches_label_id_field_and_entity_kind() {
    let inv = list_channels(&config(), Some(&transient()));
    let pipe = inv.iter().find(|c| c.channel.id == "b1").unwrap();
    for q in ["main pipe", "B1", "mdot", "mass flow", "branch", ""] {
        assert!(matches_query(pipe, q), "{q}");
    }
    assert!(!matches_query(pipe, "zzz"));
}
