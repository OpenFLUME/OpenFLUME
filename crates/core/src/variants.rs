//! Resolve and record simulation variants.
//!
//! A variant is a sparse patch over the network in the file (the implicit
//! "Base"). Two pure functions, exact inverses of each other over the shapes
//! the editor can produce:
//!
//! ```text
//! apply_variant(base, spec)      base + patch → the network you edit/solve
//! diff_variant(base, resolved)   the patch that turns base into resolved
//! ```
//!
//! Round-trip contract, property-tested:
//!
//! ```text
//! apply_variant(base, { patch: diff_variant(base, X) }) == X
//! ```
//!
//! Robustness contract: a patch that names an element the base no longer has
//! is SKIPPED, never an error. Base edits and variant patches are authored
//! independently, so dangling references are an ordinary occurrence — the
//! caller can report them ([`resolve_variant`] returns them) but the model
//! must still open.
//!
//! The one hard failure is a patch whose fields, applied, do not form a valid
//! `NetworkConfig` (a typed schema cannot hold `temperature: "hot"`).  That is
//! reported as a [`VariantError`] carrying the decode path.

use indexmap::IndexMap;
use serde_json::{Map, Value};

use crate::config::{ConfigDecodeError, decode_network_config_owned};
use crate::schema::{
    EntityPatches, NetworkConfig, VARIANT_DOCUMENT_FIELDS, VariantAdditions, VariantPatch,
    VariantSpec,
};
use crate::text::js::js_stringify;

/// Why a variant could not be resolved or diffed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum VariantError {
    /// Applying a patch produced a document that is not a valid
    /// `NetworkConfig`.
    #[error("variant resolves to an invalid network: {0}")]
    InvalidNetwork(#[source] ConfigDecodeError),
    /// A schema value did not serialise to JSON (not expected for any
    /// `NetworkConfig`: a defence instead of a panic).
    #[error("a network value could not be serialized to JSON: {0}")]
    Serialize(String),
    /// A `NetworkConfig` did not serialize to a JSON object.
    #[error("a network did not serialize to a JSON object")]
    NotAnObject,
}

impl From<serde_json::Error> for VariantError {
    fn from(e: serde_json::Error) -> Self {
        VariantError::Serialize(e.to_string())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EntityKey {
    Nodes,
    Branches,
    SolidNodes,
    Conductors,
}

const ENTITY_KEYS: [EntityKey; 4] = [
    EntityKey::Nodes,
    EntityKey::Branches,
    EntityKey::SolidNodes,
    EntityKey::Conductors,
];

impl EntityKey {
    fn json_key(self) -> &'static str {
        match self {
            EntityKey::Nodes => "nodes",
            EntityKey::Branches => "branches",
            EntityKey::SolidNodes => "solidNodes",
            EntityKey::Conductors => "conductors",
        }
    }

    fn patches(self, patch: &VariantPatch) -> Option<&EntityPatches> {
        match self {
            EntityKey::Nodes => patch.nodes.as_ref(),
            EntityKey::Branches => patch.branches.as_ref(),
            EntityKey::SolidNodes => patch.solid_nodes.as_ref(),
            EntityKey::Conductors => patch.conductors.as_ref(),
        }
    }
}

/// JSON-safe deletion marker (see `VariantPatch`).
fn is_deletion(value: &Value) -> bool {
    value.is_null()
}

fn entity_id(entity: &Value) -> Option<&str> {
    entity.get("id").and_then(Value::as_str)
}

/// Deep structural equality over JSON-shaped values; numbers compare by
/// value (so an integer-valued float equals the integer).
fn deep_equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| deep_equal(p, q))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(k, v)| y.get(k).is_some_and(|w| deep_equal(v, w)))
        }
        _ => a == b,
    }
}

/// Field-level diff of two objects sharing an id.
///
/// Nested values are compared but recorded WHOLE: a variant that changes a
/// pipe's diameter records `{ component }` (the whole component), and one that
/// swaps the component type does the same. Sub-object merging would make a
/// patch unable to express "this key was deleted".
fn diff_fields(base: &Map<String, Value>, next: &Map<String, Value>) -> Option<Map<String, Value>> {
    let mut patch = Map::new();
    let keys = base
        .keys()
        .chain(next.keys().filter(|k| !base.contains_key(*k)));
    for key in keys {
        if key == "id" {
            continue;
        }
        let b = base.get(key);
        let n = next.get(key);
        match (b, n) {
            (Some(b), Some(n)) if deep_equal(b, n) => {}
            (_, Some(n)) => {
                patch.insert(key.clone(), n.clone());
            }
            (Some(_), None) => {
                patch.insert(key.clone(), Value::Null);
            }
            (None, None) => {}
        }
    }
    (!patch.is_empty()).then_some(patch)
}

/// Apply a field patch to a base object, deleting marked keys.
fn apply_fields(base: &mut Map<String, Value>, patch: &Map<String, Value>) {
    for (key, value) in patch {
        if is_deletion(value) {
            base.shift_remove(key);
        } else {
            base.insert(key.clone(), value.clone());
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct VariantResolution {
    pub config: NetworkConfig,
    /// Patch targets that no longer exist in the base, in patch order.
    pub dangling_ids: Vec<String>,
}

/// The document form of a config: the JSON object the patch model edits.
fn to_document(config: &NetworkConfig) -> Result<Map<String, Value>, VariantError> {
    match serde_json::to_value(config)? {
        Value::Object(doc) => Ok(doc),
        _ => Err(VariantError::NotAnObject),
    }
}

fn entity_list_mut(doc: &mut Map<String, Value>, key: EntityKey) -> Option<&mut Vec<Value>> {
    match doc.get_mut(key.json_key()) {
        Some(Value::Array(list)) => Some(list),
        _ => None,
    }
}

/// The network a variant describes.  `variants` is stripped from the output so
/// a resolved config is an ordinary solvable model.  A `None` spec, or one with
/// no patch, yields the base unchanged (minus `variants`).
///
/// Resolution order is removals → field overrides → additions.
pub fn resolve_variant(
    base: &NetworkConfig,
    spec: Option<&VariantSpec>,
) -> Result<VariantResolution, VariantError> {
    let mut out = base.clone();
    out.variants = None;
    let Some(patch) = spec.and_then(|s| s.patch.as_ref()) else {
        return Ok(VariantResolution {
            config: out,
            dangling_ids: Vec::new(),
        });
    };

    let mut doc = to_document(&out)?;
    let mut dangling: Vec<String> = Vec::new();

    // 1. Removals. A removed node takes its incident branches, conductors
    //    and interfaces with it, exactly as removeNode does in the editor — a variant must
    //    never resolve to a network with dangling endpoints.
    if let Some(removed) = patch.removed.as_ref().filter(|r| !r.is_empty()) {
        let removed_set: std::collections::HashSet<&str> =
            removed.iter().map(String::as_str).collect();
        let mut present: std::collections::HashSet<String> = std::collections::HashSet::new();
        for key in ENTITY_KEYS {
            if let Some(list) = entity_list_mut(&mut doc, key) {
                present.extend(list.iter().filter_map(|e| entity_id(e).map(str::to_string)));
            }
        }
        for id in removed {
            if !present.contains(id) {
                dangling.push(id.clone());
            }
        }

        if let Some(nodes) = entity_list_mut(&mut doc, EntityKey::Nodes) {
            nodes.retain(|n| !entity_id(n).is_some_and(|id| removed_set.contains(id)));
        }
        if let Some(solids) = entity_list_mut(&mut doc, EntityKey::SolidNodes) {
            solids.retain(|n| !entity_id(n).is_some_and(|id| removed_set.contains(id)));
        }
        let mut surviving: std::collections::HashSet<String> = std::collections::HashSet::new();
        for key in [EntityKey::Nodes, EntityKey::SolidNodes] {
            if let Some(list) = entity_list_mut(&mut doc, key) {
                surviving.extend(list.iter().filter_map(|e| entity_id(e).map(str::to_string)));
            }
        }
        let keep = |e: &Value| {
            let end = |k: &str| {
                e.get(k)
                    .and_then(Value::as_str)
                    .is_some_and(|s| surviving.contains(s))
            };
            !entity_id(e).is_some_and(|id| removed_set.contains(id)) && end("from") && end("to")
        };
        if let Some(branches) = entity_list_mut(&mut doc, EntityKey::Branches) {
            branches.retain(&keep);
        }
        if let Some(conductors) = entity_list_mut(&mut doc, EntityKey::Conductors) {
            conductors.retain(&keep);
        }
        if let Some(Value::Array(interfaces)) = doc.get_mut("interfaces") {
            interfaces.retain(&keep);
        }
    }

    // 2. Singleton overrides.
    if let Some(settings) = &patch.settings
        && let Some(Value::Object(base_settings)) = doc.get_mut("settings")
    {
        apply_fields(base_settings, settings);
    }
    if let Some(fluid) = &patch.fluid {
        doc.insert("fluid".into(), serde_json::to_value(fluid)?);
    }
    if let Some(fields) = &patch.fields {
        for key in VARIANT_DOCUMENT_FIELDS {
            let Some(value) = fields.get(key) else {
                continue;
            };
            if is_deletion(value) {
                doc.shift_remove(key);
            } else {
                doc.insert(key.into(), value.clone());
            }
        }
    }

    // 3. Per-entity field overrides.
    for key in ENTITY_KEYS {
        let Some(overrides) = key.patches(patch) else {
            continue;
        };
        let existed = doc.contains_key(key.json_key());
        let mut list = match doc.shift_remove(key.json_key()) {
            Some(Value::Array(list)) => list,
            _ => Vec::new(),
        };
        for (id, fields) in overrides {
            match list.iter_mut().find(|e| entity_id(e) == Some(id)) {
                Some(Value::Object(entity)) => apply_fields(entity, fields),
                _ => dangling.push(id.clone()),
            }
        }
        if !list.is_empty() || existed {
            doc.insert(key.json_key().into(), Value::Array(list));
        }
    }

    // 4. Additions, appended in patch order.
    if let Some(added) = &patch.added {
        let additions: [(EntityKey, Vec<Value>); 4] = [
            (EntityKey::Nodes, to_values(added.nodes.as_deref())?),
            (EntityKey::Branches, to_values(added.branches.as_deref())?),
            (
                EntityKey::SolidNodes,
                to_values(added.solid_nodes.as_deref())?,
            ),
            (
                EntityKey::Conductors,
                to_values(added.conductors.as_deref())?,
            ),
        ];
        for (key, additions) in additions {
            if additions.is_empty() {
                continue;
            }
            let mut list = match doc.shift_remove(key.json_key()) {
                Some(Value::Array(list)) => list,
                _ => Vec::new(),
            };
            let mut present: std::collections::HashSet<String> = list
                .iter()
                .filter_map(|e| entity_id(e).map(str::to_string))
                .collect();
            for entity in additions {
                if entity_id(&entity).is_some_and(|id| present.contains(id)) {
                    continue;
                }
                if let Some(id) = entity_id(&entity) {
                    present.insert(id.to_string());
                }
                list.push(entity);
            }
            doc.insert(key.json_key().into(), Value::Array(list));
        }
    }

    let config =
        decode_network_config_owned(Value::Object(doc)).map_err(VariantError::InvalidNetwork)?;
    Ok(VariantResolution {
        config,
        dangling_ids: dangling,
    })
}

fn to_values<T: serde::Serialize>(items: Option<&[T]>) -> Result<Vec<Value>, VariantError> {
    items
        .unwrap_or_default()
        .iter()
        .map(|i| serde_json::to_value(i).map_err(VariantError::from))
        .collect()
}

/// Convenience wrapper when the caller does not care about dangling ids.
pub fn apply_variant(
    base: &NetworkConfig,
    spec: Option<&VariantSpec>,
) -> Result<NetworkConfig, VariantError> {
    resolve_variant(base, spec).map(|r| r.config)
}

/// The patch that turns `base` into `resolved` — the inverse of
/// [`apply_variant`].  Returns `None` when the two describe the same network,
/// so an unmodified variant carries no patch at all.
///
/// A config that cannot be serialised (not expected for any `NetworkConfig`)
/// is reported as "no patch"; [`diff_variant_checked`] returns the error.
#[must_use]
pub fn diff_variant(base: &NetworkConfig, resolved: &NetworkConfig) -> Option<VariantPatch> {
    diff_variant_checked(base, resolved).unwrap_or(None)
}

/// [`diff_variant`] that reports a serialisation failure instead of `None`.
pub fn diff_variant_checked(
    base: &NetworkConfig,
    resolved: &NetworkConfig,
) -> Result<Option<VariantPatch>, VariantError> {
    let mut patch = VariantPatch::default();
    let (base_doc, next_doc) = (to_document(base)?, to_document(resolved)?);

    let as_map = |doc: &Map<String, Value>, key: &str| match doc.get(key) {
        Some(Value::Object(m)) => m.clone(),
        _ => Map::new(),
    };
    if let Some(settings) = diff_fields(
        &as_map(&base_doc, "settings"),
        &as_map(&next_doc, "settings"),
    ) {
        patch.settings = Some(settings);
    }
    if base.fluid != resolved.fluid {
        patch.fluid = Some(resolved.fluid.clone());
    }

    // `meta` is intentionally not diffed: it identifies the file, not the
    // network, so the editor routes meta edits to the base (see store).
    let mut fields = Map::new();
    for key in VARIANT_DOCUMENT_FIELDS {
        match (base_doc.get(key), next_doc.get(key)) {
            (Some(b), Some(n)) if deep_equal(b, n) => {}
            (_, Some(n)) => {
                fields.insert(key.into(), n.clone());
            }
            (Some(_), None) => {
                fields.insert(key.into(), Value::Null);
            }
            (None, None) => {}
        }
    }
    if !fields.is_empty() {
        patch.fields = Some(fields);
    }

    let mut removed: Vec<String> = Vec::new();
    let mut added = VariantAdditions::default();

    for key in ENTITY_KEYS {
        let list = |doc: &Map<String, Value>| match doc.get(key.json_key()) {
            Some(Value::Array(l)) => l.clone(),
            _ => Vec::new(),
        };
        let base_list = list(&base_doc);
        let next_list = list(&next_doc);
        let next_by_id: IndexMap<&str, &Value> = next_list
            .iter()
            .filter_map(|e| entity_id(e).map(|id| (id, e)))
            .collect();
        let base_ids: std::collections::HashSet<&str> =
            base_list.iter().filter_map(entity_id).collect();

        let mut bucket: EntityPatches = IndexMap::new();
        for base_entity in &base_list {
            let Some(id) = entity_id(base_entity) else {
                continue;
            };
            let Some(next) = next_by_id.get(id) else {
                removed.push(id.to_string());
                continue;
            };
            if let (Value::Object(b), Value::Object(n)) = (base_entity, *next)
                && let Some(fields) = diff_fields(b, n)
            {
                bucket.insert(id.to_string(), fields);
            }
        }
        if !bucket.is_empty() {
            match key {
                EntityKey::Nodes => patch.nodes = Some(bucket),
                EntityKey::Branches => patch.branches = Some(bucket),
                EntityKey::SolidNodes => patch.solid_nodes = Some(bucket),
                EntityKey::Conductors => patch.conductors = Some(bucket),
            }
        }

        // New elements are taken from the typed config so they keep their
        // exact typed form.
        let is_new = |id: &str| !base_ids.contains(id);
        match key {
            EntityKey::Nodes => {
                let new: Vec<_> = resolved
                    .nodes
                    .iter()
                    .filter(|e| is_new(e.id.as_str()))
                    .cloned()
                    .collect();
                if !new.is_empty() {
                    added.nodes = Some(new);
                }
            }
            EntityKey::Branches => {
                let new: Vec<_> = resolved
                    .branches
                    .iter()
                    .filter(|e| is_new(e.id.as_str()))
                    .cloned()
                    .collect();
                if !new.is_empty() {
                    added.branches = Some(new);
                }
            }
            EntityKey::SolidNodes => {
                let new: Vec<_> = resolved
                    .solid_nodes
                    .iter()
                    .flatten()
                    .filter(|e| is_new(e.id.as_str()))
                    .cloned()
                    .collect();
                if !new.is_empty() {
                    added.solid_nodes = Some(new);
                }
            }
            EntityKey::Conductors => {
                let new: Vec<_> = resolved
                    .conductors
                    .iter()
                    .flatten()
                    .filter(|e| is_new(e.id.as_str()))
                    .cloned()
                    .collect();
                if !new.is_empty() {
                    added.conductors = Some(new);
                }
            }
        }
    }

    if !removed.is_empty() {
        patch.removed = Some(removed);
    }
    if added != VariantAdditions::default() {
        patch.added = Some(added);
    }

    Ok((patch != VariantPatch::default()).then_some(patch))
}

/// How many distinct things a variant changes — the outline's "3 changes".
pub fn count_variant_changes(spec: &VariantSpec) -> usize {
    let Some(patch) = &spec.patch else { return 0 };
    let mut n = 0;
    n += patch.settings.as_ref().map_or(0, Map::len);
    n += usize::from(patch.fluid.is_some());
    n += patch.fields.as_ref().map_or(0, Map::len);
    for key in ENTITY_KEYS {
        n += key.patches(patch).map_or(0, IndexMap::len);
    }
    if let Some(added) = &patch.added {
        n += added.nodes.as_ref().map_or(0, Vec::len)
            + added.branches.as_ref().map_or(0, Vec::len)
            + added.solid_nodes.as_ref().map_or(0, Vec::len)
            + added.conductors.as_ref().map_or(0, Vec::len);
    }
    n += patch.removed.as_ref().map_or(0, Vec::len);
    n
}

/// One line per change, for the variant hover card.
pub fn describe_variant_changes(spec: &VariantSpec) -> Vec<String> {
    let Some(patch) = &spec.patch else {
        return Vec::new();
    };
    let mut lines = Vec::new();
    for (key, value) in patch.settings.iter().flatten() {
        lines.push(format!("settings.{key} = {}", js_stringify(value)));
    }
    if patch.fluid.is_some() {
        lines.push("default fluid replaced".into());
    }
    for (key, value) in patch.fields.iter().flatten() {
        lines.push(if is_deletion(value) {
            format!("{key} removed")
        } else {
            format!("{key} replaced")
        });
    }
    for key in ENTITY_KEYS {
        for (id, fields) in key.patches(patch).into_iter().flatten() {
            let names: Vec<&str> = fields.keys().map(String::as_str).collect();
            lines.push(format!("{id}: {}", names.join(", ")));
        }
    }
    if let Some(added) = &patch.added {
        for id in added
            .nodes
            .iter()
            .flatten()
            .map(|e| e.id.as_str())
            .chain(added.branches.iter().flatten().map(|e| e.id.as_str()))
            .chain(added.solid_nodes.iter().flatten().map(|e| e.id.as_str()))
            .chain(added.conductors.iter().flatten().map(|e| e.id.as_str()))
        {
            lines.push(format!("added {id}"));
        }
    }
    for id in patch.removed.iter().flatten() {
        lines.push(format!("removed {id}"));
    }
    lines
}
