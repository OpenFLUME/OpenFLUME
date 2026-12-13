//! Port of src/core/__tests__/rewriteIds.test.ts — entity-id rewriting inside
//! user formula expressions: exact-span in-place replacement,
//! formatting/quote-style preservation, register exclusion, escaping,
//! malformed-input tolerance, and segmentation round-trip invariants after
//! rewriting.

use openflume_core::usercode::formula_tokens::{
    FormulaAccessor, FormulaChip, FormulaSegment, segment_formula, source_from_segments,
};
use openflume_core::usercode::rewrite_ids::rewrite_expression_ids;
use std::collections::HashMap;

fn map(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

/// Collect the chips of a segmentation result.
fn chips_of(segments: &[FormulaSegment]) -> Vec<&FormulaChip> {
    segments.iter().filter_map(FormulaSegment::chip).collect()
}

#[test]
fn rewrites_a_single_reference_id_in_place() {
    assert_eq!(
        rewrite_expression_ids("pipe('seg1').length", &map(&[("seg1", "seg2")])),
        "pipe('seg2').length"
    );
}

#[test]
fn rewrites_multiple_references_across_different_accessors_in_one_expression() {
    let src = "pipe('seg1').length + node('n1').volume * bend('b1').angle";
    let out = rewrite_expression_ids(src, &map(&[("seg1", "seg2"), ("n1", "n2"), ("b1", "b2")]));
    assert_eq!(
        out,
        "pipe('seg2').length + node('n2').volume * bend('b2').angle"
    );
}

#[test]
fn preserves_arithmetic_operators_and_irregular_whitespace_byte_for_byte() {
    let src = "pipe('seg1').length  *   2 +\t node('n1').volume";
    let out = rewrite_expression_ids(src, &map(&[("seg1", "seg2"), ("n1", "n2")]));
    assert_eq!(out, "pipe('seg2').length  *   2 +\t node('n2').volume");
}

#[test]
fn replaces_only_the_id_literal_keeping_whitespace_inside_the_reference_untouched() {
    let src = "  pipe( 'seg1' ) . length * 2";
    let out = rewrite_expression_ids(src, &map(&[("seg1", "seg2")]));
    assert_eq!(out, "  pipe( 'seg2' ) . length * 2");
}

#[test]
fn applies_the_plain_id_map_to_every_entity_accessor_even_on_cross_accessor_id_collisions() {
    // Documented semantics: the map is keyed by PLAIN id (not accessor+id).
    // Fluid/solid node ids share a namespace and branch ids another, but a
    // pipe literally named 'n1' collides with the node 'n1' here — both are
    // remapped. Callers build a disjoint map per authoring operation, so
    // such collisions cannot arise in practice.
    let src = "pipe('n1').length + node('n1').volume";
    let out = rewrite_expression_ids(src, &map(&[("n1", "n2")]));
    assert_eq!(out, "pipe('n2').length + node('n2').volume");
}

#[test]
fn never_rewrites_reg_references_registers_are_not_entities() {
    let src = "reg('x') + pipe('x').length";
    let out = rewrite_expression_ids(src, &map(&[("x", "y")]));
    assert_eq!(out, "reg('x') + pipe('y').length");
    // A lone register reference stays untouched even when its name is mapped.
    assert_eq!(
        rewrite_expression_ids("reg('k')", &map(&[("k", "v")])),
        "reg('k')"
    );
}

#[test]
fn escapes_replacement_ids_containing_a_single_quote() {
    let src = "pipe('a').length";
    let out = rewrite_expression_ids(src, &map(&[("a", "it's")]));
    assert_eq!(out, r"pipe('it\'s').length");
    // …and the result still segments with the decoded id.
    assert_eq!(chips_of(&segment_formula(&out))[0].id, "it's");
}

#[test]
fn escapes_replacement_ids_containing_a_backslash() {
    let src = "pipe('a').length";
    let out = rewrite_expression_ids(src, &map(&[("a", "c\\d")]));
    assert_eq!(out, r"pipe('c\\d').length");
    assert_eq!(chips_of(&segment_formula(&out))[0].id, "c\\d");
}

#[test]
fn handles_replacement_ids_containing_spaces_and_both_quote_kinds() {
    assert_eq!(
        rewrite_expression_ids("pipe('a b').length", &map(&[("a b", "c d")])),
        "pipe('c d').length"
    );
    // A double quote needs no escaping inside a single-quoted literal.
    let out = rewrite_expression_ids("pipe('a').length", &map(&[("a", "say \"hi\"")]));
    assert_eq!(out, "pipe('say \"hi\"').length");
    // Both quotes at once: the active quote is escaped, the other stays literal.
    let both = rewrite_expression_ids("pipe('a').length", &map(&[("a", "q'\"w")]));
    assert_eq!(both, r#"pipe('q\'"w').length"#);
}

#[test]
fn matches_ids_by_their_decoded_value_escapes_in_the_source_resolved() {
    let src = r"pipe('we\'ird').length + pipe('x\\y').roughness";
    let out = rewrite_expression_ids(src, &map(&[("we'ird", "plain"), ("x\\y", "z")]));
    assert_eq!(out, "pipe('plain').length + pipe('z').roughness");
}

#[test]
fn round_trips_double_quoted_references_preserving_the_quote_style() {
    assert_eq!(
        rewrite_expression_ids("pipe(\"seg1\").length", &map(&[("seg1", "seg2")])),
        "pipe(\"seg2\").length"
    );
    // A single quote inside a double-quoted literal needs no escaping.
    let out = rewrite_expression_ids("pipe(\"a\").length", &map(&[("a", "it's")]));
    assert_eq!(out, "pipe(\"it's\").length");
}

#[test]
fn never_panics_on_malformed_or_partial_input_and_leaves_it_unchanged() {
    let m = map(&[("seg1", "seg2"), ("a", "b")]);
    let cases = [
        "pipe('seg1'",     // unterminated / missing close paren
        "pipe(",           // lone partial call
        "pipe('seg1').",   // dangling property dot
        "pipe('seg1')",    // bare call, no property — not a complete reference
        "",                // empty
        "   ",             // whitespace only
        "1 +* 2",          // operator garbage
        "pipe('a' + 'b')", // non-literal argument shape
    ];
    for src in cases {
        assert_eq!(rewrite_expression_ids(src, &m), src, "{src}");
    }
}

#[test]
fn returns_the_source_unchanged_for_an_empty_map() {
    let src = "pipe('seg1').length + reg('k')";
    assert_eq!(rewrite_expression_ids(src, &HashMap::new()), src);
}

#[test]
fn returns_the_source_unchanged_when_no_chip_id_matches_the_map() {
    let src = "pipe('seg1').length + node('n1').volume";
    assert_eq!(rewrite_expression_ids(src, &map(&[("other", "x")])), src);
}

#[test]
fn preserves_chained_properties_on_nested_references() {
    assert_eq!(
        rewrite_expression_ids(
            "conductor('c1').correlation.diameter",
            &map(&[("c1", "c2")])
        ),
        "conductor('c2').correlation.diameter"
    );
}

#[test]
fn never_touches_property_names_that_collide_with_mapped_ids() {
    let m = map(&[("length", "x"), ("diameter", "y"), ("correlation", "z")]);
    assert_eq!(
        rewrite_expression_ids("pipe('seg1').length", &m),
        "pipe('seg1').length"
    );
    assert_eq!(
        rewrite_expression_ids("conductor('c1').correlation.diameter", &m),
        "conductor('c1').correlation.diameter"
    );
    // …while an id that happens to equal a property name IS rewritten.
    let renamed = rewrite_expression_ids("pipe('seg1').length", &map(&[("seg1", "length")]));
    assert_eq!(renamed, "pipe('length').length");
    assert_eq!(chips_of(&segment_formula(&renamed))[0].id, "length");
}

#[test]
fn restores_the_original_source_when_a_map_is_followed_by_its_inverse() {
    let src = "pipe('seg1').length * node('n1').volume + reg('scale')";
    let forward = map(&[("seg1", "seg2"), ("n1", "n2")]);
    let inverse = map(&[("seg2", "seg1"), ("n2", "n1")]);
    let rewritten = rewrite_expression_ids(src, &forward);
    assert_eq!(
        rewritten,
        "pipe('seg2').length * node('n2').volume + reg('scale')"
    );
    assert_eq!(rewrite_expression_ids(&rewritten, &inverse), src);
}

#[test]
fn keeps_segmentation_round_trip_invariants_after_rewriting() {
    let cases: Vec<(&str, HashMap<String, String>)> = vec![
        ("heatedPipe('hx').ua", map(&[("hx", "hx-2")])),
        (
            "  pipe( 'a' ) . diameter  * conductor('w').correlation.flowArea",
            map(&[("a", "b"), ("w", "w2")]),
        ),
        (
            r"node('a\'b').volume >= 1e-3 && solid('s').mass < 10",
            map(&[("a'b", "c"), ("s", "s2")]),
        ),
        (
            "branch('b').area - reg('k') + bend('b').angle",
            map(&[("b", "b2")]),
        ),
    ];
    for (src, m) in &cases {
        let out = rewrite_expression_ids(src, m);
        // The rewritten source still reproduces itself through segmentation.
        assert_eq!(
            source_from_segments(&out, &segment_formula(&out)),
            out,
            "{src}"
        );
        let before_segs = segment_formula(src);
        let after_segs = segment_formula(&out);
        let before = chips_of(&before_segs);
        let after = chips_of(&after_segs);
        // Same chips in the same order, property chains untouched…
        assert_eq!(after.len(), before.len(), "{src}");
        for i in 0..before.len() {
            assert_eq!(after[i].accessor, before[i].accessor);
            assert_eq!(after[i].properties, before[i].properties);
            let expected_id = if before[i].accessor == FormulaAccessor::Reg {
                before[i].id.clone()
            } else {
                m.get(&before[i].id)
                    .cloned()
                    .unwrap_or(before[i].id.clone())
            };
            assert_eq!(after[i].id, expected_id);
        }
        // …and every non-chip character survives verbatim: stripping chip
        // spans from both sources must yield the same text skeleton.
        let skeleton = |s: &str, segs: &[FormulaSegment]| -> String {
            segs.iter()
                .filter(|seg| matches!(seg, FormulaSegment::Text { .. }))
                .map(|seg| &s[seg.start()..seg.end()])
                .collect()
        };
        assert_eq!(
            skeleton(&out, &after_segs),
            skeleton(src, &before_segs),
            "{src}"
        );
    }
}
