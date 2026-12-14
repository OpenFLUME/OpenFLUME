//! Port of `src/ui/tests/formulaCompletion.test.ts`: catalog scope and type
//! filters, value hints, context detection, deterministic ranking, safe
//! insertion / escaping, malformed-input tolerance, and parity with core's
//! `preview_network_parameters` for every suggested reference.

mod common;

use common::decode;
use openflume_app::state::formula_completion::*;
use openflume_core::param_bindings::preview_network_parameters;
use openflume_core::schema::{NetworkConfig, Param};
use openflume_core::usercode::expression::expression_builtin_names;
use openflume_core::usercode::formula_tokens::{
    FormulaAccessor as A, FormulaSegment, segment_formula,
};
use serde_json::json;

/// Representative steady network: boundary a → n1 → n2 → boundary b with a pipe,
/// a heated pipe (formula-bound ua), an elevated pipe, a bend and a valve in
/// parallel, four conductor kinds, two solid nodes and two registers.
fn fixture() -> NetworkConfig {
    decode(json!({
        "meta": { "name": "completion-fixture", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-8, "maxIterations": 100 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "registers": { "gain": 2.5, "setpoint": 1e5 },
        "nodes": [
            { "id": "a", "type": "boundary", "x": 0, "y": 0, "position": { "z": 3 }, "pressure": 2e5, "temperature": 300 },
            { "id": "n1", "type": "internal", "x": 1, "y": 0, "volume": 1e-3 },
            { "id": "n2", "type": "internal", "x": 1.5, "y": 0, "volume": 2e-3 },
            { "id": "b", "type": "boundary", "x": 2, "y": 0, "pressure": 1e5, "temperature": 300 }
        ],
        "solidNodes": [
            { "id": "wall", "type": "solid", "x": 1, "y": 1, "temperature": 350, "mass": 2, "cp": 385 },
            { "id": "amb", "type": "ambient", "x": 0, "y": 1, "temperature": 290 }
        ],
        "conductors": [
            { "id": "c1", "from": "wall", "to": "amb", "type": { "kind": "conduction", "k": 200, "area": 0.01, "length": 0.05 } },
            { "id": "cm", "from": "wall", "to": "amb", "type": { "kind": "conduction", "k": { "material": "ofhc-copper" }, "area": 0.02, "length": 0.1 } },
            { "id": "cv", "from": "a", "to": "wall", "type": { "kind": "convection", "h": 50, "area": 0.02,
                "correlation": { "model": "custom", "expression": "50", "diameter": 0.05, "axialPosition": 0.4 } } },
            { "id": "rad", "from": "wall", "to": "amb", "type": { "kind": "radiation", "emissivity": 0.8, "area": 0.03, "viewFactor": 0.5 } }
        ],
        "branches": [
            { "id": "seg1", "from": "a", "to": "n1", "component": { "type": "pipe", "length": 2, "diameter": 0.05, "roughness": 1e-5 } },
            { "id": "seg2", "from": "n1", "to": "n2", "component": { "type": "heatedPipe", "length": 1, "diameter": 0.05,
                "roughness": 1e-5, "ua": { "expr": "pipe('seg1').diameter * 800" }, "wallTemperature": 350 } },
            { "id": "seg3", "from": "n2", "to": "b", "component": { "type": "pipe", "length": 1, "diameter": 0.04, "roughness": 1e-5, "elevationChange": 0.5 } },
            { "id": "elbow", "from": "n2", "to": "b", "component": { "type": "bend", "diameter": 0.02, "angle": 90, "rOverD": 1.5 } },
            { "id": "v1", "from": "n2", "to": "b", "component": { "type": "valve", "area": 1e-3, "cd": 0.8, "position": 1 } }
        ]
    }))
}

fn catalog() -> FormulaCatalog {
    build_formula_catalog(&fixture())
}

fn labels(s: &[FormulaSuggestion]) -> Vec<&str> {
    s.iter().map(|x| x.label.as_str()).collect()
}

fn prop_paths(cat: &FormulaCatalog, accessor: A, id: &str) -> Vec<String> {
    cat.entities_of(accessor)
        .iter()
        .find(|e| e.id == id)
        .unwrap_or_else(|| panic!("missing {accessor:?} entity '{id}'"))
        .properties
        .iter()
        .map(|p| p.path.join("."))
        .collect()
}

fn ids(cat: &FormulaCatalog, a: A) -> Vec<&str> {
    cat.entities_of(a).iter().map(|e| e.id.as_str()).collect()
}

fn at_end(src: &str) -> FormulaCompletion {
    completion_context(src, src.len(), &catalog())
}

#[test]
fn type_filters_branch_accessors() {
    let cat = catalog();
    assert_eq!(ids(&cat, A::Pipe), ["seg1", "seg3"]);
    assert_eq!(ids(&cat, A::HeatedPipe), ["seg2"]);
    assert_eq!(ids(&cat, A::Bend), ["elbow"]);
    assert_eq!(
        ids(&cat, A::Branch),
        ["elbow", "seg1", "seg2", "seg3", "v1"]
    );
}

#[test]
fn exposes_pipe_heated_pipe_and_bend_properties_with_derived_geometry_in_canonical_order() {
    let cat = catalog();
    assert_eq!(
        prop_paths(&cat, A::Pipe, "seg1"),
        [
            "length",
            "diameter",
            "roughness",
            "area",
            "volume",
            "surfaceArea"
        ]
    );
    assert_eq!(
        prop_paths(&cat, A::Pipe, "seg3"),
        [
            "length",
            "diameter",
            "roughness",
            "elevationChange",
            "area",
            "volume",
            "surfaceArea"
        ]
    );
    assert_eq!(
        prop_paths(&cat, A::HeatedPipe, "seg2"),
        [
            "length",
            "diameter",
            "roughness",
            "area",
            "volume",
            "surfaceArea",
            "ua",
            "wallTemperature"
        ]
    );
    assert_eq!(
        prop_paths(&cat, A::Bend, "elbow"),
        ["diameter", "angle", "rOverD", "area"]
    );
}

#[test]
fn branch_accessor_exposes_stored_numeric_properties_only() {
    let cat = catalog();
    assert_eq!(
        prop_paths(&cat, A::Branch, "v1"),
        ["area", "cd", "position"]
    );
    assert_eq!(
        prop_paths(&cat, A::Branch, "seg2"),
        ["length", "diameter", "roughness", "ua", "wallTemperature"]
    );
}

#[test]
fn exposes_configured_node_properties_when_statically_present() {
    let cat = catalog();
    assert_eq!(prop_paths(&cat, A::Node, "n1"), ["volume"]);
    assert_eq!(
        prop_paths(&cat, A::Node, "a"),
        ["pressure", "temperature", "position.z", "z"]
    );
    assert_eq!(prop_paths(&cat, A::Node, "b"), ["pressure", "temperature"]);
}

#[test]
fn exposes_conductor_properties_kind_specifically() {
    let cat = catalog();
    assert_eq!(
        prop_paths(&cat, A::Conductor, "c1"),
        ["k", "area", "length"]
    );
    assert_eq!(prop_paths(&cat, A::Conductor, "cm"), ["area", "length"]);
    assert_eq!(
        prop_paths(&cat, A::Conductor, "cv"),
        [
            "area",
            "h",
            "correlation.diameter",
            "correlation.axialPosition"
        ]
    );
    assert_eq!(
        prop_paths(&cat, A::Conductor, "rad"),
        ["emissivity", "area", "viewFactor"]
    );
}

#[test]
fn exposes_solid_mass_temperature_and_registers() {
    let cat = catalog();
    assert_eq!(prop_paths(&cat, A::Solid, "wall"), ["temperature", "mass"]);
    assert_eq!(prop_paths(&cat, A::Solid, "amb"), ["temperature"]);
    assert_eq!(ids(&cat, A::Reg), ["gain", "setpoint"]);
    assert!(
        cat.entities_of(A::Reg)
            .iter()
            .all(|e| e.properties.is_empty())
    );
}

#[test]
fn lists_all_accessors_helpers_and_the_expression_builtins() {
    let cat = catalog();
    let names = |v: &[FormulaNameInfo]| v.iter().map(|n| n.name.clone()).collect::<Vec<_>>();
    assert_eq!(
        names(&cat.accessors),
        [
            "pipe",
            "heatedPipe",
            "bend",
            "branch",
            "node",
            "conductor",
            "solid",
            "reg"
        ]
    );
    assert_eq!(
        names(&cat.helpers),
        [
            "circleArea",
            "circleDiameter",
            "cylinderVolume",
            "cylinderArea"
        ]
    );
    assert_eq!(names(&cat.builtins), expression_builtin_names());
    assert!(names(&cat.builtins).contains(&"pi".to_string()));
    assert_eq!(
        build_formula_catalog(&fixture()),
        build_formula_catalog(&fixture())
    );
}

#[test]
fn value_hints_literal_derived_and_formula_bound() {
    let cat = catalog();
    let seg1 = cat
        .entities_of(A::Pipe)
        .iter()
        .find(|e| e.id == "seg1")
        .unwrap();
    let get =
        |e: &FormulaEntityInfo, n: &str| e.properties.iter().find(|p| p.name == n).unwrap().clone();
    let length = get(seg1, "length");
    assert_eq!(
        (length.value, length.detail.as_str(), length.derived),
        (Some(2.0), "= 2", false)
    );
    let area = get(seg1, "area");
    assert!(area.derived);
    assert!((area.value.unwrap() - std::f64::consts::PI * 0.05 * 0.05 / 4.0).abs() < 1e-15);
    let volume = get(seg1, "volume");
    assert!(
        (volume.value.unwrap() - 2.0 * (std::f64::consts::PI * 0.05 * 0.05 / 4.0)).abs() < 1e-15
    );
    let elbow = cat
        .entities_of(A::Bend)
        .iter()
        .find(|e| e.id == "elbow")
        .unwrap();
    assert!(
        (get(elbow, "area").value.unwrap() - std::f64::consts::PI * 0.02 * 0.02 / 4.0).abs()
            < 1e-15
    );
    let seg2 = cat
        .entities_of(A::HeatedPipe)
        .iter()
        .find(|e| e.id == "seg2")
        .unwrap();
    let ua = get(seg2, "ua");
    assert!(ua.value.is_none() && ua.detail.contains("formula-bound"));
    assert_eq!(get(seg2, "wallTemperature").value, Some(350.0));
}

// ── context detection + ranking ─────────────────────────────────────────

#[test]
fn toplevel_offers_accessors_then_helpers_then_builtins_at_an_empty_position() {
    let c = completion_context("", 0, &catalog());
    assert_eq!(
        (c.kind, c.prefix.as_str(), c.replace_start, c.replace_end),
        (CompletionKind::Toplevel, "", 0, 0)
    );
    assert_eq!(
        labels(&c.suggestions)[..12],
        [
            "pipe",
            "heatedPipe",
            "bend",
            "branch",
            "node",
            "conductor",
            "solid",
            "reg",
            "circleArea",
            "circleDiameter",
            "cylinderVolume",
            "cylinderArea"
        ]
    );
    assert_eq!(
        c.suggestions
            .iter()
            .find(|s| s.label == "sqrt")
            .unwrap()
            .kind,
        SuggestionKind::Builtin
    );
}

#[test]
fn filters_and_ranks_deterministically_exact_match_first_then_catalog_order() {
    let c = completion_context("pi", 2, &catalog());
    assert_eq!(c.prefix, "pi");
    assert_eq!(labels(&c.suggestions), ["pi", "pipe"]);
    assert_eq!(
        labels(&completion_context("s", 1, &catalog()).suggestions),
        ["solid", "sqrt", "sin", "smoothstep"]
    );
    let cyl = completion_context("cyl", 3, &catalog());
    assert_eq!(labels(&cyl.suggestions), ["cylinderVolume", "cylinderArea"]);
    assert!(
        cyl.suggestions
            .iter()
            .all(|x| x.kind == SuggestionKind::Helper)
    );
}

#[test]
fn replaces_the_whole_identifier_around_the_caret() {
    let src = "1 + cyl";
    let c = at_end(src);
    assert_eq!((c.replace_start, c.replace_end), (4, 7));
    let (out, caret) = apply_formula_completion(src, &c, &c.suggestions[0]);
    assert_eq!(out, "1 + cylinderVolume");
    assert_eq!(caret, out.len());
}

#[test]
fn suggests_type_filtered_ids_inside_an_open_string() {
    let src = "pipe('";
    let c = at_end(src);
    assert_eq!(
        (c.kind, c.accessor, c.prefix.as_str()),
        (CompletionKind::Id, Some(A::Pipe), "")
    );
    assert_eq!(labels(&c.suggestions), ["seg1", "seg3"]);
    // Already inside a string: insertion is the bare (escaped) id.
    assert_eq!(c.suggestions[0].insert_text, "seg1");
    assert_eq!(
        apply_formula_completion(src, &c, &c.suggestions[0]).0,
        "pipe('seg1"
    );
}

#[test]
fn filters_ids_by_the_typed_prefix() {
    let src = "conductor('c";
    let c = at_end(src);
    assert_eq!((c.kind, c.prefix.as_str()), (CompletionKind::Id, "c"));
    assert_eq!(labels(&c.suggestions), ["c1", "cm", "cv"]);
    assert_eq!(c.replace_start, src.find('\'').unwrap() + 1);
    assert_eq!(c.replace_end, src.len());
}

#[test]
fn inserts_a_fully_quoted_id_when_no_quote_has_been_typed_yet() {
    let src = "pipe(";
    let c = at_end(src);
    assert_eq!(c.kind, CompletionKind::Id);
    assert_eq!(c.suggestions[0].insert_text, "'seg1'");
    let (out, caret) = apply_formula_completion(src, &c, &c.suggestions[0]);
    assert_eq!((out.as_str(), caret), ("pipe('seg1'", out.len()));
}

#[test]
fn replaces_the_whole_existing_id_when_the_caret_is_inside_it() {
    let src = "pipe('seg1').diameter";
    let caret = src.find('g').unwrap();
    let c = completion_context(src, caret, &catalog());
    assert_eq!((c.kind, c.prefix.as_str()), (CompletionKind::Id, "se"));
    let seg3 = c.suggestions.iter().find(|s| s.label == "seg3").unwrap();
    assert_eq!(
        apply_formula_completion(src, &c, seg3).0,
        "pipe('seg3').diameter"
    );
}

#[test]
fn suggests_registers_for_reg() {
    let c = completion_context("reg('", 5, &catalog());
    assert_eq!(c.kind, CompletionKind::Id);
    assert_eq!(labels(&c.suggestions), ["gain", "setpoint"]);
}

#[test]
fn suggests_config_filtered_properties_after_a_dot() {
    let src = "pipe('seg1').";
    let c = at_end(src);
    assert_eq!(
        (c.kind, c.accessor, c.id.as_deref()),
        (CompletionKind::Property, Some(A::Pipe), Some("seg1"))
    );
    assert!(c.property_chain.is_empty());
    assert_eq!(
        labels(&c.suggestions),
        [
            "length",
            "diameter",
            "roughness",
            "area",
            "volume",
            "surfaceArea"
        ]
    );
    assert_eq!(
        apply_formula_completion(src, &c, &c.suggestions[1]).0,
        "pipe('seg1').diameter"
    );
}

#[test]
fn filters_by_partial_property_text() {
    let src = "pipe('seg1').surf";
    let c = at_end(src);
    assert_eq!(c.prefix, "surf");
    assert_eq!(labels(&c.suggestions), ["surfaceArea"]);
    assert_eq!(
        apply_formula_completion(src, &c, &c.suggestions[0]).0,
        "pipe('seg1').surfaceArea"
    );
}

#[test]
fn flattens_nested_correlation_leaves_at_the_root_and_expands_inside_the_chain() {
    let root = at_end("conductor('cv').");
    assert_eq!(
        labels(&root.suggestions),
        [
            "area",
            "h",
            "correlation.diameter",
            "correlation.axialPosition"
        ]
    );
    let pick = root
        .suggestions
        .iter()
        .find(|s| s.label == "correlation.diameter")
        .unwrap();
    assert_eq!(
        apply_formula_completion("conductor('cv').", &root, pick).0,
        "conductor('cv').correlation.diameter"
    );
    let nested = at_end("conductor('cv').correlation.");
    assert_eq!(nested.property_chain, ["correlation"]);
    assert_eq!(labels(&nested.suggestions), ["diameter", "axialPosition"]);
    assert_eq!(
        labels(&at_end("conductor('cv').correlation.a").suggestions),
        ["axialPosition"]
    );
}

#[test]
fn adds_the_leading_dot_when_the_caret_sits_right_after_the_call() {
    let src = "node('n1')";
    let c = at_end(src);
    assert_eq!(c.kind, CompletionKind::Property);
    assert_eq!(labels(&c.suggestions), ["volume"]);
    assert_eq!(c.suggestions[0].insert_text, ".volume");
    assert_eq!(
        apply_formula_completion(src, &c, &c.suggestions[0]).0,
        "node('n1').volume"
    );
}

#[test]
fn returns_no_property_suggestions_for_unknown_ids_or_entity_less_accessors() {
    assert!(at_end("pipe('nope').").suggestions.is_empty());
    assert!(at_end("node('nope').").suggestions.is_empty());
    let reg = at_end("reg('gain').");
    assert_eq!(reg.kind, CompletionKind::Property);
    assert!(reg.suggestions.is_empty());
}

fn with_weird_pipe() -> NetworkConfig {
    let mut v = serde_json::to_value(fixture()).unwrap();
    v["branches"].as_array_mut().unwrap().push(json!({
        "id": "we'ird", "from": "n2", "to": "b",
        "component": { "type": "pipe", "length": 1, "diameter": 0.03, "roughness": 1e-5 }
    }));
    decode(v)
}

#[test]
fn decodes_escaped_ids_when_looking_the_entity_up() {
    let cat = build_formula_catalog(&with_weird_pipe());
    let src = "pipe('we\\'ird').";
    let c = completion_context(src, src.len(), &cat);
    assert_eq!(
        (c.kind, c.id.as_deref()),
        (CompletionKind::Property, Some("we'ird"))
    );
    assert!(labels(&c.suggestions).contains(&"volume"));
}

#[test]
fn repeated_calls_produce_identical_results() {
    let cat = catalog();
    for (src, pos) in [("pi", 2), ("conductor('cv').", 16), ("pipe('", 6), ("", 0)] {
        assert_eq!(
            completion_context(src, pos, &cat),
            completion_context(src, pos, &cat)
        );
    }
}

// ── escaping + insertion ────────────────────────────────────────────────

#[test]
fn escapes_backslashes_the_active_quote_newlines_and_tabs() {
    use openflume_core::usercode::formula_tokens::{escape_formula_id, quote_formula_id};
    assert_eq!(escape_formula_id("plain", '\''), "plain");
    assert_eq!(escape_formula_id("we'ird", '\''), "we\\'ird");
    assert_eq!(escape_formula_id("back\\slash", '\''), "back\\\\slash");
    assert_eq!(escape_formula_id("tab\there", '\''), "tab\\there");
    assert_eq!(escape_formula_id("line\nbreak", '\''), "line\\nbreak");
    assert_eq!(escape_formula_id("a\"b", '\''), "a\"b");
    assert_eq!(quote_formula_id("a\"b", '"'), "\"a\\\"b\"");
    assert_eq!(quote_formula_id("we'ird", '\''), "'we\\'ird'");
}

#[test]
fn round_trips_escaped_ids_through_the_formula_tokenizer() {
    for id in ["we'ird", "back\\slash", "tab\there", "line\nbreak", "a\"b"] {
        let reference = reference_source(A::Pipe, id, &["volume"], '\'');
        let chips: Vec<_> = segment_formula(&reference)
            .into_iter()
            .filter_map(|s| {
                if let FormulaSegment::Chip { chip, .. } = s {
                    Some(chip)
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(chips.len(), 1, "{id:?}");
        assert_eq!(chips[0].id, id);
        assert_eq!(chips[0].properties, ["volume"]);
    }
    let reg = reference_source(A::Reg, "gain", &[], '\'');
    assert_eq!(
        segment_formula(&reg)
            .iter()
            .filter(|s| matches!(s, FormulaSegment::Chip { .. }))
            .count(),
        1
    );
}

#[test]
fn escapes_id_suggestions_inside_strings_and_quotes_them_after_the_paren() {
    let cat = build_formula_catalog(&with_weird_pipe());
    let in_string = completion_context("pipe('we", 8, &cat);
    let s = in_string
        .suggestions
        .iter()
        .find(|x| x.label == "we'ird")
        .unwrap();
    assert_eq!(s.insert_text, "we\\'ird");
    assert_eq!(
        apply_formula_completion("pipe('we", &in_string, s).0,
        "pipe('we\\'ird"
    );
    let after = completion_context("pipe(", 5, &cat);
    assert_eq!(
        after
            .suggestions
            .iter()
            .find(|x| x.label == "we'ird")
            .unwrap()
            .insert_text,
        "'we\\'ird'"
    );
}

// ── malformed input tolerance ───────────────────────────────────────────

#[test]
fn never_panics_on_malformed_sources_at_any_caret() {
    let cat = catalog();
    let sources = [
        "",
        "(",
        ")",
        ",",
        ".",
        "'unterminated",
        "\"",
        "\\",
        "1e",
        "..",
        "pipe('x",
        "pipe(",
        "pipe)",
        "pipe('a').",
        "pipe('a').vol",
        "pipe(a').b",
        "pipe('a', 'b').c",
        "#$%",
        "conductor('cv').correlation.",
        "node('n1').volume +",
        "9999",
        "pipe('é').µ",
        "ß'",
    ];
    for src in sources {
        for pos in [0, 1, src.len() / 2, src.len(), src.len() + 50] {
            let _ = completion_context(src, pos, &cat);
        }
    }
}

#[test]
fn clamps_out_of_range_carets() {
    let cat = catalog();
    assert_eq!(
        completion_context("pipe('", 1_000_000_000, &cat).kind,
        CompletionKind::Id
    );
    assert_eq!(completion_context("", 0, &cat).replace_start, 0);
    let end = completion_context("pi", usize::MAX, &cat);
    assert_eq!(
        (end.kind, end.prefix.as_str()),
        (CompletionKind::Toplevel, "pi")
    );
}

#[test]
fn offers_nothing_inside_non_accessor_strings_or_for_unknown_chains() {
    let cat = catalog();
    assert!(
        completion_context("min('ab", 7, &cat)
            .suggestions
            .is_empty()
    );
    assert!(
        completion_context("pipe('seg1').volume.extra", 24, &cat)
            .suggestions
            .is_empty()
    );
}

#[test]
fn apply_formula_completion_clamps_bad_ranges() {
    let completion = |s, e| FormulaCompletion {
        kind: CompletionKind::Toplevel,
        replace_start: s,
        replace_end: e,
        prefix: String::new(),
        accessor: None,
        id: None,
        property_chain: vec![],
        suggestions: vec![],
    };
    let sug = |t: &str| FormulaSuggestion {
        kind: SuggestionKind::Builtin,
        label: t.into(),
        insert_text: t.into(),
        detail: String::new(),
    };
    let _ = apply_formula_completion("abc", &completion(0, 99), &sug("x"));
    assert_eq!(
        apply_formula_completion("abc", &completion(1, 2), &sug("X")),
        ("aXc".to_string(), 2)
    );
    // A range that cuts a multi-byte char is pulled back to a boundary.
    let _ = apply_formula_completion("aé", &completion(2, 2), &sug("x"));
}

// ── core parity ─────────────────────────────────────────────────────────

#[test]
fn every_catalog_leaf_reference_is_accepted_in_a_formula_bound_node_volume() {
    let cat = catalog();
    let mut checked = Vec::new();
    for accessor in ACCESSOR_ORDER {
        for entity in cat.entities_of(accessor) {
            if entity.properties.is_empty() && accessor != A::Reg {
                continue;
            }
            let leaves: Vec<Vec<String>> = if accessor == A::Reg {
                vec![vec![]]
            } else {
                entity.properties.iter().map(|p| p.path.clone()).collect()
            };
            for path in leaves {
                let path_refs: Vec<&str> = path.iter().map(String::as_str).collect();
                let expr = reference_source(accessor, &entity.id, &path_refs, '\'');
                let mut config = fixture();
                // Avoid a self-dependency cycle when the reference IS the bound field.
                let target = if accessor == A::Node && entity.id == "n1" {
                    "n2"
                } else {
                    "n1"
                };
                config
                    .nodes
                    .iter_mut()
                    .find(|n| n.id == target)
                    .unwrap()
                    .volume = Some(Param::expr(expr.clone()));
                let result = preview_network_parameters(&config)
                    .unwrap_or_else(|e| panic!("{expr} → {}", e.join("; ")));
                let value = result.resolved[&format!("node '{target}'.volume")];
                assert!(value.is_finite(), "{expr}");
                checked.push(expr);
            }
        }
    }
    assert!(checked.len() > 30, "{}", checked.len());
    for expected in [
        "pipe('seg1').volume",
        "heatedPipe('seg2').ua",
        "conductor('cv').correlation.axialPosition",
        "node('a').z",
        "node('a').position.z",
        "reg('gain')",
    ] {
        assert!(checked.contains(&expected.to_string()), "{expected}");
    }
}
