//! Pure config → config primitives that REPEAT a subgraph "unit" (a set of
//! member fluid/solid nodes plus the edges fully inside it) into a chain of
//! per-instance copies.
//!
//! One primitive powers three commands:
//!
//! * **Duplicate** — `seam_branch: None`. Free-floating copies; every crossing
//!   edge stays attached to the template only (mirrors the store's
//!   `duplicateSelection` topology).
//! * **Repeat-N** — `seam_branch` set. The seam branch (the single branch
//!   ENTERING the unit) is cloned and chained from instance i-1's exit node
//!   to instance i, and every exit crossing LEAVING FROM THE UNIT'S EXIT NODE
//!   is rewired to the last instance's exit node. An exit crossing leaving
//!   from any OTHER member node (a side tap on the first segment, say)
//!   describes instance 1 specifically and stays attached to the template.
//! * **Split-pipe-N** — thin wrapper ([`split_pipe_branch`]) that inserts one
//!   mid-node + seam pipe, then lets [`repeat_unit`] do everything else. There
//!   is deliberately NO second algorithm.
//!
//! # Parameter handling
//!
//! Two rules compose:
//!
//! **Rule 1 (ALWAYS — correctness):** every cloned field that can hold a
//! `{ expr }` formula (the `formula_fields` allowlists plus position axes,
//! gasCushion, conduction k and convection correlation fields — the exact set
//! `param_bindings` visits) gets its expression rewritten through
//! `rewrite_expression_ids` with the instance's id map, so
//! `pipe('seg1').volume` on the template becomes `pipe('seg2').volume` on
//! instance 2. Non-member references and `reg('…')` are untouched by
//! construction.
//!
//! **Rule 2 (only when `link_params`):** every cloned field holding a plain
//! finite number that sits in the allowlist for its entity is replaced by
//! `{ expr: "<accessor>('<templateId>').<field>" }`, binding the copy to
//! instance 1. Canvas x/y, physical `position.*` and fields already holding
//! `{ expr }` are skipped (Rule 1 owns the latter; offsets own position).
//!
//! Rule 2 is structurally incapable of creating a parameter-binding CYCLE, and
//! that invariant is load-bearing: it fires only when the clone's value is a
//! plain finite number, which means the template field it binds to is a
//! literal carrying NO binding edge of its own. Every edge Rule 2 adds
//! therefore points from a later instance BACK to a literal on instance 1,
//! never sideways into another binding — the binding graph stays acyclic by
//! construction. Do not let Rule 2 fire on non-literal template fields.
//!
//! Everything here is pure and never panics: inputs are cloned, never
//! mutated, and all failures are returned as [`RepeatError`]. Core must not
//! import from the UI, so the id allocators are implemented locally: the
//! default "instance" strategy (trailing-integer bump) and the "firstFree"
//! strategy, which replicates the editor's `createId` exactly.
//!
//! # Implementation notes
//!
//! * The bindable-field walk runs over the entity's persisted JSON form (the
//!   camelCase names of `formula_fields`), then decodes it back, so there is no
//!   second per-component field table to keep in sync.
//! * `count` / `segments` are signed integers; rejecting a non-integer count is
//!   the UI's job (`parseSplitCount`).

use std::collections::{HashMap, HashSet};

use indexmap::{IndexMap, IndexSet};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::formula_fields::{
    BINDABLE_CORRELATION_FIELDS, BINDABLE_NODE_FIELDS, BINDABLE_SOLID_FIELDS,
};
use crate::js_compat::js_number_to_string;
use crate::param_bindings::is_parameter_expression;
use crate::schema::{
    Axis, Branch, BranchComponent, ComponentKind, Conductor, ConductorKind, FluidNode,
    NetworkConfig, NodeKind, Param, PhysicalPosition, SolidNode,
};
use crate::usercode::formula_tokens::quote_formula_id;
use crate::usercode::rewrite_ids::rewrite_expression_ids;

/* ------------------------------------------------------------------ */
/* Public types                                                        */
/* ------------------------------------------------------------------ */

/// A repeat/split request was rejected; the message is the user-facing reason.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct RepeatError(pub String);

fn err<T>(message: impl Into<String>) -> Result<T, RepeatError> {
    Err(RepeatError(message.into()))
}

/// The subgraph unit: member fluid nodes and solid nodes by id.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RepeatMembers {
    pub nodes: Vec<String>,
    pub solid_nodes: Vec<String>,
}

/// Conductors with exactly one endpoint inside the unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrossingConductors {
    /// Clone per instance, remapping only the member endpoint, so every
    /// instance ties to the SAME external node (N tubes → one ambient).
    Share,
    /// Never clone them (today's `duplicateSelection` behaviour).
    Drop,
}

/// How ids for the copies are minted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum IdStrategy {
    /// (default) Bump the id's trailing integer per instance (`n1` → `n2`),
    /// falling back to `<id>_<i>` when there is no trailing integer;
    /// collisions walk upward from the candidate. Monotone with the chain's
    /// per-instance numbering — the right naming for Repeat and Split.
    #[default]
    Instance,
    /// The legacy Duplicate naming: the leading `[A-Za-z]+` run of the old id
    /// is the prefix (`N` when the id starts with a digit or symbol) and the
    /// first free integer is taken, checked against every existing id plus
    /// the ids already allocated by this operation (`j` → `j1`, `n12` → `n1`
    /// when `n1` is free). Exactly the semantics of the store's pre-repeat
    /// `createId(prefixOf(id), existingIds)`.
    FirstFree,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CanvasOffset {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PhysicalOffset {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl PhysicalOffset {
    fn axis(&self, axis: Axis) -> f64 {
        match axis {
            Axis::X => self.x,
            Axis::Y => self.y,
            Axis::Z => self.z,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RepeatOptions {
    pub members: RepeatMembers,
    /// Branch ENTERING the unit (`to` inside, `from` outside the member set);
    /// cloned and chained per instance. `None` produces free-floating copies
    /// (Duplicate): no seam cloning, no exit rewiring, and crossing edges are
    /// never cloned regardless of `crossing_conductors`.
    pub seam_branch: Option<String>,
    /// TOTAL instances including the original; 2 == one duplicate.
    pub count: i64,
    /// Bind cloned literal parameters to instance 1 (Rule 2).
    pub link_params: bool,
    /// Canvas-pixel offset applied per instance step (instance i: ×(i-1)).
    /// Defaults to `{ x: 0, y: 0 }` (copies land on the template).
    pub canvas_offset: Option<CanvasOffset>,
    /// Physical-position offset \[m\] applied per instance step.
    pub physical_offset: Option<PhysicalOffset>,
    /// Ignored when `seam_branch` is `None` (Duplicate drops all crossings).
    pub crossing_conductors: CrossingConductors,
    pub id_strategy: Option<IdStrategy>,
}

impl RepeatOptions {
    /// Chained repeat with the defaults of the editor's store action:
    /// shared crossing conductors, instance ids, no offsets, no linking.
    pub fn new(members: RepeatMembers, seam_branch: Option<String>, count: i64) -> Self {
        RepeatOptions {
            members,
            seam_branch,
            count,
            link_params: false,
            canvas_offset: None,
            physical_offset: None,
            crossing_conductors: CrossingConductors::Share,
            id_strategy: None,
        }
    }
}

/// Every id created by an operation, grouped by kind.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CreatedIds {
    pub nodes: Vec<String>,
    pub solid_nodes: Vec<String>,
    pub branches: Vec<String>,
    pub conductors: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RepeatOutput {
    pub config: NetworkConfig,
    pub created: CreatedIds,
    /// Ids created for each GENERATED instance: `instances[0]` is instance 2.
    /// Per instance the order is fluid nodes, solid nodes, branches (induced,
    /// then the seam clone), conductors (induced, then shared crossing
    /// clones).
    pub instances: Vec<Vec<String>>,
}

pub type RepeatResult = Result<RepeatOutput, RepeatError>;

/// Static analysis of a candidate unit — returned as data (never an error for
/// a merely un-repeatable unit) so the UI can enable/disable a Repeat button
/// without duplicating the seam / exit-node derivation logic. All id lists
/// preserve config order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepeatAnalysis {
    /// Branches with BOTH endpoints in the member set.
    pub induced_branches: Vec<String>,
    /// Conductors with BOTH endpoints in the member set.
    pub induced_conductors: Vec<String>,
    /// Branches entering the unit: `to` ∈ members, `from` ∉ members.
    pub entry_crossings: Vec<String>,
    /// Branches leaving the unit: `from` ∈ members, `to` ∉ members.
    pub exit_crossings: Vec<String>,
    /// Conductors with exactly ONE endpoint in the member set.
    pub crossing_conductors: Vec<String>,
    /// The unambiguous seam (exactly one entry crossing), else `None`.
    pub seam_branch: Option<String>,
    /// Why no seam could be derived (`None` when `seam_branch` is set).
    pub seam_error: Option<String>,
    /// Derived exit node (where the next instance attaches from).
    pub exit_node: Option<String>,
    /// Why no exit node could be derived (`None` when `exit_node` is set).
    pub exit_error: Option<String>,
}

/* ------------------------------------------------------------------ */
/* Id + label generation                                               */
/* ------------------------------------------------------------------ */

fn is_js_line_terminator(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// JS `/^(.*?)(\d+)$/` on `s`: the prefix before the maximal trailing run of
/// ASCII digits, and that run. `.` does not match a line terminator.
fn split_trailing_integer(s: &str) -> Option<(&str, &str)> {
    let digits = s.chars().rev().take_while(char::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    let at = s.len() - digits;
    let (prefix, run) = s.split_at(at);
    if prefix.chars().any(is_js_line_terminator) {
        return None;
    }
    Some((prefix, run))
}

/// `Number.parseInt(run, 10)` for an ASCII digit run (a float, so very long
/// runs round exactly like JS).
fn parse_int(run: &str) -> f64 {
    run.parse::<f64>().unwrap_or(f64::NAN)
}

/// Per-instance id: on a trailing integer k produce `prefix + (k+i-1)`
/// (`n1`→`n2`, `wall1`→`wall2`); otherwise `` `${baseId}_${i}` ``. On any
/// collision with `taken` (all pre-existing ids plus everything already
/// allocated by this operation) fall back to a first-free-integer search
/// upward from the colliding candidate (`seg2` taken → `seg3`), the same
/// first-free spirit as the editor's `createId` but staying monotone with the
/// per-instance numbering. The allocated id is added to `taken`.
fn instance_id(base_id: &str, i: i64, taken: &mut HashSet<String>) -> String {
    let (prefix, mut n) = match split_trailing_integer(base_id) {
        Some((prefix, run)) => (prefix.to_string(), parse_int(run) + i as f64 - 1.0),
        None => (format!("{base_id}_"), i as f64),
    };
    let mut candidate = format!("{prefix}{}", js_number_to_string(n));
    while taken.contains(&candidate) {
        n += 1.0;
        candidate = format!("{prefix}{}", js_number_to_string(n));
    }
    taken.insert(candidate.clone());
    candidate
}

/// Legacy-Duplicate id: the leading `[A-Za-z]+` run of `base_id` is the prefix
/// (`N` when the id starts with a digit or symbol — the old store's
/// `prefixOf`), then the first integer whose `${prefix}${n}` is free against
/// `taken` — an exact replica of the pre-repeat store's
/// `createId(prefixOf(id), existingIds)` (`j` → `j1`, `n12` → the first free
/// `n<k>`). The instance number plays no role: the numbering is per-prefix,
/// not per-instance, so consecutive duplicates of the same template mint
/// `j1`, `j2`, … across operations exactly as repeated legacy duplicates did.
/// The allocated id is added to `taken`.
fn first_free_id(base_id: &str, taken: &mut HashSet<String>) -> String {
    let letters: String = base_id
        .chars()
        .take_while(char::is_ascii_alphabetic)
        .collect();
    let prefix = if letters.is_empty() { "N" } else { &letters };
    let mut n = 1u64;
    let mut candidate = format!("{prefix}{n}");
    while taken.contains(&candidate) {
        n += 1;
        candidate = format!("{prefix}{n}");
    }
    taken.insert(candidate.clone());
    candidate
}

/// Old id → new id for one instance, keeping JS `Map` semantics: iteration in
/// first-insertion order, a repeated key keeps its slot and takes the last
/// value.
#[derive(Debug, Default)]
struct IdMap {
    order: Vec<String>,
    map: HashMap<String, String>,
}

impl IdMap {
    fn insert(&mut self, from: &str, to: String) {
        if self.map.insert(from.to_string(), to).is_none() {
            self.order.push(from.to_string());
        }
    }

    fn get(&self, id: &str) -> Option<&String> {
        self.map.get(id)
    }
}

fn is_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Replace every occurrence of `id` in `text` that JS would match with
/// `new RegExp("(^|[^A-Za-z0-9_])" + escape(id) + "(?![A-Za-z0-9_])", "g")`
/// and the replacer `(m, left) => left + mapped`.
///
/// The boundary is matched WITHOUT a lookbehind: the left boundary is either
/// the start of the string or one consumed non-word character, which is
/// re-emitted. Matches are non-overlapping and scanned left to right, so the
/// consumed boundary character can never be part of the previous match.
fn replace_bounded(text: &[char], id: &[char], mapped: &str) -> Vec<char> {
    let n = text.len();
    let m = id.len();
    let mut out: Vec<char> = Vec::with_capacity(n);
    let right_ok = |end: usize| end >= n || !is_word_char(text[end]);
    let mut pos = 0usize; // regex lastIndex
    let mut s = 0usize; // candidate match start
    while s < n {
        let mut matched: Option<(usize, usize)> = None; // (id_start, match_end)
        // Alternative 1: `^` (only at index 0) then the id.
        if s == 0 && text.len() >= m && text[..m] == *id && right_ok(m) {
            matched = Some((0, m));
        } else if s < n
            && !is_word_char(text[s])
            && s + 1 + m <= n
            && text[s + 1..s + 1 + m] == *id
            && right_ok(s + 1 + m)
        {
            matched = Some((s + 1, s + 1 + m));
        }
        match matched {
            Some((id_start, end)) => {
                out.extend_from_slice(&text[pos..id_start]);
                out.extend(mapped.chars());
                pos = end;
                s = end; // never a zero-length match (the id is non-empty)
            }
            None => s += 1,
        }
    }
    out.extend_from_slice(&text[pos.min(n)..]);
    out
}

/// Per-instance label: when the label mentions template member ids, every
/// such id is remapped through the instance's id map ("Conv wall1-n1" →
/// "Conv wall2-n2"), matching how the shipped models name per-segment
/// conductors. Ids are matched LONGEST FIRST and only at a token boundary
/// (never preceded/followed by `[A-Za-z0-9_]`), so `n1` cannot corrupt `n10`
/// and `wall1` cannot corrupt `wall10` or a longer word. When NO member id
/// appears in the label, fall back to bumping a trailing integer
/// ("Segment 1" → "Segment 2"), else append ` ${i}`. `None` labels stay
/// `None`.
fn instance_label(label: Option<&str>, i: i64, id_map: &IdMap) -> Option<String> {
    let label = label?;
    let mut out: Vec<char> = label.chars().collect();
    let mut matched = false;
    // JS `sort` is stable; ties keep insertion order.
    let mut ids: Vec<&String> = id_map.order.iter().collect();
    ids.sort_by_key(|id| std::cmp::Reverse(id.chars().count()));
    for id in ids {
        let id_chars: Vec<char> = id.chars().collect();
        if id_chars.is_empty() {
            continue;
        }
        let mapped = &id_map.map[id.as_str()];
        let next = replace_bounded(&out, &id_chars, mapped);
        if next != out {
            matched = true;
            out = next;
        }
    }
    if matched {
        return Some(out.into_iter().collect());
    }
    if let Some((prefix, run)) = split_trailing_integer(label) {
        return Some(format!(
            "{prefix}{}",
            js_number_to_string(parse_int(run) + i as f64 - 1.0)
        ));
    }
    Some(format!("{label} {i}"))
}

/* ------------------------------------------------------------------ */
/* Parameter retargeting (Rule 1 + Rule 2)                             */
/* ------------------------------------------------------------------ */

fn rewrite_map(id_map: &IdMap) -> &HashMap<String, String> {
    &id_map.map
}

/// Apply the two parameter rules to one field of a cloned entity (its JSON
/// form).
///
/// Rule 1 (always): a `{ expr }` value gets its member references rewritten
/// through `id_map`. Rule 2 (only when `link_expr` is `Some`): a plain finite
/// literal becomes `{ expr: link_expr }`, binding the copy to the template
/// (instance 1). Absent, non-finite and non-numeric values (tables,
/// schedules, strings) pass through untouched.
fn retarget_field(
    holder: &mut Map<String, Value>,
    field: &str,
    id_map: &IdMap,
    link_expr: Option<&str>,
) {
    let Some(value) = holder.get(field) else {
        return;
    };
    if is_parameter_expression(value) {
        let source = value["expr"].as_str().unwrap_or_default();
        let rewritten = rewrite_expression_ids(source, rewrite_map(id_map));
        holder.insert(field.to_string(), serde_json::json!({ "expr": rewritten }));
        return;
    }
    if let Some(link) = link_expr
        && value.as_f64().is_some_and(f64::is_finite)
    {
        holder.insert(field.to_string(), serde_json::json!({ "expr": link }));
    }
}

/// Run `f` on an entity's persisted JSON object and decode the result back.
/// A value that no longer decodes would be a programming error in `f` (it
/// only substitutes `Param` forms for `Param` forms); it is reported rather
/// than panicking.
fn with_json_object<T: Serialize + DeserializeOwned>(
    entity: &mut T,
    f: impl FnOnce(&mut Map<String, Value>),
) -> Result<(), RepeatError> {
    let Ok(Value::Object(mut obj)) = serde_json::to_value(&*entity) else {
        return err("internal error: entity did not serialize to an object");
    };
    f(&mut obj);
    match serde_json::from_value(Value::Object(obj)) {
        Ok(next) => {
            *entity = next;
            Ok(())
        }
        Err(e) => err(format!("internal error: retargeted entity is invalid: {e}")),
    }
}

/// Physical-position handling for a clone: Rule 1 on `{ expr }` axes, then add
/// `offset × (i-1)` — literals numerically, expressions by wrapping in
/// `(<rewritten>) + <delta>`. A zero delta leaves the axis alone.
fn retarget_position(
    position: &mut PhysicalPosition,
    id_map: &IdMap,
    offset: Option<&PhysicalOffset>,
    i: i64,
) {
    for axis in Axis::ALL {
        let Some(value) = position.axis_mut(axis).as_mut() else {
            continue;
        };
        let delta = offset.map_or(0.0, |o| o.axis(axis) * (i - 1) as f64);
        match value {
            Param::Expr { expr } => {
                let rewritten = rewrite_expression_ids(expr, rewrite_map(id_map));
                *expr = if delta == 0.0 {
                    rewritten
                } else {
                    format!("({rewritten}) + {}", js_number_to_string(delta))
                };
            }
            Param::Value(v) if delta != 0.0 => *v += delta,
            Param::Value(_) => {}
        }
    }
}

/// Static-scope accessor for a branch component (`param_bindings`).
fn branch_accessor(kind: ComponentKind) -> &'static str {
    match kind {
        ComponentKind::Pipe | ComponentKind::HeatedPipe | ComponentKind::Bend => kind.as_str(),
        // Every other component is reached through the generic accessor.
        _ => "branch",
    }
}

/* ------------------------------------------------------------------ */
/* Entity cloning                                                      */
/* ------------------------------------------------------------------ */

struct CloneContext<'a> {
    i: i64,
    id_map: &'a IdMap,
    link_params: bool,
    canvas_offset: CanvasOffset,
    physical_offset: Option<PhysicalOffset>,
}

fn quoted(id: &str) -> String {
    quote_formula_id(id, '\'')
}

fn clone_fluid_node(
    node: &FluidNode,
    new_id: &str,
    ctx: &CloneContext<'_>,
) -> Result<FluidNode, RepeatError> {
    let mut clone = node.clone();
    clone.id = new_id.into();
    if let Some(label) = instance_label(node.label.as_deref(), ctx.i, ctx.id_map) {
        clone.label = Some(label);
    }
    let step = (ctx.i - 1) as f64;
    clone.x = node.x + ctx.canvas_offset.x * step;
    clone.y = node.y + ctx.canvas_offset.y * step;
    if let Some(position) = clone.position.as_mut() {
        retarget_position(position, ctx.id_map, ctx.physical_offset.as_ref(), ctx.i);
    }
    let node_id = node.id.clone();
    with_json_object(&mut clone, |holder| {
        for field in BINDABLE_NODE_FIELDS {
            let link = format!("node({}).{field}", quoted(node_id.as_str()));
            retarget_field(holder, field, ctx.id_map, ctx.link_params.then_some(&*link));
        }
        // gasCushion fields can hold `{ expr }` (param_bindings visits them)
        // but are not in the static accessor scope — Rule 1 only, never Rule 2.
        if let Some(Value::Object(gc)) = holder.get_mut("gasCushion") {
            for field in ["initialGasVolume", "polytropicIndex"] {
                retarget_field(gc, field, ctx.id_map, None);
            }
        }
    })?;
    Ok(clone)
}

fn clone_solid_node(
    node: &SolidNode,
    new_id: &str,
    ctx: &CloneContext<'_>,
) -> Result<SolidNode, RepeatError> {
    let mut clone = node.clone();
    clone.id = new_id.into();
    if let Some(label) = instance_label(node.label.as_deref(), ctx.i, ctx.id_map) {
        clone.label = Some(label);
    }
    let step = (ctx.i - 1) as f64;
    clone.x = node.x + ctx.canvas_offset.x * step;
    clone.y = node.y + ctx.canvas_offset.y * step;
    if let Some(position) = clone.position.as_mut() {
        retarget_position(position, ctx.id_map, ctx.physical_offset.as_ref(), ctx.i);
    }
    let node_id = node.id.clone();
    with_json_object(&mut clone, |holder| {
        for field in BINDABLE_SOLID_FIELDS {
            let link = format!("solid({}).{field}", quoted(node_id.as_str()));
            retarget_field(holder, field, ctx.id_map, ctx.link_params.then_some(&*link));
        }
    })?;
    Ok(clone)
}

fn clone_branch(
    branch: &Branch,
    new_id: &str,
    from: &str,
    to: &str,
    ctx: &CloneContext<'_>,
) -> Result<Branch, RepeatError> {
    let mut clone = branch.clone();
    clone.id = new_id.into();
    if let Some(label) = instance_label(branch.label.as_deref(), ctx.i, ctx.id_map) {
        clone.label = Some(label);
    }
    clone.from = from.into();
    clone.to = to.into();
    // A copied heat exchanger pairs with the copy of its other stream when
    // that branch is copied too.
    if let BranchComponent::HeatExchanger { other_branch, .. } = &mut clone.component
        && let Some(mapped) = ctx.id_map.map.get(other_branch.as_str())
    {
        *other_branch = mapped.as_str().into();
    }
    let kind = branch.component.kind();
    let accessor = branch_accessor(kind);
    let allowlist = kind.bindable_fields();
    with_json_object(&mut clone.component, |holder| {
        for field in allowlist {
            let link = format!("{accessor}({}).{field}", quoted(branch.id.as_str()));
            retarget_field(holder, field, ctx.id_map, ctx.link_params.then_some(&*link));
        }
    })?;
    Ok(clone)
}

fn clone_conductor(
    conductor: &Conductor,
    new_id: &str,
    from: &str,
    to: &str,
    ctx: &CloneContext<'_>,
) -> Result<Conductor, RepeatError> {
    let mut clone = conductor.clone();
    clone.id = new_id.into();
    if let Some(label) = instance_label(conductor.label.as_deref(), ctx.i, ctx.id_map) {
        clone.label = Some(label);
    }
    clone.from = from.into();
    clone.to = to.into();
    let kind = conductor.spec.conductor_kind();
    let allowlist = kind.bindable_fields();
    with_json_object(&mut clone.spec, |holder| {
        for field in allowlist {
            let link = format!("conductor({}).{field}", quoted(conductor.id.as_str()));
            retarget_field(holder, field, ctx.id_map, ctx.link_params.then_some(&*link));
        }
        // Conduction k is a SolidPropertySpec OR a constant `{ expr }` formula
        // — only the formula form is a binding (Rule 1); it is not in the
        // BINDABLE_CONDUCTOR_FIELDS allowlist, so Rule 2 never links it.
        if kind == ConductorKind::Conduction {
            retarget_field(holder, "k", ctx.id_map, None);
        }
        if kind == ConductorKind::Convection
            && let Some(Value::Object(correlation)) = holder.get_mut("correlation")
        {
            for field in BINDABLE_CORRELATION_FIELDS {
                let link = format!(
                    "conductor({}).correlation.{field}",
                    quoted(conductor.id.as_str())
                );
                retarget_field(
                    correlation,
                    field,
                    ctx.id_map,
                    ctx.link_params.then_some(&*link),
                );
            }
        }
    })?;
    Ok(clone)
}

/* ------------------------------------------------------------------ */
/* Analysis                                                            */
/* ------------------------------------------------------------------ */

/// The full member/crossing analysis behind a candidate unit, returned by
/// [`validate_repeat_unit`] so [`repeat_unit`] (and tests) can act on the
/// validated topology without re-deriving it.
#[derive(Debug, Clone)]
pub struct RepeatUnitAnalysis<'a> {
    pub member_nodes: Vec<&'a FluidNode>,
    pub member_solids: Vec<&'a SolidNode>,
    pub induced_branches: Vec<&'a Branch>,
    pub induced_conductors: Vec<&'a Conductor>,
    pub entry_crossings: Vec<&'a Branch>,
    pub exit_crossings: Vec<&'a Branch>,
    pub crossing_conductors: Vec<&'a Conductor>,
    pub seam_branch: Option<String>,
    pub seam_error: Option<String>,
    pub exit_node: Option<String>,
    pub exit_error: Option<String>,
}

fn analyze_members<'a>(
    config: &'a NetworkConfig,
    members: &RepeatMembers,
) -> Result<RepeatUnitAnalysis<'a>, RepeatError> {
    let node_ids = &members.nodes;
    let solid_ids = &members.solid_nodes;
    if node_ids.len() + solid_ids.len() == 0 {
        return err("no member ids given — the unit is empty");
    }
    let mut seen: HashSet<&str> = HashSet::new();
    for id in node_ids.iter().chain(solid_ids) {
        if !seen.insert(id) {
            return err(format!("duplicate member id '{id}'"));
        }
    }
    let node_by_id: HashMap<&str, &FluidNode> =
        config.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let solid_by_id: HashMap<&str, &SolidNode> = config
        .solid_nodes
        .iter()
        .flatten()
        .map(|s| (s.id.as_str(), s))
        .collect();
    let unknown_nodes: Vec<&str> = node_ids
        .iter()
        .map(String::as_str)
        .filter(|id| !node_by_id.contains_key(id))
        .collect();
    if !unknown_nodes.is_empty() {
        return err(format!(
            "unknown fluid node member id(s): {}",
            unknown_nodes.join(", ")
        ));
    }
    let unknown_solids: Vec<&str> = solid_ids
        .iter()
        .map(String::as_str)
        .filter(|id| !solid_by_id.contains_key(id))
        .collect();
    if !unknown_solids.is_empty() {
        return err(format!(
            "unknown solid node member id(s): {}",
            unknown_solids.join(", ")
        ));
    }
    let member_set: HashSet<&str> = node_ids
        .iter()
        .chain(solid_ids)
        .map(String::as_str)
        .collect();

    let mut induced_branches: Vec<&Branch> = Vec::new();
    let mut entry_crossings: Vec<&Branch> = Vec::new();
    let mut exit_crossings: Vec<&Branch> = Vec::new();
    for b in &config.branches {
        let from_in = member_set.contains(b.from.as_str());
        let to_in = member_set.contains(b.to.as_str());
        if from_in && to_in {
            induced_branches.push(b);
        } else if to_in {
            entry_crossings.push(b);
        } else if from_in {
            exit_crossings.push(b);
        }
    }
    let mut induced_conductors: Vec<&Conductor> = Vec::new();
    let mut crossing_conductors: Vec<&Conductor> = Vec::new();
    for c in config.conductors.iter().flatten() {
        let from_in = member_set.contains(c.from.as_str());
        let to_in = member_set.contains(c.to.as_str());
        if from_in && to_in {
            induced_conductors.push(c);
        } else if from_in != to_in {
            crossing_conductors.push(c);
        }
    }

    // Cross-namespace id collisions make the per-instance id map ambiguous:
    // ids are only unique PER KIND in a config (a node 'seg1' may sit next to
    // a pipe 'seg1'), but the id map and `rewrite_expression_ids` key by PLAIN
    // id across every accessor, so one entry would silently overwrite the
    // other and expressions would retarget to the wrong entity. Reject such
    // units outright: they are pathological, and renaming one entity is
    // trivial. (`validate_repeat_unit` extends the same guard to the seam
    // branch and shared crossing conductors, which also enter the map.)
    let mut kinds_by_id: IndexMap<String, IndexSet<&'static str>> = IndexMap::new();
    let mut note_kind = |id: &str, kind: &'static str| {
        kinds_by_id.entry(id.to_string()).or_default().insert(kind);
    };
    for id in node_ids {
        note_kind(id, "fluid node");
    }
    for id in solid_ids {
        note_kind(id, "solid node");
    }
    for b in &induced_branches {
        note_kind(b.id.as_str(), "branch");
    }
    for c in &induced_conductors {
        note_kind(c.id.as_str(), "conductor");
    }
    for (id, kinds) in &kinds_by_id {
        if kinds.len() > 1 {
            return err(format!(
                "the unit's entities share the id '{id}' across namespaces ({}) — \
                 repeat rewrites formula references through one id map and needs ids unique across the unit's nodes, solid nodes, branches and conductors; rename one of them",
                kinds.iter().copied().collect::<Vec<_>>().join(" + ")
            ));
        }
    }

    // Seam derivation: exactly one entry crossing is unambiguous.
    let (seam_branch, seam_error) = match entry_crossings.len() {
        1 => (Some(entry_crossings[0].id.to_string()), None),
        0 => (None, Some("no branch enters the unit".to_string())),
        _ => (
            None,
            Some(format!(
                "multiple branches enter the unit: {} — pass seamBranch explicitly",
                entry_crossings
                    .iter()
                    .map(|b| b.id.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
        ),
    };

    // Exit node: (1) every exit crossing leaves from the same node; else
    // (2) the unique fluid member with no outgoing induced branch (sink).
    let (exit_node, exit_error) = if !exit_crossings.is_empty()
        && exit_crossings
            .iter()
            .all(|b| b.from == exit_crossings[0].from)
    {
        (Some(exit_crossings[0].from.to_string()), None)
    } else {
        let sinks: Vec<&String> = node_ids
            .iter()
            .filter(|id| induced_branches.iter().all(|b| b.from != ***id))
            .collect();
        match sinks.len() {
            1 => (Some(sinks[0].clone()), None),
            0 => (
                None,
                Some(
                    "cannot determine the unit's exit node: no exit crossing and every \
                     fluid member has an outgoing internal branch"
                        .to_string(),
                ),
            ),
            _ => (
                None,
                Some(format!(
                    "cannot determine the unit's exit node: ambiguous candidates {}",
                    sinks
                        .iter()
                        .map(|s| s.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                )),
            ),
        }
    };

    Ok(RepeatUnitAnalysis {
        member_nodes: node_ids.iter().map(|id| node_by_id[id.as_str()]).collect(),
        member_solids: solid_ids
            .iter()
            .map(|id| solid_by_id[id.as_str()])
            .collect(),
        induced_branches,
        induced_conductors,
        entry_crossings,
        exit_crossings,
        crossing_conductors,
        seam_branch,
        seam_error,
        exit_node,
        exit_error,
    })
}

/// Analyze a candidate repeat unit without modifying anything. Pure.
pub fn analyze_repeat_unit(
    config: &NetworkConfig,
    members: &RepeatMembers,
) -> Result<RepeatAnalysis, RepeatError> {
    let a = analyze_members(config, members)?;
    let ids = |v: &[&Branch]| v.iter().map(|b| b.id.to_string()).collect::<Vec<_>>();
    Ok(RepeatAnalysis {
        induced_branches: ids(&a.induced_branches),
        induced_conductors: a
            .induced_conductors
            .iter()
            .map(|c| c.id.to_string())
            .collect(),
        entry_crossings: ids(&a.entry_crossings),
        exit_crossings: ids(&a.exit_crossings),
        crossing_conductors: a
            .crossing_conductors
            .iter()
            .map(|c| c.id.to_string())
            .collect(),
        seam_branch: a.seam_branch,
        seam_error: a.seam_error,
        exit_node: a.exit_node,
        exit_error: a.exit_error,
    })
}

/* ------------------------------------------------------------------ */
/* validate_repeat_unit — the ONE guard set                            */
/* ------------------------------------------------------------------ */

/// The outcome of validating a candidate unit against a concrete seam. The
/// caller gets the resolved seam, the exit node and the full analysis, so
/// executing the repeat never re-derives (or disagrees with) what was
/// validated.
#[derive(Debug, Clone)]
pub struct RepeatUnitValidation<'a> {
    /// The validated seam branch id (`None` in Duplicate mode).
    pub seam_branch: Option<String>,
    /// The unit's exit node. Always set when `seam_branch` is set (chaining
    /// needs it); informational only in Duplicate mode, where exit rewiring
    /// does not happen and an underivable exit is not an error.
    pub exit_node: Option<String>,
    pub analysis: RepeatUnitAnalysis<'a>,
}

/// EVERY guard [`repeat_unit`] (count ≥ 2) can reject on, in one place, so the
/// UI's Repeat-button enablement and the execution path can never drift apart:
/// the UI reports "can repeat" for exactly the (members, seam) pairs this
/// accepts, and `repeat_unit` returns this function's error verbatim. When you
/// add a guard here, add a row to the guard-parity table
/// (`tests/repeat_guard_parity.rs`) — that suite pins the UI's reason to this
/// function's wording for every rejection.
///
/// `seam_branch: None` is Duplicate mode: only the member set itself is
/// validated (a free-floating copy of a boundary node is legitimate, and
/// neither the exit node nor reachability matters without chaining).
/// `crossing_conductors` must match the intended execution mode: the
/// shared-crossing collision guard applies only in `Share` mode (the mode the
/// store's repeatSelection always uses).
pub fn validate_repeat_unit<'a>(
    config: &'a NetworkConfig,
    members: &RepeatMembers,
    seam_branch: Option<&str>,
    crossing_conductors: CrossingConductors,
) -> Result<RepeatUnitValidation<'a>, RepeatError> {
    let analysis = analyze_members(config, members)?;

    // Duplicate mode: no seam cloning, no exit rewiring — the member-set
    // guards above are the whole story.
    let Some(seam_id) = seam_branch else {
        return Ok(RepeatUnitValidation {
            seam_branch: None,
            exit_node: analysis.exit_node.clone(),
            analysis,
        });
    };

    // An explicit seam must be one of the entry crossings.
    let Some(seam) = analysis
        .entry_crossings
        .iter()
        .find(|b| b.id == seam_id)
        .copied()
    else {
        let entries = if analysis.entry_crossings.is_empty() {
            "none — no branch enters the unit".to_string()
        } else {
            analysis
                .entry_crossings
                .iter()
                .map(|b| b.id.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        };
        return err(format!(
            "seam branch '{seam_id}' is not a branch entering the unit (entry crossings: {entries})"
        ));
    };

    // A chained unit must not contain a BOUNDARY fluid node: Repeat/Split
    // clone the members per instance, and a cloned pressure/temperature
    // boundary in the middle of the chain silently re-imposes the boundary
    // condition on every segment. Duplicate (no seam) is unaffected —
    // free-floating copies of a boundary are legitimate.
    let boundary_members: Vec<&str> = analysis
        .member_nodes
        .iter()
        .filter(|n| n.node_type == NodeKind::Boundary)
        .map(|n| n.id.as_str())
        .collect();
    if !boundary_members.is_empty() {
        return err(format!(
            "the unit contains boundary node(s) {} — chaining would clone the boundary condition into every instance; use Duplicate instead",
            boundary_members.join(", ")
        ));
    }

    if analysis.exit_node.is_none() {
        return err(analysis
            .exit_error
            .clone()
            .unwrap_or_else(|| "cannot determine the unit's exit node".to_string()));
    }

    // Reachability guard: instance i is fed from instance i−1's exit node
    // through the seam clone, so EVERY member fluid node must be reachable
    // from the seam's target along the unit's own (induced) branches —
    // otherwise its per-instance copies have no inflow at all (orphaned
    // zero-inflow nodes). The exit node is itself a fluid member, so this
    // single check subsumes exit-node reachability.
    let mut reachable: HashSet<&str> = HashSet::from([seam.to.as_str()]);
    let mut stack = vec![seam.to.as_str()];
    while let Some(at) = stack.pop() {
        for b in &analysis.induced_branches {
            if b.from == at && reachable.insert(b.to.as_str()) {
                stack.push(b.to.as_str());
            }
        }
    }
    let orphaned: Vec<String> = analysis
        .member_nodes
        .iter()
        .filter(|n| !reachable.contains(n.id.as_str()))
        .map(|n| format!("'{}'", n.id))
        .collect();
    if !orphaned.is_empty() {
        return err(format!(
            "member node(s) {} are not reachable from the seam's target '{}' along branches inside the unit — their copies would have no inflow",
            orphaned.join(", "),
            seam.to
        ));
    }

    // The seam branch and (when shared) the crossing conductors also enter the
    // per-instance id map, so the cross-namespace uniqueness that
    // `analyze_members` enforced among the unit's own entities must extend to
    // them (see the collision guard there for why).
    let unit_entity_ids: HashSet<&str> = analysis
        .member_nodes
        .iter()
        .map(|n| n.id.as_str())
        .chain(analysis.member_solids.iter().map(|s| s.id.as_str()))
        .chain(analysis.induced_branches.iter().map(|b| b.id.as_str()))
        .chain(analysis.induced_conductors.iter().map(|c| c.id.as_str()))
        .collect();
    if unit_entity_ids.contains(seam.id.as_str()) {
        return err(format!(
            "the seam branch '{}' shares its id with another unit entity — \
             repeat needs ids unique across the unit's nodes, solid nodes, branches and conductors; rename one of them",
            seam.id
        ));
    }
    if crossing_conductors == CrossingConductors::Share {
        for c in &analysis.crossing_conductors {
            if unit_entity_ids.contains(c.id.as_str()) {
                return err(format!(
                    "the crossing conductor '{}' shares its id with another unit entity — \
                     repeat needs ids unique across the unit's nodes, solid nodes, branches and conductors; rename one of them",
                    c.id
                ));
            }
        }
    }

    Ok(RepeatUnitValidation {
        seam_branch: Some(seam.id.to_string()),
        exit_node: analysis.exit_node.clone(),
        analysis,
    })
}

/* ------------------------------------------------------------------ */
/* repeat_unit                                                         */
/* ------------------------------------------------------------------ */

/// Repeat a subgraph unit into `count` total instances. Pure: the input config
/// is cloned, never mutated.
pub fn repeat_unit(config: &NetworkConfig, opts: &RepeatOptions) -> RepeatResult {
    let count = opts.count;
    if count < 1 {
        return err(format!("count must be a positive integer (got {count})"));
    }

    // count === 1 is a strict no-op: the member set is validated (empty /
    // duplicate / unknown / colliding member ids still report), but nothing is
    // cloned, chained or rewired (any exit rewiring would target instance 1,
    // i.e. be the identity), so the chained-mode guards — seam validity,
    // boundary members, exit node, reachability — are not required.
    if count == 1 {
        analyze_members(config, &opts.members)?;
        return Ok(RepeatOutput {
            config: config.clone(),
            created: CreatedIds::default(),
            instances: Vec::new(),
        });
    }

    // Seam resolution and every other topology guard live in ONE place —
    // validate_repeat_unit — shared with the UI's Repeat-button enablement,
    // which validates with the same members, seam and "share" crossing mode
    // the store action executes with. An explicit seam must be one of the
    // entry crossings; no seam is Duplicate mode — no chaining, and every
    // crossing (branch and conductor) is left attached to the template only.
    let seam_id = opts.seam_branch.as_deref();
    let validation =
        validate_repeat_unit(config, &opts.members, seam_id, opts.crossing_conductors)?;
    let analysis = &validation.analysis;
    // validate_repeat_unit guarantees the seam is an entry crossing and (in
    // chained mode) that the exit node was derivable.
    let seam: Option<&Branch> = seam_id.and_then(|id| {
        analysis
            .entry_crossings
            .iter()
            .find(|b| b.id == id)
            .copied()
    });
    let exit_node: Option<&str> = if seam.is_some() {
        validation.exit_node.as_deref()
    } else {
        None
    };

    let mut cfg = config.clone();
    // The id pool (nodes + solid nodes + branches + conductors, plus
    // everything allocated as the operation proceeds) is exactly the pool the
    // legacy duplicateSelection's createId checked against.
    let mut taken: HashSet<String> = cfg
        .nodes
        .iter()
        .map(|n| n.id.to_string())
        .chain(cfg.solid_nodes.iter().flatten().map(|s| s.id.to_string()))
        .chain(cfg.branches.iter().map(|b| b.id.to_string()))
        .chain(cfg.conductors.iter().flatten().map(|c| c.id.to_string()))
        .collect();
    // Under "firstFree" (Duplicate's legacy naming), cloned edges take the
    // FIXED prefixes the pre-repeat store used — branches via
    // createId("b", …), conductors via createId("c", …) — NOT a prefix derived
    // from the source id (duplicating a pair joined by 'myPipe1' mints 'b7',
    // never 'myPipe2'). Node and solid ids keep the source id's own letter
    // prefix (prefixOf) exactly as the legacy code did.
    #[derive(Clone, Copy, PartialEq)]
    enum Kind {
        Node,
        Branch,
        Conductor,
    }
    let strategy = opts.id_strategy.unwrap_or_default();
    let mut allocate = |kind: Kind, id: &str, i: i64| -> String {
        if strategy == IdStrategy::FirstFree {
            let base = match kind {
                Kind::Branch => "b",
                Kind::Conductor => "c",
                Kind::Node => id,
            };
            return first_free_id(base, &mut taken);
        }
        instance_id(id, i, &mut taken)
    };

    let mut created = CreatedIds::default();
    let mut instances: Vec<Vec<String>> = Vec::new();
    let share_crossings = seam.is_some() && opts.crossing_conductors == CrossingConductors::Share;
    let mut prev_exit_id: Option<String> = exit_node.map(str::to_string); // instance 1 is the template itself
    let mut last_id_map: Option<IdMap> = None;

    for i in 2..=count {
        // 1. Build the ENTIRE id map for instance i before cloning anything, so
        //    expression rewriting sees every new id of the instance.
        let mut id_map = IdMap::default();
        for n in &analysis.member_nodes {
            id_map.insert(n.id.as_str(), allocate(Kind::Node, n.id.as_str(), i));
        }
        for s in &analysis.member_solids {
            id_map.insert(s.id.as_str(), allocate(Kind::Node, s.id.as_str(), i));
        }
        for b in &analysis.induced_branches {
            id_map.insert(b.id.as_str(), allocate(Kind::Branch, b.id.as_str(), i));
        }
        for c in &analysis.induced_conductors {
            id_map.insert(c.id.as_str(), allocate(Kind::Conductor, c.id.as_str(), i));
        }
        if let Some(seam) = seam {
            id_map.insert(
                seam.id.as_str(),
                allocate(Kind::Branch, seam.id.as_str(), i),
            );
        }
        if share_crossings {
            for c in &analysis.crossing_conductors {
                id_map.insert(c.id.as_str(), allocate(Kind::Conductor, c.id.as_str(), i));
            }
        }
        let ctx = CloneContext {
            i,
            id_map: &id_map,
            link_params: opts.link_params,
            canvas_offset: opts.canvas_offset.unwrap_or_default(),
            physical_offset: opts.physical_offset,
        };
        let mapped = |id: &str| -> String {
            id_map
                .get(id)
                .cloned()
                .expect("member endpoint is in the instance id map")
        };

        // 2–5. Clone members, induced edges, the seam, and shared crossings.
        let mut instance_ids: Vec<String> = Vec::new();
        for n in &analysis.member_nodes {
            let clone = clone_fluid_node(n, &mapped(n.id.as_str()), &ctx)?;
            created.nodes.push(clone.id.to_string());
            instance_ids.push(clone.id.to_string());
            cfg.nodes.push(clone);
        }
        for s in &analysis.member_solids {
            let clone = clone_solid_node(s, &mapped(s.id.as_str()), &ctx)?;
            created.solid_nodes.push(clone.id.to_string());
            instance_ids.push(clone.id.to_string());
            cfg.solid_nodes.get_or_insert_with(Vec::new).push(clone);
        }
        for b in &analysis.induced_branches {
            let clone = clone_branch(
                b,
                &mapped(b.id.as_str()),
                &mapped(b.from.as_str()),
                &mapped(b.to.as_str()),
                &ctx,
            )?;
            created.branches.push(clone.id.to_string());
            instance_ids.push(clone.id.to_string());
            cfg.branches.push(clone);
        }
        if let Some(seam) = seam {
            let from = prev_exit_id.clone().expect("chained mode has an exit node");
            let clone = clone_branch(
                seam,
                &mapped(seam.id.as_str()),
                &from,
                &mapped(seam.to.as_str()),
                &ctx,
            )?;
            created.branches.push(clone.id.to_string());
            instance_ids.push(clone.id.to_string());
            cfg.branches.push(clone);
        }
        for c in &analysis.induced_conductors {
            let clone = clone_conductor(
                c,
                &mapped(c.id.as_str()),
                &mapped(c.from.as_str()),
                &mapped(c.to.as_str()),
                &ctx,
            )?;
            created.conductors.push(clone.id.to_string());
            instance_ids.push(clone.id.to_string());
            cfg.conductors.get_or_insert_with(Vec::new).push(clone);
        }
        if share_crossings {
            for c in &analysis.crossing_conductors {
                // Remap only the member endpoint.
                let from = id_map
                    .get(c.from.as_str())
                    .cloned()
                    .unwrap_or_else(|| c.from.to_string());
                let to = id_map
                    .get(c.to.as_str())
                    .cloned()
                    .unwrap_or_else(|| c.to.to_string());
                let clone = clone_conductor(c, &mapped(c.id.as_str()), &from, &to, &ctx)?;
                created.conductors.push(clone.id.to_string());
                instance_ids.push(clone.id.to_string());
                cfg.conductors.get_or_insert_with(Vec::new).push(clone);
            }
        }
        instances.push(instance_ids);
        if let Some(exit) = exit_node {
            prev_exit_id = Some(mapped(exit));
        }
        last_id_map = Some(id_map);
    }

    // Exit rewiring: exit crossings LEAVING FROM THE UNIT'S EXIT NODE now leave
    // from the LAST instance's exit node (series-chaining semantics — the
    // unit's outflow port moves to the end of the chain). An exit crossing
    // leaving from any OTHER member node describes instance 1 specifically — a
    // side tap on the first segment, say — and stays attached to the template;
    // rewiring it to the end of the chain would silently move the tap. Entry
    // crossings other than the seam stay on instance 1.
    if seam.is_some()
        && let (Some(exit), Some(last)) = (exit_node, &last_id_map)
    {
        let final_exit_id = last.get(exit).cloned().expect("exit node is a member");
        for b in &analysis.exit_crossings {
            if b.from != exit {
                continue;
            }
            if let Some(target) = cfg.branches.iter_mut().find(|x| x.id == b.id) {
                target.from = final_exit_id.as_str().into();
            }
        }
    }

    Ok(RepeatOutput {
        config: cfg,
        created,
        instances,
    })
}

/* ------------------------------------------------------------------ */
/* split_pipe_branch — a thin wrapper over repeat_unit                 */
/* ------------------------------------------------------------------ */

/// The branch gates a split applies — known id, pipe/heatedPipe component, both
/// endpoints present — exported so the UI's Split-menu enablement runs the SAME
/// predicate as [`split_pipe_branch`] and can never offer a split the core
/// would reject. Segment-count validation is a separate, dialog-level concern
/// and stays out of this predicate.
pub fn validate_split_branch<'a>(
    config: &'a NetworkConfig,
    branch_id: &str,
) -> Result<&'a Branch, RepeatError> {
    let Some(branch) = config.branches.iter().find(|b| b.id == branch_id) else {
        return err(format!("unknown branch '{branch_id}'"));
    };
    if !matches!(
        branch.component,
        BranchComponent::Pipe { .. } | BranchComponent::HeatedPipe { .. }
    ) {
        return err(format!(
            "only pipe and heatedPipe branches can be split ('{branch_id}' is a '{}')",
            branch.component.type_name()
        ));
    }
    let node_ids: HashSet<&str> = config.nodes.iter().map(|n| n.id.as_str()).collect();
    if !node_ids.contains(branch.from.as_str()) || !node_ids.contains(branch.to.as_str()) {
        return err(format!("branch '{branch_id}' has dangling endpoint(s)"));
    }
    Ok(branch)
}

/// Divide an extensive field by the segment count, preserving formulas:
/// `{ expr: L }` becomes `{ expr: "(L) / <segments>" }`.
fn divide(value: Option<&Param>, segments: i64) -> Option<Param> {
    match value? {
        Param::Expr { expr } => Some(Param::Expr {
            expr: format!("({expr}) / {segments}"),
        }),
        Param::Value(v) => Some(Param::Value(v / segments as f64)),
    }
}

/// Split a pipe/heatedPipe branch into `segments` series segments of equal
/// length, dividing the EXTENSIVE fields — length, elevationChange and a
/// heatedPipe's ua (U·A ∝ π·D·L, the wall heat-leak conductance) — so the
/// split preserves the total of each; copying ua verbatim would multiply the
/// model's total wall heat leak by `segments`. The intensive fields (diameter,
/// roughness, wallTemperature) and the categorical boilingModel are copied
/// verbatim. Inserts `segments-1` internal nodes. Implemented as: insert node
/// `m1` one segment-step downstream of `from`, create a seam pipe `from → m1`
/// cloned from the branch at 1/segments length, rewire the original branch to
/// `m1 → to` at 1/segments length, then [`repeat_unit`] the `{m1}` unit
/// `segments-1` times so exit-crossing rewiring lands the original branch on
/// the last mid-node. With `link_params` the original branch's bindable
/// literals are bound to segment 1 as well (Rule 2 only reaches CLONES, and
/// the original is never cloned), so every segment except the first tracks
/// segment 1 and "edit the first segment" really does retune them all.
///
/// Each inserted node binds its volume to its own upstream pipe
/// (`pipe('<seam>').volume` — matching the shipped examples, needed for
/// transient) and inherits its initial pressure/temperature from an endpoint,
/// preferring the internal one. Total length is preserved.
///
/// The new node id is the first free `m1`, `m2`, …; the seam pipe id is the
/// first free `${branchId}_seg1`, `_seg2`, ….
pub fn split_pipe_branch(
    config: &NetworkConfig,
    branch_id: &str,
    segments: i64,
    link_params: bool,
) -> RepeatResult {
    if segments < 2 {
        return err(format!("segments must be an integer ≥ 2 (got {segments})"));
    }
    let mut cfg = config.clone();
    // One predicate with the UI (analyzeSplitSelection): unknown id,
    // non-pipe/heatedPipe component, dangling endpoints.
    validate_split_branch(config, branch_id)?;
    let branch_ix = cfg
        .branches
        .iter()
        .position(|b| b.id == branch_id)
        .expect("validated above");
    let from = cfg
        .nodes
        .iter()
        .find(|n| n.id == cfg.branches[branch_ix].from)
        .expect("validated above")
        .clone();
    let to = cfg
        .nodes
        .iter()
        .find(|n| n.id == cfg.branches[branch_ix].to)
        .expect("validated above")
        .clone();
    let component_kind = cfg.branches[branch_ix].component.kind();

    let mut taken: HashSet<String> = cfg
        .nodes
        .iter()
        .map(|n| n.id.to_string())
        .chain(cfg.solid_nodes.iter().flatten().map(|s| s.id.to_string()))
        .chain(cfg.branches.iter().map(|b| b.id.to_string()))
        .chain(cfg.conductors.iter().flatten().map(|c| c.id.to_string()))
        .collect();
    let mut k = 1;
    while taken.contains(&format!("m{k}")) {
        k += 1;
    }
    let mid_id = format!("m{k}");
    taken.insert(mid_id.clone());
    let mut j = 1;
    while taken.contains(&format!("{branch_id}_seg{j}")) {
        j += 1;
    }
    let seam_id = format!("{branch_id}_seg{j}");
    taken.insert(seam_id.clone());

    // Extensive fields of the (narrowed) pipe | heatedPipe component.
    let (orig_length, orig_elevation, orig_ua) = match &cfg.branches[branch_ix].component {
        BranchComponent::Pipe {
            length,
            elevation_change,
            ..
        } => (length.clone(), elevation_change.clone(), None),
        BranchComponent::HeatedPipe {
            length,
            elevation_change,
            ua,
            ..
        } => (length.clone(), elevation_change.clone(), Some(ua.clone())),
        _ => unreachable!("validate_split_branch accepts only pipe and heatedPipe"),
    };
    // ua is EXTENSIVE (U·A ∝ π·D·L): it must divide exactly like length, or a
    // split would multiply the model's total wall heat leak by `segments`.
    let divided_length = divide(Some(&orig_length), segments).expect("length is present");
    let divided_elevation = divide(orig_elevation.as_ref(), segments);
    let divided_ua = divide(orig_ua.as_ref(), segments);

    // Mid-node placement: canvas and physical positions step (to-from)/segments
    // per instance. Axes defined numerically on BOTH endpoints interpolate; an
    // axis defined on only one endpoint (or as an expression) is held constant
    // from that endpoint.
    let seg_f = segments as f64;
    let step_x = (to.x - from.x) / seg_f;
    let step_y = (to.y - from.y) / seg_f;
    let mut mid_position = PhysicalPosition::default();
    let mut physical_delta = PhysicalOffset::default();
    let mut any_position = false;
    let axis_of = |p: &Option<PhysicalPosition>, axis: Axis| -> Option<Param> {
        p.as_ref()?.axis(axis).clone()
    };
    for axis in Axis::ALL {
        let a = axis_of(&from.position, axis);
        let b = axis_of(&to.position, axis);
        let finite = |p: &Option<Param>| match p {
            Some(Param::Value(v)) if v.is_finite() => Some(*v),
            _ => None,
        };
        let (slot, delta) = match axis {
            Axis::X => (&mut mid_position.x, &mut physical_delta.x),
            Axis::Y => (&mut mid_position.y, &mut physical_delta.y),
            Axis::Z => (&mut mid_position.z, &mut physical_delta.z),
        };
        if let (Some(a_num), Some(b_num)) = (finite(&a), finite(&b)) {
            *slot = Some(Param::Value(a_num + (b_num - a_num) / seg_f));
            *delta = (b_num - a_num) / seg_f;
            any_position = true;
        } else if a.is_some() {
            *slot = a;
            any_position = true;
        } else if b.is_some() {
            *slot = b;
            any_position = true;
        }
    }

    // Initial conditions (pressure, temperature, composition) come from the
    // internal endpoint when there is one.
    let ic_source = if from.node_type == NodeKind::Internal {
        &from
    } else if to.node_type == NodeKind::Internal {
        &to
    } else {
        &from
    };
    let mid_node = FluidNode {
        id: mid_id.as_str().into(),
        label: None,
        node_type: NodeKind::Internal,
        x: from.x + step_x,
        y: from.y + step_y,
        position: any_position.then_some(mid_position),
        group: None,
        pressure: ic_source.pressure.clone(),
        temperature: ic_source.temperature.clone(),
        quality: None,
        volume: Some(Param::Expr {
            expr: format!("{}({}).volume", component_kind.as_str(), quoted(&seam_id)),
        }),
        heat_input: None,
        pressure_schedule: None,
        temperature_schedule: None,
        gas_cushion: None,
        compliance: None,
        mass_fractions: ic_source.mass_fractions.clone(),
        partial_pressures: ic_source.partial_pressures.clone(),
        fluid: None,
        fluid_front_inlet: None,
        initially_wet: None,
    };

    // Seam pipe: a 1/segments clone of the branch covering from → m1. The
    // original branch keeps its id and becomes the LAST segment (m1 → to).
    let mut seam = cfg.branches[branch_ix].clone();
    seam.id = seam_id.as_str().into();
    seam.to = mid_id.as_str().into();
    set_extensive(
        &mut seam.component,
        &divided_length,
        orig_elevation
            .is_some()
            .then_some(divided_elevation.as_ref())
            .flatten(),
        divided_ua.as_ref(),
    );
    {
        let branch = &mut cfg.branches[branch_ix];
        branch.from = mid_id.as_str().into();
        set_extensive(
            &mut branch.component,
            &divided_length,
            orig_elevation
                .is_some()
                .then_some(divided_elevation.as_ref())
                .flatten(),
            divided_ua.as_ref(),
        );
        // Rule 2 for the LAST segment too: the original branch keeps its id and
        // is never cloned, so repeat_unit's linking never reaches it — with
        // link_params it would stay a literal island and editing segment 1
        // would leave the final segment (and the resolved totals) behind. Bind
        // its bindable literals to segment 1 exactly like the clones. Fields
        // holding `{ expr }` keep their divided expression (Rule 1's
        // territory), matching Rule 2's "literals only" scope. The empty id
        // map makes Rule 1 a no-op here; nothing on this branch references the
        // instance's new ids.
        if link_params {
            let accessor = branch_accessor(component_kind);
            let no_rewrites = IdMap::default();
            let seam_quoted = quoted(&seam_id);
            with_json_object(&mut branch.component, |holder| {
                for field in component_kind.bindable_fields() {
                    let link = format!("{accessor}({seam_quoted}).{field}");
                    retarget_field(holder, field, &no_rewrites, Some(&link));
                }
            })?;
        }
    }
    cfg.nodes.push(mid_node);
    cfg.branches.push(seam);

    let repeated = repeat_unit(
        &cfg,
        &RepeatOptions {
            members: RepeatMembers {
                nodes: vec![mid_id.clone()],
                solid_nodes: Vec::new(),
            },
            seam_branch: Some(seam_id.clone()),
            count: segments - 1,
            link_params,
            canvas_offset: Some(CanvasOffset {
                x: step_x,
                y: step_y,
            }),
            physical_offset: any_position.then_some(physical_delta),
            crossing_conductors: CrossingConductors::Share,
            id_strategy: None,
        },
    )?;
    let mut created = repeated.created;
    created.nodes.insert(0, mid_id);
    created.branches.insert(0, seam_id);
    Ok(RepeatOutput {
        config: repeated.config,
        created,
        instances: repeated.instances,
    })
}

/// Write the divided extensive fields into a pipe/heatedPipe component:
/// length always, elevationChange / ua when they were present on the original.
fn set_extensive(
    component: &mut BranchComponent,
    length: &Param,
    elevation: Option<&Param>,
    ua: Option<&Param>,
) {
    match component {
        BranchComponent::Pipe {
            length: l,
            elevation_change,
            ..
        } => {
            *l = length.clone();
            if let Some(e) = elevation {
                *elevation_change = Some(e.clone());
            }
        }
        BranchComponent::HeatedPipe {
            length: l,
            elevation_change,
            ua: u,
            ..
        } => {
            *l = length.clone();
            if let Some(e) = elevation {
                *elevation_change = Some(e.clone());
            }
            if let Some(v) = ua {
                *u = v.clone();
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn label_for(label: &str, pairs: &[(&str, &str)]) -> String {
        let mut map = IdMap::default();
        for (from, to) in pairs {
            map.insert(from, (*to).to_string());
        }
        // The id-map path of `instance_label` (a mapped id is present).
        instance_label(Some(label), 2, &map).unwrap()
    }

    /// Expected strings come from running the TypeScript `instanceLabel`
    /// regex replacement (`(^|[^A-Za-z0-9_])id(?![A-Za-z0-9_])`, global) in
    /// node, including ids that end in a non-word character, where the
    /// consumed-left-boundary rule matters.
    #[test]
    fn label_boundary_matcher_agrees_with_the_javascript_regex() {
        assert_eq!(
            label_for(
                "n1,n1 (n1) n1-n1 xn1 n1x n1_ _n1",
                &[("n1", "n2"), ("wall1", "wall2")]
            ),
            "n2,n2 (n2) n2-n2 xn1 n1x n1_ _n1"
        );
        assert_eq!(label_for("a- a-a- a-", &[("a-", "Z")]), "Z a-Z Z");
        assert_eq!(label_for("n1 n1 n1n1 n1", &[("n1", "n2")]), "n2 n2 n1n1 n2");
    }

    #[test]
    fn trailing_integer_helpers_follow_the_javascript_regexes() {
        assert_eq!(split_trailing_integer("wall12"), Some(("wall", "12")));
        assert_eq!(split_trailing_integer("12"), Some(("", "12")));
        assert_eq!(split_trailing_integer("wall"), None);
        // `.` does not match a line terminator.
        assert_eq!(split_trailing_integer("a\nb1"), None);
        let mut taken = HashSet::new();
        assert_eq!(instance_id("seg", 3, &mut taken), "seg_3");
        assert_eq!(instance_id("n9", 2, &mut taken), "n10");
        assert_eq!(instance_id("n9", 2, &mut taken), "n11"); // collision walks upward
    }
}
