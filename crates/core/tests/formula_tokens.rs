//! Port of src/core/__tests__/formulaTokens.test.ts.
//!
//! Spans are byte offsets here (UTF-16 offsets in the TS); every source in the
//! suite is ASCII except labels, so the expected offsets are unchanged.

use openflume_core::usercode::formula_tokens::{
    FormulaAccessor, FormulaChip, FormulaSegment, FormulaToken, FormulaTokenKind,
    explode_segment_source, remove_segment_source, segment_formula, source_from_segments,
    tokenize_formula,
};

fn tok(kind: FormulaTokenKind, start: usize, end: usize, value: &str) -> FormulaToken {
    FormulaToken {
        kind,
        start,
        end,
        value: value.to_string(),
    }
}

/// Collect the chip segments of a segmentation result.
fn chips_of(segments: &[FormulaSegment]) -> Vec<(usize, usize, &FormulaChip)> {
    segments
        .iter()
        .filter_map(|s| match s {
            FormulaSegment::Chip { start, end, chip } => Some((*start, *end, chip)),
            FormulaSegment::Text { .. } => None,
        })
        .collect()
}

mod tokenize_formula_ {
    use super::*;
    use FormulaTokenKind::*;

    #[test]
    fn tokenizes_numbers_strings_idents_ops_and_punctuation_with_exact_spans() {
        let src = r#"pipe('a').diameter * 1.5e-3 + node("n1").volume"#;
        let tokens = tokenize_formula(src);
        // Every token value is its exact source slice and tokens are ordered.
        let mut prev_end = 0;
        for t in &tokens {
            assert_eq!(t.value, &src[t.start..t.end]);
            assert!(t.start >= prev_end);
            prev_end = t.end;
        }
        let kinds: Vec<_> = tokens.iter().map(|t| t.kind).collect();
        assert_eq!(
            kinds,
            vec![
                Ident,  // pipe
                Punct,  // (
                String, // 'a'
                Punct,  // )
                Punct,  // .
                Ident,  // diameter
                Op,     // *
                Number, // 1.5e-3
                Op,     // +
                Ident,  // node
                Punct,  // (
                String, // "n1"
                Punct,  // )
                Punct,  // .
                Ident,  // volume
            ]
        );
    }

    #[test]
    fn handles_numbers_multi_char_operators_whitespace_and_unknown_chars() {
        let tokens = tokenize_formula("  42 >= .5 && # ");
        assert_eq!(
            tokens,
            vec![
                tok(Number, 2, 4, "42"),
                tok(Op, 5, 7, ">="),
                tok(Number, 8, 10, ".5"),
                tok(Op, 11, 13, "&&"),
                tok(Unknown, 14, 15, "#"),
            ]
        );
    }

    #[test]
    fn never_panics_and_stays_tolerant_on_malformed_input() {
        for src in [
            "",
            "(",
            ")",
            ",",
            ".",
            "'unterminated",
            "\"",
            "\\",
            "1e",
            "1e+",
            "..",
            "pipe('x",
            // non-ASCII must not split a character
            "é",
            "'é",
            "'\\é",
            "pipe('é').ü",
            "日本語 + 1",
        ] {
            let tokens = tokenize_formula(src);
            for t in &tokens {
                assert_eq!(t.value, &src[t.start..t.end]);
            }
        }
        // Unterminated string becomes a string token running to end of source.
        assert_eq!(
            tokenize_formula("a + 'x"),
            vec![
                tok(Ident, 0, 1, "a"),
                tok(Op, 2, 3, "+"),
                tok(String, 4, 6, "'x"),
            ]
        );
    }
}

mod segment_formula_ {
    use super::*;

    #[test]
    fn recognizes_a_standard_reference_chip_with_exact_span() {
        let src = "pipe('inlet').diameter";
        let segments = segment_formula(src);
        assert_eq!(
            segments,
            vec![FormulaSegment::Chip {
                start: 0,
                end: src.len(),
                chip: FormulaChip {
                    accessor: FormulaAccessor::Pipe,
                    id: "inlet".to_string(),
                    id_start: 5,
                    id_end: 12,
                    properties: vec!["diameter".to_string()],
                    label: "inlet · diameter".to_string(),
                },
            }]
        );
    }

    #[test]
    fn recognizes_every_accessor_and_double_quoted_ids() {
        for accessor in [
            FormulaAccessor::Pipe,
            FormulaAccessor::HeatedPipe,
            FormulaAccessor::Bend,
            FormulaAccessor::Branch,
            FormulaAccessor::Node,
            FormulaAccessor::Conductor,
            FormulaAccessor::Solid,
        ] {
            let src = format!("{}(\"id-1\").area", accessor.as_str());
            let segments = segment_formula(&src);
            let chips = chips_of(&segments);
            assert_eq!(chips.len(), 1);
            assert_eq!(chips[0].2.accessor, accessor);
            assert_eq!(chips[0].2.id, "id-1");
            assert_eq!(chips[0].2.properties, vec!["area"]);
            assert_eq!(&src[chips[0].0..chips[0].1], src);
        }
        // reg is a complete reference without a property chain.
        let segments = segment_formula("reg('coolant flow')");
        let chips = chips_of(&segments);
        assert_eq!(chips.len(), 1);
        assert_eq!(
            *chips[0].2,
            FormulaChip {
                accessor: FormulaAccessor::Reg,
                id: "coolant flow".to_string(),
                id_start: 4,
                id_end: 18,
                properties: vec![],
                label: "coolant flow".to_string(),
            }
        );
    }

    #[test]
    fn supports_nested_property_chains_like_conductor_correlation_properties() {
        let src = "conductor('wall1').correlation.diameter";
        let segments = segment_formula(src);
        assert_eq!(
            segments,
            vec![FormulaSegment::Chip {
                start: 0,
                end: src.len(),
                chip: FormulaChip {
                    accessor: FormulaAccessor::Conductor,
                    id: "wall1".to_string(),
                    id_start: 10,
                    id_end: 17,
                    properties: vec!["correlation".to_string(), "diameter".to_string()],
                    label: "wall1 · diameter".to_string(),
                },
            }]
        );
    }

    #[test]
    fn segments_multiple_chips_mixed_with_operators_and_text() {
        let src = "0.5 * pipe('a').roughness / node('n1').volume + reg('k')";
        let segments = segment_formula(src);
        let chips = chips_of(&segments);
        assert_eq!(chips.len(), 3);
        assert_eq!(chips[0].2.accessor, FormulaAccessor::Pipe);
        assert_eq!(chips[0].2.id, "a");
        assert_eq!(chips[0].2.properties, vec!["roughness"]);
        assert_eq!(chips[1].2.accessor, FormulaAccessor::Node);
        assert_eq!(chips[1].2.id, "n1");
        assert_eq!(chips[1].2.properties, vec!["volume"]);
        assert_eq!(chips[2].2.accessor, FormulaAccessor::Reg);
        assert_eq!(chips[2].2.id, "k");
        assert!(chips[2].2.properties.is_empty());
        // Chip spans hold exactly the reference source text.
        assert_eq!(&src[chips[0].0..chips[0].1], "pipe('a').roughness");
        assert_eq!(&src[chips[1].0..chips[1].1], "node('n1').volume");
        assert_eq!(&src[chips[2].0..chips[2].1], "reg('k')");
        // Text segments carry the operators/operands between the chips.
        let texts: Vec<&str> = segments
            .iter()
            .filter(|s| matches!(s, FormulaSegment::Text { .. }))
            .map(|s| &src[s.start()..s.end()])
            .collect();
        assert_eq!(texts, vec!["0.5 * ", " / ", " + "]);
    }

    #[test]
    fn decodes_escape_sequences_in_chip_ids_without_normalizing_the_source() {
        let src = r"node('a\'b').volume";
        let segments = segment_formula(src);
        let chips = chips_of(&segments);
        assert_eq!(chips.len(), 1);
        assert_eq!(chips[0].2.id, "a'b");
        assert_eq!(&src[chips[0].0..chips[0].1], src);
    }

    #[test]
    fn exposes_the_exact_id_literal_span_quotes_included_on_every_chip() {
        // slice(id_start, id_end) is the literal as written, so in-place
        // rewrites can preserve the original quote style (see rewrite_ids).
        let cases: [(&str, &str); 6] = [
            ("pipe('inlet').diameter", "'inlet'"),
            (r#"node("n1").volume"#, r#""n1""#),
            (r"node('a\'b').volume", r"'a\'b'"),
            ("  pipe( 'a' ) . diameter  ", "'a'"),
            ("reg('coolant flow')", "'coolant flow'"),
            ("conductor('w').correlation.diameter", "'w'"),
        ];
        for (src, literal) in cases {
            let segments = segment_formula(src);
            let chips = chips_of(&segments);
            assert_eq!(chips.len(), 1, "{src}");
            let (start, end, chip) = chips[0];
            assert_eq!(&src[chip.id_start..chip.id_end], literal);
            // The span always sits inside the chip's own span.
            assert!(chip.id_start >= start);
            assert!(chip.id_end <= end);
        }
    }

    #[test]
    fn keeps_malformed_and_incomplete_references_as_plain_text() {
        let cases = [
            "pipe(name).diameter",    // non-literal id argument
            "pipe().diameter",        // missing argument
            "pipe(12).diameter",      // numeric argument
            "pipe('a').",             // dangling property dot
            "pipe('a'",               // unterminated string / missing close paren
            "pipe('a')",              // bare call, no property
            "pipe 'a'.diameter",      // missing parens
            "pipe('a','b').diameter", // extra argument
            "piper('a').diameter",    // unknown accessor name
            "pipe(('a')).diameter",   // parenthesized argument
            "pipe(",                  // lone partial call
        ];
        for src in cases {
            let segments = segment_formula(src);
            assert_eq!(chips_of(&segments).len(), 0, "{src}");
            assert_eq!(source_from_segments(src, &segments), src);
        }
        // Whole-source plain text when nothing segments.
        assert_eq!(
            segment_formula("1 + 2 * x"),
            vec![FormulaSegment::Text { start: 0, end: 9 }]
        );
        assert_eq!(segment_formula(""), vec![]);
    }

    #[test]
    fn rejects_the_incomplete_reference_but_keeps_the_rest_of_the_formula_segmented() {
        let src = "pipe('x + node('n1').volume";
        let segments = segment_formula(src);
        // `pipe('x` is incomplete (string swallows ` + node('n1'` …); the
        // remaining `).volume` tail stays text too. Nothing panics.
        assert_eq!(chips_of(&segments).len(), 0);
        assert_eq!(source_from_segments(src, &segments), src);

        let src2 = "pipe('x') + node('n1').volume";
        let segments2 = segment_formula(src2);
        let chips2 = chips_of(&segments2);
        // pipe('x') is not a complete reference (no property) but the node chip is.
        assert_eq!(chips2.len(), 1);
        assert_eq!(chips2[0].2.accessor, FormulaAccessor::Node);
    }

    #[test]
    fn reproduces_the_source_exactly_for_arbitrary_inputs_span_preservation() {
        let sources = [
            "",
            "   ",
            "1+1",
            "pipe('a').diameter",
            "  pipe( 'a' ) . diameter  ", // whitespace inside the reference
            "conductor('w').correlation.flowArea*2 - bend('b1').angle",
            "pipe('x", // garbage
            "### ???",
            "node('n').volume + 'stray string' + pipe(name).x",
            "solid('s1').temperature ^ 2 % reg('r')",
            "pipe('é').größe + 'ß' + ü",
        ];
        for src in sources {
            let segments = segment_formula(src);
            assert_eq!(source_from_segments(src, &segments), src);
            // Segments are contiguous and cover [0, source.len()].
            let mut cursor = 0;
            for seg in &segments {
                assert_eq!(seg.start(), cursor);
                cursor = seg.end();
            }
            assert_eq!(cursor, src.len());
        }
        // Whitespace is tolerated inside the reference span and stays untouched.
        let ws = "  pipe( 'a' ) . diameter  ";
        assert_eq!(chips_of(&segment_formula(ws)).len(), 1);
    }
}

mod remove_segment_source_ {
    use super::*;

    #[test]
    fn removes_a_chip_span_and_places_the_caret_at_the_deletion_point() {
        let src = "1 + pipe('a').diameter + 2";
        let segments = segment_formula(src);
        let chips = chips_of(&segments);
        let chip_seg = segments
            .iter()
            .find(|s| matches!(s, FormulaSegment::Chip { .. }))
            .unwrap();
        assert_eq!(&src[chips[0].0..chips[0].1], "pipe('a').diameter");
        let result = remove_segment_source(src, chip_seg);
        assert_eq!(result.source, "1 +  + 2");
        assert_eq!(result.caret, 4);
        assert_eq!(&result.source[result.caret..], " + 2");
    }

    #[test]
    fn removes_a_text_span() {
        let src = "abc + def";
        let result = remove_segment_source(src, &FormulaSegment::Text { start: 4, end: 5 });
        assert_eq!(result.source, "abc  def");
        assert_eq!(result.caret, 4);
    }

    #[test]
    fn clamps_out_of_range_and_non_boundary_spans_instead_of_panicking() {
        let r = remove_segment_source("ab", &FormulaSegment::Text { start: 1, end: 99 });
        assert_eq!((r.source.as_str(), r.caret), ("a", 1));
        let r = remove_segment_source("ab", &FormulaSegment::Text { start: 2, end: 0 });
        assert_eq!((r.source.as_str(), r.caret), ("", 0));
        // 'é' is 2 bytes: a span that cuts it is widened to whole characters.
        let r = remove_segment_source("aéb", &FormulaSegment::Text { start: 2, end: 3 });
        assert_eq!(r.source, "ab");
    }
}

mod explode_segment_source_ {
    use super::*;

    #[test]
    fn keeps_the_exact_reference_text_and_selects_it_for_editing() {
        let src = "= 2*conductor('w').correlation.diameter";
        let segments = segment_formula(src);
        let chip_seg = segments
            .iter()
            .find(|s| matches!(s, FormulaSegment::Chip { .. }))
            .unwrap();
        let result = explode_segment_source(src, chip_seg);
        assert_eq!(result.source, src);
        assert_eq!(
            &result.source[result.selection_start..result.selection_end],
            "conductor('w').correlation.diameter"
        );
    }

    #[test]
    fn passes_text_segments_through_with_the_span_selected() {
        let src = "1 + x";
        let result = explode_segment_source(src, &FormulaSegment::Text { start: 0, end: 5 });
        assert_eq!(result.source, src);
        assert_eq!((result.selection_start, result.selection_end), (0, 5));
    }
}

mod source_from_segments_ {
    use super::*;

    #[test]
    fn round_trips_the_source_through_segmentation_for_every_case_above() {
        let sources = [
            "heatedPipe('hx').ua",
            "branch('b').area * conductor('c').k - reg('scale')",
            "pipe('unclosed",
            "pipe(name).diameter",
            "node('n1').volume>=1e-3 && solid('s').mass<10",
        ];
        for src in sources {
            assert_eq!(source_from_segments(src, &segment_formula(src)), src);
        }
    }
}

/// Replays crates/core/tests/golden/formula_cases.json (gen_formula_cases.ts):
/// tokens, segments and id rewriting of the TypeScript implementation on a
/// deterministic fuzz corpus of ASCII formula-like strings (byte offsets equal
/// the TS's UTF-16 offsets there).
#[test]
fn matches_typescript_golden() {
    use openflume_core::usercode::rewrite_ids::rewrite_expression_ids;
    use serde::Deserialize;
    use std::collections::HashMap;

    #[derive(Deserialize)]
    struct Case {
        src: String,
        tokens: Vec<FormulaToken>,
        segments: Vec<FormulaSegment>,
        rewritten: String,
    }
    #[derive(Deserialize)]
    struct Golden {
        map: Vec<(String, String)>,
        cases: Vec<Case>,
    }
    let g: Golden = serde_json::from_str(include_str!("golden/formula_cases.json")).unwrap();
    let map: HashMap<String, String> = g.map.into_iter().collect();
    assert!(g.cases.len() >= 350);
    let mut chips = 0;
    for c in &g.cases {
        assert_eq!(tokenize_formula(&c.src), c.tokens, "tokens of {:?}", c.src);
        let segs = segment_formula(&c.src);
        assert_eq!(segs, c.segments, "segments of {:?}", c.src);
        chips += segs.iter().filter(|s| s.chip().is_some()).count();
        assert_eq!(
            rewrite_expression_ids(&c.src, &map),
            c.rewritten,
            "rewrite of {:?}",
            c.src
        );
    }
    assert!(chips > 100, "corpus should exercise chips ({chips})");
}
