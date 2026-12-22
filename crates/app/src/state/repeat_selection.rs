//! Pure derivation of the repeat "unit" (member node ids + seam branch) from the
//! current UI selection, the dialog derivations behind Repeat and Split, and the
//! "not copied" warnings.
//!
//! Shared by the store's `repeat_selection` action and by the UI that enables /
//! disables the Repeat button, so the seam / exit derivation is never
//! duplicated.  No egui, no store: plain functions of `(config, selection)`.
//!
//! **Guard parity:** enablement is predicted by the SAME predicate that executes
//! the repeat — `openflume_core::repeat::validate_repeat_unit`, called with the
//! exact members, seam and `Share` crossing mode the store action uses — so
//! every topology guard disables the button with the verbatim error as its
//! reason instead of failing after the dialog.  The invariant is pinned by
//! `tests/repeat_guard_parity.rs`.

use std::collections::HashSet;

use openflume_core::param_bindings::preview_network_parameters;
use openflume_core::repeat::{
    CrossingConductors, RepeatMembers, analyze_repeat_unit, validate_repeat_unit,
    validate_split_branch,
};
use openflume_core::schema::{
    BranchComponent, ControllerConfig, ControllerSense, NetworkConfig, NodeId,
};
use openflume_core::usercode::formula_tokens::{FormulaAccessor, FormulaSegment, segment_formula};

use super::canvas_geometry::{
    CANVAS_GRID_SIZE, CanvasPoint, SOLID_NODE_SIZE, fluid_node_size, snap_point_to_grid,
};
use super::format::format_sig;
use super::selection::{MultiItem, Selection};

/// Created-entity counts returned by the repeat / split store actions.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RepeatCounts {
    pub nodes: usize,
    pub solid_nodes: usize,
    pub branches: usize,
    pub conductors: usize,
}

/// What the current selection contributes to a repeat.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RepeatSelection {
    pub members: RepeatMembers,
    /// Selected branch ids.  The canvas selection carries node ids only, so a
    /// branch can accompany nodes only through a `Multi` selection — that is how
    /// the user disambiguates the seam when several branches enter the unit.
    pub selected_branches: Vec<String>,
}

/// Derive the repeat unit from the selection.  Node members come from the
/// canvas selection, falling back to a single panel-selected node, then to a
/// `Multi` selection's node items.
pub fn repeat_members_from_selection(
    config: &NetworkConfig,
    selection: &Selection,
    canvas_selection: &[NodeId],
) -> RepeatSelection {
    let node_ids: HashSet<&str> = config.nodes.iter().map(|n| n.id.as_str()).collect();
    let solid_ids: HashSet<&str> = config
        .solid_nodes
        .iter()
        .flatten()
        .map(|n| n.id.as_str())
        .collect();
    let mut selected_branches = Vec::new();
    if let Selection::Multi(items) = selection {
        for item in items {
            if let MultiItem::Branch(id) = item {
                selected_branches.push(id.to_string());
            }
        }
    }
    let mut members = RepeatMembers::default();
    let from_canvas: Vec<&NodeId> = canvas_selection
        .iter()
        .filter(|id| node_ids.contains(id.as_str()) || solid_ids.contains(id.as_str()))
        .collect();
    if !from_canvas.is_empty() {
        members.nodes = from_canvas
            .iter()
            .filter(|id| node_ids.contains(id.as_str()))
            .map(|s| s.to_string())
            .collect();
        members.solid_nodes = from_canvas
            .iter()
            .filter(|id| solid_ids.contains(id.as_str()))
            .map(|s| s.to_string())
            .collect();
    } else {
        match selection {
            Selection::Node(id) if node_ids.contains(id.as_str()) => {
                members.nodes = vec![id.to_string()]
            }
            Selection::SolidNode(id) if solid_ids.contains(id.as_str()) => {
                members.solid_nodes = vec![id.to_string()]
            }
            Selection::Multi(items) => {
                for item in items {
                    match item {
                        MultiItem::Node(id) if node_ids.contains(id.as_str()) => {
                            members.nodes.push(id.to_string())
                        }
                        MultiItem::SolidNode(id) if solid_ids.contains(id.as_str()) => {
                            members.solid_nodes.push(id.to_string())
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    RepeatSelection {
        members,
        selected_branches,
    }
}

/// Button-state analysis for a would-be repeat of the current selection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repeatability {
    pub can_repeat: bool,
    /// The resolved seam: a selected entry branch when exactly one is in the
    /// selection, else the derived single entry crossing.
    pub seam_branch: Option<String>,
    /// Why a repeat is not possible (present iff `!can_repeat`).
    pub reason: Option<String>,
    /// The derived unit (empty when the selection holds no nodes).
    pub members: RepeatMembers,
}

/// Fold the unit derivation into one can-repeat / seam / reason triple.
pub fn analyze_repeat_selection(
    config: &NetworkConfig,
    selection: &Selection,
    canvas_selection: &[NodeId],
) -> Repeatability {
    let RepeatSelection {
        members,
        selected_branches,
    } = repeat_members_from_selection(config, selection, canvas_selection);
    let no = |reason: String, seam: Option<String>, members: RepeatMembers| Repeatability {
        can_repeat: false,
        seam_branch: seam,
        reason: Some(reason),
        members,
    };
    if members.nodes.len() + members.solid_nodes.len() == 0 {
        return no(
            "select the nodes of the unit to repeat".into(),
            None,
            members,
        );
    }
    let analysis = match analyze_repeat_unit(config, &members) {
        Ok(a) => a,
        Err(e) => return no(e.0, None, members),
    };
    // An explicitly selected ENTRY branch disambiguates the seam; two or more
    // selected entry branches are contradictory.
    let explicit: Vec<&String> = selected_branches
        .iter()
        .filter(|id| analysis.entry_crossings.contains(id))
        .collect();
    if explicit.len() > 1 {
        let ids: Vec<&str> = explicit.iter().map(|s| s.as_str()).collect();
        return no(
            format!(
                "multiple selected branches enter the unit: {}",
                ids.join(", ")
            ),
            None,
            members,
        );
    }
    // A selected branch that does NOT enter the unit would be rejected as the
    // seam at execution time: surface that exact error now rather than
    // silently falling back to the derived seam and ignoring the user's pick.
    if explicit.is_empty()
        && let Some(first) = selected_branches.first()
        && let Err(e) =
            validate_repeat_unit(config, &members, Some(first), CrossingConductors::Share)
    {
        return no(e.0, None, members);
    }
    let seam = explicit
        .first()
        .map(|s| s.to_string())
        .or(analysis.seam_branch.clone());
    let Some(seam) = seam else {
        let reason = analysis
            .seam_error
            .clone()
            .unwrap_or_else(|| "no seam branch could be derived".into());
        return no(reason, None, members);
    };
    if let Err(e) = validate_repeat_unit(config, &members, Some(&seam), CrossingConductors::Share) {
        return no(e.0, Some(seam), members);
    }
    Repeatability {
        can_repeat: true,
        seam_branch: Some(seam),
        reason: None,
        members,
    }
}

/// "1 node, 2 branches" fragment for the repeat / split notices.
pub fn format_repeat_counts(c: &RepeatCounts) -> String {
    let mut parts = Vec::new();
    let plural =
        |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    if c.nodes > 0 {
        parts.push(plural(c.nodes, "node", "nodes"));
    }
    if c.solid_nodes > 0 {
        parts.push(plural(c.solid_nodes, "solid node", "solid nodes"));
    }
    if c.branches > 0 {
        parts.push(plural(c.branches, "branch", "branches"));
    }
    if c.conductors > 0 {
        parts.push(plural(c.conductors, "conductor", "conductors"));
    }
    parts.join(", ")
}

/// Restore the legacy Duplicate label convention, `<label or id> copy`, on the
/// entities `repeat_unit` created (whose own label rule remaps member ids /
/// bumps trailing integers: right for Repeat-N, surprising for Duplicate).
///
/// The correspondence is positional and guaranteed by `repeat_unit`: with
/// `count: 2` there is exactly one generated instance whose created lists are
/// parallel to `members` and to the analysis's induced-branch / conductor lists
/// (Duplicate has no seam clone and drops crossings).
pub fn apply_duplicate_copy_labels(
    before: &NetworkConfig,
    after: &mut NetworkConfig,
    members: &RepeatMembers,
    induced_branches: &[String],
    induced_conductors: &[String],
    created: &openflume_core::repeat::CreatedIds,
) {
    let copy = |label: &Option<String>, id: &str| {
        Some(format!(
            "{} copy",
            label.as_deref().filter(|l| !l.is_empty()).unwrap_or(id)
        ))
    };
    for (k, id) in members.nodes.iter().enumerate() {
        let (Some(orig), Some(cid)) = (
            before.nodes.iter().find(|n| &n.id == id),
            created.nodes.get(k),
        ) else {
            continue;
        };
        if let Some(clone) = after.nodes.iter_mut().find(|n| &n.id == cid) {
            clone.label = copy(&orig.label, orig.id.as_str());
        }
    }
    for (k, id) in members.solid_nodes.iter().enumerate() {
        let (Some(orig), Some(cid)) = (
            before.solid_nodes.iter().flatten().find(|n| &n.id == id),
            created.solid_nodes.get(k),
        ) else {
            continue;
        };
        if let Some(clone) = after
            .solid_nodes
            .iter_mut()
            .flatten()
            .find(|n| &n.id == cid)
        {
            clone.label = copy(&orig.label, orig.id.as_str());
        }
    }
    for (k, id) in induced_branches.iter().enumerate() {
        let (Some(orig), Some(cid)) = (
            before.branches.iter().find(|n| &n.id == id),
            created.branches.get(k),
        ) else {
            continue;
        };
        if let Some(clone) = after.branches.iter_mut().find(|n| &n.id == cid) {
            clone.label = copy(&orig.label, orig.id.as_str());
        }
    }
    for (k, id) in induced_conductors.iter().enumerate() {
        let (Some(orig), Some(cid)) = (
            before.conductors.iter().flatten().find(|n| &n.id == id),
            created.conductors.get(k),
        ) else {
            continue;
        };
        if let Some(clone) = after.conductors.iter_mut().flatten().find(|n| &n.id == cid) {
            clone.label = copy(&orig.label, orig.id.as_str());
        }
    }
}

// ── Repeat-dialog derivations ──────────────────────────────────────────

/// Count-field bounds: TOTAL instances, original included (core semantics).
pub const REPEAT_COUNT_MIN: i64 = 2;
pub const REPEAT_COUNT_MAX: i64 = 200;

/// Message wording for the shared count validator, so Repeat ("total
/// instances") and Split ("segments") reuse one parse with field-appropriate
/// copy.
#[derive(Debug, Clone, Copy)]
pub struct CountWording {
    pub empty: &'static str,
    pub noun: &'static str,
    pub verb: &'static str,
    pub min_detail: &'static str,
}

pub const REPEAT_COUNT_WORDING: CountWording = CountWording {
    empty: "Enter the total number of instances.",
    noun: "total instances",
    verb: "Repeat",
    min_detail: " (the original plus one copy)",
};

/// The split dialog's count is the TOTAL segment count, original included.
pub const SPLIT_COUNT_WORDING: CountWording = CountWording {
    empty: "Enter the number of segments.",
    noun: "segments",
    verb: "Split",
    min_detail: "",
};

/// Validate a count field (a string, as typed) against the shared bounds.
pub fn parse_count(raw: &str, wording: &CountWording) -> Result<i64, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(wording.empty.to_string());
    }
    let value: f64 = match trimmed.parse() {
        Ok(v) if f64::is_finite(v) && v.fract() == 0.0 => v,
        _ => {
            let mut noun = wording.noun.to_string();
            if let Some(first) = noun.get_mut(0..1) {
                first.make_ascii_uppercase();
            }
            return Err(format!("{noun} must be an integer (got \"{trimmed}\")."));
        }
    };
    if value < REPEAT_COUNT_MIN as f64 {
        return Err(format!(
            "{} needs at least {REPEAT_COUNT_MIN} {}{}.",
            wording.verb, wording.noun, wording.min_detail
        ));
    }
    if value > REPEAT_COUNT_MAX as f64 {
        return Err(format!(
            "{} is limited to {REPEAT_COUNT_MAX} {} (got {value}).",
            wording.verb, wording.noun
        ));
    }
    Ok(value as i64)
}

pub fn parse_repeat_count(raw: &str) -> Result<i64, String> {
    parse_count(raw, &REPEAT_COUNT_WORDING)
}

/// What ONE additional instance creates (the repeat creates count − 1 of
/// these): branches include the per-instance seam clone; conductors include the
/// crossing conductors cloned "share"-style.  `None` when the selection cannot
/// repeat.
pub fn per_instance_repeat_counts(
    config: &NetworkConfig,
    r: &Repeatability,
) -> Option<RepeatCounts> {
    if !r.can_repeat {
        return None;
    }
    let a = analyze_repeat_unit(config, &r.members).ok()?;
    Some(RepeatCounts {
        nodes: r.members.nodes.len(),
        solid_nodes: r.members.solid_nodes.len(),
        branches: a.induced_branches.len() + 1,
        conductors: a.induced_conductors.len() + a.crossing_conductors.len(),
    })
}

/// Live summary: "Creates 19 more instances: 19 nodes, 19 branches."
pub fn repeat_summary_text(count: i64, per: &RepeatCounts) -> String {
    let extra = (count - 1).max(0) as usize;
    let scaled = RepeatCounts {
        nodes: per.nodes * extra,
        solid_nodes: per.solid_nodes * extra,
        branches: per.branches * extra,
        conductors: per.conductors * extra,
    };
    format!(
        "Creates {extra} more instance{}: {}.",
        if extra == 1 { "" } else { "s" },
        format_repeat_counts(&scaled)
    )
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RepeatSpacingDefaults {
    pub canvas_offset: (f64, f64),
    pub physical_offset: (f64, f64, f64),
}

/// Gap left between tiled instances by the bbox fallback: two grid cells.
const TILE_GAP: f64 = 2.0 * CANVAS_GRID_SIZE;

fn member_bounds_width(config: &NetworkConfig, members: &RepeatMembers) -> Option<f64> {
    let mut min_x = f64::INFINITY;
    let mut max_right = f64::NEG_INFINITY;
    for id in &members.nodes {
        if let Some(n) = config.nodes.iter().find(|n| &n.id == id) {
            min_x = min_x.min(n.x);
            max_right = max_right.max(n.x + fluid_node_size(n.node_type));
        }
    }
    for id in &members.solid_nodes {
        if let Some(n) = config.solid_nodes.iter().flatten().find(|n| &n.id == id) {
            min_x = min_x.min(n.x);
            max_right = max_right.max(n.x + SOLID_NODE_SIZE);
        }
    }
    (min_x != f64::INFINITY).then_some(max_right - min_x)
}

/// Default per-instance canvas translation.  Preferred: the pitch that maps the
/// seam's external endpoint onto the unit's exit node, so every cloned seam
/// branch spans the same canvas distance as the original and the chain reads as
/// one continuous run.  Fallback: the member bounding box plus a gap.  Either
/// way snapped to the grid (a sub-grid pitch keeps its exact delta rather than
/// collapse to zero and stack the instances).
fn default_canvas_offset(config: &NetworkConfig, r: &Repeatability) -> (f64, f64) {
    let seam = r
        .seam_branch
        .as_deref()
        .and_then(|id| config.branches.iter().find(|b| b.id == id));
    if let Some(seam) = seam
        && r.can_repeat
    {
        let exit_id = analyze_repeat_unit(config, &r.members)
            .ok()
            .and_then(|a| a.exit_node);
        let from = config.nodes.iter().find(|n| n.id == seam.from);
        let exit = exit_id
            .as_deref()
            .and_then(|id| config.nodes.iter().find(|n| n.id == id));
        if let (Some(from), Some(exit)) = (from, exit) {
            let pitch = CanvasPoint::new(exit.x - from.x, exit.y - from.y);
            if pitch.x != 0.0 || pitch.y != 0.0 {
                let snapped = snap_point_to_grid(pitch);
                return if snapped.x == 0.0 && snapped.y == 0.0 {
                    (pitch.x, pitch.y)
                } else {
                    (snapped.x, snapped.y)
                };
            }
        }
    }
    match member_bounds_width(config, &r.members) {
        Some(width) => {
            let p = snap_point_to_grid(CanvasPoint::new(width + TILE_GAP, 0.0));
            (p.x, p.y)
        }
        None => (TILE_GAP, 0.0),
    }
}

/// The seam pipe's RESOLVED length along +x, so a discretised pipe run lands
/// end-to-end in the hydrostatics / 3D layout.  Zero when the seam is not a
/// pipe / heatedPipe or its length does not resolve.
fn default_physical_offset(config: &NetworkConfig, seam: Option<&str>) -> (f64, f64, f64) {
    seam.and_then(|id| resolved_branch_length(config, id))
        .map_or((0.0, 0.0, 0.0), |l| (l, 0.0, 0.0))
}

pub fn derive_repeat_defaults(config: &NetworkConfig, r: &Repeatability) -> RepeatSpacingDefaults {
    RepeatSpacingDefaults {
        canvas_offset: default_canvas_offset(config, r),
        physical_offset: default_physical_offset(config, r.seam_branch.as_deref()),
    }
}

/// Raw field strings behind the Repeat dialog (inputs stay text while typing).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepeatDraft {
    pub count: String,
    pub link_params: bool,
    pub canvas_x: String,
    pub canvas_y: String,
    pub phys_x: String,
    pub phys_y: String,
    pub phys_z: String,
}

/// Parsed, typed arguments for the store's `repeat_selection` action.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RepeatArgs {
    pub count: i64,
    pub link_params: bool,
    pub canvas_offset: (f64, f64),
    pub physical_offset: (f64, f64, f64),
}

/// A spacing field: blank is `blank`, otherwise a finite number is required.
fn parse_spacing_field(raw: &str, blank: Option<f64>) -> Option<Option<f64>> {
    let t = raw.trim();
    if t.is_empty() {
        return Some(blank);
    }
    t.parse::<f64>().ok().filter(|v| v.is_finite()).map(Some)
}

/// Fold the dialog's raw fields into `repeat_selection` arguments.  The confirm
/// button is enabled exactly when this returns `Ok`.
pub fn build_repeat_args(d: &RepeatDraft) -> Result<RepeatArgs, String> {
    let count = parse_repeat_count(&d.count)?;
    let (Some(Some(cx)), Some(Some(cy))) = (
        parse_spacing_field(&d.canvas_x, None),
        parse_spacing_field(&d.canvas_y, None),
    ) else {
        return Err("Canvas spacing needs a finite number for both x and y.".into());
    };
    let (Some(Some(px)), Some(Some(py)), Some(Some(pz))) = (
        parse_spacing_field(&d.phys_x, Some(0.0)),
        parse_spacing_field(&d.phys_y, Some(0.0)),
        parse_spacing_field(&d.phys_z, Some(0.0)),
    ) else {
        return Err("Physical spacing fields need numbers (or blank for 0).".into());
    };
    Ok(RepeatArgs {
        count,
        link_params: d.link_params,
        canvas_offset: (cx, cy),
        physical_offset: (px, py, pz),
    })
}

// ── Split-pipe derivations ─────────────────────────────────────────────

/// Mirrors the gate in core `split_pipe_branch` so the menu action is enabled
/// exactly when the store action could accept it.
pub fn is_splittable_component_type(type_name: &str) -> bool {
    type_name == "pipe" || type_name == "heatedPipe"
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Splittability {
    /// The branch a split would divide (`None` when the selection is not
    /// exactly one splittable branch).
    pub branch_id: Option<String>,
    /// Why a split is not offered (present iff `branch_id` is `None`).
    pub reason: Option<String>,
}

/// Enabled iff the selection is EXACTLY one branch (no canvas node selection,
/// no multi selection) that core `validate_split_branch` accepts: the same
/// predicate `split_pipe_branch` runs, so the menu can never offer a split the
/// store would reject.  A stale canvas selection disables the action too.
pub fn analyze_split_selection(
    config: &NetworkConfig,
    selection: &Selection,
    canvas_selection: &[NodeId],
) -> Splittability {
    let no = |reason: String| Splittability {
        branch_id: None,
        reason: Some(reason),
    };
    let Selection::Branch(id) = selection else {
        return no("select a single pipe or heated pipe branch".into());
    };
    if !canvas_selection.is_empty() {
        return no("select a single pipe or heated pipe branch".into());
    }
    match validate_split_branch(config, id.as_str()) {
        Ok(b) => Splittability {
            branch_id: Some(b.id.to_string()),
            reason: None,
        },
        Err(e) => no(e.0),
    }
}

pub fn parse_split_count(raw: &str) -> Result<i64, String> {
    parse_count(raw, &SPLIT_COUNT_WORDING)
}

/// The branch's RESOLVED length: an `{ expr }` length is evaluated against the
/// static model scope, never read as a raw literal.  `None` when the branch is
/// not a pipe / heatedPipe or the length does not resolve to a finite positive
/// number.
pub fn resolved_branch_length(config: &NetworkConfig, branch_id: &str) -> Option<f64> {
    let branch = config.branches.iter().find(|b| b.id == branch_id)?;
    if !is_splittable_component_type(branch.component.type_name()) {
        return None;
    }
    let resolved = preview_network_parameters(config).ok()?;
    let b = resolved
        .config
        .branches
        .iter()
        .find(|b| b.id == branch_id)?;
    let length = match &b.component {
        BranchComponent::Pipe { length, .. } | BranchComponent::HeatedPipe { length, .. } => {
            length.value()?
        }
        _ => return None,
    };
    (length.is_finite() && length > 0.0).then_some(length)
}

/// "Creates 9 new nodes and 9 new pipes; each segment 0.305 m."  A split into N
/// segments inserts N−1 internal nodes and N−1 seam pipes.  The per-segment
/// clause is omitted when the length could not be resolved.
pub fn split_summary_text(segments: i64, total_length: Option<f64>) -> String {
    let extra = (segments - 1).max(0);
    let nodes = format!("{extra} new node{}", if extra == 1 { "" } else { "s" });
    let pipes = format!("{extra} new pipe{}", if extra == 1 { "" } else { "s" });
    let per_segment = match total_length {
        Some(l) if l.is_finite() && segments > 0 => {
            format!("; each segment {} m", format_sig(l / segments as f64, 4))
        }
        _ => String::new(),
    };
    format!("Creates {nodes} and {pipes}{per_segment}.")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitDraft {
    pub segments: String,
    pub link_params: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SplitArgs {
    pub segments: i64,
    pub link_params: bool,
}

pub fn build_split_args(d: &SplitDraft) -> Result<SplitArgs, String> {
    Ok(SplitArgs {
        segments: parse_split_count(&d.segments)?,
        link_params: d.link_params,
    })
}

// ── Uncloned-record detection ──────────────────────────────────────────
//
// `repeat_unit` clones nodes, solid nodes, branches and conductors ONLY:
// controllers, junctions and logic rules are top-level records keyed by id and
// never cloned or retargeted.  A repeat of a unit one of them references
// therefore produces UNCONTROLLED copies.  These helpers detect that so the
// dialogs warn exactly when it applies.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnclonedSource {
    Controller,
    Junction,
    LogicRule,
    /// A two-zone tank over a zone (or a wall-band element) in the unit:
    /// tanks are not repeated.
    Tank,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnclonedReference {
    pub source: UnclonedSource,
    pub id: String,
    /// The unit entity ids it references, deduplicated in encounter order.
    pub targets: Vec<String>,
}

/// Ids a repeat would clone: member nodes, induced + seam branches, induced +
/// crossing conductors.  Empty when the selection cannot repeat.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UnitReferenceIds {
    pub nodes: Vec<String>,
    pub branches: Vec<String>,
    pub conductors: Vec<String>,
}

pub fn repeat_unit_reference_ids(config: &NetworkConfig, r: &Repeatability) -> UnitReferenceIds {
    if !r.can_repeat {
        return UnitReferenceIds::default();
    }
    let Ok(a) = analyze_repeat_unit(config, &r.members) else {
        return UnitReferenceIds::default();
    };
    UnitReferenceIds {
        nodes: r
            .members
            .nodes
            .iter()
            .chain(&r.members.solid_nodes)
            .cloned()
            .collect(),
        branches: a
            .induced_branches
            .iter()
            .cloned()
            .chain(r.seam_branch.clone())
            .collect(),
        conductors: a
            .induced_conductors
            .iter()
            .chain(&a.crossing_conductors)
            .cloned()
            .collect(),
    }
}

/// The controllers, junctions and logic rules that reference any of the unit's
/// ids.  Controllers and junctions reference entities by typed id fields; logic
/// rules carry expression STRINGS, scanned with the tolerant formula segmenter:
/// only syntactically complete accessor references match, `reg('…')` reads never
/// do, and a malformed expression yields no reference.  Pure; never panics.
pub fn uncloned_unit_references(
    config: &NetworkConfig,
    unit: &UnitReferenceIds,
) -> Vec<UnclonedReference> {
    let nodes: HashSet<&str> = unit.nodes.iter().map(String::as_str).collect();
    let branches: HashSet<&str> = unit.branches.iter().map(String::as_str).collect();
    let conductors: HashSet<&str> = unit.conductors.iter().map(String::as_str).collect();
    let mut refs = Vec::new();
    let mut push = |source, id: &str, targets: Vec<String>| {
        if !targets.is_empty() {
            refs.push(UnclonedReference {
                source,
                id: id.to_string(),
                targets,
            });
        }
    };

    for ctrl in config.controllers.iter().flatten() {
        let mut targets: Vec<String> = Vec::new();
        let mut note = |id: &str, is_node: bool| {
            if (if is_node { &nodes } else { &branches }).contains(id)
                && !targets.iter().any(|t| t == id)
            {
                targets.push(id.to_string());
            }
        };
        // A PID senses a node quantity or a branch mass flow…
        if let ControllerConfig::Pid(pid) = ctrl {
            match &pid.sense {
                ControllerSense::Node { id, .. } => note(id.as_str(), true),
                ControllerSense::Branch { id, .. } => note(id.as_str(), false),
            }
        }
        // …and either kind actuates a valve / flowSource branch or a node.
        let out = ctrl.output();
        let is_branch = matches!(
            out,
            openflume_core::schema::ControllerOutputTarget::ValvePosition { .. }
                | openflume_core::schema::ControllerOutputTarget::FlowRate { .. }
                | openflume_core::schema::ControllerOutputTarget::PumpSpeed { .. }
        );
        note(out.id(), !is_branch);
        push(UnclonedSource::Controller, ctrl.id(), targets);
    }

    for junction in config.junctions.iter().flatten() {
        let mut targets: Vec<String> = Vec::new();
        if nodes.contains(junction.node.as_str()) {
            targets.push(junction.node.to_string());
        }
        for inlet in &junction.inlets {
            if branches.iter().any(|v| *v == inlet.branch)
                && !targets.iter().any(|v| *v == inlet.branch)
            {
                targets.push(inlet.branch.to_string());
            }
        }
        push(UnclonedSource::Junction, &junction.id, targets);
    }

    for rule in config.logic.iter().flatten() {
        let mut targets: Vec<String> = Vec::new();
        let mut scan = |source: &str| {
            for seg in segment_formula(source) {
                let FormulaSegment::Chip { chip, .. } = seg else {
                    continue;
                };
                if chip.accessor == FormulaAccessor::Reg {
                    continue;
                }
                let in_unit = match chip.accessor {
                    FormulaAccessor::Conductor => conductors.contains(chip.id.as_str()),
                    FormulaAccessor::Node | FormulaAccessor::Solid => {
                        nodes.contains(chip.id.as_str())
                    }
                    _ => branches.contains(chip.id.as_str()),
                };
                if in_unit && !targets.contains(&chip.id) {
                    targets.push(chip.id.clone());
                }
            }
        };
        scan(&rule.when);
        for value in rule.set.iter().flat_map(|s| s.values()) {
            scan(value);
        }
        push(UnclonedSource::LogicRule, &rule.id, targets);
    }

    for tank in config.tanks.iter().flatten() {
        let mut targets: Vec<String> = Vec::new();
        for id in [tank.liquid.as_str(), tank.ullage.as_str()] {
            if nodes.contains(id) {
                targets.push(id.to_string());
            }
        }
        for band in &tank.wall_bands {
            if nodes.contains(band.solid.as_str()) && !targets.iter().any(|t| *t == band.solid) {
                targets.push(band.solid.to_string());
            }
            for c in [
                band.liquid_conductor.as_str(),
                band.ullage_conductor.as_str(),
            ] {
                if conductors.contains(c) && !targets.iter().any(|t| t == c) {
                    targets.push(c.to_string());
                }
            }
        }
        push(UnclonedSource::Tank, tank.id.as_str(), targets);
    }
    refs
}

/// `label ?? id` of an entity, for warning text that names what is hit.
fn entity_display_name(config: &NetworkConfig, id: &str) -> String {
    let label = config
        .nodes
        .iter()
        .find(|n| n.id == id)
        .map(|n| &n.label)
        .or_else(|| {
            config
                .solid_nodes
                .iter()
                .flatten()
                .find(|s| s.id == id)
                .map(|s| &s.label)
        })
        .or_else(|| {
            config
                .branches
                .iter()
                .find(|b| b.id == id)
                .map(|b| &b.label)
        })
        .or_else(|| {
            config
                .conductors
                .iter()
                .flatten()
                .find(|c| c.id == id)
                .map(|c| &c.label)
        });
    label
        .and_then(|l| l.clone())
        .unwrap_or_else(|| id.to_string())
}

/// The Repeat dialog's warning sentences, one per referencing record.
pub fn repeat_uncloned_warnings(config: &NetworkConfig, r: &Repeatability) -> Vec<String> {
    uncloned_unit_references(config, &repeat_unit_reference_ids(config, r))
        .into_iter()
        .map(|rf| {
            let targets: Vec<String> = rf.targets.iter().map(|id| entity_display_name(config, id)).collect();
            let targets = targets.join(", ");
            match rf.source {
                UnclonedSource::Controller => format!(
                    "Controller {} references {targets} and will not be copied. The new instances will be uncontrolled.",
                    rf.id
                ),
                UnclonedSource::Junction => format!(
                    "Junction {} references {targets} and will not be copied. The copies will be plain internal nodes.",
                    rf.id
                ),
                UnclonedSource::LogicRule => format!(
                    "Logic rule {} references {targets} and will not be copied. It keeps referencing the original instance only.",
                    rf.id
                ),
                UnclonedSource::Tank => format!(
                    "Tank {} uses {targets} and will not be copied. The copies will be plain nodes and conductors.",
                    rf.id
                ),
            }
        })
        .collect()
}

/// The split dialog's warning sentences.  A split branch KEEPS its id (it
/// becomes the last segment), so a referencing record does not break: it then
/// sees only that one segment, not the new ones upstream of it.
pub fn split_uncloned_warnings(config: &NetworkConfig, branch_id: &str) -> Vec<String> {
    let unit = UnitReferenceIds {
        nodes: vec![],
        branches: vec![branch_id.to_string()],
        conductors: vec![],
    };
    uncloned_unit_references(config, &unit)
        .into_iter()
        .map(|rf| {
            let kind = match rf.source {
                UnclonedSource::Controller => format!("Controller {}", rf.id),
                UnclonedSource::Junction => format!("Junction {}", rf.id),
                UnclonedSource::LogicRule => format!("Logic rule {}", rf.id),
                UnclonedSource::Tank => format!("Tank {}", rf.id),
            };
            format!(
                "{kind} references this branch. After the split it sees only the last segment (which keeps the id); the new segments are not covered."
            )
        })
        .collect()
}
