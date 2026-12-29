//! Result channels: inventory, keys, resolution, filtering, defaults.
mod common;

use common::channel_fixture::{config, steady, steady_json, transient, transient_json};
use openflume_app::state::channels::*;
use openflume_app::state::selection::Selection;
use openflume_app::state::solve::SolveOutput;
use openflume_app::state::units::QuantityKind;
use serde_json::json;

fn keys(list: &[ChannelDescriptor]) -> Vec<String> {
    list.iter()
        .map(|c| {
            format!(
                "{}:{}:{}",
                c.channel.entity.as_str(),
                c.channel.id,
                c.channel.field.as_str()
            )
        })
        .collect()
}
fn cid(e: ChannelEntity, id: &str, f: ChannelField) -> ChannelId {
    ChannelId::new(e, id, f)
}
fn steady_with(f: impl FnOnce(&mut serde_json::Value)) -> SolveOutput {
    let mut v = steady_json();
    f(&mut v);
    SolveOutput::Steady(Box::new(serde_json::from_value(v).unwrap()))
}
fn transient_with(f: impl FnOnce(&mut serde_json::Value)) -> SolveOutput {
    let mut v = transient_json();
    f(&mut v);
    SolveOutput::Transient(Box::new(serde_json::from_value(v).unwrap()))
}

// ── listChannels ────────────────────────────────────────────────────────

#[test]
fn full_steady_inventory_in_deterministic_config_order() {
    let list = list_channels(&config(), Some(&steady()));
    let expect: Vec<&str> = vec![
        "node:n1:pressure",
        "node:n1:temperature",
        "node:n1:density",
        "node:n2:pressure",
        "node:n2:temperature",
        "node:n2:density",
        "node:n2:enthalpy",
        "node:n2:internalEnergy",
        "node:n2:entropy",
        "node:n2:specificHeat",
        "node:n2:viscosity",
        "node:n2:thermalConductivity",
        "node:n2:speedOfSound",
        "node:n2:quality",
        "branch:b1:mdot",
        "branch:b1:dP",
        "branch:b1:velocity",
        "branch:b1:volumetricFlow",
        "branch:b1:massFlux",
        "branch:b1:dynamicPressure",
        "branch:b1:reynolds",
        "branch:b1:mach",
        "solidNode:s1:temperature",
        "conductor:c1:heatRate",
        "conductor:c1:heatFlux",
        "conductor:c1:heatTransferCoeff",
    ];
    assert_eq!(keys(&list), expect);
}

#[test]
fn full_transient_inventory_includes_optional_and_side_table_channels() {
    let list = list_channels(&config(), Some(&transient()));
    let k = keys(&list);
    for want in [
        "node:n1:gasVolume",
        "node:n1:enthalpy",
        "node:n1:viscosity",
        "node:n2:quality",
        "node:n2:fluidFront",
        "conductor:c1:fWet",
        "conductor:c1:heatFlux",
        "branch:b1:velocity",
    ] {
        assert!(k.contains(&want.to_string()), "missing {want}: {k:?}");
    }
    assert!(!k.contains(&"node:n1:quality".to_string()));
    // n1 minimal fields come first in canonical order.
    assert_eq!(
        &k[..3],
        ["node:n1:pressure", "node:n1:temperature", "node:n1:density"]
    );
}

#[test]
fn transient_only_channels_are_excluded_from_a_steady_inventory() {
    let k = keys(&list_channels(&config(), Some(&steady())));
    assert!(
        !k.iter().any(|c| c.ends_with(":gasVolume")
            || c.ends_with(":fluidFront")
            || c.ends_with(":fWet"))
    );
}

#[test]
fn absent_optionals_are_skipped() {
    let minimal = steady_with(|v| {
        v["nodes"] = json!({ "n1": { "pressure": 1, "temperature": 2, "density": 3 }, "n2": { "pressure": 1, "temperature": 2, "density": 3 } });
        v["branches"] = json!({ "b1": { "mdot": 1, "velocity": 1, "dP": 1, "reynolds": 1 } });
        v["conductors"] = json!({ "c1": { "heatRate": 1 } });
    });
    let k = keys(&list_channels(&config(), Some(&minimal)));
    for gone in [
        "enthalpy",
        "quality",
        "mach",
        "massFlux",
        "heatTransferCoeff",
        "heatFlux",
    ] {
        assert!(
            !k.iter().any(|c| c.ends_with(&format!(":{gone}"))),
            "{gone} present"
        );
    }
}

#[test]
fn no_result_is_an_empty_inventory() {
    assert!(list_channels(&config(), None).is_empty());
}

#[test]
fn empty_transient_arrays_are_not_channels() {
    let r = transient_with(|v| v["nodes"]["n2"]["quality"] = json!([]));
    let k = keys(&list_channels(&config(), Some(&r)));
    assert!(!k.contains(&"node:n2:quality".to_string()));
}

#[test]
fn labels_fall_back_to_ids_and_extra_result_elements_follow_config_ones() {
    let r = steady_with(|v| {
        v["nodes"]["zz"] = json!({ "pressure": 1, "temperature": 2, "density": 3 });
        v["nodes"]["aa"] = json!({ "pressure": 1, "temperature": 2, "density": 3 });
    });
    let list = list_channels(&config(), Some(&r));
    let n1 = list.iter().find(|c| c.channel.id == "n1").unwrap();
    assert_eq!(n1.element_label, "Feed Tank");
    assert_eq!(n1.label, "Feed Tank · Pressure");
    let n2 = list.iter().find(|c| c.channel.id == "n2").unwrap();
    assert_eq!(n2.element_label, "n2");
    // extras sorted by id, after every config-ordered element of their entity… and
    // after the whole config-ordered set.
    let ids: Vec<&str> = list.iter().map(|c| c.channel.id.as_str()).collect();
    let pos = |id: &str| ids.iter().position(|x| *x == id).unwrap();
    assert!(pos("aa") > pos("c1") && pos("zz") > pos("aa"));
}

#[test]
fn descriptors_report_quantity_availability_and_sign() {
    let list = list_channels(&config(), Some(&steady()));
    let get = |k: &str| list.iter().find(|c| c.key == k).unwrap();
    let mdot = get(&channel_key(&cid(
        ChannelEntity::Branch,
        "b1",
        ChannelField::Mdot,
    )));
    assert_eq!(mdot.quantity, QuantityKind::MassFlow);
    assert!(mdot.signed);
    assert_eq!(mdot.availability, ChannelAvailability::Both);
    let re = get(&channel_key(&cid(
        ChannelEntity::Branch,
        "b1",
        ChannelField::Reynolds,
    )));
    assert!(!re.signed);
    assert_eq!(re.quantity, QuantityKind::Dimensionless);
    let h = get(&channel_key(&cid(
        ChannelEntity::Node,
        "n2",
        ChannelField::Enthalpy,
    )));
    assert_eq!(h.quantity, QuantityKind::SpecificEnergy);
    let t = list_channels(&config(), Some(&transient()));
    let gv = t
        .iter()
        .find(|c| c.channel.field == ChannelField::GasVolume)
        .unwrap();
    assert_eq!(gv.availability, ChannelAvailability::Transient);
    assert_eq!(gv.quantity, QuantityKind::Volume);
}

#[test]
fn list_channel_fields_merges_shared_fields() {
    let fields = list_channel_fields();
    let names: Vec<&str> = fields.iter().map(|f| f.field.as_str()).collect();
    let uniq: std::collections::HashSet<_> = names.iter().collect();
    assert_eq!(names.len(), uniq.len());
    let temp = fields
        .iter()
        .find(|f| f.field == ChannelField::Temperature)
        .unwrap();
    assert_eq!(
        temp.entities,
        [ChannelEntity::Node, ChannelEntity::SolidNode]
    );
    assert_eq!(channel_field_info("mdot").unwrap().label, "Mass flow");
    assert!(channel_field_info("nope").is_none());
    let desc = list_channels(&config(), Some(&steady()));
    for d in &desc {
        let info = channel_field_info(d.channel.field.as_str()).unwrap();
        assert_eq!(
            (info.quantity, info.signed, info.availability),
            (d.quantity, d.signed, d.availability)
        );
    }
}

// ── keys ────────────────────────────────────────────────────────────────

#[test]
fn keys_round_trip_arbitrary_ids() {
    for id in [
        "n1",
        "",
        "a.b",
        "has space",
        "ünïcode ✓",
        "x/y+z=",
        "💧",
        "a\"b\\c",
        "ch1.fake",
    ] {
        let c = cid(ChannelEntity::Node, id, ChannelField::Pressure);
        assert_eq!(parse_channel_key(&channel_key(&c)), Some(c));
    }
}

#[test]
fn every_listed_channel_round_trips() {
    for r in [steady(), transient()] {
        for d in list_channels(&config(), Some(&r)) {
            assert_eq!(parse_channel_key(&d.key), Some(d.channel.clone()));
            assert_eq!(d.key, channel_key(&d.channel));
        }
    }
}

#[test]
fn keys_are_url_safe_and_versioned() {
    let k = channel_key(&cid(
        ChannelEntity::Conductor,
        "ü?&=/ ",
        ChannelField::HeatRate,
    ));
    assert!(k.starts_with("ch1."));
    assert!(
        k[4..]
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    );
}

#[test]
fn the_key_format_is_compatible_with_the_typescript_app() {
    // base64url of ["node","n1","pressure"]
    assert_eq!(
        channel_key(&cid(ChannelEntity::Node, "n1", ChannelField::Pressure)),
        "ch1.WyJub2RlIiwibjEiLCJwcmVzc3VyZSJd"
    );
}

#[test]
fn malformed_keys_are_none() {
    for bad in [
        "",
        "ch1.",
        "ch2.abc",
        "ch1.!!!",
        "ch1.a",
        "nonsense",
        "ch1.WyJub2RlIiwibjEiXQ",
        &format!("ch1.{}", "A".repeat(3)),
    ] {
        assert_eq!(parse_channel_key(bad), None, "{bad}");
    }
    // wrong field for the entity
    let wrong = format!("ch1.{}", {
        let payload = json!(["branch", "b1", "pressure"]).to_string();
        // encode through the public API's inverse: build a valid node key and swap
        let _ = payload;
        "WyJicmFuY2giLCJiMSIsInByZXNzdXJlIl0"
    });
    assert_eq!(parse_channel_key(&wrong), None);
    // unknown entity
    assert_eq!(parse_channel_key("ch1.WyJ4IiwiYSIsInByZXNzdXJlIl0"), None);
}

// ── resolveChannel ──────────────────────────────────────────────────────

#[test]
fn resolves_steady_scalars_including_optional_quality() {
    let r = steady();
    let at = |e, id, f| resolve_channel(Some(&r), &cid(e, id, f));
    assert_eq!(
        at(ChannelEntity::Node, "n1", ChannelField::Pressure),
        Some(ChannelData::Scalar(101325.0))
    );
    assert_eq!(
        at(ChannelEntity::Node, "n2", ChannelField::Quality),
        Some(ChannelData::Scalar(0.5))
    );
    assert_eq!(at(ChannelEntity::Node, "n1", ChannelField::Quality), None);
    assert_eq!(
        at(ChannelEntity::Conductor, "c1", ChannelField::HeatFlux),
        Some(ChannelData::Scalar(84.0))
    );
}

#[test]
fn resolves_transient_series_including_side_tables() {
    let r = transient();
    let s = resolve_channel(
        Some(&r),
        &cid(ChannelEntity::Node, "n1", ChannelField::Pressure),
    )
    .unwrap();
    assert_eq!(
        s,
        ChannelData::Series {
            times: vec![0.0, 0.5, 1.0],
            values: vec![101325.0, 101300.0, 101250.0]
        }
    );
    let f = resolve_channel(
        Some(&r),
        &cid(ChannelEntity::Node, "n2", ChannelField::FluidFront),
    )
    .unwrap();
    assert_eq!(
        f,
        ChannelData::Series {
            times: vec![0.0, 0.5, 1.0],
            values: vec![0.0, 0.4, 0.8]
        }
    );
    let w = resolve_channel(
        Some(&r),
        &cid(ChannelEntity::Conductor, "c1", ChannelField::FWet),
    )
    .unwrap();
    assert_eq!(
        w,
        ChannelData::Series {
            times: vec![0.0, 0.5, 1.0],
            values: vec![0.0, 0.5, 1.0]
        }
    );
}

#[test]
fn mismatched_series_are_truncated_to_the_aligned_length() {
    let r = transient_with(|v| v["nodes"]["n1"]["pressure"] = json!([1, 2]));
    let ChannelData::Series { times, values } = resolve_channel(
        Some(&r),
        &cid(ChannelEntity::Node, "n1", ChannelField::Pressure),
    )
    .unwrap() else {
        panic!()
    };
    assert_eq!((times, values), (vec![0.0, 0.5], vec![1.0, 2.0]));
}

#[test]
fn pairs_with_a_non_finite_member_are_dropped() {
    let mut r = match transient() {
        SolveOutput::Transient(t) => *t,
        _ => unreachable!(),
    };
    r.times[1] = f64::NAN;
    r.nodes.get_mut("n1").unwrap().pressure[2] = f64::INFINITY;
    let out = SolveOutput::Transient(Box::new(r));
    let ChannelData::Series { times, values } = resolve_channel(
        Some(&out),
        &cid(ChannelEntity::Node, "n1", ChannelField::Pressure),
    )
    .unwrap() else {
        panic!()
    };
    assert_eq!((times, values), (vec![0.0], vec![101325.0]));
}

#[test]
fn present_but_empty_series_resolve_to_an_empty_series_and_absent_ones_to_none() {
    let r = transient_with(|v| v["nodes"]["n2"]["quality"] = json!([]));
    assert_eq!(
        resolve_channel(
            Some(&r),
            &cid(ChannelEntity::Node, "n2", ChannelField::Quality)
        ),
        Some(ChannelData::Series {
            times: vec![],
            values: vec![]
        })
    );
    assert_eq!(
        resolve_channel(
            Some(&r),
            &cid(ChannelEntity::Node, "n1", ChannelField::Quality)
        ),
        None
    );
    assert_eq!(
        resolve_channel(
            Some(&r),
            &cid(ChannelEntity::Node, "ghost", ChannelField::Pressure)
        ),
        None
    );
    // wrong mode
    assert_eq!(
        resolve_channel(
            Some(&steady()),
            &cid(ChannelEntity::Node, "n1", ChannelField::GasVolume)
        ),
        None
    );
    assert_eq!(
        resolve_channel(
            None,
            &cid(ChannelEntity::Node, "n1", ChannelField::Pressure)
        ),
        None
    );
    // non-finite scalar
    let mut s = match steady() {
        SolveOutput::Steady(s) => *s,
        _ => unreachable!(),
    };
    s.nodes.get_mut("n1").unwrap().pressure = f64::NAN;
    assert_eq!(
        resolve_channel(
            Some(&SolveOutput::Steady(Box::new(s))),
            &cid(ChannelEntity::Node, "n1", ChannelField::Pressure)
        ),
        None
    );
}

#[test]
fn resolve_at_selects_last_sample_and_clamps() {
    let r = transient();
    let p = cid(ChannelEntity::Node, "n1", ChannelField::Pressure);
    assert_eq!(resolve_channel_at(Some(&r), &p, None), Some(101250.0));
    assert_eq!(resolve_channel_at(Some(&r), &p, Some(0)), Some(101325.0));
    assert_eq!(resolve_channel_at(Some(&r), &p, Some(1)), Some(101300.0));
    assert_eq!(resolve_channel_at(Some(&r), &p, Some(99)), Some(101250.0));
}

#[test]
fn resolve_at_indexes_the_raw_aligned_series_and_rejects_non_finite_samples() {
    let r = transient_with(|v| v["nodes"]["n1"]["pressure"] = json!([1, 2]));
    let p = cid(ChannelEntity::Node, "n1", ChannelField::Pressure);
    assert_eq!(resolve_channel_at(Some(&r), &p, None), Some(2.0));
    assert_eq!(resolve_channel_at(Some(&r), &p, Some(7)), Some(2.0));
    let empty = transient_with(|v| v["nodes"]["n2"]["quality"] = json!([]));
    assert_eq!(
        resolve_channel_at(
            Some(&empty),
            &cid(ChannelEntity::Node, "n2", ChannelField::Quality),
            None
        ),
        None
    );
    let mut t = match transient() {
        SolveOutput::Transient(t) => *t,
        _ => unreachable!(),
    };
    t.nodes.get_mut("n1").unwrap().pressure[1] = f64::NAN;
    let out = SolveOutput::Transient(Box::new(t));
    assert_eq!(resolve_channel_at(Some(&out), &p, Some(1)), None);
    assert_eq!(resolve_channel_at(Some(&out), &p, Some(0)), Some(101325.0));
}

#[test]
fn steady_scalars_ignore_the_time_index() {
    let r = steady();
    let p = cid(ChannelEntity::Node, "n1", ChannelField::Pressure);
    assert_eq!(resolve_channel_at(Some(&r), &p, Some(5)), Some(101325.0));
    assert_eq!(resolve_channel_at(Some(&r), &p, None), Some(101325.0));
}

// ── filter / group / defaults / selection ───────────────────────────────

#[test]
fn filters_are_and_across_criteria_or_within() {
    let list = list_channels(&config(), Some(&steady()));
    let f = ChannelFilter {
        entity: Some(vec![ChannelEntity::Node, ChannelEntity::Branch]),
        quantity: Some(vec![QuantityKind::Pressure]),
        ..Default::default()
    };
    let got: Vec<_> = filter_channels(&list, &f)
        .iter()
        .map(|c| c.channel.field.as_str())
        .collect();
    assert_eq!(got, ["pressure", "pressure", "dP", "dynamicPressure"]);
    let signed = filter_channels(
        &list,
        &ChannelFilter {
            signed: Some(true),
            ..Default::default()
        },
    );
    assert!(signed.iter().all(|c| c.signed) && !signed.is_empty());
    let id = filter_channels(
        &list,
        &ChannelFilter {
            id: Some(vec!["s1".into()]),
            ..Default::default()
        },
    );
    assert_eq!(id.len(), 1);
    let fld = filter_channels(
        &list,
        &ChannelFilter {
            field: Some(vec![ChannelField::Mdot]),
            ..Default::default()
        },
    );
    assert_eq!(fld.len(), 1);
    let t = list_channels(&config(), Some(&transient()));
    let only = filter_channels(
        &t,
        &ChannelFilter {
            availability: Some(vec![ChannelAvailability::Transient]),
            ..Default::default()
        },
    );
    assert!(
        only.iter()
            .all(|c| c.availability == ChannelAvailability::Transient)
            && !only.is_empty()
    );
    let steady_only = filter_channels(
        &list,
        &ChannelFilter {
            availability: Some(vec![ChannelAvailability::Transient]),
            ..Default::default()
        },
    );
    assert!(steady_only.is_empty());
}

#[test]
fn groups_by_quantity_in_first_appearance_order() {
    let list = list_channels(&config(), Some(&steady()));
    let groups = group_channels_by_quantity(&list);
    let order: Vec<QuantityKind> = groups.iter().map(|g| g.quantity).collect();
    assert_eq!(
        &order[..3],
        [
            QuantityKind::Pressure,
            QuantityKind::Temperature,
            QuantityKind::Density
        ]
    );
    assert_eq!(groups[0].channels.len(), 4); // 2 node pressures + dP + dynamic pressure
    let total: usize = groups.iter().map(|g| g.channels.len()).sum();
    assert_eq!(total, list.len());
}

#[test]
fn defaults_are_the_first_eight_in_order() {
    let list = list_channels(&config(), Some(&steady()));
    let d = default_channels(&list, None, None);
    assert_eq!(d.len(), DEFAULT_CHANNEL_LIMIT);
    assert_eq!(d[0].key, list[0].key);
    assert_eq!(default_channels(&list, None, Some(3)).len(), 3);
    assert!(default_channels(&list, None, Some(0)).is_empty());
    assert_eq!(default_channels(&list, None, Some(1000)).len(), list.len());
}

#[test]
fn defaults_prioritise_the_selected_element() {
    let list = list_channels(&config(), Some(&steady()));
    let d = default_channels(&list, Some(&Selection::Branch("b1".into())), Some(4));
    let names: Vec<_> = d.iter().map(|c| c.channel.field.as_str()).collect();
    assert_eq!(names, ["mdot", "dP", "velocity", "volumetricFlow"]);
    for s in [
        Selection::None,
        Selection::Group("g".into()),
        Selection::Node("ghost".into()),
    ] {
        let d = default_channels(&list, Some(&s), Some(3));
        assert_eq!(d[0].key, list[0].key);
    }
}

#[test]
fn selection_and_primary_channels() {
    assert_eq!(
        selection_for_channel(&cid(ChannelEntity::Conductor, "c1", ChannelField::HeatRate)),
        Selection::Conductor("c1".into())
    );
    let list = list_channels(&config(), Some(&steady()));
    let p =
        |s: Selection| primary_channel_for_selection(&list, &s).map(|c| c.channel.field.as_str());
    assert_eq!(p(Selection::Node("n2".into())), Some("pressure"));
    assert_eq!(p(Selection::Branch("b1".into())), Some("mdot"));
    assert_eq!(p(Selection::SolidNode("s1".into())), Some("temperature"));
    assert_eq!(p(Selection::Conductor("c1".into())), Some("heatRate"));
    assert_eq!(p(Selection::None), None);
    assert_eq!(p(Selection::Node("ghost".into())), None);
    // primary absent → first channel of the element
    let no_p = list
        .iter()
        .filter(|c| c.channel.field != ChannelField::Pressure)
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(
        primary_channel_for_selection(&no_p, &Selection::Node("n2".into()))
            .unwrap()
            .channel
            .field,
        ChannelField::Temperature
    );
}

#[test]
fn capillary_fill_and_wetness_come_from_the_side_table() {
    let r = steady_with(|v| {
        v["capillary"] = json!({
            "branches": { "b1": { "fill": 0.25, "status": "filling", "fillEnd": "from" } },
            "nodes": { "n2": { "wet": true } },
            "events": []
        });
    });
    let list = list_channels(&config(), Some(&r));
    let k = keys(&list);
    assert!(
        k.contains(&"branch:b1:capillaryFill".to_string())
            && k.contains(&"node:n2:capillaryWet".to_string())
    );
    assert_eq!(
        resolve_channel(
            Some(&r),
            &cid(ChannelEntity::Branch, "b1", ChannelField::CapillaryFill)
        ),
        Some(ChannelData::Scalar(0.25))
    );
    assert_eq!(
        resolve_channel(
            Some(&r),
            &cid(ChannelEntity::Node, "n2", ChannelField::CapillaryWet)
        ),
        Some(ChannelData::Scalar(1.0))
    );
    let t = transient_with(|v| {
        v["capillary"] = json!({
            "branches": { "b1": { "fill": [0, 0.5, 1], "status": ["dry", "filling", "full"], "fillEnd": [null, "from", "from"] } },
            "nodes": { "n2": { "wet": [false, false, true] } },
            "events": []
        });
    });
    assert_eq!(
        resolve_channel(
            Some(&t),
            &cid(ChannelEntity::Node, "n2", ChannelField::CapillaryWet)
        ),
        Some(ChannelData::Series {
            times: vec![0.0, 0.5, 1.0],
            values: vec![0.0, 0.0, 1.0]
        })
    );
}

/// The inventory memo lists a run once, and again only when the config or
/// the result it was listed from is replaced.
#[test]
fn the_inventory_memo_relists_only_for_a_new_config_or_result() {
    use std::sync::Arc;
    let cfg = Arc::new(config());
    let result = Arc::new(steady());
    let mut memo = InventoryMemo::default();
    let first = memo.get(&cfg, &result);
    assert_eq!(&first[..], &list_channels(&cfg, Some(&result))[..]);
    assert!(Arc::ptr_eq(&first, &memo.get(&cfg, &result)), "reused");
    let other = Arc::new(transient());
    let second = memo.get(&cfg, &other);
    assert!(!Arc::ptr_eq(&first, &second));
    assert_eq!(&second[..], &list_channels(&cfg, Some(&other))[..]);
    let cfg2 = Arc::new(config());
    assert!(
        !Arc::ptr_eq(&second, &memo.get(&cfg2, &other)),
        "a new config relists"
    );
}

// ── mixture composition ─────────────────────────────────────────────────

fn with_composition(v: &mut serde_json::Value) {
    let n2 = &mut v["nodes"]["n2"];
    n2["massFractions"] = json!({ "he": 0.25, "n2": 0.75 });
    n2["moleFractions"] = json!({ "he": 0.7, "n2": 0.3 });
    n2["partialPressures"] = json!({ "he": 7.0e5, "n2": 3.0e5 });
    n2["condensateFractions"] = json!({ "he": 0.0, "n2": 0.0 });
}

fn comp(id: &str, f: ChannelField, c: &str) -> ChannelId {
    ChannelId::of_component(ChannelEntity::Node, id, f, c)
}

const COMPOSITION: [ChannelField; 4] = [
    ChannelField::MassFraction,
    ChannelField::MoleFraction,
    ChannelField::PartialPressure,
    ChannelField::CondensateFraction,
];

/// A mixture node lists one channel per composition field and component,
/// after its other fields; a pure node lists none.
#[test]
fn a_mixture_node_lists_its_composition_per_component() {
    let r = steady_with(with_composition);
    let list = list_channels(&config(), Some(&r));
    let n2: Vec<&ChannelDescriptor> = list.iter().filter(|d| d.channel.id == "n2").collect();
    let composition: Vec<(&str, Option<&str>)> = n2
        .iter()
        .filter(|d| d.channel.field.is_composition())
        .map(|d| (d.channel.field.as_str(), d.channel.component.as_deref()))
        .collect();
    assert_eq!(
        composition,
        [
            ("massFraction", Some("he")),
            ("massFraction", Some("n2")),
            ("moleFraction", Some("he")),
            ("moleFraction", Some("n2")),
            ("partialPressure", Some("he")),
            ("partialPressure", Some("n2")),
            ("condensateFraction", Some("he")),
            ("condensateFraction", Some("n2")),
        ]
    );
    assert!(
        n2.iter()
            .rev()
            .take(8)
            .all(|d| d.channel.field.is_composition()),
        "composition follows the node's other fields"
    );
    assert!(
        !list
            .iter()
            .any(|d| d.channel.id == "n1" && d.channel.field.is_composition()),
        "a pure node has no composition channels"
    );
    let pp = n2
        .iter()
        .find(|d| d.channel == comp("n2", ChannelField::PartialPressure, "he"))
        .unwrap();
    assert_eq!(pp.label, "n2 · Partial pressure (he)");
    assert_eq!(pp.channel.label(), "Partial pressure (he)");
    assert_eq!(pp.channel.field_name(), "partialPressure[he]");
    assert_eq!(pp.quantity, QuantityKind::Pressure);
    assert_eq!(pp.availability, ChannelAvailability::Both);
    assert!(!pp.signed);
    for f in [
        ChannelField::MassFraction,
        ChannelField::MoleFraction,
        ChannelField::CondensateFraction,
    ] {
        let d = n2
            .iter()
            .find(|d| d.channel == comp("n2", f, "n2"))
            .unwrap();
        assert_eq!(d.quantity, QuantityKind::Dimensionless, "{f:?}");
    }
    let labels: Vec<&str> = n2
        .iter()
        .filter(|d| d.channel.component.as_deref() == Some("he"))
        .map(|d| d.label.as_str())
        .collect();
    assert_eq!(
        labels,
        [
            "n2 · Mass fraction (he)",
            "n2 · Mole fraction (he)",
            "n2 · Partial pressure (he)",
            "n2 · Condensate fraction (he)",
        ]
    );
}

/// The composition fields are per component, so the per-field lists (color,
/// tables) leave them out.
#[test]
fn composition_fields_are_not_per_field_quantities() {
    let fields = list_channel_fields();
    for f in COMPOSITION {
        assert!(fields.iter().all(|i| i.field != f), "{f:?}");
        assert!(field_meta(ChannelEntity::Node, f).is_some());
        assert!(field_meta(ChannelEntity::Branch, f).is_none());
    }
    assert!(!ChannelField::Pressure.is_composition());
}

#[test]
fn composition_values_come_through_steady_and_transient() {
    let r = steady_with(with_composition);
    let at = |c: ChannelId| resolve_channel(Some(&r), &c);
    assert_eq!(
        at(comp("n2", ChannelField::MassFraction, "he")),
        Some(ChannelData::Scalar(0.25))
    );
    assert_eq!(
        at(comp("n2", ChannelField::MoleFraction, "n2")),
        Some(ChannelData::Scalar(0.3))
    );
    assert_eq!(
        at(comp("n2", ChannelField::PartialPressure, "he")),
        Some(ChannelData::Scalar(7.0e5))
    );
    assert_eq!(
        at(comp("n2", ChannelField::CondensateFraction, "n2")),
        Some(ChannelData::Scalar(0.0))
    );
    // An unknown component, a pure node, a field without its component and
    // a component on a plain field name no value.
    assert_eq!(at(comp("n2", ChannelField::MassFraction, "ar")), None);
    assert_eq!(at(comp("n1", ChannelField::MassFraction, "he")), None);
    assert_eq!(
        at(cid(ChannelEntity::Node, "n2", ChannelField::MassFraction)),
        None
    );
    assert_eq!(at(comp("n2", ChannelField::Pressure, "he")), None);

    let t = transient_with(|v| {
        let n2 = &mut v["nodes"]["n2"];
        n2["massFractions"] = json!({ "he": [0.25, 0.3, 0.35] });
        n2["moleFractions"] = json!({ "he": [0.7, 0.75, 0.8] });
        n2["partialPressures"] = json!({ "he": [7.0e5, null, 8.0e5] });
        n2["condensateFractions"] = json!({ "he": [0, 0, 0] });
    });
    let k = keys(&list_channels(&config(), Some(&t)));
    for f in COMPOSITION {
        assert!(
            k.contains(&format!("node:n2:{}", f.as_str())),
            "missing {f:?}: {k:?}"
        );
    }
    assert_eq!(
        resolve_channel(Some(&t), &comp("n2", ChannelField::PartialPressure, "he")),
        Some(ChannelData::Series {
            times: vec![0.0, 1.0],
            values: vec![7.0e5, 8.0e5]
        })
    );
    assert_eq!(
        resolve_channel_at(
            Some(&t),
            &comp("n2", ChannelField::MassFraction, "he"),
            Some(1)
        ),
        Some(0.3)
    );
}

/// A composition channel's key carries its component and round-trips; a
/// composition field without one, or a component on another field, is not a
/// channel.
#[test]
fn composition_keys_round_trip_and_need_their_component() {
    for c in ["he", "", "has space", "ünïcode ✓", "a\"b"] {
        let ch = comp("n 2", ChannelField::PartialPressure, c);
        assert_eq!(parse_channel_key(&channel_key(&ch)), Some(ch));
    }
    let r = steady_with(with_composition);
    for d in list_channels(&config(), Some(&r)) {
        assert_eq!(parse_channel_key(&d.key), Some(d.channel.clone()));
    }
    // base64url of ["node","n2","massFraction","he"]
    assert_eq!(
        channel_key(&comp("n2", ChannelField::MassFraction, "he")),
        "ch1.WyJub2RlIiwibjIiLCJtYXNzRnJhY3Rpb24iLCJoZSJd"
    );
    assert_eq!(
        make_channel_id(ChannelEntity::Node, "n2", "massFraction"),
        None
    );
    assert_eq!(
        make_component_channel_id(ChannelEntity::Node, "n2", "pressure", "he"),
        None
    );
    assert_eq!(
        make_component_channel_id(ChannelEntity::Branch, "b1", "massFraction", "he"),
        None
    );
    assert_eq!(
        make_component_channel_id(ChannelEntity::Node, "n2", "massFraction", "he"),
        Some(comp("n2", ChannelField::MassFraction, "he"))
    );
}
