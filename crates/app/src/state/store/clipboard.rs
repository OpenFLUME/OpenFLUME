//! Copy / paste of canvas selections.
//!
//! Copy serialises the selected nodes, the branches / conductors fully inside
//! the selection and the selected notes to a JSON text (`openflume.clip/1`) that
//! travels through the system clipboard, so a paste works across documents and
//! app windows.  Paste mints fresh ids (the editor's first-free naming),
//! offsets the copies, retargets `{ expr }` references among the pasted
//! entities, drops references that dangle in the target document (group, named
//! fluid) and commits the whole thing as exactly ONE undo step.

use std::collections::{HashMap, HashSet};

use openflume_core::schema::{
    Branch, Conductor, FluidNode, NetworkConfig, Note, ParamSlot, SolidNode,
};
use openflume_core::usercode::rewrite_ids::rewrite_expression_ids;
use serde::{Deserialize, Serialize};

use super::Store;
use crate::state::ids::create_id;
use crate::state::repeat_selection::RepeatCounts;
use crate::state::selection::{MultiItem, Selection};

pub const CLIP_FORMAT: &str = "openflume.clip/1";

/// Canvas offset applied to pasted entities.
pub const PASTE_OFFSET: f64 = 30.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClipPayload {
    pub format: String,
    #[serde(default)]
    pub nodes: Vec<FluidNode>,
    #[serde(default)]
    pub solid_nodes: Vec<SolidNode>,
    #[serde(default)]
    pub branches: Vec<Branch>,
    #[serde(default)]
    pub conductors: Vec<Conductor>,
    #[serde(default)]
    pub notes: Vec<Note>,
}

impl ClipPayload {
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty() && self.solid_nodes.is_empty() && self.notes.is_empty()
    }

    pub fn from_text(text: &str) -> Option<ClipPayload> {
        let payload: ClipPayload = serde_json::from_str(text.trim()).ok()?;
        (payload.format == CLIP_FORMAT && !payload.is_empty()).then_some(payload)
    }

    pub fn to_text(&self) -> String {
        serde_json::to_string(self).expect("clip payload serialises")
    }
}

/// The leading alphabetic run of an id (`N` when it starts with a digit or
/// symbol): the prefix a first-free id keeps.
fn letter_prefix(id: &str) -> String {
    let p: String = id.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
    if p.is_empty() { "N".into() } else { p }
}

impl Store {
    /// The current selection as a clipboard payload (`None` when nothing
    /// copyable is selected).
    pub fn copy_selection(&self) -> Option<ClipPayload> {
        let mut node_ids: Vec<String> = self.canvas_selection.clone();
        let mut note_ids: Vec<String> = Vec::new();
        match &self.selection {
            Selection::Node(id) | Selection::SolidNode(id) if !node_ids.contains(id) => {
                node_ids.push(id.clone())
            }
            Selection::Note(id) => note_ids.push(id.clone()),
            Selection::Multi(items) => {
                for item in items {
                    if let MultiItem::Node(id) | MultiItem::SolidNode(id) = item
                        && !node_ids.contains(id)
                    {
                        node_ids.push(id.clone());
                    }
                }
            }
            _ => {}
        }
        let set: HashSet<&str> = node_ids.iter().map(String::as_str).collect();
        let c = &self.config;
        let nodes: Vec<FluidNode> = c
            .nodes
            .iter()
            .filter(|n| set.contains(n.id.as_str()))
            .cloned()
            .collect();
        let solid_nodes: Vec<SolidNode> = c
            .solid_nodes
            .iter()
            .flatten()
            .filter(|n| set.contains(n.id.as_str()))
            .cloned()
            .collect();
        let branches = c
            .branches
            .iter()
            .filter(|b| set.contains(b.from.as_str()) && set.contains(b.to.as_str()))
            .cloned()
            .collect();
        let conductors = c
            .conductors
            .iter()
            .flatten()
            .filter(|k| set.contains(k.from.as_str()) && set.contains(k.to.as_str()))
            .cloned()
            .collect();
        let notes = c
            .notes
            .iter()
            .flatten()
            .filter(|n| note_ids.contains(&n.id))
            .cloned()
            .collect();
        let payload = ClipPayload {
            format: CLIP_FORMAT.into(),
            nodes,
            solid_nodes,
            branches,
            conductors,
            notes,
        };
        (!payload.is_empty()).then_some(payload)
    }

    /// Paste a clipboard payload into the model as one undo step; selects the
    /// pasted nodes.  Returns the created counts.
    pub fn paste_clip(&mut self, clip: &ClipPayload) -> Option<RepeatCounts> {
        if clip.is_empty() {
            return None;
        }
        let mut taken_nodes = self.node_id_set();
        let mut taken_branches: HashSet<String> =
            self.config.branches.iter().map(|b| b.id.clone()).collect();
        let mut taken_conductors: HashSet<String> = self
            .config
            .conductors
            .iter()
            .flatten()
            .map(|c| c.id.clone())
            .collect();
        let mut taken_notes: HashSet<String> = self
            .config
            .notes
            .iter()
            .flatten()
            .map(|n| n.id.clone())
            .collect();

        let mut node_map: HashMap<String, String> = HashMap::new();
        for id in clip
            .nodes
            .iter()
            .map(|n| &n.id)
            .chain(clip.solid_nodes.iter().map(|n| &n.id))
        {
            let new_id = create_id(&letter_prefix(id), &taken_nodes);
            taken_nodes.insert(new_id.clone());
            node_map.insert(id.clone(), new_id);
        }
        let mut branch_map: HashMap<String, String> = HashMap::new();
        for b in &clip.branches {
            let new_id = create_id("b", &taken_branches);
            taken_branches.insert(new_id.clone());
            branch_map.insert(b.id.clone(), new_id);
        }
        let mut conductor_map: HashMap<String, String> = HashMap::new();
        for k in &clip.conductors {
            let new_id = create_id("c", &taken_conductors);
            taken_conductors.insert(new_id.clone());
            conductor_map.insert(k.id.clone(), new_id);
        }

        // Scratch config over the pasted entities so core's parameter walk can
        // retarget every formula in one pass (no second per-field table).
        let mut scratch = super::super::store::default_config();
        scratch.nodes = clip.nodes.clone();
        scratch.solid_nodes = Some(clip.solid_nodes.clone());
        scratch.branches = clip.branches.clone();
        scratch.conductors = Some(clip.conductors.clone());
        let mut id_map: HashMap<String, String> = node_map.clone();
        id_map.extend(branch_map.clone());
        id_map.extend(conductor_map.clone());
        scratch.visit_params_mut(&mut |_, slot| match slot {
            ParamSlot::Param(p) => {
                if let openflume_core::schema::Param::Expr { expr } = p {
                    *expr = rewrite_expression_ids(expr, &id_map);
                }
            }
            ParamSlot::ConductionK(k) => {
                if let openflume_core::schema::ConductionK::Formula { expr } = k {
                    *expr = rewrite_expression_ids(expr, &id_map);
                }
            }
        });

        let groups: HashSet<&str> = self
            .config
            .groups
            .iter()
            .flatten()
            .map(|g| g.id.as_str())
            .collect();
        let fluids: HashSet<&str> = self
            .config
            .fluids
            .iter()
            .flatten()
            .map(|(k, _)| k.as_str())
            .collect();
        let known_fluid = |f: &Option<String>| {
            f.as_deref()
                .filter(|f| fluids.contains(f))
                .map(str::to_string)
        };
        let known_group = |g: &Option<String>| {
            g.as_deref()
                .filter(|g| groups.contains(g))
                .map(str::to_string)
        };

        let mut counts = RepeatCounts::default();
        let mut created_nodes: Vec<String> = Vec::new();
        let mut cfg: NetworkConfig = self.config.clone();
        for mut n in scratch.nodes {
            n.id = node_map[&n.id].clone();
            n.x += PASTE_OFFSET;
            n.y += PASTE_OFFSET;
            n.group = known_group(&n.group);
            n.fluid = known_fluid(&n.fluid);
            created_nodes.push(n.id.clone());
            counts.nodes += 1;
            cfg.nodes.push(n);
        }
        for mut n in scratch.solid_nodes.into_iter().flatten() {
            n.id = node_map[&n.id].clone();
            n.x += PASTE_OFFSET;
            n.y += PASTE_OFFSET;
            n.group = known_group(&n.group);
            created_nodes.push(n.id.clone());
            counts.solid_nodes += 1;
            cfg.solid_nodes.get_or_insert_with(Vec::new).push(n);
        }
        for mut b in scratch.branches {
            b.id = branch_map[&b.id].clone();
            b.from = node_map[&b.from].clone();
            b.to = node_map[&b.to].clone();
            counts.branches += 1;
            cfg.branches.push(b);
        }
        for mut k in scratch.conductors.into_iter().flatten() {
            k.id = conductor_map[&k.id].clone();
            k.from = node_map[&k.from].clone();
            k.to = node_map[&k.to].clone();
            counts.conductors += 1;
            cfg.conductors.get_or_insert_with(Vec::new).push(k);
        }
        let notes_only = created_nodes.is_empty();
        for mut n in clip.notes.iter().cloned() {
            let new_id = create_id("NOTE", &taken_notes);
            taken_notes.insert(new_id.clone());
            n.id = new_id;
            n.x += PASTE_OFFSET;
            n.y += PASTE_OFFSET;
            n.group = known_group(&n.group);
            cfg.notes.get_or_insert_with(Vec::new).push(n);
        }
        // Notes never stale a result; anything else does.
        if !self.commit_edited(cfg, !notes_only) {
            return None;
        }
        self.canvas_selection = created_nodes.clone();
        if let [only] = created_nodes.as_slice() {
            self.selection = if self.config.nodes.iter().any(|n| &n.id == only) {
                Selection::Node(only.clone())
            } else {
                Selection::SolidNode(only.clone())
            };
        }
        self.notice = format!(
            "Pasted {}",
            super::super::repeat_selection::format_repeat_counts(&counts)
        );
        Some(counts)
    }
}
