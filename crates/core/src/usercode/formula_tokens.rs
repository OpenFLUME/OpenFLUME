//! Pure, tolerant tokenizer + static-reference segmenter for user formula
//! expressions (the visual formula editor's source format).
//!
//! This module lives in `usercode` (not the UI) so core-side authoring
//! transforms — e.g. [`super::rewrite_ids`] — can share it without a
//! UI → core dependency inversion.
//!
//! This is NOT a parser and never evaluates anything: it is just enough
//! lexical analysis to find model references of the shape
//!
//! ```text
//! pipe('inlet').diameter
//! conductor('wall').correlation.diameter
//! reg("some name")
//! ```
//!
//! and lift them out of the source as [`FormulaChip`]s with exact source spans
//! so a token-field editor can render chips inline. Everything else — and
//! every malformed or incomplete reference — stays plain text with its exact
//! characters preserved.
//!
//! Guarantees:
//!  - none of these functions ever panics, on any input;
//!  - spans are exact **byte** offsets into the original source (the TS used
//!    UTF-16 code units; both coincide for ASCII, and byte offsets are what
//!    Rust slicing needs). Every span boundary falls on a `char` boundary;
//!  - `source_from_segments(source, &segment_formula(source)) == source`.
//!
//! Port note: an unrecognised character becomes one `Unknown` token per
//! Unicode scalar (the TS emitted one per UTF-16 unit, i.e. two lone
//! surrogates for an astral character).

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FormulaTokenKind {
    Number,
    String,
    Ident,
    Op,
    Punct,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FormulaToken {
    pub kind: FormulaTokenKind,
    /// Inclusive start byte offset into the source.
    pub start: usize,
    /// Exclusive end byte offset into the source.
    pub end: usize,
    /// Exact source text of the token (never normalized).
    pub value: String,
}

/// Model accessor a reference chip is rooted at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FormulaAccessor {
    Pipe,
    HeatedPipe,
    Bend,
    Branch,
    Node,
    Conductor,
    Solid,
    Reg,
}

impl FormulaAccessor {
    pub fn as_str(self) -> &'static str {
        match self {
            FormulaAccessor::Pipe => "pipe",
            FormulaAccessor::HeatedPipe => "heatedPipe",
            FormulaAccessor::Bend => "bend",
            FormulaAccessor::Branch => "branch",
            FormulaAccessor::Node => "node",
            FormulaAccessor::Conductor => "conductor",
            FormulaAccessor::Solid => "solid",
            FormulaAccessor::Reg => "reg",
        }
    }

    fn from_ident(s: &str) -> Option<FormulaAccessor> {
        Some(match s {
            "pipe" => FormulaAccessor::Pipe,
            "heatedPipe" => FormulaAccessor::HeatedPipe,
            "bend" => FormulaAccessor::Bend,
            "branch" => FormulaAccessor::Branch,
            "node" => FormulaAccessor::Node,
            "conductor" => FormulaAccessor::Conductor,
            "solid" => FormulaAccessor::Solid,
            "reg" => FormulaAccessor::Reg,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FormulaChip {
    /// Model accessor the reference is rooted at.
    pub accessor: FormulaAccessor,
    /// Decoded string-literal id argument (escapes resolved).
    pub id: String,
    /// Span of the id string-literal argument INCLUDING its surrounding
    /// quotes: `&source[id_start..id_end]` is the exact literal text, e.g.
    /// `'seg1'`. Lets in-place rewrites (see [`super::rewrite_ids`]) replace
    /// just the id — preserving the original quote style and every other
    /// character of the reference — instead of re-serializing the whole
    /// reference.
    pub id_start: usize,
    pub id_end: usize,
    /// Property chain after the call, in order (may be empty for `reg`).
    pub properties: Vec<String>,
    /// Short display label: `"{id} · {last property}"` (just the id for `reg`).
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum FormulaSegment {
    Text {
        start: usize,
        end: usize,
    },
    Chip {
        start: usize,
        end: usize,
        chip: FormulaChip,
    },
}

impl FormulaSegment {
    pub fn start(&self) -> usize {
        match self {
            FormulaSegment::Text { start, .. } | FormulaSegment::Chip { start, .. } => *start,
        }
    }

    pub fn end(&self) -> usize {
        match self {
            FormulaSegment::Text { end, .. } | FormulaSegment::Chip { end, .. } => *end,
        }
    }

    pub fn chip(&self) -> Option<&FormulaChip> {
        match self {
            FormulaSegment::Chip { chip, .. } => Some(chip),
            FormulaSegment::Text { .. } => None,
        }
    }
}

/// Multi-char operators, longest first (only what segmentation needs).
const OPS: [&str; 18] = [
    "&&", "||", "==", "!=", "<=", ">=", "<", ">", "+", "-", "*", "/", "%", "^", "!", "?", ":", "=",
];
/// Call / grouping / member-access punctuation.
const PUNCT: [&str; 4] = ["(", ")", ",", "."];

fn is_digit(c: u8) -> bool {
    c.is_ascii_digit()
}

fn is_ident_start(c: u8) -> bool {
    c.is_ascii_alphabetic() || c == b'_' || c == b'$'
}

fn is_ident_char(c: u8) -> bool {
    is_ident_start(c) || is_digit(c)
}

/// Byte length of the UTF-8 character starting at byte `i` (1 past the end).
fn char_len_at(source: &str, i: usize) -> usize {
    source[i..].chars().next().map_or(1, char::len_utf8)
}

/// Scan one string literal starting at `start` (which must sit on a quote).
/// Returns the token end (exclusive) and whether a closing quote was found.
/// An unterminated literal runs to the end of the source.
fn scan_string(source: &str, start: usize) -> (usize, bool) {
    let bytes = source.as_bytes();
    let quote = bytes[start];
    let mut i = start + 1;
    while i < bytes.len() {
        let c = bytes[i];
        if c == b'\\' {
            // Skip the escaped char if there is one; a trailing backslash simply
            // runs into the unterminated-string case below.
            i += if i + 1 < bytes.len() {
                1 + char_len_at(source, i + 1)
            } else {
                1
            };
            continue;
        }
        if c == quote {
            return (i + 1, true);
        }
        i += 1;
    }
    (bytes.len(), false)
}

/// Decode a TERMINATED string literal's raw inner text (the exact characters
/// between the quotes, with the escapes still in place). Escape handling
/// matches `usercode::expression`: `\n` and `\t` are special, any other
/// escaped character stands for itself (`\'` `\"` `\\` included).
fn decode_string_literal(raw: &str) -> String {
    let mut out = String::new();
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c == '\\'
            && let Some(esc) = chars.next()
        {
            match esc {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                other => out.push(other),
            }
            continue;
        }
        out.push(c);
    }
    out
}

/// Escape an id for inclusion in a formula string literal delimited by
/// `quote` — the exact encode-side inverse of the decoder above (and of the
/// lexer in `usercode::expression`): backslash and the active quote are
/// backslash-escaped, newline/tab use their special escapes; every other
/// character (including the OTHER quote and `\r`) stays literal.
pub fn escape_formula_id(id: &str, quote: char) -> String {
    let mut out = String::with_capacity(id.len());
    for ch in id.chars() {
        if ch == '\\' || ch == quote {
            out.push('\\');
            out.push(ch);
        } else if ch == '\n' {
            out.push_str("\\n");
        } else if ch == '\t' {
            out.push_str("\\t");
        } else {
            out.push(ch);
        }
    }
    out
}

/// Fully quoted + escaped id literal, e.g. `'seg1'` or `'we\'ird'`.
pub fn quote_formula_id(id: &str, quote: char) -> String {
    format!("{quote}{}{quote}", escape_formula_id(id, quote))
}

/// Tokenize `source` into exact-span tokens. Whitespace is skipped (it is
/// never part of a chip and segmentation reads the raw source between tokens).
/// Tolerant by construction: unterminated strings become a string token that
/// runs to the end of the source, and characters that fit nothing else become
/// single-char `Unknown` tokens. Never panics.
pub fn tokenize_formula(source: &str) -> Vec<FormulaToken> {
    let bytes = source.as_bytes();
    let n = bytes.len();
    let mut tokens: Vec<FormulaToken> = Vec::new();
    let mut i = 0;
    let push = |tokens: &mut Vec<FormulaToken>, kind, start: usize, end: usize| {
        tokens.push(FormulaToken {
            kind,
            start,
            end,
            value: source[start..end].to_string(),
        });
    };
    while i < n {
        let c = bytes[i];
        if c == b' ' || c == b'\t' || c == b'\n' || c == b'\r' {
            i += 1;
            continue;
        }
        // Number: digits with optional fraction/exponent, or leading .digits.
        if is_digit(c) || (c == b'.' && i + 1 < n && is_digit(bytes[i + 1])) {
            let start = i;
            while i < n && is_digit(bytes[i]) {
                i += 1;
            }
            if i < n && bytes[i] == b'.' {
                i += 1;
                while i < n && is_digit(bytes[i]) {
                    i += 1;
                }
            }
            if i < n && (bytes[i] == b'e' || bytes[i] == b'E') {
                let mut j = i + 1;
                if j < n && (bytes[j] == b'+' || bytes[j] == b'-') {
                    j += 1;
                }
                if j < n && is_digit(bytes[j]) {
                    i = j;
                    while i < n && is_digit(bytes[i]) {
                        i += 1;
                    }
                }
            }
            push(&mut tokens, FormulaTokenKind::Number, start, i);
            continue;
        }
        // String literal (terminated or not — either way it is a string token).
        if c == b'\'' || c == b'"' {
            let (end, _) = scan_string(source, i);
            push(&mut tokens, FormulaTokenKind::String, i, end);
            i = end;
            continue;
        }
        // Identifier.
        if is_ident_start(c) {
            let start = i;
            while i < n && is_ident_char(bytes[i]) {
                i += 1;
            }
            push(&mut tokens, FormulaTokenKind::Ident, start, i);
            continue;
        }
        // Operators / punctuation (longest match first).
        let rest = &source[i..];
        if let Some(op) = OPS.iter().find(|op| rest.starts_with(**op)) {
            push(&mut tokens, FormulaTokenKind::Op, i, i + op.len());
            i += op.len();
            continue;
        }
        if let Some(p) = PUNCT.iter().find(|p| rest.starts_with(**p)) {
            push(&mut tokens, FormulaTokenKind::Punct, i, i + p.len());
            i += p.len();
            continue;
        }
        // Anything else: single unknown char, always making progress.
        let len = char_len_at(source, i);
        push(&mut tokens, FormulaTokenKind::Unknown, i, i + len);
        i += len;
    }
    tokens
}

struct ChipMatch {
    start: usize,
    end: usize,
    chip: FormulaChip,
}

fn is_punct(tok: Option<&FormulaToken>, value: &str) -> bool {
    matches!(tok, Some(t) if t.kind == FormulaTokenKind::Punct && t.value == value)
}

/// Try to match a complete model reference starting at token index `i`
/// (which must be an accessor ident). On success returns the chip plus the
/// end offsets of its exact source span; on any deviation from the required
/// syntax returns `None` and the caller treats the tokens as plain text.
///
/// Required shape: `accessor ( <string-literal> ) ( . ident )+`
/// — except `reg`, where the property chain is optional.
fn match_chip(source: &str, tokens: &[FormulaToken], i: usize) -> Option<ChipMatch> {
    let head = &tokens[i];
    if head.kind != FormulaTokenKind::Ident {
        return None;
    }
    let accessor = FormulaAccessor::from_ident(&head.value)?;

    if !is_punct(tokens.get(i + 1), "(") {
        return None;
    }

    let arg = tokens.get(i + 2)?;
    if arg.kind != FormulaTokenKind::String || arg.end - arg.start < 2 {
        return None;
    }
    // An unterminated literal cannot ground a chip (`pipe('x` stays text).
    let bytes = source.as_bytes();
    let quote = bytes[arg.start];
    if bytes[arg.end - 1] != quote {
        return None;
    }
    let id = decode_string_literal(&source[arg.start + 1..arg.end - 1]);

    let close = tokens.get(i + 3)?;
    if !is_punct(Some(close), ")") {
        return None;
    }

    // Property chain: (. ident)*
    let mut properties: Vec<String> = Vec::new();
    let mut end = close.end;
    let mut j = i + 4;
    loop {
        let dot = tokens.get(j);
        let name = tokens.get(j + 1);
        match (dot, name) {
            (Some(dot), Some(name))
                if dot.kind == FormulaTokenKind::Punct
                    && dot.value == "."
                    && name.kind == FormulaTokenKind::Ident =>
            {
                properties.push(name.value.clone());
                end = name.end;
                j += 2;
            }
            _ => break,
        }
    }

    // A dangling trailing dot (`pipe('a').`) is incomplete: reject the whole
    // reference so it stays plain text, as required.
    if bytes.get(end) == Some(&b'.') {
        return None;
    }

    // References must read at least one property — except `reg('name')`,
    // which resolves to the registered value on its own.
    if accessor != FormulaAccessor::Reg && properties.is_empty() {
        return None;
    }

    let label = match properties.last() {
        Some(last) => format!("{id} · {last}"),
        None => id.clone(),
    };
    Some(ChipMatch {
        start: head.start,
        end,
        chip: FormulaChip {
            accessor,
            id,
            id_start: arg.start,
            id_end: arg.end,
            properties,
            label,
        },
    })
}

/// Segment `source` into an alternating run of exact-span text and chip
/// segments covering the whole source. Only syntactically complete model
/// references become chips; everything else (including malformed or
/// incomplete references) stays text. Never panics.
pub fn segment_formula(source: &str) -> Vec<FormulaSegment> {
    let mut segments: Vec<FormulaSegment> = Vec::new();
    let tokens = tokenize_formula(source);
    let mut cursor = 0;

    fn push_text(segments: &mut Vec<FormulaSegment>, start: usize, end: usize) {
        if end <= start {
            return;
        }
        if let Some(FormulaSegment::Text { end: last_end, .. }) = segments.last_mut()
            && *last_end == start
        {
            *last_end = end;
            return;
        }
        segments.push(FormulaSegment::Text { start, end });
    }

    let mut i = 0;
    while i < tokens.len() {
        if let Some(m) = match_chip(source, &tokens, i) {
            push_text(&mut segments, cursor, m.start);
            segments.push(FormulaSegment::Chip {
                start: m.start,
                end: m.end,
                chip: m.chip,
            });
            cursor = m.end;
            // Skip all tokens fully inside the chip span.
            while i < tokens.len() && tokens[i].end <= m.end {
                i += 1;
            }
            continue;
        }
        i += 1;
    }
    push_text(&mut segments, cursor, source.len());
    segments
}

/// `source[start..end]`, or `""` when the span is out of range / not on char
/// boundaries (only reachable with hand-built segments).
fn slice(source: &str, start: usize, end: usize) -> &str {
    source.get(start..end).unwrap_or("")
}

/// Rebuild the source from segments. With segments produced by
/// [`segment_formula`] this reproduces the source EXACTLY; in general it
/// concatenates each span's slice in order.
pub fn source_from_segments(source: &str, segments: &[FormulaSegment]) -> String {
    let mut out = String::new();
    for seg in segments {
        out.push_str(slice(source, seg.start(), seg.end()));
    }
    out
}

/// Clamp a hand-built segment's span into `source` and onto char boundaries.
fn clamped_span(source: &str, segment: &FormulaSegment) -> (usize, usize) {
    let mut start = segment.start().min(segment.end()).min(source.len());
    let mut end = segment.start().max(segment.end()).min(source.len());
    while !source.is_char_boundary(start) {
        start -= 1;
    }
    while !source.is_char_boundary(end) {
        end += 1;
    }
    (start, end)
}

/// Result of [`remove_segment_source`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemovedSegment {
    pub source: String,
    pub caret: usize,
}

/// Delete a segment's exact source span. The caret lands at the deletion
/// point (the removed span's start offset in the new source). For chip
/// segments the whole reference source goes; for text segments just that
/// span. Never panics.
pub fn remove_segment_source(source: &str, segment: &FormulaSegment) -> RemovedSegment {
    let (start, end) = clamped_span(source, segment);
    RemovedSegment {
        source: format!("{}{}", &source[..start], &source[end..]),
        caret: start,
    }
}

/// Result of [`explode_segment_source`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExplodedSegment {
    pub source: String,
    pub selection_start: usize,
    pub selection_end: usize,
}

/// Replace a chip segment with its plain-text reference source so the user
/// can edit it as text. Returns the new source plus a selection covering
/// exactly the exploded text. Text segments pass through unchanged
/// (selected) since there is nothing to explode. Never panics.
pub fn explode_segment_source(source: &str, segment: &FormulaSegment) -> ExplodedSegment {
    let (start, end) = clamped_span(source, segment);
    // The span already holds the exact reference source; keeping it in place
    // IS the explode — the chip rendering is what goes away.
    ExplodedSegment {
        source: source.to_string(),
        selection_start: start,
        selection_end: end,
    }
}
