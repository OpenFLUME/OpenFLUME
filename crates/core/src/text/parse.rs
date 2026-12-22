//! `.fn` text → `NetworkConfig`.  Never panics: every failure is a
//! [`ParseError`].

use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};

use serde_json::{Map, Value};

use super::js::js_string;
use super::serialize::FIELD_ORDER;
use super::{
    HEADER, LineMap, LineRange, ParseError, ParseErrorSeverity, ParseErrorStage, ParseOptions,
    ParseResult,
};
use crate::config::{ConfigDecodeError, decode_network_config_owned};
use crate::schema::{ComponentKind, InterfaceKind, NetworkConfig, TankKind};
use crate::validate::references::validate_references;
use crate::validate::{EntityKind, ValidationIssue};

const NODE_TYPES: [&str; 2] = ["internal", "boundary"];
const SOLID_TYPES: [&str; 2] = ["solid", "ambient"];
const CONDUCTOR_KINDS: [&str; 5] = [
    "conduction",
    "convection",
    "radiation",
    "heatPipe",
    "thermoelectric",
];

/// Optional entity arrays whose present-but-empty state must survive the round
/// trip (records already imply a present non-empty array).  A present-empty
/// array is emitted as the marker line `<key>: []`.
const OPTIONAL_ENTITY_ARRAYS: [&str; 6] = [
    "solidNodes",
    "conductors",
    "interfaces",
    "tanks",
    "groups",
    "notes",
];

/// Keys a data payload must NOT carry (they live on the record line).
const NODE_RESERVED_KEYS: [&str; 4] = ["id", "type", "x", "y"];
const SOLID_RESERVED_KEYS: [&str; 4] = ["id", "type", "x", "y"];
// 'component' is deliberately NOT reserved: userComponent carries it.
const BRANCH_RESERVED_KEYS: [&str; 4] = ["id", "from", "to", "type"];
const CONDUCTOR_RESERVED_KEYS: [&str; 4] = ["id", "from", "to", "kind"];
const INTERFACE_RESERVED_KEYS: [&str; 4] = ["id", "from", "to", "type"];
const TANK_RESERVED_KEYS: [&str; 2] = ["id", "type"];
const GROUP_RESERVED_KEYS: [&str; 3] = ["id", "x", "y"];
const NOTE_RESERVED_KEYS: [&str; 3] = ["id", "x", "y"];

/* ------------------------------------------------------------------ */
/* JS-compatible whitespace                                            */
/* ------------------------------------------------------------------ */

/// ECMAScript `WhiteSpace` + `LineTerminator`: Unicode `Zs`, TAB, VT, FF, the
/// byte-order mark and the line terminators.  (`char::is_whitespace` also
/// covers U+0085, which JS does not trim.)
fn is_js_ws(c: char) -> bool {
    c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}')
}

fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_ws)
}

fn js_trim_end(s: &str) -> &str {
    s.trim_end_matches(is_js_ws)
}

/* ------------------------------------------------------------------ */
/* Cursor                                                              */
/* ------------------------------------------------------------------ */

/// Byte cursor over one trimmed line.  Every structural character is ASCII, so
/// byte offsets are safe; slices are only taken at ASCII boundaries.
struct Cursor<'a> {
    text: &'a str,
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(text: &'a str) -> Self {
        Cursor { text, pos: 0 }
    }

    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.pos).copied()
    }

    fn rest(&self) -> &'a str {
        &self.text[self.pos..]
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t')) {
            self.pos += 1;
        }
    }

    /// Consume at least one whitespace character.
    fn require_ws(&mut self) -> bool {
        let before = self.pos;
        self.skip_ws();
        self.pos > before
    }

    /// Skip whitespace; true when nothing but whitespace remains on the line.
    fn at_line_end(&mut self) -> bool {
        self.skip_ws();
        self.pos >= self.text.len()
    }

    fn expect_char(&mut self, ch: u8) -> bool {
        if self.peek() == Some(ch) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    /// Consume `literal` exactly (no word-boundary check — for punctuation).
    fn expect_literal(&mut self, literal: &str) -> bool {
        if self.rest().starts_with(literal) {
            self.pos += literal.len();
            true
        } else {
            false
        }
    }

    /// Consume `word` only when not immediately followed by another
    /// identifier character.
    fn scan_keyword(&mut self, word: &str) -> bool {
        if !self.rest().starts_with(word) {
            return false;
        }
        let next = self.text.as_bytes().get(self.pos + word.len()).copied();
        if next.is_some_and(|b| b.is_ascii_alphanumeric()) {
            return false;
        }
        self.pos += word.len();
        true
    }

    /// `^[A-Za-z][A-Za-z0-9]*`
    fn scan_identifier(&mut self) -> Option<&'a str> {
        let bytes = self.text.as_bytes();
        let start = self.pos;
        if !bytes.get(start).is_some_and(u8::is_ascii_alphabetic) {
            return None;
        }
        let mut end = start + 1;
        while bytes.get(end).is_some_and(u8::is_ascii_alphanumeric) {
            end += 1;
        }
        self.pos = end;
        Some(&self.text[start..end])
    }

    /// Scan a JSON string token starting at the cursor (which must be on
    /// `"`).  Escape-aware: a `\` skips the next character so `"` inside the
    /// string never terminates the scan early; the JSON parser then validates
    /// the token (legal escapes, no raw control characters).
    fn scan_json_string(&mut self) -> Option<String> {
        if self.peek() != Some(b'"') {
            return None;
        }
        let bytes = self.text.as_bytes();
        let mut i = self.pos + 1;
        while i < bytes.len() {
            match bytes[i] {
                b'\\' => {
                    i += 2;
                    continue;
                }
                b'"' => {
                    let token = &self.text[self.pos..=i];
                    return match serde_json::from_str::<String>(token) {
                        Ok(value) => {
                            self.pos = i + 1;
                            Some(value)
                        }
                        Err(_) => None,
                    };
                }
                _ => i += 1,
            }
        }
        None
    }

    /// Strict JSON number grammar (rejects NaN/Infinity, `+1`, `.5`, `1.`,
    /// `01`): `-?(0|[1-9]\d*)(\.\d+)?([eE][+-]?\d+)?`.
    fn scan_number(&mut self) -> Option<f64> {
        let bytes = self.text.as_bytes();
        let start = self.pos;
        let mut i = start;
        let digit = |i: usize| bytes.get(i).is_some_and(u8::is_ascii_digit);
        if bytes.get(i) == Some(&b'-') {
            i += 1;
        }
        if bytes.get(i) == Some(&b'0') {
            i += 1;
        } else if digit(i) {
            while digit(i) {
                i += 1;
            }
        } else {
            return None;
        }
        if bytes.get(i) == Some(&b'.') && digit(i + 1) {
            i += 1;
            while digit(i) {
                i += 1;
            }
        }
        if matches!(bytes.get(i), Some(b'e' | b'E')) {
            let mut j = i + 1;
            if matches!(bytes.get(j), Some(b'+' | b'-')) {
                j += 1;
            }
            if digit(j) {
                while digit(j) {
                    j += 1;
                }
                i = j;
            }
        }
        let value: f64 = self.text[start..i].parse().ok()?;
        // e.g. 1e999 overflows to infinity.
        if !value.is_finite() {
            return None;
        }
        self.pos = i;
        Some(value)
    }

    /// Scan the shared `@ (<x>, <y>` prefix, leaving the closing token unread.
    fn scan_coord_pair_prefix(&mut self) -> Option<(f64, f64)> {
        self.skip_ws();
        if !self.expect_char(b'@') {
            return None;
        }
        self.skip_ws();
        if !self.expect_char(b'(') {
            return None;
        }
        self.skip_ws();
        let x = self.scan_number()?;
        self.skip_ws();
        if !self.expect_char(b',') {
            return None;
        }
        self.skip_ws();
        let y = self.scan_number()?;
        self.skip_ws();
        Some((x, y))
    }

    fn scan_coord_list(&mut self) -> Option<(f64, f64)> {
        let pair = self.scan_coord_pair_prefix()?;
        if !self.expect_char(b')') {
            return None;
        }
        Some(pair)
    }

    /// Canvas `@ (x, y)` plus optional legacy third z / null.
    fn scan_node_coord_list(&mut self) -> Option<(f64, f64, Option<f64>)> {
        let (x, y) = self.scan_coord_pair_prefix()?;
        if self.peek() == Some(b',') {
            self.pos += 1;
            self.skip_ws();
            let z = if self.rest().starts_with("null") {
                self.pos += 4;
                None
            } else {
                Some(self.scan_number()?)
            };
            self.skip_ws();
            if !self.expect_char(b')') {
                return None;
            }
            return Some((x, y, z));
        }
        if !self.expect_char(b')') {
            return None;
        }
        Some((x, y, None))
    }
}

/* ------------------------------------------------------------------ */
/* Semantic-error line attribution                                     */
/* ------------------------------------------------------------------ */

/// The line a validation issue is shown on: the record line of the entity it
/// names (dangling references), else the line of the singleton field it
/// concerns, else none (whole-document problems).  The issue says which; see
/// [`ValidationIssue::subject`] and [`ValidationIssue::field`].
fn line_for_semantic_error(
    issue: &ValidationIssue,
    line_map: &LineMap,
    field_lines: &HashMap<&'static str, usize>,
) -> Option<usize> {
    if let Some((kind, id)) = issue.subject()
        && let Some(range) = line_map.get(&format!("{}:{id}", kind.line_key()))
    {
        return Some(range.start_line);
    }
    let field = issue.field()?;
    field_lines.get(field.key()).copied()
}

/* ------------------------------------------------------------------ */
/* Parser                                                              */
/* ------------------------------------------------------------------ */

#[derive(Default)]
struct EntityLines {
    nodes: Vec<usize>,
    solid_nodes: Vec<usize>,
    branches: Vec<usize>,
    conductors: Vec<usize>,
    interfaces: Vec<usize>,
    tanks: Vec<usize>,
    groups: Vec<usize>,
    notes: Vec<usize>,
}

impl EntityLines {
    fn get(&self, root: &str) -> Option<&Vec<usize>> {
        match root {
            "nodes" => Some(&self.nodes),
            "solidNodes" => Some(&self.solid_nodes),
            "branches" => Some(&self.branches),
            "conductors" => Some(&self.conductors),
            "interfaces" => Some(&self.interfaces),
            "tanks" => Some(&self.tanks),
            "groups" => Some(&self.groups),
            "notes" => Some(&self.notes),
            _ => None,
        }
    }
}

struct Parser {
    errors: Vec<ParseError>,
    line_map: LineMap,
    /// Singleton field values (JSON), keyed by field key.
    fields: HashMap<&'static str, Value>,
    field_lines: HashMap<&'static str, usize>,
    seen_fields: HashSet<&'static str>,
    nodes: Vec<Map<String, Value>>,
    solid_nodes: Vec<Map<String, Value>>,
    branches: Vec<Map<String, Value>>,
    conductors: Vec<Map<String, Value>>,
    interfaces: Vec<Map<String, Value>>,
    tanks: Vec<Map<String, Value>>,
    groups: Vec<Map<String, Value>>,
    notes: Vec<Map<String, Value>>,
    /// Empty-array presence markers: category → line of the `<key>: []` line.
    empty_markers: HashMap<&'static str, usize>,
    /// Entity-array parse-order line numbers, for mapping decode-error paths.
    entity_lines: EntityLines,
    z_by_node_id: HashMap<String, f64>,
}

type Validator<'a> = &'a dyn Fn(&NetworkConfig) -> Vec<ValidationIssue>;

impl Parser {
    fn new() -> Self {
        Parser {
            errors: Vec::new(),
            line_map: LineMap::new(),
            fields: HashMap::new(),
            field_lines: HashMap::new(),
            seen_fields: HashSet::new(),
            nodes: Vec::new(),
            solid_nodes: Vec::new(),
            branches: Vec::new(),
            conductors: Vec::new(),
            interfaces: Vec::new(),
            tanks: Vec::new(),
            groups: Vec::new(),
            notes: Vec::new(),
            empty_markers: HashMap::new(),
            entity_lines: EntityLines::default(),
            z_by_node_id: HashMap::new(),
        }
    }

    fn fail(&mut self, line: Option<usize>, message: impl Into<String>, stage: ParseErrorStage) {
        self.errors.push(ParseError {
            line,
            message: message.into(),
            severity: ParseErrorSeverity::Error,
            stage,
        });
    }

    fn syntax(&mut self, line: usize, message: impl Into<String>) {
        self.fail(Some(line), message, ParseErrorStage::Syntax);
    }

    fn finish_early(self) -> ParseResult {
        ParseResult {
            document: None,
            config: None,
            errors: self.errors,
            line_map: self.line_map,
        }
    }

    /// Parse the shared `data: <jsonObject>` tail; `None` = error pushed.
    fn parse_data_payload(
        &mut self,
        c: &mut Cursor,
        line_no: usize,
        ctx: &str,
        reserved: &[&str],
    ) -> Option<Map<String, Value>> {
        if !c.require_ws() || !c.scan_keyword("data") {
            self.syntax(line_no, format!("{ctx}: expected 'data: <JSON>'"));
            return None;
        }
        c.skip_ws();
        if !c.expect_char(b':') {
            self.syntax(line_no, format!("{ctx}: expected ':' after 'data'"));
            return None;
        }
        let value = match serde_json::from_str::<Value>(js_trim(c.rest())) {
            Ok(v) => v,
            Err(e) => {
                self.syntax(line_no, format!("{ctx}: malformed data JSON — {e}"));
                return None;
            }
        };
        let Value::Object(map) = value else {
            self.syntax(
                line_no,
                format!("{ctx}: data payload must be a JSON object"),
            );
            return None;
        };
        for key in map.keys() {
            if reserved.contains(&key.as_str()) {
                self.syntax(
                    line_no,
                    format!(
                        "{ctx}: data payload contains reserved key {}",
                        js_string(key)
                    ),
                );
                return None;
            }
        }
        if let Some(label) = map.get("label")
            && !label.is_string()
        {
            self.syntax(line_no, format!("{ctx}: label must be a string"));
            return None;
        }
        if let Some(mdot) = map.get("initialMdot")
            && !mdot.as_f64().is_some_and(f64::is_finite)
        {
            self.syntax(
                line_no,
                format!("{ctx}: initialMdot must be a finite number"),
            );
            return None;
        }
        Some(map)
    }

    fn parse_field_line(&mut self, key: &'static str, c: &mut Cursor, line_no: usize) {
        c.skip_ws();
        if !c.expect_char(b':') {
            self.syntax(line_no, format!("'{key}' field: expected '<key>: <JSON>'"));
            return;
        }
        if !self.seen_fields.insert(key) {
            self.syntax(line_no, format!("duplicate singleton block '{key}'"));
            return;
        }
        match serde_json::from_str::<Value>(js_trim(c.rest())) {
            Ok(value) => {
                self.fields.insert(key, value);
                self.field_lines.insert(key, line_no);
            }
            Err(e) => self.syntax(line_no, format!("'{key}' field: malformed JSON — {e}")),
        }
    }

    /// Presence-metadata line `<key>: []` for an optional entity array.  Any
    /// value other than the literal empty array is rejected; the conflict with
    /// records of the same category is reported after the body scan.
    fn parse_marker_line(&mut self, key: &'static str, c: &mut Cursor, line_no: usize) {
        c.skip_ws();
        if !c.expect_char(b':') {
            self.syntax(line_no, format!("'{key}' marker: expected '{key}: []'"));
            return;
        }
        if self.empty_markers.contains_key(key) {
            self.syntax(line_no, format!("duplicate '{key}' marker"));
            return;
        }
        let value = match serde_json::from_str::<Value>(js_trim(c.rest())) {
            Ok(v) => v,
            Err(e) => {
                self.syntax(line_no, format!("'{key}' marker: malformed JSON — {e}"));
                return;
            }
        };
        if !matches!(&value, Value::Array(a) if a.is_empty()) {
            self.syntax(
                line_no,
                format!(
                    "'{key}' marker must be the empty array literal '[]' (records already imply presence)"
                ),
            );
            return;
        }
        self.empty_markers.insert(key, line_no);
    }

    fn record_line(&mut self, kind: EntityKind, id: &str, line_no: usize) {
        self.line_map.insert(
            format!("{}:{id}", kind.line_key()),
            LineRange {
                start_line: line_no,
                end_line: line_no,
            },
        );
    }

    fn parse_node_record(&mut self, c: &mut Cursor, line_no: usize) {
        if !c.require_ws() {
            self.syntax(
                line_no,
                "node record: expected `node <JSON-id> <type> @ (<x>, <y>) data: <JSON>`",
            );
            return;
        }
        let Some(id) = c.scan_json_string() else {
            self.syntax(line_no, "node record: expected JSON-quoted id");
            return;
        };
        let ctx = format!("node {}", js_string(&id));
        if !c.require_ws() {
            self.syntax(
                line_no,
                format!("{ctx}: expected node type ('internal' | 'boundary')"),
            );
            return;
        }
        let ty = c.scan_identifier();
        let Some(ty) = ty.filter(|t| NODE_TYPES.contains(t)) else {
            let message = match ty {
                None => format!("{ctx}: expected node type ('internal' | 'boundary')"),
                Some(t) => format!(
                    "{ctx}: unknown node type {} (expected 'internal' | 'boundary')",
                    js_string(t)
                ),
            };
            self.syntax(line_no, message);
            return;
        };
        if !c.require_ws() {
            self.syntax(line_no, format!("{ctx}: expected '@ (<x>, <y>)'"));
            return;
        }
        let Some((x, y, z)) = c.scan_node_coord_list() else {
            self.syntax(
                line_no,
                format!(
                    "{ctx}: malformed coordinates — expected '@ (<x>, <y>)' (legacy third z still accepted)"
                ),
            );
            return;
        };
        let Some(data) = self.parse_data_payload(c, line_no, &ctx, &NODE_RESERVED_KEYS) else {
            return;
        };
        let mut node = Map::new();
        node.insert("id".into(), Value::String(id.clone()));
        node.insert("type".into(), Value::String(ty.into()));
        node.insert("x".into(), Value::from(x));
        node.insert("y".into(), Value::from(y));
        if let Some(z) = z {
            node.insert("z".into(), Value::from(z));
        }
        node.extend(data);
        let elevation = node
            .get("position")
            .and_then(|p| p.get("z"))
            .and_then(number_value)
            .or_else(|| node.get("z").and_then(number_value))
            .unwrap_or(0.0);
        self.entity_lines.nodes.push(line_no);
        self.nodes.push(node);
        self.z_by_node_id.insert(id.clone(), elevation);
        self.record_line(EntityKind::Node, &id, line_no);
    }

    fn parse_solid_record(&mut self, c: &mut Cursor, line_no: usize) {
        if !c.require_ws() {
            self.syntax(
                line_no,
                "solid record: expected `solid <JSON-id> <type> @ (<x>, <y>) data: <JSON>`",
            );
            return;
        }
        let Some(id) = c.scan_json_string() else {
            self.syntax(line_no, "solid record: expected JSON-quoted id");
            return;
        };
        let ctx = format!("solid {}", js_string(&id));
        if !c.require_ws() {
            self.syntax(
                line_no,
                format!("{ctx}: expected solid node type ('solid' | 'ambient')"),
            );
            return;
        }
        let ty = c.scan_identifier();
        let Some(ty) = ty.filter(|t| SOLID_TYPES.contains(t)) else {
            let message = match ty {
                None => format!("{ctx}: expected solid node type ('solid' | 'ambient')"),
                Some(t) => format!(
                    "{ctx}: unknown solid node type {} (expected 'solid' | 'ambient')",
                    js_string(t)
                ),
            };
            self.syntax(line_no, message);
            return;
        };
        if !c.require_ws() {
            self.syntax(line_no, format!("{ctx}: expected '@ (<x>, <y>)'"));
            return;
        }
        let Some((x, y)) = c.scan_coord_list() else {
            self.syntax(
                line_no,
                format!("{ctx}: malformed coordinates — expected '@ (<x>, <y>)'"),
            );
            return;
        };
        let Some(data) = self.parse_data_payload(c, line_no, &ctx, &SOLID_RESERVED_KEYS) else {
            return;
        };
        let mut solid = Map::new();
        solid.insert("id".into(), Value::String(id.clone()));
        solid.insert("type".into(), Value::String(ty.into()));
        solid.insert("x".into(), Value::from(x));
        solid.insert("y".into(), Value::from(y));
        solid.extend(data);
        self.entity_lines.solid_nodes.push(line_no);
        self.solid_nodes.push(solid);
        self.record_line(EntityKind::SolidNode, &id, line_no);
    }

    /// Shared scan for `branch`/`conductor` endpoints: `: <from> -> <to>`.
    fn scan_endpoints(
        &mut self,
        c: &mut Cursor,
        line_no: usize,
        ctx: &str,
    ) -> Option<(String, String)> {
        c.skip_ws();
        if !c.expect_char(b':') {
            self.syntax(line_no, format!("{ctx}: expected ':' after id"));
            return None;
        }
        c.skip_ws();
        let Some(from) = c.scan_json_string() else {
            self.syntax(line_no, format!("{ctx}: expected JSON-quoted 'from' id"));
            return None;
        };
        c.skip_ws();
        if !c.expect_literal("->") {
            self.syntax(line_no, format!("{ctx}: expected '->'"));
            return None;
        }
        c.skip_ws();
        let Some(to) = c.scan_json_string() else {
            self.syntax(line_no, format!("{ctx}: expected JSON-quoted 'to' id"));
            return None;
        };
        Some((from, to))
    }

    fn parse_branch_record(&mut self, c: &mut Cursor, line_no: usize) {
        if !c.require_ws() {
            self.syntax(
                line_no,
                "branch record: expected `branch <JSON-id>: <JSON-from> -> <JSON-to> <component-type> data: <JSON>`",
            );
            return;
        }
        let Some(id) = c.scan_json_string() else {
            self.syntax(line_no, "branch record: expected JSON-quoted id");
            return;
        };
        let ctx = format!("branch {}", js_string(&id));
        let Some((from, to)) = self.scan_endpoints(c, line_no, &ctx) else {
            return;
        };
        if !c.require_ws() {
            self.syntax(line_no, format!("{ctx}: expected component type"));
            return;
        }
        let Some(ty) = c.scan_identifier() else {
            self.syntax(line_no, format!("{ctx}: expected component type"));
            return;
        };
        if ComponentKind::from_name(ty).is_none() {
            self.syntax(
                line_no,
                format!("{ctx}: unknown component type {}", js_string(ty)),
            );
            return;
        }
        let Some(mut data) = self.parse_data_payload(c, line_no, &ctx, &BRANCH_RESERVED_KEYS)
        else {
            return;
        };
        let label = data.shift_remove("label");
        let initial_mdot = data.shift_remove("initialMdot");
        let draw = data.shift_remove("draw");
        let mut branch = Map::new();
        branch.insert("id".into(), Value::String(id.clone()));
        branch.insert("from".into(), Value::String(from));
        branch.insert("to".into(), Value::String(to));
        if let Some(label) = label {
            branch.insert("label".into(), label);
        }
        if let Some(mdot) = initial_mdot {
            branch.insert("initialMdot".into(), mdot);
        }
        if let Some(draw) = draw {
            branch.insert("draw".into(), draw);
        }
        let mut component = Map::new();
        component.insert("type".into(), Value::String(ty.into()));
        component.extend(data);
        branch.insert("component".into(), Value::Object(component));
        self.entity_lines.branches.push(line_no);
        self.branches.push(branch);
        self.record_line(EntityKind::Branch, &id, line_no);
    }

    fn parse_conductor_record(&mut self, c: &mut Cursor, line_no: usize) {
        if !c.require_ws() {
            self.syntax(
                line_no,
                "conductor record: expected `conductor <JSON-id>: <JSON-from> -> <JSON-to> <kind> data: <JSON>`",
            );
            return;
        }
        let Some(id) = c.scan_json_string() else {
            self.syntax(line_no, "conductor record: expected JSON-quoted id");
            return;
        };
        let ctx = format!("conductor {}", js_string(&id));
        let Some((from, to)) = self.scan_endpoints(c, line_no, &ctx) else {
            return;
        };
        if !c.require_ws() {
            self.syntax(
                line_no,
                format!(
                    "{ctx}: expected conductor kind ('conduction' | 'convection' | 'radiation' | 'heatPipe' | 'thermoelectric')"
                ),
            );
            return;
        }
        let kind = c.scan_identifier();
        let Some(kind) = kind.filter(|k| CONDUCTOR_KINDS.contains(k)) else {
            let message = match kind {
                None => format!(
                    "{ctx}: expected conductor kind ('conduction' | 'convection' | 'radiation' | 'heatPipe' | 'thermoelectric')"
                ),
                Some(k) => format!(
                    "{ctx}: unknown conductor kind {} (expected 'conduction' | 'convection' | 'radiation' | 'heatPipe' | 'thermoelectric')",
                    js_string(k)
                ),
            };
            self.syntax(line_no, message);
            return;
        };
        let Some(mut data) = self.parse_data_payload(c, line_no, &ctx, &CONDUCTOR_RESERVED_KEYS)
        else {
            return;
        };
        let label = data.shift_remove("label");
        let mut conductor = Map::new();
        conductor.insert("id".into(), Value::String(id.clone()));
        conductor.insert("from".into(), Value::String(from));
        conductor.insert("to".into(), Value::String(to));
        if let Some(label) = label {
            conductor.insert("label".into(), label);
        }
        let mut spec = Map::new();
        spec.insert("kind".into(), Value::String(kind.into()));
        spec.extend(data);
        conductor.insert("type".into(), Value::Object(spec));
        self.entity_lines.conductors.push(line_no);
        self.conductors.push(conductor);
        self.record_line(EntityKind::Conductor, &id, line_no);
    }

    fn parse_interface_record(&mut self, c: &mut Cursor, line_no: usize) {
        if !c.require_ws() {
            self.syntax(
                line_no,
                "interface record: expected `interface <JSON-id>: <JSON-from> -> <JSON-to> <type> data: <JSON>`",
            );
            return;
        }
        let Some(id) = c.scan_json_string() else {
            self.syntax(line_no, "interface record: expected JSON-quoted id");
            return;
        };
        let ctx = format!("interface {}", js_string(&id));
        let Some((from, to)) = self.scan_endpoints(c, line_no, &ctx) else {
            return;
        };
        let expected = InterfaceKind::ALL
            .iter()
            .map(|k| format!("'{}'", k.as_str()))
            .collect::<Vec<_>>()
            .join(" | ");
        if !c.require_ws() {
            self.syntax(
                line_no,
                format!("{ctx}: expected interface type ({expected})"),
            );
            return;
        }
        let kind = c.scan_identifier();
        let Some(kind) = kind.filter(|k| InterfaceKind::from_name(k).is_some()) else {
            let message = match kind {
                None => format!("{ctx}: expected interface type ({expected})"),
                Some(k) => format!(
                    "{ctx}: unknown interface type {} (expected {expected})",
                    js_string(k)
                ),
            };
            self.syntax(line_no, message);
            return;
        };
        let Some(data) = self.parse_data_payload(c, line_no, &ctx, &INTERFACE_RESERVED_KEYS) else {
            return;
        };
        let mut itf = Map::new();
        itf.insert("id".into(), Value::String(id.clone()));
        itf.insert("type".into(), Value::String(kind.into()));
        itf.insert("from".into(), Value::String(from));
        itf.insert("to".into(), Value::String(to));
        itf.extend(data);
        self.entity_lines.interfaces.push(line_no);
        self.interfaces.push(itf);
        self.record_line(EntityKind::Interface, &id, line_no);
    }

    fn parse_tank_record(&mut self, c: &mut Cursor, line_no: usize) {
        if !c.require_ws() {
            self.syntax(
                line_no,
                "tank record: expected `tank <JSON-id> <type> data: <JSON>`",
            );
            return;
        }
        let Some(id) = c.scan_json_string() else {
            self.syntax(line_no, "tank record: expected JSON-quoted id");
            return;
        };
        let ctx = format!("tank {}", js_string(&id));
        let expected = TankKind::ALL
            .iter()
            .map(|k| format!("'{}'", k.as_str()))
            .collect::<Vec<_>>()
            .join(" | ");
        if !c.require_ws() {
            self.syntax(line_no, format!("{ctx}: expected tank type ({expected})"));
            return;
        }
        let kind = c.scan_identifier();
        let Some(kind) = kind.filter(|k| TankKind::from_name(k).is_some()) else {
            let message = match kind {
                None => format!("{ctx}: expected tank type ({expected})"),
                Some(k) => format!(
                    "{ctx}: unknown tank type {} (expected {expected})",
                    js_string(k)
                ),
            };
            self.syntax(line_no, message);
            return;
        };
        let Some(data) = self.parse_data_payload(c, line_no, &ctx, &TANK_RESERVED_KEYS) else {
            return;
        };
        let mut tank = Map::new();
        tank.insert("id".into(), Value::String(id.clone()));
        tank.insert("type".into(), Value::String(kind.into()));
        tank.extend(data);
        self.entity_lines.tanks.push(line_no);
        self.tanks.push(tank);
        self.record_line(EntityKind::Tank, &id, line_no);
    }

    /// `group` / `note` records share one shape: `<kw> <id> @ (x, y) data: {…}`.
    fn parse_positioned_record(
        &mut self,
        entity_kind: EntityKind,
        c: &mut Cursor,
        line_no: usize,
        reserved: &[&str],
    ) {
        let kind = entity_kind.line_key();
        if !c.require_ws() {
            self.syntax(
                line_no,
                format!("{kind} record: expected `{kind} <JSON-id> @ (<x>, <y>) data: <JSON>`"),
            );
            return;
        }
        let Some(id) = c.scan_json_string() else {
            self.syntax(line_no, format!("{kind} record: expected JSON-quoted id"));
            return;
        };
        let ctx = format!("{kind} {}", js_string(&id));
        if !c.require_ws() {
            self.syntax(line_no, format!("{ctx}: expected '@ (<x>, <y>)'"));
            return;
        }
        let Some((x, y)) = c.scan_coord_list() else {
            self.syntax(
                line_no,
                format!("{ctx}: malformed coordinates — expected '@ (<x>, <y>)'"),
            );
            return;
        };
        let Some(data) = self.parse_data_payload(c, line_no, &ctx, reserved) else {
            return;
        };
        let mut entity = Map::new();
        entity.insert("id".into(), Value::String(id.clone()));
        entity.insert("x".into(), Value::from(x));
        entity.insert("y".into(), Value::from(y));
        entity.extend(data);
        if entity_kind == EntityKind::Group {
            self.entity_lines.groups.push(line_no);
            self.groups.push(entity);
        } else {
            self.entity_lines.notes.push(line_no);
            self.notes.push(entity);
        }
        self.record_line(entity_kind, &id, line_no);
    }

    fn parse_body_line(&mut self, line: &str, line_no: usize) {
        let mut c = Cursor::new(line);
        let Some(keyword) = c.scan_identifier() else {
            self.syntax(line_no, format!("unrecognized line: {}", js_string(line)));
            return;
        };
        match keyword {
            "node" => self.parse_node_record(&mut c, line_no),
            "solid" => self.parse_solid_record(&mut c, line_no),
            "branch" => self.parse_branch_record(&mut c, line_no),
            "conductor" => self.parse_conductor_record(&mut c, line_no),
            "interface" => self.parse_interface_record(&mut c, line_no),
            "tank" => self.parse_tank_record(&mut c, line_no),
            "group" => self.parse_positioned_record(
                EntityKind::Group,
                &mut c,
                line_no,
                &GROUP_RESERVED_KEYS,
            ),
            "note" => {
                self.parse_positioned_record(EntityKind::Note, &mut c, line_no, &NOTE_RESERVED_KEYS)
            }
            other => {
                if let Some(key) = FIELD_ORDER.iter().find(|k| **k == other) {
                    self.parse_field_line(key, &mut c, line_no);
                } else if let Some(key) = OPTIONAL_ENTITY_ARRAYS.iter().find(|k| **k == other) {
                    self.parse_marker_line(key, &mut c, line_no);
                } else {
                    self.syntax(
                        line_no,
                        format!("unknown record keyword {}", js_string(other)),
                    );
                }
            }
        }
    }

    /// Map a decode-error path (`"settings"`, `"nodes[2].x"`, …) to a line.
    fn line_for_decode_error(&self, e: &ConfigDecodeError) -> Option<usize> {
        let path = e.path.as_str();
        let root_len = path.bytes().take_while(u8::is_ascii_alphabetic).count();
        if root_len == 0 {
            return None;
        }
        let root = &path[..root_len];
        let tail = &path[root_len..];
        let index = tail.strip_prefix('[').and_then(|t| {
            let digits = t.bytes().take_while(u8::is_ascii_digit).count();
            (digits > 0 && t[digits..].starts_with(']')).then(|| t[..digits].parse::<usize>().ok())
        });
        if let Some(index) = index
            && let Some(lines) = self.entity_lines.get(root)
        {
            return index.and_then(|i| lines.get(i).copied());
        }
        FIELD_ORDER
            .iter()
            .find(|k| **k == root)
            .and_then(|k| self.field_lines.get(k).copied())
    }

    fn run(mut self, text: &str, validator: Validator) -> ParseResult {
        let lines: Vec<&str> = text.split('\n').collect();

        // Line 1: exact header.
        if js_trim_end(lines.first().copied().unwrap_or("")) != HEADER {
            self.syntax(
                1,
                format!(
                    "missing or malformed header: expected first line {}",
                    js_string(HEADER)
                ),
            );
            return self.finish_early();
        }

        // Network line (first non-blank line after the header).
        let mut i = 1;
        while i < lines.len() && js_trim(lines[i]).is_empty() {
            i += 1;
        }
        if i >= lines.len() {
            self.syntax(
                lines.len() + 1,
                "missing network line: expected `network <JSON-quoted-name> {`",
            );
            return self.finish_early();
        }
        let name = {
            let line_no = i + 1;
            let mut c = Cursor::new(js_trim(lines[i]));
            let keyword_ok = c.scan_keyword("network") && c.require_ws();
            let parsed_name = if keyword_ok {
                c.scan_json_string()
            } else {
                None
            };
            let brace_ok = parsed_name.is_some() && {
                c.skip_ws();
                c.expect_char(b'{')
            };
            match parsed_name {
                Some(name) if brace_ok && c.at_line_end() => {
                    i += 1;
                    name
                }
                _ => {
                    self.syntax(
                        line_no,
                        "malformed network line: expected `network <JSON-quoted-name> {`",
                    );
                    return self.finish_early();
                }
            }
        };

        // Body lines until the closing brace.
        let mut closed = false;
        while i < lines.len() {
            let trimmed = js_trim(lines[i]);
            if trimmed.is_empty() {
                i += 1;
                continue;
            }
            if trimmed == "}" {
                closed = true;
                i += 1;
                break;
            }
            self.parse_body_line(trimmed, i + 1);
            i += 1;
        }
        if !closed {
            self.syntax(lines.len(), "missing closing brace '}'");
        } else {
            while i < lines.len() {
                if !js_trim(lines[i]).is_empty() {
                    self.syntax(i + 1, "unexpected content after closing brace '}'");
                    break;
                }
                i += 1;
            }
        }

        // Presence-marker conflicts: `<key>: []` contradicts records of the
        // same category (checked regardless of relative order in the body).
        let counts = [
            ("solidNodes", self.solid_nodes.len()),
            ("conductors", self.conductors.len()),
            ("interfaces", self.interfaces.len()),
            ("tanks", self.tanks.len()),
            ("groups", self.groups.len()),
            ("notes", self.notes.len()),
        ];
        for (key, count) in counts {
            if let Some(&marker_line) = self.empty_markers.get(key)
                && count > 0
            {
                self.syntax(
                    marker_line,
                    format!(
                        "'{key}' declared empty by marker but {count} record(s) of that category are present"
                    ),
                );
            }
        }
        if !self.errors.is_empty() {
            return self.finish_early();
        }

        // Derived-elevation marker: "elevationChange": "derived" becomes
        // z_to - z_from (missing z counts as 0).  When an endpoint is unknown
        // the marker is dropped (a typed config cannot hold the string); the
        // dangling reference is reported by validation either way.
        for branch in &mut self.branches {
            let (from, to) = (
                branch
                    .get("from")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                branch.get("to").and_then(Value::as_str).map(str::to_string),
            );
            let Some(Value::Object(component)) = branch.get_mut("component") else {
                continue;
            };
            if component.get("elevationChange").and_then(Value::as_str) == Some("derived") {
                let z_from = from.and_then(|f| self.z_by_node_id.get(&f).copied());
                let z_to = to.and_then(|t| self.z_by_node_id.get(&t).copied());
                match (z_from, z_to) {
                    (Some(z_from), Some(z_to)) => {
                        component.insert("elevationChange".into(), Value::from(z_to - z_from));
                    }
                    _ => {
                        component.shift_remove("elevationChange");
                    }
                }
            }
        }

        // Assemble; optional fields omitted stay omitted, optional arrays
        // present-empty (via marker) stay present-empty.
        let mut assembled = Map::new();
        let mut meta = Map::new();
        meta.insert("name".into(), Value::String(name));
        meta.insert("version".into(), Value::from(2));
        assembled.insert("meta".into(), Value::Object(meta));
        for key in FIELD_ORDER {
            if let Some(value) = self.fields.remove(key) {
                assembled.insert(key.into(), value);
            }
        }
        let to_array = |entities: &mut Vec<Map<String, Value>>| {
            Value::Array(
                std::mem::take(entities)
                    .into_iter()
                    .map(Value::Object)
                    .collect(),
            )
        };
        assembled.insert("nodes".into(), to_array(&mut self.nodes));
        for (key, entities) in [
            ("solidNodes", &mut self.solid_nodes),
            ("conductors", &mut self.conductors),
            ("interfaces", &mut self.interfaces),
            ("tanks", &mut self.tanks),
            ("groups", &mut self.groups),
            ("notes", &mut self.notes),
        ] {
            if !entities.is_empty() || self.empty_markers.contains_key(key) {
                assembled.insert(key.into(), to_array(entities));
            }
        }
        assembled.insert("branches".into(), to_array(&mut self.branches));

        // Structural boundary: convert decode errors into parse errors.
        let config = match decode_network_config_owned(Value::Object(assembled)) {
            Ok(config) => config,
            Err(e) => {
                let line = self.line_for_decode_error(&e);
                self.fail(
                    line,
                    format!("config decode failed: {}", e.message),
                    ParseErrorStage::Decode,
                );
                return self.finish_early();
            }
        };
        // Syntax errors recorded above (e.g. an unparseable record line that
        // was skipped) mean the decoded document is incomplete: still validate
        // it so every problem is reported at once, but never hand it out as a
        // document.  Likewise a document the editor's own invariants reject
        // (dangling endpoint, duplicate id) is malformed rather than
        // unfinished.
        let editable = self.errors.is_empty() && validate_references(&config).is_empty();

        // Semantic validation: dangling refs, bad ranges, cross-field rules.
        match catch_unwind(AssertUnwindSafe(|| validator(&config))) {
            Ok(issues) => {
                for issue in issues {
                    let line = line_for_semantic_error(&issue, &self.line_map, &self.field_lines);
                    self.fail(line, issue.to_string(), ParseErrorStage::Validate);
                }
            }
            Err(payload) => {
                self.fail(
                    None,
                    format!(
                        "validation failed unexpectedly: {}",
                        panic_message(&*payload)
                    ),
                    ParseErrorStage::Validate,
                );
            }
        }
        let solvable = self.errors.is_empty();
        ParseResult {
            document: editable.then(|| config.clone()),
            config: solvable.then_some(config),
            errors: self.errors,
            line_map: self.line_map,
        }
    }
}

fn number_value(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        _ => None,
    }
}

fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "panic".to_string()
    }
}

/// Parse `.fn` text with the default semantic validator
/// ([`crate::validate::validate_network`]).
#[must_use]
pub fn parse_text(text: &str) -> ParseResult {
    parse_text_with_issue_validator(text, &crate::validate::validate_network_issues)
}

/// Parse with explicit options.  `preset` and `show_geometry` are reserved
/// (see the module docs of [`crate::text`]) and have no effect.
pub fn parse_text_with_options(text: &str, options: &ParseOptions) -> ParseResult {
    let _ = options;
    parse_text(text)
}

/// Parse with an explicit string-valued semantic validator for the `validate`
/// stage.  The messages carry no line attribution (a sentence does not say
/// which entity it concerns); use [`parse_text_with_issue_validator`] for that.
///
/// A panic (including one from `validator`) is caught and reported as a
/// [`ParseError`].  That net is a defence, not a design: the parser has no
/// intentional panic path, and a caught panic is a bug to fix.
#[must_use]
pub fn parse_text_with_validator(
    text: &str,
    validator: &dyn Fn(&NetworkConfig) -> Vec<String>,
) -> ParseResult {
    parse_text_with_issue_validator(text, &|config| ValidationIssue::others(validator(config)))
}

/// Parse with an explicit typed semantic validator for the `validate` stage.
/// Each issue is shown on the line of the entity or field it names.
///
/// A panic (including one from `validator`) is caught and reported as a
/// [`ParseError`].  That net is a defence, not a design: the parser has no
/// intentional panic path, and a caught panic is a bug to fix.
#[must_use]
pub fn parse_text_with_issue_validator(
    text: &str,
    validator: &dyn Fn(&NetworkConfig) -> Vec<ValidationIssue>,
) -> ParseResult {
    match catch_unwind(AssertUnwindSafe(|| Parser::new().run(text, validator))) {
        Ok(result) => result,
        // A defence, not a design: the parser reports every problem it knows
        // about as a `ParseError` and never panics on purpose.  This net only
        // catches a bug (an invariant violated by input nobody tried), so the
        // editor shows an error instead of crashing.
        Err(payload) => ParseResult {
            document: None,
            config: None,
            errors: vec![ParseError {
                line: None,
                message: format!("internal parser error: {}", panic_message(&*payload)),
                severity: ParseErrorSeverity::Error,
                stage: ParseErrorStage::Syntax,
            }],
            line_map: LineMap::new(),
        },
    }
}
