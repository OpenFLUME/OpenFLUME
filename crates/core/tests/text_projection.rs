//! Port of `src/substrate/__tests__/textProjection.test.ts`: tests for the
//! NetworkConfig text projection.
//!
//! Coverage:
//!  - every representative fixture (`fixtures.rs`) round-trips through
//!    `serialize_text` → `parse_text` with ZERO errors and exact equality —
//!    no skips, no normalization;
//!  - stable (byte-identical) serialization after a parse, for a simple, a
//!    thermal, and a component-library/multiline-source fixture;
//!  - error / no-config cases (header, brace, ids, keywords, component types,
//!    coordinates, JSON, dangling endpoints incl. line attribution);
//!  - elevation: absent z stays absent, explicit z = 0 stays 0, and the
//!    hand-authoring `"elevationChange": "derived"` marker computes z_to-z_from;
//!  - the 'Metric engineering' unit preset accepted with SI values preserved
//!    bit-exactly;
//!  - lineMap shape and range-to-line consistency;
//!  - presence metadata for optional empty entity arrays plus uncommon
//!    top-level/nested content fixtures;
//!  - `parse_text` never panics on malformed / fuzz-like inputs.
//!
//! The reference-integrity subset of the dangling-endpoint cases also runs
//! through `parse_text_with_validator` with `validate_references`, next to
//! the same cases against the full `validate_network` that `parse_text` uses.

#[path = "text_projection/fixtures.rs"]
mod fixtures;

use openflume_core::config::decode_network_config;
use openflume_core::schema::BranchComponent;
use openflume_core::schema::{NetworkConfig, Param, PhysicalPosition, VariantSpec};
use openflume_core::text::{
    LineMap, ParseOptions, ParseResult, SerializeOptions, parse_text,
    parse_text_with_issue_validator, parse_text_with_options, parse_text_with_validator,
    serialize_text, serialize_text_with_line_map, serialize_text_with_options,
};
use openflume_core::validate::references::validate_references_issues;
use openflume_core::validate::{EntityKind, IssueField, ValidationIssue};
use serde_json::{Value, json};

use fixtures::fixtures;

/* ------------------------------------------------------------------ */
/* Helpers                                                             */
/* ------------------------------------------------------------------ */

fn cfg(value: Value) -> NetworkConfig {
    decode_network_config(&value).expect("test config decodes")
}

/// Minimal valid v2 config used as a base for hand-crafted variants.
fn minimal_config() -> NetworkConfig {
    cfg(minimal_json())
}

fn minimal_json() -> Value {
    json!({
        "meta": { "name": "mini", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 100 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "a", "type": "boundary", "x": 0, "y": 0, "pressure": 200_000, "temperature": 300 },
            { "id": "b", "type": "boundary", "x": 100, "y": 0, "pressure": 100_000, "temperature": 300 },
        ],
        "branches": [
            { "id": "p1", "from": "a", "to": "b",
              "component": { "type": "pipe", "length": 1, "diameter": 0.05, "roughness": 1e-5 } },
        ],
    })
}

const HEADER: &str = "// Fluid Network config v2";

fn minimal_text(body: &[&str]) -> String {
    let mut lines = vec![
        HEADER,
        "network \"mini\" {",
        "settings: {\"mode\":\"steady\",\"tolerance\":1e-9,\"maxIterations\":100}",
        "fluid: {\"model\":\"incompressible\",\"preset\":\"water\"}",
        "node \"a\" boundary @ (0, 0) data: {\"pressure\":200000,\"temperature\":300}",
        "node \"b\" boundary @ (100, 0) data: {\"pressure\":100000,\"temperature\":300}",
    ];
    lines.extend_from_slice(body);
    lines.push("}");
    lines.push("");
    lines.join("\n")
}

/// Parse with the referential-integrity subset of the semantic validator.
fn parse_refs(text: &str) -> ParseResult {
    parse_text_with_issue_validator(text, &validate_references_issues)
}

fn expect_error(result: &ParseResult, pattern: &str) {
    assert!(
        result.config.is_none(),
        "expected no config, errors: {:?}",
        result.errors
    );
    assert!(!result.errors.is_empty(), "expected errors");
    assert!(
        result.errors.iter().any(|e| e.message.contains(pattern)),
        "expected an error containing {pattern:?}, got: {:#?}",
        result.errors
    );
}

fn expect_ok(result: &ParseResult) -> &NetworkConfig {
    assert!(
        result.errors.is_empty(),
        "unexpected errors: {:#?}",
        result.errors
    );
    result.config.as_ref().expect("config present")
}

/// Parse and demand success + strict equality with the expected config.
fn expect_round_trip(config: &NetworkConfig) -> (String, LineMap, NetworkConfig) {
    let (text, line_map) = serialize_text_with_line_map(config);
    let result = parse_text(&text);
    let parsed = expect_ok(&result);
    assert_eq!(parsed, config);
    (text, line_map, parsed.clone())
}

fn line_of(text: &str, needle: &str) -> usize {
    text.split('\n')
        .position(|l| l == needle)
        .expect("line present")
        + 1
}

/* ------------------------------------------------------------------ */
/* 1. Representative fixture round trip (no skips)                     */
/* ------------------------------------------------------------------ */

mod fixture_round_trip {
    use super::*;

    #[test]
    fn covers_exactly_4_fixtures() {
        assert_eq!(fixtures().len(), 4);
    }

    #[test]
    fn round_trips_exactly_every_fixture() {
        let mut failures: Vec<&str> = Vec::new();
        for (name, fixture) in fixtures() {
            let (text, _) = serialize_text_with_line_map(&fixture);
            let result = parse_text(&text);
            if !result.errors.is_empty() || result.config.as_ref() != Some(&fixture) {
                failures.push(name);
            }
        }
        assert!(failures.is_empty(), "failed: {failures:?}");
    }
}

/* ------------------------------------------------------------------ */
/* 1b. Formula bindings ({ expr }) round-trip naturally as JSON        */
/* ------------------------------------------------------------------ */

mod formula_bindings {
    use super::*;

    #[test]
    fn round_trips_formula_objects_in_node_branch_conductor_payloads_exactly() {
        let mut doc = minimal_json();
        doc["nodes"].as_array_mut().unwrap().push(json!({
            "id": "n1", "type": "internal", "x": 50, "y": 0,
            "position": { "x": { "expr": "pipe('p1').length" } },
            "volume": { "expr": "pipe('p1').volume" },
        }));
        doc["branches"][0]["component"]["diameter"] = json!({ "expr": "0.04 + 0.01" });
        doc["solidNodes"] = json!([{
            "id": "amb", "type": "ambient", "x": 50, "y": 20,
            "position": { "x": { "expr": "node('n1').position.x" } },
            "temperature": 290,
        }]);
        doc["conductors"] = json!([{
            "id": "cv", "from": "n1", "to": "amb",
            "type": { "kind": "convection", "h": 25, "area": { "expr": "pipe('p1').surfaceArea" } },
        }]);
        // Formulas resolve in a later phase: the CONFIG (with formula objects,
        // not resolved numbers) is preserved exactly.
        expect_round_trip(&cfg(doc));
    }

    #[test]
    fn serializes_formulas_as_ordinary_json_inside_data_payloads() {
        let mut doc = minimal_json();
        doc["nodes"].as_array_mut().unwrap().push(json!({
            "id": "n1", "type": "internal", "x": 50, "y": 0,
            "volume": { "expr": "pipe('p1').volume" },
        }));
        let (text, _) = serialize_text_with_line_map(&cfg(doc));
        assert!(
            text.contains("data: {\"volume\":{\"expr\":\"pipe('p1').volume\"}}"),
            "{text}"
        );
    }

    #[test]
    fn surfaces_formula_resolution_errors_as_parse_errors_validation_phase() {
        let mut doc = minimal_json();
        doc["nodes"].as_array_mut().unwrap().push(json!({
            "id": "n1", "type": "internal", "x": 50, "y": 0,
            "volume": { "expr": "pipe('ghost').volume" },
        }));
        let result = parse_text(&serialize_text(&cfg(doc)));
        assert!(result.config.is_none());
        assert!(
            result.errors.iter().any(|e| e
                .message
                .contains("pipe('ghost') references unknown branch")),
            "{:?}",
            result.errors
        );
    }
}

/* ------------------------------------------------------------------ */
/* 2. Stable serialization after parse                                 */
/* ------------------------------------------------------------------ */

mod stable_serialization_after_parse {
    use super::*;

    #[test]
    fn serialize_parse_serialize_is_identity_for_representative_fixtures() {
        for name in [
            "Three-pipe junction",                            // simple
            "Heated pipe with radiating wall (conjugate HT)", // thermal (solids/conductors)
            "Extension: embedded K resistance",               // component library, multiline source
        ] {
            let migrated = fixtures().into_iter().find(|(n, _)| *n == name).unwrap().1;
            let (first_text, first_map) = serialize_text_with_line_map(&migrated);
            let parsed = parse_text(&first_text);
            let parsed_config = expect_ok(&parsed);
            let (second_text, second_map) = serialize_text_with_line_map(parsed_config);
            assert_eq!(second_text, first_text, "{name}");
            assert_eq!(
                second_map.iter().collect::<Vec<_>>(),
                first_map.iter().collect::<Vec<_>>(),
                "{name}"
            );
            // The multiline user code survives on a single (escaped) line.
            if name == "Extension: embedded K resistance" {
                assert!(first_text.contains("const metadata = #{"));
                assert!(first_text.contains("\\n"));
                assert_eq!(
                    parsed_config.component_library.as_ref().unwrap()["embedded-k"].code,
                    migrated.component_library.as_ref().unwrap()["embedded-k"].code
                );
            }
        }
    }
}

/* ------------------------------------------------------------------ */
/* 3. Error / no-config cases                                          */
/* ------------------------------------------------------------------ */

mod error_cases {
    use super::*;

    const PIPE_P1: &str = "branch \"p1\": \"a\" -> \"b\" pipe data: {\"length\":1,\"diameter\":0.05,\"roughness\":1e-5}";

    #[test]
    fn rejects_a_malformed_header() {
        let text = minimal_text(&[]).replace(HEADER, "// fluid network config v2");
        expect_error(&parse_text(&text), "missing or malformed header");
    }

    #[test]
    fn rejects_a_missing_header_empty_input() {
        expect_error(&parse_text(""), "missing or malformed header");
        expect_error(
            &parse_text("network \"mini\" {\n}\n"),
            "missing or malformed header",
        );
    }

    #[test]
    fn rejects_a_missing_network_line() {
        expect_error(&parse_text(&format!("{HEADER}\n")), "missing network line");
    }

    #[test]
    fn rejects_a_malformed_network_line() {
        expect_error(
            &parse_text(&format!("{HEADER}\nnetwork mini {{\n}}\n")),
            "malformed network line",
        );
        expect_error(
            &parse_text(&format!("{HEADER}\nnetwork \"mini\"\n}}\n")),
            "malformed network line",
        );
    }

    #[test]
    fn rejects_a_missing_closing_brace() {
        let text = minimal_text(&[PIPE_P1]);
        let unterminated = text.strip_suffix("}\n").unwrap().to_string();
        expect_error(&parse_text(&unterminated), "missing closing brace");
    }

    #[test]
    fn rejects_content_after_the_closing_brace() {
        let text = minimal_text(&[PIPE_P1]);
        expect_error(
            &parse_text(&(text + "node \"z\" boundary @ (0, 0, 0) data: {}\n")),
            "unexpected content after closing brace",
        );
    }

    #[test]
    fn rejects_a_missing_node_id() {
        expect_error(
            &parse_text(&minimal_text(&[
                "node boundary @ (0, 0, 0) data: {\"pressure\":1,\"temperature\":2}",
            ])),
            "node record: expected JSON-quoted id",
        );
    }

    #[test]
    fn rejects_an_unknown_record_keyword() {
        expect_error(
            &parse_text(&minimal_text(&["widget \"x\" data: {}"])),
            "unknown record keyword \"widget\"",
        );
    }

    #[test]
    fn rejects_an_unrecognized_line() {
        expect_error(
            &parse_text(&minimal_text(&["!!! not a record"])),
            "unrecognized line",
        );
    }

    #[test]
    fn rejects_an_unknown_component_type() {
        expect_error(
            &parse_text(&minimal_text(&[
                "branch \"p1\": \"a\" -> \"b\" fluxCapacitor data: {}",
            ])),
            "unknown component type \"fluxCapacitor\"",
        );
    }

    #[test]
    fn rejects_an_unknown_node_type_solid_type_conductor_kind() {
        expect_error(
            &parse_text(&minimal_text(&["node \"n\" mystery @ (0, 0, 0) data: {}"])),
            "unknown node type \"mystery\"",
        );
        expect_error(
            &parse_text(&minimal_text(&[
                "solid \"s\" mystery @ (0, 0) data: {\"temperature\":300}",
            ])),
            "unknown solid node type \"mystery\"",
        );
        expect_error(
            &parse_text(&minimal_text(&[
                "conductor \"c\": \"a\" -> \"b\" teleport data: {}",
            ])),
            "unknown conductor kind \"teleport\"",
        );
    }

    #[test]
    fn rejects_malformed_coordinates() {
        expect_error(
            &parse_text(&minimal_text(&["node \"n\" boundary @ (0, , 0) data: {}"])),
            "malformed coordinates",
        );
        expect_error(
            &parse_text(&minimal_text(&[
                "node \"n\" boundary @ (0, 0, NaN) data: {}",
            ])),
            "malformed coordinates",
        );
        expect_error(
            &parse_text(&minimal_text(&[
                "group \"g\" @ (0) data: {\"label\":\"g\"}",
            ])),
            "malformed coordinates",
        );
    }

    #[test]
    fn rejects_malformed_json_payloads() {
        expect_error(
            &parse_text(&minimal_text(&[
                "branch \"p1\": \"a\" -> \"b\" pipe data: {oops",
            ])),
            "malformed data JSON",
        );
        expect_error(
            &parse_text(&minimal_text(&["registers: {oops"])),
            "'registers' field: malformed JSON",
        );
    }

    #[test]
    fn rejects_non_object_and_reserved_key_data_payloads() {
        expect_error(
            &parse_text(&minimal_text(&[
                "node \"n\" boundary @ (0, 0, 0) data: [1,2]",
            ])),
            "data payload must be a JSON object",
        );
        expect_error(
            &parse_text(&minimal_text(&[
                "node \"n\" boundary @ (0, 0) data: {\"x\":4}",
            ])),
            "reserved key \"x\"",
        );
    }

    #[test]
    fn rejects_duplicate_singleton_blocks() {
        expect_error(
            &parse_text(&minimal_text(&[
                "settings: {\"mode\":\"steady\",\"tolerance\":1e-9,\"maxIterations\":100}",
            ])),
            "duplicate singleton block 'settings'",
        );
    }

    #[test]
    fn reports_a_dangling_endpoint_and_attributes_it_to_the_branch_line() {
        let branch_line = "branch \"p1\": \"a\" -> \"ghost\" pipe data: {\"length\":1,\"diameter\":0.05,\"roughness\":1e-5}";
        let text = minimal_text(&[branch_line]);
        // The reference check is the part of validate_network that exists today.
        let result = parse_refs(&text);
        expect_error(&result, "Branch p1 references missing node: ghost");
        let semantic = result
            .errors
            .iter()
            .find(|e| e.message.contains("references missing node"))
            .unwrap();
        let expected_line = line_of(&text, branch_line);
        assert_eq!(semantic.line, Some(expected_line));
        let range = result.line_map["branch:p1"];
        assert_eq!(
            (range.start_line, range.end_line),
            (expected_line, expected_line)
        );
    }

    #[test]
    fn attributes_a_dangling_conductor_endpoint_to_the_conductor_line() {
        let line = "conductor \"c1\": \"a\" -> \"nowhere\" conduction data: {\"k\":10,\"area\":0.1,\"length\":0.2}";
        let text = minimal_text(&[line]);
        let result = parse_refs(&text);
        expect_error(&result, "Conductor c1 references missing node: nowhere");
        let semantic = result
            .errors
            .iter()
            .find(|e| e.message.contains("references missing node"))
            .unwrap();
        assert_eq!(semantic.line, Some(line_of(&text, line)));
    }

    #[test]
    fn full_validator_reports_a_dangling_endpoint_on_the_branch_line() {
        let branch_line = "branch \"p1\": \"a\" -> \"ghost\" pipe data: {\"length\":1,\"diameter\":0.05,\"roughness\":1e-5}";
        let text = minimal_text(&[branch_line]);
        let result = parse_text(&text);
        expect_error(&result, "Branch p1 references missing node: ghost");
        let semantic = result
            .errors
            .iter()
            .find(|e| e.message.contains("references missing node"))
            .unwrap();
        assert_eq!(semantic.line, Some(line_of(&text, branch_line)));
    }

    const WIP_TEXT: [&str; 6] = [
        HEADER,
        "network \"wip\" {",
        "settings: {\"mode\":\"steady\",\"tolerance\":1e-9,\"maxIterations\":100}",
        "fluid: {\"model\":\"incompressible\",\"preset\":\"water\"}",
        "node \"a\" internal @ (0, 0, 0) data: {\"pressure\":200000,\"temperature\":300}",
        "}",
    ];

    #[test]
    fn hands_out_a_work_in_progress_document_that_fails_solver_validation() {
        // No boundary node: the solver rejects it, the editor must still open
        // it (Save wrote it without complaint).
        let text = WIP_TEXT.join("\n") + "\n";
        let result = parse_text(&text);
        assert!(result.config.is_none());
        let ids: Vec<_> = result
            .document
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .map(|n| n.id.as_str())
            .collect();
        assert_eq!(ids, ["a"]);
        assert!(
            result
                .errors
                .iter()
                .all(|e| e.stage == openflume_core::text::ParseErrorStage::Validate)
        );
        assert!(
            result
                .errors
                .iter()
                .any(|e| e.message.contains("No boundary nodes"))
        );
    }

    #[test]
    fn hands_out_a_work_in_progress_document_when_the_validator_objects() {
        // Same case with a stand-in validator, to exercise the
        // document-vs-config split today.
        let text = WIP_TEXT.join("\n") + "\n";
        let result =
            parse_text_with_validator(&text, &|_| vec!["No boundary nodes defined".into()]);
        assert!(result.config.is_none());
        assert_eq!(result.document.as_ref().unwrap().nodes[0].id, "a");
        assert!(
            result
                .errors
                .iter()
                .all(|e| e.stage == openflume_core::text::ParseErrorStage::Validate)
        );
    }

    #[test]
    fn withholds_the_document_when_a_reference_dangles_or_a_line_failed_to_parse() {
        let dangling = parse_refs(&minimal_text(&[
            "branch \"p1\": \"a\" -> \"ghost\" pipe data: {\"length\":1,\"diameter\":0.05,\"roughness\":1e-5}",
        ]));
        assert!(dangling.document.is_none());
        assert!(dangling.config.is_none());

        let bad_line = parse_text(&minimal_text(&["this is not a record"]));
        assert!(bad_line.document.is_none());
        assert!(
            bad_line
                .errors
                .iter()
                .any(|e| e.stage == openflume_core::text::ParseErrorStage::Syntax)
        );
    }

    #[test]
    fn tags_decode_failures_with_the_decode_stage() {
        // A variant without a name is structurally invalid at the decode
        // boundary (config.rs check_variant), not a syntax or validation error.
        let text = serialize_text(&minimal_config()).replacen(
            "\n}\n",
            "\nvariants: [{\"id\":\"v\"}]\n}\n",
            1,
        );
        let result = parse_text(&text);
        assert!(result.document.is_none());
        assert!(
            result
                .errors
                .iter()
                .any(|e| e.stage == openflume_core::text::ParseErrorStage::Decode)
        );
    }

    #[test]
    fn leaves_line_undefined_for_whole_document_semantic_errors() {
        // Valid structure, but no boundary node -> whole-document semantic error.
        let text = [
            HEADER,
            "network \"mini\" {",
            "settings: {\"mode\":\"steady\",\"tolerance\":1e-9,\"maxIterations\":100}",
            "fluid: {\"model\":\"incompressible\",\"preset\":\"water\"}",
            "node \"a\" internal @ (0, 0, 0) data: {\"pressure\":200000,\"temperature\":300}",
            "node \"b\" internal @ (1, 0, 0) data: {\"pressure\":100000,\"temperature\":300}",
            "branch \"p1\": \"a\" -> \"b\" pipe data: {\"length\":1,\"diameter\":0.05,\"roughness\":1e-5}",
            "}",
            "",
        ]
        .join("\n");
        let result = parse_text(&text);
        expect_error(&result, "No boundary nodes defined");
        let semantic = result
            .errors
            .iter()
            .find(|e| e.message.contains("No boundary nodes"))
            .unwrap();
        assert_eq!(semantic.line, None);
    }

    #[test]
    fn attributes_validator_messages_to_entity_and_field_lines() {
        let logic = "logic: [{\"id\":\"r\",\"when\":\"1\"}]";
        let text = minimal_text(&[logic]);
        let result = parse_text_with_issue_validator(&text, &|_| {
            vec![
                ValidationIssue::other("Whole-document problem"),
                ValidationIssue::in_field(IssueField::Logic, "Logic rule r has a problem"),
                ValidationIssue::NodeUnknownGroup {
                    node: "a".into(),
                    group: "g".into(),
                },
                ValidationIssue::in_field(IssueField::Settings, "settings.dt must be positive"),
            ]
        });
        let line_for = |msg: &str| {
            result
                .errors
                .iter()
                .find(|e| e.message == msg)
                .unwrap()
                .line
        };
        assert_eq!(line_for("Whole-document problem"), None);
        assert_eq!(
            line_for("Logic rule r has a problem"),
            Some(line_of(&text, logic))
        );
        assert_eq!(
            line_for("Node a references unknown group: g"),
            Some(result.line_map["node:a"].start_line)
        );
        assert_eq!(
            line_for("settings.dt must be positive"),
            Some(line_of(
                &text,
                "settings: {\"mode\":\"steady\",\"tolerance\":1e-9,\"maxIterations\":100}"
            ))
        );
    }

    /// Every kind of attribution the text parser performs, driven through
    /// the real validator: if a validation message and the issue's subject or
    /// field drift apart, the message lands on the wrong line (or none).
    #[test]
    fn real_validator_issues_land_on_the_line_of_the_entity_or_field_they_name() {
        let node_line = "node \"c\" internal @ (50, 0, 0) data: {\"group\":\"ghostGroup\"}";
        let solid_line =
            "solid \"s\" solid @ (50, 50) data: {\"group\":\"ghostGroup\",\"temperature\":300}";
        let user_line = "branch \"u\": \"a\" -> \"b\" userComponent data: {\"component\":\"nope\"}";
        let logic_line = "logic: [{\"id\":\"r\",\"when\":\"\"}]";
        let controllers_line = "controllers: [{\"type\":\"register\",\"id\":\"k\",\"register\":\"r\",\"output\":{\"kind\":\"valvePosition\",\"id\":\"p1\"}}]";
        let fluids_line = "fluids: {\"x\":{\"model\":\"realFluid\"}}";
        let species_line = "species: {\"names\":[\"A\"],\"molecularWeights\":[0.03]}";
        let library_line = "componentLibrary: {\"bad\":{\"code\":\"defineComponent(\"}}";
        let cases: [(&str, &str); 8] = [
            (node_line, "Node c references unknown group: ghostGroup"),
            (
                solid_line,
                "Solid node s references unknown group: ghostGroup",
            ),
            (
                user_line,
                "User component u references unknown componentLibrary entry: nope",
            ),
            (
                logic_line,
                "Logic rule r when must be a non-empty expression string",
            ),
            (
                controllers_line,
                "Controllers require settings.mode \"transient\"",
            ),
            (fluids_line, "Named fluid \"x\" requires params.fluidName"),
            (
                species_line,
                "Species transport is only supported for idealGas fluid model",
            ),
            (
                library_line,
                "Component library \"bad\" code does not compile",
            ),
        ];
        for (record, fragment) in cases {
            let text = minimal_text(&[record]);
            let result = parse_text(&text);
            let issue = result
                .errors
                .iter()
                .find(|e| e.message.contains(fragment))
                .unwrap_or_else(|| {
                    panic!("no error containing {fragment:?}: {:#?}", result.errors)
                });
            assert_eq!(issue.line, Some(line_of(&text, record)), "{fragment}");
        }
    }

    #[test]
    fn typed_issues_and_message_text_agree_on_attribution() {
        let branch = ValidationIssue::BranchMissingNode {
            branch: "p1".into(),
            node: "ghost".into(),
        };
        assert_eq!(
            branch.to_string(),
            "Branch p1 references missing node: ghost"
        );
        assert_eq!(branch.subject(), Some((EntityKind::Branch, "p1")));
        let controllers = ValidationIssue::ControllersNeedTransient;
        assert_eq!(controllers.field(), Some(IssueField::Controllers));
        assert_eq!(controllers.subject(), None);
        let duplicate = ValidationIssue::DuplicateId {
            entity: EntityKind::Group,
            id: "g".into(),
        };
        assert_eq!(duplicate.to_string(), "Duplicate group id: g");
        assert_eq!((duplicate.subject(), duplicate.field()), (None, None));
    }

    #[test]
    fn a_panicking_validator_is_reported_not_propagated() {
        let result = parse_text_with_validator(&minimal_text(&[]), &|_| panic!("boom"));
        assert!(result.config.is_none());
        assert!(
            result
                .errors
                .iter()
                .any(|e| e.message.contains("validation failed unexpectedly: boom"))
        );
    }

    #[test]
    fn rejects_structural_decode_failures_and_attributes_them_to_the_entity_line() {
        // pressureSchedule pairs must be arrays: decode rejects nodes[2]-style paths.
        let node_line = "node \"n2\" boundary @ (5, 0, 0) data: {\"pressure\":1,\"temperature\":2,\"pressureSchedule\":[5]}";
        let result = parse_text(&minimal_text(&[node_line]));
        expect_error(&result, "config decode failed");
        let decode_err = result
            .errors
            .iter()
            .find(|e| e.message.contains("config decode failed"))
            .unwrap();
        assert_eq!(decode_err.line, Some(result.line_map["node:n2"].start_line));
    }

    #[test]
    fn attributes_unknown_field_errors_to_the_entity_line() {
        let node_line =
            "node \"n2\" boundary @ (5, 0) data: {\"pressure\":1,\"temperature\":2,\"presure\":3}";
        let result = parse_text(&minimal_text(&[node_line]));
        let decode_err = result
            .errors
            .iter()
            .find(|e| e.message.contains("presure"))
            .expect("unknown field reported");
        assert_eq!(
            decode_err.stage,
            openflume_core::text::ParseErrorStage::Decode
        );
        assert_eq!(decode_err.line, Some(result.line_map["node:n2"].start_line));
    }
}

/* ------------------------------------------------------------------ */
/* 4. Elevation (z) handling                                           */
/* ------------------------------------------------------------------ */

mod elevation {
    use super::*;

    fn z(value: f64) -> Option<PhysicalPosition> {
        Some(PhysicalPosition {
            z: Some(Param::Value(value)),
            ..Default::default()
        })
    }

    #[test]
    fn absent_position_z_remains_absent_explicit_zero_remains_zero() {
        let mut config = minimal_config();
        config.nodes[1].position = z(0.0);
        let (text, _, parsed) = expect_round_trip(&config);
        let lines: Vec<&str> = text.split('\n').collect();
        let line_a = lines.iter().find(|l| l.starts_with("node \"a\" ")).unwrap();
        let line_b = lines.iter().find(|l| l.starts_with("node \"b\" ")).unwrap();
        assert!(line_a.contains("@ (0, 0)"));
        assert!(!line_a.contains("\"position\""));
        assert!(line_b.contains("\"position\":{\"z\":0}"));
        assert_eq!(parsed.nodes[0].position, None);
        assert_eq!(parsed.nodes[1].position, z(0.0));
    }

    #[test]
    fn accepts_a_legacy_third_at_coordinate_as_position_z() {
        let text = serialize_text(&minimal_config()).replace(
            "node \"a\" boundary @ (0, 0)",
            "node \"a\" boundary @ (0, 0, 4.5)",
        );
        let result = parse_text(&text);
        let config = expect_ok(&result);
        let a = config.nodes.iter().find(|n| n.id == "a").unwrap();
        assert_eq!(a.position, z(4.5));
    }

    fn pipe_with_elevation(config: &mut NetworkConfig, elevation: f64) {
        config.branches[0].component = BranchComponent::Pipe {
            length: Param::Value(1.0),
            diameter: Param::Value(0.05),
            roughness: Param::Value(1e-5),
            elevation_change: Some(Param::Value(elevation)),
            inertia: None,
            friction_factor: None,
            diameter_out: None,
        };
    }

    fn elevation_change(config: &NetworkConfig) -> Option<f64> {
        match &config.branches[0].component {
            BranchComponent::Pipe {
                elevation_change, ..
            } => elevation_change.as_ref().map(Param::resolved),
            other => panic!("expected pipe, got {other:?}"),
        }
    }

    #[test]
    fn computes_elevation_change_derived_as_z_to_minus_z_from_from_a_hand_edited_payload() {
        let mut config = minimal_config();
        config.nodes[0].position = z(2.0);
        config.nodes[1].position = z(5.0);
        pipe_with_elevation(&mut config, 3.0);
        let (text, _) = serialize_text_with_line_map(&config);
        let edited = text.replace("\"elevationChange\":3", "\"elevationChange\":\"derived\"");
        assert_ne!(edited, text);
        let result = parse_text(&edited);
        assert_eq!(elevation_change(expect_ok(&result)), Some(5.0 - 2.0));
    }

    #[test]
    fn treats_a_missing_z_as_0_for_the_derived_marker() {
        let mut config = minimal_config();
        config.nodes[1].position = z(7.0);
        pipe_with_elevation(&mut config, 1.0);
        let (text, _) = serialize_text_with_line_map(&config);
        let edited = text.replace("\"elevationChange\":1", "\"elevationChange\":\"derived\"");
        let result = parse_text(&edited);
        assert_eq!(elevation_change(expect_ok(&result)), Some(7.0));
    }

    #[test]
    fn drops_the_derived_marker_on_unknown_endpoints_and_the_dangling_ref_is_reported() {
        let text = minimal_text(&[
            "branch \"p1\": \"a\" -> \"ghost\" pipe data: {\"length\":1,\"diameter\":0.05,\"roughness\":1e-5,\"elevationChange\":\"derived\"}",
        ]);
        expect_error(
            &parse_refs(&text),
            "Branch p1 references missing node: ghost",
        );
    }

    #[test]
    fn full_validator_reports_the_dangling_ref_under_a_derived_marker() {
        let text = minimal_text(&[
            "branch \"p1\": \"a\" -> \"ghost\" pipe data: {\"length\":1,\"diameter\":0.05,\"roughness\":1e-5,\"elevationChange\":\"derived\"}",
        ]);
        expect_error(
            &parse_text(&text),
            "Branch p1 references missing node: ghost",
        );
    }
}

/* ------------------------------------------------------------------ */
/* 5. Unit-preset compatibility (SI-only core)                         */
/* ------------------------------------------------------------------ */

mod unit_presets {
    use super::*;

    #[test]
    fn the_metric_engineering_preset_is_accepted_and_si_values_round_trip_bit_exactly() {
        // The preset is passed BY NAME, so this suite needs no UI-layer import.
        let metric = "Metric engineering".to_string();
        let migrated = fixtures()
            .into_iter()
            .find(|(n, _)| *n == "Water distribution network")
            .unwrap()
            .1;
        let si_text = serialize_text(&migrated);
        let metric_text = serialize_text_with_options(
            &migrated,
            &SerializeOptions {
                preset: Some(metric.clone()),
                ..Default::default()
            },
        );
        // No conversion and no display-unit decoration: byte-identical output.
        assert_eq!(metric_text, si_text);
        for unit in ["bar", "°C", "mm", "kg/h"] {
            assert!(!metric_text.contains(unit), "{unit}");
        }
        let result = parse_text_with_options(
            &metric_text,
            &ParseOptions {
                preset: Some(metric),
                ..Default::default()
            },
        );
        assert_eq!(expect_ok(&result), &migrated);
    }

    #[test]
    fn show_geometry_remains_compatibility_only_geometry_always_emitted() {
        let config = minimal_config();
        let with_flag = serialize_text_with_options(
            &config,
            &SerializeOptions {
                show_geometry: Some(false),
                ..Default::default()
            },
        );
        assert_eq!(with_flag, serialize_text(&config));
        assert!(with_flag.contains("@ (0, 0)"));
        let parsed = parse_text_with_options(
            &with_flag,
            &ParseOptions {
                show_geometry: Some(false),
                ..Default::default()
            },
        );
        assert_eq!(expect_ok(&parsed), &config);
    }
}

/* ------------------------------------------------------------------ */
/* 6. lineMap                                                          */
/* ------------------------------------------------------------------ */

mod line_map {
    use super::*;

    #[test]
    fn points_at_the_matching_entity_lines() {
        let migrated = fixtures()
            .into_iter()
            .find(|(n, _)| *n == "Heated pipe with radiating wall (conjugate HT)")
            .unwrap()
            .1;
        let (text, line_map) = serialize_text_with_line_map(&migrated);
        let lines: Vec<&str> = text.split('\n').collect();
        let mut checked = 0;
        for (key, range) in &line_map {
            let (kind, id) = key.split_once(':').unwrap();
            assert!(
                ["node", "solid", "branch", "conductor", "group"].contains(&kind),
                "{kind}"
            );
            assert!(range.start_line >= 1);
            assert_eq!(range.end_line, range.start_line); // single-line records
            let line = lines[range.start_line - 1];
            assert!(
                line.starts_with(&format!("{kind} {}", serde_json::to_string(id).unwrap())),
                "{line}"
            );
            checked += 1;
        }
        let expected_count = migrated.nodes.len()
            + migrated.solid_nodes.as_ref().map_or(0, Vec::len)
            + migrated.branches.len()
            + migrated.conductors.as_ref().map_or(0, Vec::len)
            + migrated.groups.as_ref().map_or(0, Vec::len);
        assert_eq!(checked, expected_count);
        assert!(checked > 0);

        // Parse-side line map agrees exactly.
        let parsed = parse_text(&text);
        assert!(parsed.errors.is_empty());
        assert_eq!(
            parsed.line_map.iter().collect::<Vec<_>>(),
            line_map.iter().collect::<Vec<_>>()
        );
    }
}

/* ------------------------------------------------------------------ */
/* 7. Presence metadata + uncommon content fixtures                    */
/* ------------------------------------------------------------------ */

mod optional_empty_entity_arrays {
    use super::*;

    fn with_empty_arrays() -> NetworkConfig {
        cfg(json!({
            "meta": { "name": "empty-arrays", "version": 2 },
            "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 50 },
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": [
                { "id": "a", "type": "boundary", "x": 0, "y": 0, "pressure": 200_000, "temperature": 300 },
                { "id": "b", "type": "boundary", "x": 10, "y": 0, "pressure": 100_000, "temperature": 300 },
            ],
            "solidNodes": [], "conductors": [], "groups": [], "notes": [],
            "logic": [], "registers": {},
            "branches": [
                { "id": "p", "from": "a", "to": "b",
                  "component": { "type": "pipe", "length": 1, "diameter": 0.05, "roughness": 0 } },
            ],
        }))
    }

    #[test]
    fn present_but_empty_arrays_survive_the_round_trip() {
        let config = with_empty_arrays();
        let (text, _, parsed) = expect_round_trip(&config);
        // Compact deterministic presence metadata is emitted...
        for marker in [
            "\nsolidNodes: []\n",
            "\nconductors: []\n",
            "\ngroups: []\n",
            "\nnotes: []\n",
        ] {
            assert!(text.contains(marker), "{marker:?}");
        }
        // ...and reconstructs the present-empty arrays exactly.
        assert_eq!(parsed.solid_nodes, Some(vec![]));
        assert_eq!(parsed.conductors, Some(vec![]));
        assert_eq!(parsed.groups, Some(vec![]));
        assert_eq!(parsed.notes, Some(vec![]));
        assert_eq!(parsed.logic, Some(vec![]));
        assert_eq!(parsed.registers.as_ref().map(|r| r.len()), Some(0));
    }

    #[test]
    fn absent_optional_arrays_remain_absent() {
        let mut config = with_empty_arrays();
        config.solid_nodes = None;
        config.conductors = None;
        config.groups = None;
        config.notes = None;
        let (text, _, parsed) = expect_round_trip(&config);
        for key in ["solidNodes:", "conductors:", "groups:", "notes:"] {
            assert!(!text.contains(key), "{key}");
        }
        assert!(parsed.solid_nodes.is_none());
        assert!(parsed.conductors.is_none());
        assert!(parsed.groups.is_none());
        assert!(parsed.notes.is_none());
    }

    #[test]
    fn rejects_a_marker_that_conflicts_with_records_of_the_same_category() {
        let text = minimal_text(&[
            "solidNodes: []",
            "solid \"s1\" solid @ (0, 0) data: {\"temperature\":300}",
        ]);
        expect_error(&parse_text(&text), "'solidNodes' declared empty");
    }

    #[test]
    fn round_trips_canvas_notes_including_multiline_text_and_a_group_pin() {
        let mut doc = minimal_json();
        doc["groups"] = json!([{ "id": "G1", "label": "Core", "x": 0, "y": 0 }]);
        doc["notes"] = json!([
            { "id": "NOTE1", "text": "Orifice Cd from Idelchik §4.\nRe-check above Re 1e5.", "x": 60, "y": -45 },
            { "id": "NOTE2", "text": "Ω: quoted \"review\" note", "x": 15, "y": 90,
              "width": 240, "height": 120, "group": "G1" },
        ]);
        let (text, _, parsed) = expect_round_trip(&cfg(doc));
        // Newlines and quotes ride inside the single-line JSON payload.
        assert!(
            text.contains(
                "note \"NOTE1\" @ (60, -45) data: {\"text\":\"Orifice Cd from Idelchik §4.\\nRe-check above Re 1e5.\"}"
            ),
            "{text}"
        );
        let notes = parsed.notes.unwrap();
        assert!(notes[0].text.contains('\n'));
        // An auto-sized note stays auto-sized; a resized one keeps its exact box.
        assert_eq!(notes[0].width, None);
        assert_eq!(notes[1].width, Some(240.0));
        assert_eq!(notes[1].height, Some(120.0));
        assert_eq!(notes[1].group.as_deref(), Some("G1"));
    }

    #[test]
    fn rejects_a_note_size_that_could_not_be_rendered() {
        expect_error(
            &parse_text(&minimal_text(&[
                "note \"NOTE1\" @ (0, 0) data: {\"text\":\"hi\",\"width\":0}",
            ])),
            "notes[0].width",
        );
        expect_error(
            &parse_text(&minimal_text(&[
                "note \"NOTE1\" @ (0, 0) data: {\"text\":\"hi\",\"height\":\"tall\"}",
            ])),
            "notes[0].height",
        );
    }

    #[test]
    fn rejects_a_note_record_whose_data_payload_repeats_a_record_line_key() {
        expect_error(
            &parse_text(&minimal_text(&[
                "note \"NOTE1\" @ (0, 0) data: {\"text\":\"hi\",\"x\":5}",
            ])),
            "data payload contains reserved key \"x\"",
        );
    }

    #[test]
    fn rejects_a_note_without_text_at_the_decode_boundary() {
        expect_error(
            &parse_text(&minimal_text(&["note \"NOTE1\" @ (0, 0) data: {}"])),
            "notes[0].text",
        );
    }

    #[test]
    fn rejects_a_non_empty_or_duplicate_marker() {
        expect_error(
            &parse_text(&minimal_text(&["groups: [{\"id\":\"g\"}]"])),
            "'groups' marker must be the empty array literal",
        );
        expect_error(
            &parse_text(&minimal_text(&["conductors: []", "conductors: []"])),
            "duplicate 'conductors' marker",
        );
    }
}

mod uncommon_top_level_and_nested_content {
    use super::*;

    fn uncommon_config() -> NetworkConfig {
        cfg(json!({
            "meta": { "name": "Fixture: uncommon content \"Ω\"", "version": 2 },
            "closureParams": { "solidCpScale": 1.05 },
            "settings": {
                "mode": "transient", "dt": 0.05, "endTime": 1, "tolerance": 1e-9,
                "maxIterations": 100, "relaxation": 0.9,
                "gravity": { "x": 0, "y": -9.80665, "z": 0 },
                "timeStepping": "fixed", "steadySolver": "ptc",
                "globalization": "trustRegion", "jacobian": "hybrid",
            },
            "fluid": { "model": "idealGas", "params": { "R": 296.8, "gamma": 1.4, "mu": 2.2e-5, "cp": 1040 } },
            "species": {
                "names": ["N2", "O2"],
                "molecularWeights": [0.028, 0.032],
                "cp": [1040, 918],
                "formationEnthalpy": [0, 0],
                "viscosity": [1.8e-5, 2.0e-5],
                "reactions": [{
                    "reactants": { "N2": 1 }, "products": { "O2": 1 },
                    "A": 0, "b": 0, "Ea": 0, "heatOfReaction": 0,
                }],
            },
            "registers": { "throttle": 0.5 },
            "logic": [{ "id": "bump", "on": "stepAccepted", "when": "1", "set": { "throttle": "throttle + 0" } }],
            "controllers": [{
                "id": "pid1", "type": "pid",
                "sense": { "kind": "branch", "id": "b2", "quantity": "massFlow" },
                "setpoint": 0.2,
                "gains": { "kp": 0.1, "ki": 0.01, "kd": 0 },
                "output": { "kind": "flowRate", "id": "b1" },
                "limits": { "min": 0, "max": 1 },
                "initialOutput": 0.1,
            }],
            "componentLibrary": {
                "my-k": {
                    "format": "defineComponent",
                    "description": "K-factor resistance with\nmultiline description",
                    "metadata": {
                        "name": "my-k", "label": "My K",
                        "params": [{ "name": "K", "default": 1, "min": 0 }],
                    },
                    "code": "const metadata = #{\n  name: \"my-k\", label: \"My K\",\n  params: [ #{ name: \"K\", \"default\": 1.0, min: 0.0 } ],\n};\nfn pressure_drop(args) { args.params.K }",
                },
            },
            "groups": [{ "id": "G1", "label": "Core Ω group", "x": 10, "y": 20 }],
            "nodes": [
                { "id": "in", "type": "boundary", "group": "G1", "x": 0, "y": 0, "position": { "z": 0 },
                  "pressure": 300_000, "temperature": 300,
                  "massFractions": { "N2": 0.8, "O2": 0.2 },
                  "pressureSchedule": [[0, 300_000]], "label": "Inlet \"A\"" },
                { "id": "mid", "type": "internal", "x": 100, "y": 0,
                  "pressure": 250_000, "temperature": 300, "volume": 0.01 },
                { "id": "out", "type": "boundary", "x": 200, "y": 0, "position": { "z": -2.5 },
                  "pressure": 100_000, "temperature": 280 },
            ],
            "solidNodes": [
                { "id": "wall", "type": "solid", "x": 100, "y": 50, "temperature": 350, "mass": 0.5,
                  "cp": { "table": [[200, 400], [400, 500]] }, "heatInput": 10 },
                { "id": "amb", "type": "ambient", "x": 100, "y": -50, "temperature": 290,
                  "temperatureSchedule": [[0, 290], [1, 295]] },
            ],
            "branches": [
                { "id": "b1", "from": "in", "to": "mid",
                  "component": { "type": "flowSource", "massFlow": 0.1,
                                 "massFlowSchedule": [[0, 0.1], [1, 0.2]] } },
                { "id": "b2", "from": "mid", "to": "out",
                  "component": { "type": "dpTable", "points": [[0, 0], [0.1, 50_000], [0.2, 120_000]],
                                 "extrapolate": "clamp" },
                  "label": "Tabulated ΔP" },
                { "id": "b3", "from": "in", "to": "out",
                  "component": { "type": "userComponent", "component": "my-k",
                                 "params": { "K": 1.5 }, "area": 1e-4 } },
            ],
            "conductors": [
                { "id": "cd1", "from": "wall", "to": "amb",
                  "type": { "kind": "conduction", "k": { "material": "ofhc-copper" },
                            "area": 0.01, "length": 0.2 } },
                { "id": "cv1", "from": "wall", "to": "mid",
                  "type": { "kind": "convection", "h": 25, "area": 0.05 } },
                { "id": "r1", "from": "wall", "to": "amb",
                  "type": { "kind": "radiation", "emissivity": 0.5, "area": 0.02, "viewFactor": 0.5 },
                  "label": "rad" },
            ],
        }))
    }

    #[test]
    fn round_trips_exactly_with_zero_errors() {
        expect_round_trip(&uncommon_config());
    }

    #[test]
    fn serialization_is_stable_after_parse() {
        let config = uncommon_config();
        let (first_text, _) = serialize_text_with_line_map(&config);
        let parsed = parse_text(&first_text);
        let parsed = expect_ok(&parsed);
        let (second_text, _) = serialize_text_with_line_map(parsed);
        assert_eq!(second_text, first_text);
    }
}

mod named_fluids_map {
    use super::*;

    #[test]
    fn round_trips_fluids_and_node_fluid_in_data_json() {
        let mut doc = minimal_json();
        doc["fluids"] = json!({
            "oil": { "model": "incompressible", "params": { "rho": 850, "mu": 0.03, "cp": 2000 } },
        });
        for node in doc["nodes"].as_array_mut().unwrap() {
            node["fluid"] = json!("oil");
        }
        let config = cfg(doc);
        let (text, _) = serialize_text_with_line_map(&config);
        assert!(text.contains("fluids: "));
        assert!(text.contains("\"oil\""));
        assert!(text.contains("\"fluid\":\"oil\""));
        let parsed = parse_text(&text);
        assert_eq!(expect_ok(&parsed), &config);
    }
}

mod simulation_variants {
    use super::*;

    fn variants(value: Value) -> Vec<VariantSpec> {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn round_trips_the_variants_field_as_a_singleton_line() {
        let mut config = minimal_config();
        config.variants = Some(variants(json!([
            { "id": "cold", "name": "Cold day",
              "patch": { "settings": { "tolerance": 1e-9 },
                         "nodes": { "a": { "temperature": 250 } },
                         "removed": ["nope"] } },
            { "id": "asis", "name": "As designed" },
        ])));
        let (text, _) = serialize_text_with_line_map(&config);
        assert!(text.contains("variants: "));
        assert!(text.contains("\"Cold day\""));
        let parsed = parse_text(&text);
        assert_eq!(expect_ok(&parsed), &config);
    }

    #[test]
    fn is_emitted_last_after_component_library() {
        let mut config = minimal_config();
        config.registers = Some([("x".to_string(), 1.0)].into_iter().collect());
        config.variants = Some(variants(json!([{ "id": "v", "name": "V" }])));
        let (text, _) = serialize_text_with_line_map(&config);
        let lines: Vec<&str> = text.split('\n').collect();
        let variants_at = lines
            .iter()
            .position(|l| l.starts_with("variants: "))
            .unwrap();
        let registers_at = lines
            .iter()
            .position(|l| l.starts_with("registers: "))
            .unwrap();
        assert!(variants_at > registers_at);
    }

    #[test]
    fn leaves_files_without_variants_byte_identical() {
        // The field is optional and absent by default, so every model written
        // before variants existed still serializes exactly as it did.
        let config = minimal_config();
        assert!(!serialize_text(&config).contains("variants"));
        let mut with_empty = config.clone();
        with_empty.variants = Some(vec![]);
        // A present-but-empty list is a real (if unusual) state and survives.
        let parsed = parse_text(&serialize_text(&with_empty));
        assert_eq!(parsed.config.as_ref(), Some(&with_empty));
    }

    #[test]
    fn re_serializes_stably() {
        let mut config = minimal_config();
        config.variants = Some(variants(json!([{
            "id": "v", "name": "V",
            "patch": { "added": { "nodes": [{
                "id": "extra", "type": "boundary", "x": 9, "y": 9, "pressure": 1e5, "temperature": 300,
            }] } },
        }])));
        let (first_text, _) = serialize_text_with_line_map(&config);
        let parsed = parse_text(&first_text);
        let parsed = expect_ok(&parsed);
        assert_eq!(serialize_text_with_line_map(parsed).0, first_text);
    }

    #[test]
    fn rejects_a_structurally_invalid_variant_at_the_decode_boundary() {
        let text =
            serialize_text(&minimal_config()).replacen("}\n", "variants: [{\"id\":\"v\"}]\n}\n", 1);
        let parsed = parse_text(&text);
        assert!(!parsed.errors.is_empty());
        assert!(parsed.config.is_none());
    }
}

/* ------------------------------------------------------------------ */
/* 8. Never-panic robustness                                           */
/* ------------------------------------------------------------------ */

mod parse_text_never_panics {
    use super::*;

    fn base() -> String {
        serialize_text(&fixtures().into_iter().next().unwrap().1)
    }

    #[test]
    fn handles_degenerate_and_binary_ish_inputs() {
        let base = base();
        let samples: Vec<String> = vec![
            "".into(),
            "\n".into(),
            " ".into(),
            "}".into(),
            "{".into(),
            "\"".into(),
            "\\".into(),
            "a\u{0}b\u{1}".into(),
            HEADER.into(),
            format!("{HEADER}\nnetwork \"x\" {{"),
            format!("{HEADER}\nnetwork \"x\" {{\n}}\n}}\n"),
            format!("{HEADER}\nnetwork \"x\" {{\nnode \"n\" boundary @ (0, 0, 0) data: }}\n}}\n"),
            format!("{HEADER}\nnetwork \"x\" {{\nnode \"\" boundary @ (0, 0, 0) data: {{}}\n}}\n"),
            format!("{HEADER}\nnetwork \"\\u00e9\" {{\n}}\n"),
            format!("\u{feff}{base}"),  // BOM-prefixed
            base.replace('\n', "\r\n"), // CRLF
            "x".repeat(100_000),
            // Deeply nested JSON must hit the parser's recursion limit, not the stack.
            format!(
                "{HEADER}\nnetwork \"x\" {{\nregisters: {}{}\n}}\n",
                "[".repeat(100_000),
                "]".repeat(100_000)
            ),
        ];
        for s in &samples {
            let result = parse_text(s);
            // Every failure is a ParseError; the line map is always present.
            let _ = (&result.errors, &result.line_map);
        }
    }

    #[test]
    fn tolerates_crlf_line_endings_and_surrounding_whitespace() {
        let config = fixtures().into_iter().next().unwrap().1;
        let crlf = serialize_text(&config).replace('\n', "\r\n");
        assert_eq!(expect_ok(&parse_text(&crlf)), &config);
        let indented: String = serialize_text(&config)
            .split('\n')
            .map(|l| {
                if l.is_empty() {
                    String::new()
                } else {
                    format!("  \t{l}  ")
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
            .replacen("  \t// Fluid", "// Fluid", 1);
        assert_eq!(expect_ok(&parse_text(&indented)), &config);
    }

    #[test]
    fn handles_every_line_boundary_truncation_of_a_valid_document() {
        let base = base();
        let lines: Vec<&str> = base.split('\n').collect();
        for i in 0..=lines.len() {
            let prefix = lines[..i].join("\n");
            let _ = parse_text(&prefix);
        }
    }

    #[test]
    fn handles_deterministic_pseudo_random_mutations_of_a_valid_document() {
        // Seeded LCG — no unseeded randomness in tests.
        let mut state: u64 = 0x2f6e2b1;
        let mut rand = move || -> f64 {
            state = state.wrapping_mul(1103515245).wrapping_add(12345) & 0x7fff_ffff;
            state as f64 / 0x7fff_ffff as f64
        };
        let alphabet: Vec<char> = "{}[]\",:->@data nodbrchq0123456789.eE\\\t"
            .chars()
            .collect();
        let base = base();
        for _ in 0..300 {
            let mut chars: Vec<char> = base.chars().collect();
            let mutations = 1 + (rand() * 6.0) as usize;
            for _ in 0..mutations {
                let pos = (rand() * chars.len() as f64) as usize;
                let pos = pos.min(chars.len().saturating_sub(1));
                let op = rand();
                let pick =
                    alphabet[((rand() * alphabet.len() as f64) as usize).min(alphabet.len() - 1)];
                if op < 0.4 && chars.len() > 1 {
                    chars.remove(pos);
                } else if op < 0.8 {
                    chars.insert(pos, pick);
                } else {
                    chars[pos] = pick;
                }
            }
            let mutated: String = chars.into_iter().collect();
            let result = parse_text(&mutated);
            for err in &result.errors {
                assert_eq!(
                    err.severity,
                    openflume_core::text::ParseErrorSeverity::Error
                );
                if let Some(line) = err.line {
                    assert!(line >= 1);
                }
            }
        }
    }
}
