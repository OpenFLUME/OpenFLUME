//! Persisted form of simulation variants (resolution lives in `crate::variants`).

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::branches::Branch;
use super::fluids::FluidSpec;
use super::nodes::FluidNode;
use super::solids::{Conductor, SolidNode};

/// Top-level `NetworkConfig` keys a variant may override whole. Everything
/// the editor can change while a variant is active must be either here, an
/// entity array, `settings`, or `fluid` — otherwise the edit could be
/// displayed but not recorded.  `meta` is deliberately absent: the file's name
/// and schema version identify the document, so edits to them always land in
/// the base.
pub const VARIANT_DOCUMENT_FIELDS: [&str; 10] = [
    "closureParams",
    "fluids",
    "species",
    "registers",
    "logic",
    "controllers",
    "junctions",
    "componentLibrary",
    "groups",
    "notes",
];

/// Per-entity field overrides, keyed by element id.  Values are JSON because
/// a patch records only the fields that differ.
pub type EntityPatches = IndexMap<String, Map<String, Value>>;

/// Elements that exist only in a variant.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VariantAdditions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nodes: Option<Vec<FluidNode>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branches: Option<Vec<Branch>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solid_nodes: Option<Vec<SolidNode>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conductors: Option<Vec<Conductor>>,
}

/// The sparse patch of a variant.
///
/// Deletion marker: inside `settings`, the per-entity override buckets, and
/// `fields`, a JSON `null` value means "delete this key from the base". `null`
/// is never a legal value anywhere in a `NetworkConfig` (the decode boundary
/// rejects it), so the marker cannot collide with data, and it survives JSON —
/// patches travel in the `.fn` file and the runs sidecar as JSON.  (The
/// TypeScript marker also honoured in-memory `undefined`; JSON has no
/// equivalent, so only `null` exists here.)
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VariantPatch {
    /// Solver settings overrides, merged field-wise over the base.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<Map<String, Value>>,
    /// Whole-value replacement of the default fluid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fluid: Option<FluidSpec>,
    /// Whole-value overrides of the remaining top-level document fields
    /// (the keys of [`VARIANT_DOCUMENT_FIELDS`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fields: Option<Map<String, Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nodes: Option<EntityPatches>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branches: Option<EntityPatches>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solid_nodes: Option<EntityPatches>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conductors: Option<EntityPatches>,
    /// Elements that exist only in this variant.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added: Option<VariantAdditions>,
    /// Base element ids this variant suppresses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed: Option<Vec<String>>,
}

/// One named alternative to the network in the file, stored as a SPARSE
/// patch rather than a copy: only what differs is recorded, so edits to the
/// base network keep flowing into every variant and the file stays readable
/// as a diff.
///
/// Resolution order in `apply_variant` is removals → field overrides →
/// additions, which makes a patch order-independent to author.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VariantSpec {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub patch: Option<VariantPatch>,
}
