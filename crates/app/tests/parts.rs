//! The Parts panel catalogue and the type chip's list (`state::parts`).

use openflume_app::state::component_registry::BRANCH_COMPONENTS;
use openflume_app::state::parts::{
    PartGroup, PartKind, PlaceKind, TYPE_CHIP_SHORT_LIST, filter_parts, filter_type_choices,
    part_for_shortcut, parts_catalog, type_choices,
};

#[test]
fn every_built_in_component_is_a_part_in_exactly_one_flow_section() {
    let parts = parts_catalog(&[]);
    for def in BRANCH_COMPONENTS.iter().filter(|d| d.id != "userComponent") {
        let hits: Vec<_> = parts
            .iter()
            .filter(|p| p.kind == PartKind::Branch(def.id.to_string()))
            .collect();
        assert_eq!(hits.len(), 1, "{}", def.id);
        assert!(matches!(
            hits[0].group,
            PartGroup::PipesFittings | PartGroup::ValvesOrifices | PartGroup::PumpsTurbomachinery
        ));
    }
    // node-like parts and the three thermal ties
    for kind in [
        PlaceKind::Boundary,
        PlaceKind::Internal,
        PlaceKind::Solid,
        PlaceKind::Ambient,
        PlaceKind::Note,
    ] {
        assert!(parts.iter().any(|p| p.kind == PartKind::Place(kind)));
    }
    assert_eq!(
        parts
            .iter()
            .filter(|p| matches!(p.kind, PartKind::Conductor(_)))
            .count(),
        3
    );
}

#[test]
fn a_search_for_valve_lists_the_valves_and_nothing_else() {
    let parts = parts_catalog(&[]);
    let labels: Vec<&str> = filter_parts(&parts, "valve")
        .iter()
        .map(|p| p.label.as_str())
        .collect();
    for want in [
        "Valve",
        "Check Valve",
        "Relief Valve",
        "Dynamic Check Valve",
    ] {
        assert!(labels.contains(&want), "{want} in {labels:?}");
    }
    assert!(!labels.contains(&"Pipe"));
    // every word must match, in any field (here a keyword and the section)
    let hits = filter_parts(&parts, "THERMAL tie");
    assert!(
        hits.iter()
            .all(|p| matches!(p.kind, PartKind::Conductor(_)))
    );
    assert_eq!(hits.len(), 3);
    assert_eq!(filter_parts(&parts, "").len(), parts.len());
    assert!(filter_parts(&parts, "zzzz").is_empty());
}

#[test]
fn the_shortcuts_are_unique_and_case_insensitive() {
    let parts = parts_catalog(&[]);
    let keys: Vec<char> = parts.iter().filter_map(|p| p.shortcut).collect();
    let mut sorted = keys.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted.len(), keys.len(), "{keys:?}");
    assert_eq!(
        part_for_shortcut(&parts, 'b').map(|p| &p.kind),
        Some(&PartKind::Place(PlaceKind::Boundary))
    );
    assert_eq!(
        part_for_shortcut(&parts, 'P').map(|p| &p.kind),
        Some(&PartKind::Branch("pipe".into()))
    );
    assert!(part_for_shortcut(&parts, 'Z').is_none());
}

#[test]
fn the_type_chip_lists_the_common_types_first_and_searches_all() {
    let choices = type_choices(&[]);
    let first: Vec<&str> = choices
        .iter()
        .take(TYPE_CHIP_SHORT_LIST)
        .map(|(id, _)| id.as_str())
        .collect();
    assert_eq!(first, ["pipe", "valve", "orifice", "pump", "checkValve"]);
    assert_eq!(
        choices.len(),
        BRANCH_COMPONENTS.len() - 1,
        "every built-in once"
    );
    assert_eq!(
        filter_type_choices(&choices, "").len(),
        TYPE_CHIP_SHORT_LIST
    );
    let venturi = filter_type_choices(&choices, "venturi");
    assert_eq!(venturi.len(), 1);
    assert_eq!(venturi[0].0, "cavitatingVenturi");
    // keywords match too: an elbow is a bend
    assert_eq!(filter_type_choices(&choices, "elbow")[0].0, "bend");
}
