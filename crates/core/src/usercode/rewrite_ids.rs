//! Entity-id rewriting inside user formula expressions.
//!
//! Used by core-side authoring transforms (e.g. repeating/discretizing a
//! subgraph, where every reference to an original entity must be repointed
//! at its per-copy counterpart) without leaving core or re-serializing the
//! whole expression.
//!
//! Built on the tolerant segmenter of [`super::formula_tokens`]: only
//! syntactically complete model references are rewritten; everything else —
//! whitespace, operators, property chains, quote style, and any malformed or
//! partial reference — is preserved byte-for-byte.

use super::formula_tokens::{FormulaAccessor, FormulaSegment, quote_formula_id, segment_formula};
use std::collections::HashMap;

/// Rewrite entity ids inside a user formula expression.
///
/// Every syntactically complete model reference whose DECODED id argument
/// has an entry in `id_map` gets its id string literal re-encoded in place
/// (escapes resolved, original quote character kept); the rest of the source
/// — whitespace, operators, the property chain, and any malformed or
/// incomplete reference — is preserved EXACTLY. Only the id literal span
/// (quotes included) is ever replaced.
///
/// Semantics and caveats:
///  - The map is keyed by PLAIN id and applies to every entity accessor
///    (pipe, heatedPipe, bend, branch, node, conductor, solid). Ids are not
///    matched per-accessor: fluid and solid nodes share one id namespace and
///    branches another, but nothing stops an id string from colliding ACROSS
///    accessors (a pipe 'n1' next to a node 'n1') — such a string is
///    remapped wherever it appears. Callers are expected to build a
///    disjoint map per authoring operation, so this cannot bite in practice.
///  - `reg('name')` references a REGISTER, not an entity. Register names
///    live in their own namespace (`config.registers`) and are never remapped
///    by an entity id map, so reg chips are always skipped.
///  - Identity: if `id_map` is empty or no reference matches, `source` is
///    returned unchanged.
///  - Never panics, on any input (the segmenter it is built on is tolerant
///    by design).
pub fn rewrite_expression_ids(source: &str, id_map: &HashMap<String, String>) -> String {
    if source.is_empty() || id_map.is_empty() {
        return source.to_string();
    }

    let segments = segment_formula(source);
    let mut out = source.to_string();
    // Splice from the END of the source backwards: chip spans are offsets
    // into the original source, and replacing later spans first keeps every
    // earlier span valid in `out`.
    for seg in segments.iter().rev() {
        let FormulaSegment::Chip { chip, .. } = seg else {
            continue;
        };
        if chip.accessor == FormulaAccessor::Reg {
            continue; // registers, not entities
        }
        let Some(replacement) = id_map.get(&chip.id) else {
            continue;
        };
        // Keep the reference's original quote style; escape_formula_id escapes
        // the active quote, so this always yields a valid literal.
        let quote = if source.as_bytes()[chip.id_start] == b'"' {
            '"'
        } else {
            '\''
        };
        out.replace_range(
            chip.id_start..chip.id_end,
            &quote_formula_id(replacement, quote),
        );
    }
    out
}
