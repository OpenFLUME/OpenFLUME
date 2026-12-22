//! Copy / paste of canvas selections.
//!
//! Copy serialises the selected nodes, the branches / conductors / interfaces
//! / tanks fully inside the selection and the selected notes to a JSON text (`openflume.clip/1`) that
//! travels through the system clipboard, so a paste works across documents and
//! app windows.  Paste mints fresh ids (the editor's first-free naming),
//! offsets the copies, retargets `{ expr }` references among the pasted
//! entities, drops references that dangle in the target document (group, named
//! fluid) and commits the whole thing as exactly ONE undo step.  The payload is
//! untrusted text, so a branch, conductor or interface whose endpoint is not
//! among the payload's nodes is dropped and the rest is pasted.

use std::collections::{HashMap, HashSet};

use openflume_core::schema::{
    Branch, BranchId, Conductor, ConductorId, FluidNode, Interface, InterfaceId, NetworkConfig,
    NodeId, Note, ParamSlot, ShaftConfig, SolidNode, Tank, TankId,
};
use openflume_core::usercode::formula_tokens::{
    FormulaAccessor, FormulaSegment, quote_formula_id, segment_formula,
};
use serde::{Deserialize, Serialize};

use super::Store;
use crate::state::ids::create_id;
use crate::state::repeat_selection::RepeatCounts;
use crate::state::selection::{MultiItem, Selection};
use crate::state::tank_ui::{CopyLabel, copy_tanks};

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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub interfaces: Vec<Interface>,
    /// Shafts whose every member branch is in the clip.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shafts: Vec<ShaftConfig>,
    /// Tanks whose two zones are in the clip.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tanks: Vec<Tank>,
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
        serde_json::to_string(self).expect("clip payload serializes")
    }
}

/// The leading alphabetic run of an id (`N` when it starts with a digit or
/// symbol): the prefix a first-free id keeps.
fn letter_prefix(id: &str) -> String {
    let p: String = id.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
    if p.is_empty() { "N".into() } else { p }
}

/// The new id of every pasted element, per namespace.
struct PastedIds<'a> {
    nodes: &'a HashMap<NodeId, NodeId>,
    branches: &'a HashMap<BranchId, BranchId>,
    conductors: &'a HashMap<ConductorId, ConductorId>,
}

impl PastedIds<'_> {
    /// Repoint a pasted formula's references at the pasted copies.  Each
    /// reference is looked up in its own namespace (a pasted node and a
    /// pasted branch may share an id), which core's
    /// `rewrite_expression_ids`, one map for every accessor, cannot do.
    /// Otherwise the same splice: only the id literal changes, in its
    /// original quote style; malformed references are left as they are.
    fn rewrite(&self, source: &str) -> String {
        let mut out = source.to_string();
        // From the end backwards, so earlier spans stay valid in `out`.
        for seg in segment_formula(source).iter().rev() {
            let FormulaSegment::Chip { chip, .. } = seg else {
                continue;
            };
            let id = chip.id.as_str();
            let new = match chip.accessor {
                FormulaAccessor::Node | FormulaAccessor::Solid => {
                    self.nodes.get(id).map(NodeId::as_str)
                }
                FormulaAccessor::Pipe
                | FormulaAccessor::HeatedPipe
                | FormulaAccessor::Bend
                | FormulaAccessor::Branch => self.branches.get(id).map(BranchId::as_str),
                FormulaAccessor::Conductor => self.conductors.get(id).map(ConductorId::as_str),
                // Registers are not elements.
                FormulaAccessor::Reg => None,
            };
            let Some(new) = new else {
                continue;
            };
            let quote = if source.as_bytes().get(chip.id_start) == Some(&b'"') {
                '"'
            } else {
                '\''
            };
            out.replace_range(chip.id_start..chip.id_end, &quote_formula_id(new, quote));
        }
        out
    }
}

impl Store {
    /// The current selection as a clipboard payload (`None` when nothing
    /// copyable is selected).
    pub fn copy_selection(&self) -> Option<ClipPayload> {
        let mut node_ids: Vec<NodeId> = self.canvas_selection.clone();
        let mut note_ids: Vec<String> = Vec::new();
        match &self.selection {
            Selection::Node(id) | Selection::SolidNode(id) if !node_ids.contains(id) => {
                node_ids.push(id.clone())
            }
            Selection::Note(id) => note_ids.push(id.clone()),
            // A tank copies as its two zones, which carry the tank along.
            Selection::Tank(id) => {
                if let Some(t) = self.config.tanks.iter().flatten().find(|t| &t.id == id) {
                    for zone in [&t.liquid, &t.ullage] {
                        if !node_ids.contains(zone) {
                            node_ids.push(zone.clone());
                        }
                    }
                }
            }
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
        let set: HashSet<&str> = node_ids.iter().map(NodeId::as_str).collect();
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
        let branches: Vec<Branch> = c
            .branches
            .iter()
            .filter(|b| set.contains(b.from.as_str()) && set.contains(b.to.as_str()))
            .cloned()
            .collect();
        let shafts = c
            .shafts
            .iter()
            .flatten()
            .filter(|s| {
                !s.members.is_empty()
                    && s.members
                        .iter()
                        .all(|m| branches.iter().any(|b| b.id == m.branch))
            })
            .cloned()
            .collect();
        let conductors = c
            .conductors
            .iter()
            .flatten()
            .filter(|k| set.contains(k.from.as_str()) && set.contains(k.to.as_str()))
            .cloned()
            .collect();
        let interfaces = c
            .interfaces
            .iter()
            .flatten()
            .filter(|i| set.contains(i.from.as_str()) && set.contains(i.to.as_str()))
            .cloned()
            .collect();
        let tanks = c
            .tanks
            .iter()
            .flatten()
            .filter(|t| set.contains(t.liquid.as_str()) && set.contains(t.ullage.as_str()))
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
            interfaces,
            shafts,
            tanks,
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
        let mut taken_branches: HashSet<BranchId> =
            self.config.branches.iter().map(|b| b.id.clone()).collect();
        let mut taken_conductors: HashSet<ConductorId> = self
            .config
            .conductors
            .iter()
            .flatten()
            .map(|c| c.id.clone())
            .collect();
        let mut taken_interfaces: HashSet<InterfaceId> = self
            .config
            .interfaces
            .iter()
            .flatten()
            .map(|i| i.id.clone())
            .collect();
        let mut taken_notes: HashSet<String> = self
            .config
            .notes
            .iter()
            .flatten()
            .map(|n| n.id.clone())
            .collect();

        let mut node_map: HashMap<NodeId, NodeId> = HashMap::new();
        for id in clip
            .nodes
            .iter()
            .map(|n| &n.id)
            .chain(clip.solid_nodes.iter().map(|n| &n.id))
        {
            let new_id: NodeId = create_id(&letter_prefix(id.as_str()), &taken_nodes);
            taken_nodes.insert(new_id.clone());
            node_map.insert(id.clone(), new_id);
        }
        // Only edges between pasted nodes can be retargeted; a hand-edited or
        // foreign clipboard text may carry others.
        let is_pasted_node = |id: &str| node_map.contains_key(id);
        let branches: Vec<&Branch> = clip
            .branches
            .iter()
            .filter(|b| is_pasted_node(b.from.as_str()) && is_pasted_node(b.to.as_str()))
            .collect();
        let conductors: Vec<&Conductor> = clip
            .conductors
            .iter()
            .filter(|k| is_pasted_node(k.from.as_str()) && is_pasted_node(k.to.as_str()))
            .collect();
        let mut branch_map: HashMap<BranchId, BranchId> = HashMap::new();
        for b in &branches {
            let new_id: BranchId = create_id("b", &taken_branches);
            taken_branches.insert(new_id.clone());
            branch_map.insert(b.id.clone(), new_id);
        }
        let mut conductor_map: HashMap<ConductorId, ConductorId> = HashMap::new();
        for k in &conductors {
            let new_id: ConductorId = create_id("c", &taken_conductors);
            taken_conductors.insert(new_id.clone());
            conductor_map.insert(k.id.clone(), new_id);
        }

        // Scratch config over the pasted entities so core's parameter walk can
        // retarget every formula in one pass (no second per-field table).
        let mut scratch = super::super::store::default_config();
        scratch.nodes = clip.nodes.clone();
        scratch.solid_nodes = Some(clip.solid_nodes.clone());
        scratch.branches = branches.into_iter().cloned().collect();
        scratch.conductors = Some(conductors.into_iter().cloned().collect());
        // A shaft comes along when every member branch does.
        scratch.shafts = Some(
            clip.shafts
                .iter()
                .filter(|s| {
                    !s.members.is_empty()
                        && s.members
                            .iter()
                            .all(|m| branch_map.contains_key(m.branch.as_str()))
                })
                .cloned()
                .collect(),
        );
        let maps = PastedIds {
            nodes: &node_map,
            branches: &branch_map,
            conductors: &conductor_map,
        };
        scratch.visit_params_mut(&mut |_, slot| match slot {
            ParamSlot::Param(p) => {
                if let openflume_core::schema::Param::Expr { expr } = p {
                    *expr = maps.rewrite(expr);
                }
            }
            ParamSlot::ConductionK(k) => {
                if let openflume_core::schema::ConductionK::Formula { expr } = k {
                    *expr = maps.rewrite(expr);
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
        let mut created_nodes: Vec<NodeId> = Vec::new();
        let mut cfg = NetworkConfig::clone(&self.config);
        for mut n in scratch.nodes {
            n.id = node_map[n.id.as_str()].clone();
            n.x += PASTE_OFFSET;
            n.y += PASTE_OFFSET;
            n.group = known_group(&n.group);
            n.fluid = known_fluid(&n.fluid);
            created_nodes.push(n.id.clone());
            counts.nodes += 1;
            cfg.nodes.push(n);
        }
        for mut n in scratch.solid_nodes.into_iter().flatten() {
            n.id = node_map[n.id.as_str()].clone();
            n.x += PASTE_OFFSET;
            n.y += PASTE_OFFSET;
            n.group = known_group(&n.group);
            created_nodes.push(n.id.clone());
            counts.solid_nodes += 1;
            cfg.solid_nodes.get_or_insert_with(Vec::new).push(n);
        }
        // The edges left in `scratch` all have both endpoints in `node_map`.
        for mut b in scratch.branches {
            b.id = branch_map[b.id.as_str()].clone();
            b.from = node_map[b.from.as_str()].clone();
            b.to = node_map[b.to.as_str()].clone();
            // An exchanger pasted with its other pass pairs with the pasted
            // pass; without it, it asks for its own.
            if let openflume_core::schema::BranchComponent::HeatExchanger { other_branch, .. } =
                &mut b.component
            {
                *other_branch = branch_map
                    .get(other_branch.as_str())
                    .cloned()
                    .unwrap_or_else(|| "".into());
            }
            counts.branches += 1;
            cfg.branches.push(b);
        }
        for mut k in scratch.conductors.into_iter().flatten() {
            k.id = conductor_map[k.id.as_str()].clone();
            k.from = node_map[k.from.as_str()].clone();
            k.to = node_map[k.to.as_str()].clone();
            counts.conductors += 1;
            cfg.conductors.get_or_insert_with(Vec::new).push(k);
        }
        let mut taken_shafts: HashSet<String> =
            cfg.shafts.iter().flatten().map(|s| s.id.clone()).collect();
        let mut shaft_count = 0;
        for mut s in scratch.shafts.into_iter().flatten() {
            s.id = create_id("shaft", &taken_shafts);
            taken_shafts.insert(s.id.clone());
            for m in &mut s.members {
                m.branch = branch_map[m.branch.as_str()].clone();
            }
            shaft_count += 1;
            cfg.shafts.get_or_insert_with(Vec::new).push(s);
        }
        // Interfaces join fluid nodes; their fields are plain numbers, with
        // no formulas to retarget.
        let pasted_fluid: HashSet<&str> = clip.nodes.iter().map(|n| n.id.as_str()).collect();
        let mut interface_count = 0;
        for itf in clip.interfaces.iter().filter(|i| {
            pasted_fluid.contains(i.from.as_str()) && pasted_fluid.contains(i.to.as_str())
        }) {
            let mut i = itf.clone();
            i.id = create_id("i", &taken_interfaces);
            taken_interfaces.insert(i.id.clone());
            i.from = node_map[i.from.as_str()].clone();
            i.to = node_map[i.to.as_str()].clone();
            i.x = i.x.map(|x| x + PASTE_OFFSET);
            i.y = i.y.map(|y| y + PASTE_OFFSET);
            interface_count += 1;
            cfg.interfaces.get_or_insert_with(Vec::new).push(i);
        }
        // Tanks join two pasted fluid nodes; a wall band comes along with
        // its pasted solid and conductors.
        let tank_nodes: HashMap<&str, &str> = node_map
            .iter()
            .filter(|(k, _)| {
                pasted_fluid.contains(k.as_str())
                    || clip.solid_nodes.iter().any(|n| &n.id == *k)
            })
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let tank_conductors: HashMap<&str, &str> = conductor_map
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let mut taken_tanks: HashSet<TankId> =
            cfg.tanks.iter().flatten().map(|t| t.id.clone()).collect();
        let tanks = copy_tanks(
            &clip.tanks,
            &tank_nodes,
            &tank_conductors,
            &mut taken_tanks,
            CopyLabel::Keep,
            PASTE_OFFSET,
        );
        let tank_count = tanks.len();
        if !tanks.is_empty() {
            cfg.tanks.get_or_insert_with(Vec::new).extend(tanks);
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
        let mut pasted = super::super::repeat_selection::format_repeat_counts(&counts);
        if interface_count > 0 {
            pasted.push_str(&format!(
                ", {interface_count} interface{}",
                if interface_count == 1 { "" } else { "s" }
            ));
        }
        if shaft_count > 0 {
            pasted.push_str(&format!(
                ", {shaft_count} shaft{}",
                if shaft_count == 1 { "" } else { "s" }
            ));
        }
        if tank_count > 0 {
            pasted.push_str(&format!(
                ", {tank_count} tank{}",
                if tank_count == 1 { "" } else { "s" }
            ));
        }
        self.notice = format!("Pasted {pasted}");
        Some(counts)
    }
}

#[cfg(test)]
mod tests {
    use openflume_core::config::decode_network_config;
    use serde_json::json;

    use super::*;

    /// Two fluid nodes joined by a pipe, a wall and ambient joined by a
    /// conduction conductor.
    fn store() -> Store {
        let config = decode_network_config(&json!({
            "meta": { "name": "clip", "version": 2 },
            "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 100 },
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": [
                { "id": "A", "type": "boundary", "x": 0, "y": 0, "pressure": 2e5, "temperature": 300 },
                { "id": "B", "type": "boundary", "x": 100, "y": 0, "pressure": 1e5, "temperature": 300 }
            ],
            "solidNodes": [
                { "id": "w1", "type": "solid", "x": 0, "y": 60, "temperature": 350, "mass": 2, "cp": 385 },
                { "id": "amb", "type": "ambient", "x": 100, "y": 60, "temperature": 290 }
            ],
            "branches": [
                { "id": "b1", "from": "A", "to": "B",
                  "component": { "type": "pipe", "length": 1, "diameter": 0.02, "roughness": 1e-5 } }
            ],
            "conductors": [
                { "id": "c1", "from": "w1", "to": "amb",
                  "type": { "kind": "conduction", "k": 200, "area": 0.01, "length": 0.05 } }
            ]
        }))
        .expect("fixture decodes");
        Store::in_memory_with(config)
    }

    fn whole_network(store: &mut Store) -> ClipPayload {
        store.set_canvas_selection(["A", "B", "w1", "amb"].map(NodeId::from).to_vec());
        store.copy_selection().expect("something is selected")
    }

    /// The clipboard is text from anywhere: a branch or conductor whose
    /// endpoint is not among the payload's nodes must not crash the paste.
    /// The dangling element is dropped, the rest of the payload is pasted.
    /// A pasted node and a pasted branch may share an id (separate
    /// namespaces): each formula reference follows the copy of its own
    /// kind.  One merged id map sent `node('x')` to the branch's copy.
    #[test]
    fn a_pasted_formula_follows_each_reference_to_the_copy_of_its_own_kind() {
        let config = openflume_core::config::decode_network_config(&serde_json::json!({
            "meta": { "name": "Shared ids", "version": 2 },
            "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 100 },
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": [
                { "id": "x", "type": "boundary", "x": 0, "y": 0, "pressure": 2e5, "temperature": 300 },
                { "id": "y", "type": "internal", "x": 100, "y": 0, "volume": 0.01,
                  "pressure": { "expr": "node('x').pressure - branch(\"x\").dP" } }
            ],
            "branches": [
                { "id": "x", "from": "x", "to": "y",
                  "component": { "type": "pipe", "length": 1, "diameter": 0.02, "roughness": 1e-5 } }
            ]
        }))
        .expect("fixture decodes");
        let mut store = Store::in_memory_with(config);
        store.set_canvas_selection(["x", "y"].map(NodeId::from).to_vec());
        let clip = store.copy_selection().expect("copied");
        store.paste_clip(&clip).expect("pasted");
        let c = store.config();
        let new_x = c.nodes[2].id.as_str();
        let new_branch = c.branches[1].id.as_str();
        assert_ne!(new_x, new_branch);
        let Some(openflume_core::schema::Param::Expr { expr }) = &c.nodes[3].pressure else {
            panic!("the pasted y keeps its formula");
        };
        assert_eq!(
            expr,
            &format!("node('{new_x}').pressure - branch(\"{new_branch}\").dP")
        );
    }

    #[test]
    fn paste_drops_a_branch_or_conductor_with_an_endpoint_outside_the_payload() {
        let mut store = store();
        let mut clip = whole_network(&mut store);
        assert_eq!((clip.branches.len(), clip.conductors.len()), (1, 1));
        clip.branches[0].to = "nowhere".into();
        clip.conductors[0].from = "nowhere".into();
        let clip = ClipPayload::from_text(&clip.to_text()).expect("still a clip");

        let counts = store.paste_clip(&clip).expect("the nodes are pasted");

        assert_eq!(
            (
                counts.nodes,
                counts.solid_nodes,
                counts.branches,
                counts.conductors
            ),
            (2, 2, 0, 0)
        );
        assert_eq!(store.config().nodes.len(), 4);
        assert_eq!(store.config().branches.len(), 1, "only the original branch");
    }

    #[test]
    fn paste_keeps_the_valid_branches_next_to_a_dangling_one() {
        let mut store = store();
        let mut clip = whole_network(&mut store);
        let mut dangling = clip.branches[0].clone();
        dangling.id = "b2".into();
        dangling.from = "ghost".into();
        clip.branches.push(dangling);

        let counts = store.paste_clip(&clip).expect("the rest is pasted");

        assert_eq!((counts.branches, counts.conductors), (1, 1));
        assert_eq!(store.config().branches.len(), 2);
        let pasted = &store.config().branches[1];
        assert!(
            pasted.from != "A" && pasted.to != "B",
            "joins the pasted nodes"
        );
    }
}
