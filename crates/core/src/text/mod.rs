//! Text projection for `NetworkConfig` (schema v2) — a deliberately simple,
//! line-oriented, LOSSLESS text rendering of the canonical config object
//! (the `.fn` file format).
//!
//! `NetworkConfig` (`crate::schema`) is canonical; this module only projects
//! it to/from text.  Parsing is strict and NEVER panics: every malformed
//! input produces [`ParseError`] entries and `config: None`.  All JSON values
//! are handled exclusively through `serde_json` — no evaluation, no implicit
//! conversions — and numbers are written exactly as `JSON.stringify` would
//! (see [`js`]).
//!
//! # Grammar
//!
//! One record per line, LF newlines, no indentation in canonical output:
//!
//! ```text
//! text         ::= header networkLine bodyLine* closeBrace
//! header       ::= "// Fluid Network config v2"
//! networkLine  ::= "network " jsonString " {"
//! bodyLine     ::= fieldLine | markerLine | nodeRec | solidRec | branchRec
//!                | conductorRec | groupRec | noteRec
//! fieldLine    ::= fieldKey ": " jsonValue
//! fieldKey     ::= "settings" | "fluid" | "fluids" | "closureParams" | "species"
//!                | "registers" | "logic" | "controllers" | "junctions"
//!                | "shafts" | "componentLibrary" | "variants"
//! markerLine   ::= markerKey ": []"
//! markerKey    ::= "solidNodes" | "conductors" | "groups" | "notes"
//! nodeRec      ::= "node " jsonString " " nodeType
//!                  " @ (" num ", " num [", " (num | "null")] ") data: " jsonObject
//! nodeType     ::= "internal" | "boundary"
//! solidRec     ::= "solid " jsonString " " solidType
//!                  " @ (" num ", " num ") data: " jsonObject
//! solidType    ::= "solid" | "ambient"
//! branchRec    ::= "branch " jsonString ": " jsonString " -> " jsonString
//!                  " " componentType " data: " jsonObject
//! conductorRec ::= "conductor " jsonString ": " jsonString " -> " jsonString
//!                  " " conductorKind " data: " jsonObject
//! conductorKind::= "conduction" | "convection" | "radiation" | "heatPipe"
//!                | "thermoelectric"
//! groupRec     ::= "group " jsonString " @ (" num ", " num ") data: " jsonObject
//! noteRec      ::= "note " jsonString " @ (" num ", " num ") data: " jsonObject
//! closeBrace   ::= "}"
//! ```
//!
//! - `num` is a strict JSON number (no NaN/Infinity, no leading '+', no
//!   trailing/leading decimal point); `jsonString` is a JSON-quoted string
//!   (escapes preserved, so multiline source such as user code survives on one
//!   line via `\n` escaping); `jsonObject` is a single-line JSON object.
//! - Canonical emission order is fixed: header, network line, singleton field
//!   lines in `fieldKey` order (present fields only), then nodes, solidNodes,
//!   branches, conductors, groups, notes — each array in its config order.
//!   Key order inside a JSON payload follows the Rust struct field order of the
//!   schema type (stable, but not necessarily the key order of a hand-written
//!   file; the parse → serialize round trip is stable from the first
//!   serialization on).
//! - PRESENCE METADATA: the optional entity arrays solidNodes / conductors /
//!   groups / notes distinguish ABSENT from PRESENT-BUT-EMPTY.  A non-empty
//!   array is implied by its records; a present-but-empty array is emitted as a
//!   single marker line `<key>: []` at the position where that category's
//!   records would appear.  A marker combined with records of the same category
//!   is a parse error, as is a marker with anything but the literal empty array.
//! - The parser is whitespace-tolerant (arbitrary spaces/tabs between tokens,
//!   blank lines ignored) but structurally strict: unknown record keywords,
//!   unknown field keys, duplicate singleton blocks, duplicate/conflicting
//!   presence markers, malformed JSON / numbers / coordinates, unknown
//!   node/solid types, unknown component types (the exact schema union),
//!   unknown conductor kinds, reserved keys inside data payloads,
//!   malformed/missing header or network line, missing closing brace, and
//!   trailing content after it are all rejected.
//! - Data payloads carry every field not already on the record line:
//!   node: all fields except id/type/x/y.  Physical metres live in `position`;
//!   a legacy third `@` coordinate (or a `z` data field) is accepted on parse
//!   and folded into `position.z` at decode.
//!   solid: all fields except id/type/x/y (includes optional `position`).
//!   branch: `{ label?, initialMdot?, draw?, ...component fields except type }`.
//!   conductor: `{ label?, ...type fields except kind }`.
//!   group: all fields except id/x/y (includes the required label).
//!   note: all fields except id/x/y (includes the required text).
//! - Elevation: physical `position.z` (and the legacy `@ (x, y, z)` third
//!   coordinate) round-trip through `position`.  As a hand-authoring
//!   convenience the branch data value `"elevationChange": "derived"` is
//!   replaced before decode with z_to − z_from (missing z counts as 0).  When an
//!   endpoint does not exist the marker is dropped instead (a typed config
//!   cannot hold the string); the dangling endpoint is reported by validation
//!   and no config is produced either way.  The serializer NEVER invents this
//!   marker: explicit numeric values stay explicit numbers.
//!
//! After structural assembly the parser runs the standard boundary pipeline:
//! `decode_network_config` (decode errors are converted to [`ParseError`]s,
//! mapped back to the field/entity line where possible) followed by the
//! semantic validator.  Two results come out ([`ParseResult`]): `document`,
//! the editing boundary — present when the text decoded and the editor's own
//! invariants hold ([`validate_references`](crate::validate::references::validate_references)),
//! whatever the solver thinks — and `config`, the solving boundary, present
//! only when there are no errors at all.  Every error carries its `stage`.
//! Dangling-reference errors (branch/conductor endpoints, group and
//! component-library references, ...) are attributed to the referencing
//! entity's line, while genuinely whole-document errors carry no line
//! ([`ParseError::line`] is `None` — there is no sentinel line number).
//!
//! TEMPORARY LIMITATION: [`SerializeOptions::preset`] / [`ParseOptions::preset`]
//! exist for API compatibility with the UI unit presets (a preset NAME, e.g.
//! `"Metric engineering"`), but this core always writes and reads numeric
//! values in raw SI units with NO unit labels; the option is accepted and
//! ignored so SI values round-trip bit-exactly regardless of the display
//! preset.  `show_geometry` is likewise reserved: geometry (`@` coordinates)
//! is always emitted because it is part of the lossless record.

pub mod js;
mod parse;
mod serialize;

use indexmap::IndexMap;

use crate::schema::NetworkConfig;

pub use parse::{
    parse_text, parse_text_with_issue_validator, parse_text_with_options, parse_text_with_validator,
};
pub use serialize::{serialize_text, serialize_text_with_line_map, serialize_text_with_options};

/// Unit-preset reference accepted for API compatibility with the UI unit
/// presets: a preset NAME (`"SI"`, `"Metric engineering"`, `"US customary"`).
/// TEMPORARY LIMITATION: the text projection is SI-only, so the preset is
/// accepted and ignored.
pub type UnitPresetReference = String;

#[derive(Debug, Clone, Default)]
pub struct SerializeOptions {
    /// Accepted and ignored (SI-only emission); see [`UnitPresetReference`].
    pub preset: Option<UnitPresetReference>,
    /// Reserved view hint.  Canvas geometry (`@ (x, y)`) is ALWAYS emitted —
    /// it is part of the lossless record — so this flag currently has no
    /// effect.
    pub show_geometry: Option<bool>,
}

#[derive(Debug, Clone, Default)]
pub struct ParseOptions {
    /// Accepted and ignored (SI-only parsing); see [`UnitPresetReference`].
    pub preset: Option<UnitPresetReference>,
    /// Reserved view hint; currently no effect.
    pub show_geometry: Option<bool>,
}

/// 1-based inclusive line range within the serialized text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineRange {
    /// 1-based inclusive first line of the range.
    pub start_line: usize,
    /// 1-based inclusive last line of the range (`== start_line`: every record
    /// is a single line).
    pub end_line: usize,
}

/// Maps entity keys — `node:<id>`, `solid:<id>`, `branch:<id>`,
/// `conductor:<id>`, `group:<id>`, `note:<id>` — to single-line ranges, in
/// record order.
pub type LineMap = IndexMap<String, LineRange>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParseErrorSeverity {
    Error,
    Warning,
}

/// Which boundary an error came from.
///  - `Syntax`: the line grammar (unknown record, bad JSON, unclosed block).
///  - `Decode`: the structural boundary (`decode_network_config`) — the text is
///    not a NetworkConfig at all.
///  - `Validate`: the semantic boundary (`validate_network`) — the text IS a
///    NetworkConfig, but not one the solver would accept (dangling reference,
///    missing required field for the mode, bad range).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ParseErrorStage {
    Syntax,
    Decode,
    Validate,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParseError {
    /// 1-based line number for line-local problems.  `None` for
    /// whole-document problems where no line is known — missing closing brace,
    /// decode failures without a locatable path, and semantic validation errors
    /// that cannot be attributed to an entity.  There is deliberately no
    /// sentinel value.
    pub line: Option<usize>,
    pub message: String,
    pub severity: ParseErrorSeverity,
    pub stage: ParseErrorStage,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParseResult {
    /// The document as the EDITOR can hold it: decoded to a `NetworkConfig`
    /// with unique ids and every element reference resolvable
    /// (`validate_references`), regardless of whether the solver would accept
    /// it. A saved work-in-progress model — no boundary node yet, a transient
    /// without volumes — must reopen, because Save never refused to write it;
    /// the editor then shows the remaining validation issues itself.
    pub document: Option<NetworkConfig>,
    /// The same document, but only when `errors` is empty: a valid, solvable
    /// network. This is the solving boundary.
    pub config: Option<NetworkConfig>,
    pub errors: Vec<ParseError>,
    pub line_map: LineMap,
}

pub(crate) const HEADER: &str = "// Fluid Network config v2";
