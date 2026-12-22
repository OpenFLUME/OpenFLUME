//! Structural actions: subnetworks, reordering, Duplicate / Repeat / Split.

use std::collections::{HashMap, HashSet};

use openflume_core::repeat::{
    CanvasOffset, CreatedIds, CrossingConductors, IdStrategy, PhysicalOffset, RepeatMembers,
    RepeatOptions, analyze_repeat_unit, repeat_unit, split_pipe_branch,
};
use openflume_core::schema::{Group, InterfaceId, NetworkConfig, NodeId};

use super::Store;
use crate::state::canvas_geometry::*;
use crate::state::hx_ui::{prune_hx_partners, release_shared_partners};
use crate::state::ids::create_id;
use crate::state::repeat_selection::{
    RepeatCounts, analyze_repeat_selection, apply_duplicate_copy_labels, format_repeat_counts,
};
use crate::state::selection::Selection;
use crate::state::shaft_ui::prune_shafts;
use crate::state::tank_ui::{CopyLabel, copy_tanks, prune_tanks};

/// The entity lists the outline can reorder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reorderable {
    Node,
    Branch,
    SolidNode,
    Conductor,
    Interface,
    Note,
}

/// Counts reported by Duplicate (`nodes` includes solid nodes, as announced).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DuplicateCounts {
    pub nodes: usize,
    pub branches: usize,
    pub conductors: usize,
    pub interfaces: usize,
    pub shafts: usize,
    pub tanks: usize,
}

fn move_item<T>(list: &mut [T], from: usize, to: usize) {
    if from < to {
        list[from..=to].rotate_left(1);
    } else {
        list[to..=from].rotate_right(1);
    }
}

fn label_or_id<'a>(label: &'a Option<String>, id: &'a str) -> &'a str {
    label.as_deref().filter(|l| !l.is_empty()).unwrap_or(id)
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

impl Store {
    // ── groups (subnetworks) ────────────────────────────────────────────

    /// Add a group and move `node_ids` (fluid or solid nodes) into it.
    pub fn add_group(&mut self, group: Group, node_ids: &[NodeId]) -> bool {
        let gid = group.id.clone();
        self.edit(|c| {
            c.groups.get_or_insert_with(Vec::new).push(group);
            for n in c.nodes.iter_mut().filter(|n| node_ids.contains(&n.id)) {
                n.group = Some(gid.clone());
            }
            for n in c
                .solid_nodes
                .iter_mut()
                .flatten()
                .filter(|n| node_ids.contains(&n.id))
            {
                n.group = Some(gid.clone());
            }
        })
    }

    /// Ungroup: members return to the main canvas with positions preserved,
    /// notes pinned inside are released, and the group's tab closes.
    pub fn remove_group(&mut self, group_id: &str) -> bool {
        let changed = self.edit(|c| {
            if let Some(g) = c.groups.as_mut() {
                g.retain(|g| g.id != group_id);
            }
            for n in c
                .nodes
                .iter_mut()
                .filter(|n| n.group.as_deref() == Some(group_id))
            {
                n.group = None;
            }
            for n in c
                .solid_nodes
                .iter_mut()
                .flatten()
                .filter(|n| n.group.as_deref() == Some(group_id))
            {
                n.group = None;
            }
            for n in c
                .notes
                .iter_mut()
                .flatten()
                .filter(|n| n.group.as_deref() == Some(group_id))
            {
                n.group = None;
            }
        });
        if changed {
            self.close_group_tab(group_id);
        }
        changed
    }

    /// Move nodes (fluid or solid) into a group, or out of every group with `None`.
    pub fn move_nodes_to_group(&mut self, node_ids: &[String], group: Option<&str>) -> bool {
        self.edit(|c| {
            let g = group.map(str::to_string);
            for n in c
                .nodes
                .iter_mut()
                .filter(|n| node_ids.iter().any(|v| *v == n.id))
            {
                n.group = g.clone();
            }
            for n in c
                .solid_nodes
                .iter_mut()
                .flatten()
                .filter(|n| node_ids.iter().any(|v| *v == n.id))
            {
                n.group = g.clone();
            }
        })
    }

    /// Selected canvas ids that can go into a new subnetwork: real, ungrouped nodes.
    pub fn eligible_subnetwork_members(&self) -> Vec<NodeId> {
        self.canvas_selection
            .iter()
            .filter(|id| {
                if let Some(n) = self.config.nodes.iter().find(|n| &n.id == *id) {
                    return n.group.is_none();
                }
                self.config
                    .solid_nodes
                    .iter()
                    .flatten()
                    .find(|n| &n.id == *id)
                    .is_some_and(|n| n.group.is_none())
            })
            .cloned()
            .collect()
    }

    /// Create a subnetwork from the eligible multi-selection (needs at least
    /// two ungrouped members).  The container sits centred on the member
    /// bounding box and is selected.  Returns the new group id.
    pub fn create_subnetwork(&mut self) -> Option<String> {
        let members = self.eligible_subnetwork_members();
        if members.len() < 2 {
            return None;
        }
        let pos: Vec<(f64, f64)> = members
            .iter()
            .filter_map(|id| {
                self.config
                    .nodes
                    .iter()
                    .find(|n| &n.id == id)
                    .map(|n| (n.x, n.y))
                    .or_else(|| {
                        self.config
                            .solid_nodes
                            .iter()
                            .flatten()
                            .find(|n| &n.id == id)
                            .map(|n| (n.x, n.y))
                    })
            })
            .collect();
        let min = |f: fn(&(f64, f64)) -> f64| pos.iter().map(f).fold(f64::INFINITY, f64::min);
        let max = |f: fn(&(f64, f64)) -> f64| pos.iter().map(f).fold(f64::NEG_INFINITY, f64::max);
        let origin = group_origin_for_center(
            (min(|p| p.0) + max(|p| p.0)) / 2.0,
            (min(|p| p.1) + max(|p| p.1)) / 2.0,
        );
        let snapped = snap_origin_to_grid(origin, GROUP_WIDTH, GROUP_HEIGHT);
        let existing: HashSet<String> = self
            .config
            .groups
            .iter()
            .flatten()
            .map(|g| g.id.clone())
            .collect();
        let gid = create_id("G", &existing);
        let label = format!(
            "Subnetwork {}",
            self.config.groups.as_ref().map_or(0, Vec::len) + 1
        );
        let count = members.len();
        self.add_group(
            Group {
                id: gid.clone(),
                label: label.clone(),
                x: snapped.x,
                y: snapped.y,
            },
            &members,
        );
        self.set_selection(Selection::Group(gid.clone()));
        self.canvas_selection.clear();
        self.notice = format!("{label} created with {count} members");
        Some(gid)
    }

    // ── moving ──────────────────────────────────────────────────────────

    /// Move canvas elements (nodes of either kind, subnetwork containers and
    /// notes) to new top-left positions, as ONE undo step.  A move cannot change
    /// a solver answer (canvas coordinates are never solver input), so it does
    /// not stale a displayed result.
    pub fn move_elements(&mut self, updates: &[(String, f64, f64)]) -> bool {
        if updates.is_empty() {
            return false;
        }
        self.edit_without_staling(|c| {
            for (id, x, y) in updates {
                if let Some(n) = c.nodes.iter_mut().find(|n| &n.id == id) {
                    (n.x, n.y) = (*x, *y);
                } else if let Some(n) = c.solid_nodes.iter_mut().flatten().find(|n| &n.id == id) {
                    (n.x, n.y) = (*x, *y);
                } else if let Some(g) = c.groups.iter_mut().flatten().find(|g| &g.id == id) {
                    (g.x, g.y) = (*x, *y);
                } else if let Some(n) = c.notes.iter_mut().flatten().find(|n| &n.id == id) {
                    (n.x, n.y) = (*x, *y);
                }
            }
        })
    }

    // ── reordering (presentation only) ──────────────────────────────────

    /// Move one element within its own array (project-outline drag-reorder).
    /// Array order round-trips through the `.fn` text and is undoable, but it
    /// is canonicalised out of the provenance hash, so a reorder never marks
    /// results stale.
    pub fn reorder_entity(&mut self, kind: Reorderable, from: usize, to: usize) -> bool {
        let len = match kind {
            Reorderable::Node => self.config.nodes.len(),
            Reorderable::Branch => self.config.branches.len(),
            Reorderable::SolidNode => self.config.solid_nodes.as_ref().map_or(0, Vec::len),
            Reorderable::Conductor => self.config.conductors.as_ref().map_or(0, Vec::len),
            Reorderable::Interface => self.config.interfaces.as_ref().map_or(0, Vec::len),
            Reorderable::Note => self.config.notes.as_ref().map_or(0, Vec::len),
        };
        if from == to || from >= len || to >= len {
            return false;
        }
        self.edit_without_staling(|c| match kind {
            Reorderable::Node => move_item(&mut c.nodes, from, to),
            Reorderable::Branch => move_item(&mut c.branches, from, to),
            Reorderable::SolidNode => c
                .solid_nodes
                .iter_mut()
                .for_each(|l| move_item(l, from, to)),
            Reorderable::Conductor => c.conductors.iter_mut().for_each(|l| move_item(l, from, to)),
            Reorderable::Interface => c.interfaces.iter_mut().for_each(|l| move_item(l, from, to)),
            Reorderable::Note => c.notes.iter_mut().for_each(|l| move_item(l, from, to)),
        })
    }

    // ── Duplicate / Repeat / Split ──────────────────────────────────────

    /// Duplicate the selected nodes (+ internal edges) or a single branch.
    ///
    /// Nodes and induced edges are cloned by core `repeat_unit` in Duplicate
    /// mode: crossing conductors dropped, literal copies (not linked), canvas
    /// offset +30/+30, ids `firstFree` (`j → j1`), labels `<label> copy`,
    /// expression references remapped onto the copies.  A single branch is
    /// cloned as `<label> copy`.  Returns `None` when nothing applied.
    pub fn duplicate_selection(&mut self) -> Option<DuplicateCounts> {
        let node_ids: HashSet<&str> = self.config.nodes.iter().map(|n| n.id.as_str()).collect();
        let solid_ids: HashSet<&str> = self
            .config
            .solid_nodes
            .iter()
            .flatten()
            .map(|n| n.id.as_str())
            .collect();

        // Targets: canvas multi-selection, else a single panel-selected node.
        let mut target_ids: Vec<NodeId> = self
            .canvas_selection
            .iter()
            .filter(|id| node_ids.contains(id.as_str()) || solid_ids.contains(id.as_str()))
            .cloned()
            .collect();
        if target_ids.is_empty()
            && let Selection::Node(id) | Selection::SolidNode(id) = &self.selection
            && (node_ids.contains(id.as_str()) || solid_ids.contains(id.as_str()))
        {
            target_ids = vec![id.clone()];
        }
        // A selected tank duplicates its two zones, and the tank with them.
        if target_ids.is_empty()
            && let Selection::Tank(tid) = &self.selection
            && let Some(t) = self.config.tanks.iter().flatten().find(|t| &t.id == tid)
        {
            target_ids = vec![t.liquid.clone(), t.ullage.clone()];
        }

        // Single selected interface: a second interface between the same two
        // chambers.
        if target_ids.is_empty()
            && let Selection::Interface(iid) = &self.selection
        {
            let src = self
                .config
                .interfaces
                .iter()
                .flatten()
                .find(|i| &i.id == iid)?
                .clone();
            let taken: HashSet<InterfaceId> = self
                .config
                .interfaces
                .iter()
                .flatten()
                .map(|i| i.id.clone())
                .collect();
            let new_id: InterfaceId = create_id("i", &taken);
            let mut copy = src.clone();
            copy.id = new_id.clone();
            copy.label = Some(format!(
                "{} copy",
                src.label
                    .as_deref()
                    .filter(|l| !l.is_empty())
                    .unwrap_or(src.id.as_str())
            ));
            self.edit(|c| c.interfaces.get_or_insert_with(Vec::new).push(copy));
            self.set_selection(Selection::Interface(new_id));
            self.notice = "Duplicated 1 interface".into();
            return Some(DuplicateCounts {
                interfaces: 1,
                ..DuplicateCounts::default()
            });
        }

        // Single selected shaft: a second shaft driving parallel copies of its
        // machines (a machine sits on one shaft, so the members are copied
        // too).
        if target_ids.is_empty()
            && let Selection::Shaft(sid) = &self.selection
        {
            let src = self
                .config
                .shafts
                .iter()
                .flatten()
                .find(|s| &s.id == sid)?
                .clone();
            let mut cfg = NetworkConfig::clone(&self.config);
            let mut taken_branches: HashSet<String> =
                cfg.branches.iter().map(|b| b.id.to_string()).collect();
            let mut copy = src.clone();
            for m in &mut copy.members {
                let Some(b) = cfg.branches.iter().find(|b| b.id == m.branch).cloned() else {
                    continue;
                };
                let new_id = create_id("b", &taken_branches);
                taken_branches.insert(new_id.clone());
                let mut bc = b.clone();
                bc.id = new_id.as_str().into();
                bc.label = Some(format!("{} copy", label_or_id(&b.label, b.id.as_str())));
                cfg.branches.push(bc);
                m.branch = new_id.into();
            }
            let taken: HashSet<String> =
                cfg.shafts.iter().flatten().map(|s| s.id.clone()).collect();
            copy.id = create_id("shaft", &taken);
            copy.label = Some(format!("{} copy", label_or_id(&src.label, &src.id)));
            let (new_id, branches) = (copy.id.clone(), copy.members.len());
            cfg.shafts.get_or_insert_with(Vec::new).push(copy);
            self.commit_edited(cfg, true);
            self.set_selection(Selection::Shaft(new_id));
            self.notice = format!(
                "Duplicated 1 shaft, {}",
                plural(branches, "branch", "branches")
            );
            return Some(DuplicateCounts {
                branches,
                shafts: 1,
                ..DuplicateCounts::default()
            });
        }

        // Single selected branch: duplicate as a parallel branch (endpoints are
        // explicit by construction, so it is safe).
        if target_ids.is_empty() {
            let Selection::Branch(bid) = &self.selection else {
                return None;
            };
            let src = self.config.branches.iter().find(|b| &b.id == bid)?.clone();
            let taken: HashSet<String> = self
                .config
                .branches
                .iter()
                .map(|b| b.id.to_string())
                .collect();
            let new_id = create_id("b", &taken);
            let mut copy = src.clone();
            copy.id = new_id.as_str().into();
            copy.label = Some(format!(
                "{} copy",
                src.label
                    .as_deref()
                    .filter(|l| !l.is_empty())
                    .unwrap_or(src.id.as_str())
            ));
            let copies: HashSet<&str> = [new_id.as_str()].into();
            self.edit(|c| {
                c.branches.push(copy);
                release_shared_partners(c, &copies);
            });
            self.set_selection(Selection::Branch(new_id.as_str().into()));
            self.notice = "Duplicated 1 branch".into();
            return Some(DuplicateCounts {
                branches: 1,
                ..DuplicateCounts::default()
            });
        }

        // Core's repeat is string-keyed: convert at its boundary.
        let members = RepeatMembers {
            nodes: target_ids
                .iter()
                .filter(|id| node_ids.contains(id.as_str()))
                .map(NodeId::to_string)
                .collect(),
            solid_nodes: target_ids
                .iter()
                .filter(|id| solid_ids.contains(id.as_str()))
                .map(NodeId::to_string)
                .collect(),
        };
        let analysis = analyze_repeat_unit(&self.config, &members).ok()?;
        let mut opts = RepeatOptions::new(members.clone(), None, 2);
        opts.canvas_offset = Some(CanvasOffset { x: 30.0, y: 30.0 });
        opts.crossing_conductors = CrossingConductors::Drop;
        opts.id_strategy = Some(IdStrategy::FirstFree);
        let result = repeat_unit(&self.config, &opts).ok()?;
        // Members were just validated against the config, so Duplicate mode
        // (which needs no seam) cannot fail; never panic from an action anyway.
        let before = self.config.clone();
        let mut cfg = result.config;
        apply_duplicate_copy_labels(
            &before,
            &mut cfg,
            &members,
            &analysis.induced_branches,
            &analysis.induced_conductors,
            &result.created,
        );
        // Core's repeat copies nodes, branches and conductors; an interface
        // between two duplicated fluid nodes is copied here.  `created.nodes`
        // is parallel to `members.nodes`.
        let node_copy: HashMap<&str, &str> = members
            .nodes
            .iter()
            .map(String::as_str)
            .zip(result.created.nodes.iter().map(String::as_str))
            .collect();
        let mut taken_interfaces: HashSet<InterfaceId> = cfg
            .interfaces
            .iter()
            .flatten()
            .map(|i| i.id.clone())
            .collect();
        let mut interface_count = 0;
        for itf in before.interfaces.iter().flatten() {
            let (Some(from), Some(to)) = (
                node_copy.get(itf.from.as_str()),
                node_copy.get(itf.to.as_str()),
            ) else {
                continue;
            };
            let id: InterfaceId = create_id("i", &taken_interfaces);
            taken_interfaces.insert(id.clone());
            let mut copy = itf.clone();
            copy.label = Some(format!(
                "{} copy",
                itf.label
                    .as_deref()
                    .filter(|l| !l.is_empty())
                    .unwrap_or(itf.id.as_str())
            ));
            copy.id = id;
            copy.from = (*from).into();
            copy.to = (*to).into();
            copy.x = copy.x.map(|x| x + 30.0);
            copy.y = copy.y.map(|y| y + 30.0);
            cfg.interfaces.get_or_insert_with(Vec::new).push(copy);
            interface_count += 1;
        }
        // A shaft whose every member was copied drives the copies.
        let branch_copy: HashMap<&str, &str> = analysis
            .induced_branches
            .iter()
            .map(String::as_str)
            .zip(result.created.branches.iter().map(String::as_str))
            .collect();
        let mut taken_shafts: HashSet<String> =
            cfg.shafts.iter().flatten().map(|s| s.id.clone()).collect();
        let mut shaft_count = 0;
        for shaft in before.shafts.iter().flatten() {
            if shaft.members.is_empty()
                || !shaft
                    .members
                    .iter()
                    .all(|m| branch_copy.contains_key(m.branch.as_str()))
            {
                continue;
            }
            let mut copy = shaft.clone();
            for m in &mut copy.members {
                m.branch = branch_copy[m.branch.as_str()].into();
            }
            copy.id = create_id("shaft", &taken_shafts);
            taken_shafts.insert(copy.id.clone());
            copy.label = Some(format!("{} copy", label_or_id(&shaft.label, &shaft.id)));
            cfg.shafts.get_or_insert_with(Vec::new).push(copy);
            shaft_count += 1;
        }
        // A tank whose two zones were copied comes along, with the wall
        // bands whose solid and conductors were copied too.
        let mut node_copy = node_copy;
        node_copy.extend(
            members
                .solid_nodes
                .iter()
                .map(String::as_str)
                .zip(result.created.solid_nodes.iter().map(String::as_str)),
        );
        let conductor_copy: HashMap<&str, &str> = analysis
            .induced_conductors
            .iter()
            .map(String::as_str)
            .zip(result.created.conductors.iter().map(String::as_str))
            .collect();
        let mut taken_tanks = cfg.tanks.iter().flatten().map(|t| t.id.clone()).collect();
        let tank_copies = copy_tanks(
            before.tanks.as_deref().unwrap_or_default(),
            &node_copy,
            &conductor_copy,
            &mut taken_tanks,
            CopyLabel::Copy,
            30.0,
        );
        let tank_count = tank_copies.len();
        let tank_selected = tank_copies.first().map(|t| t.id.clone());
        if !tank_copies.is_empty() {
            cfg.tanks.get_or_insert_with(Vec::new).extend(tank_copies);
        }
        // Core's repeat maps an exchanger's otherBranch to the copy of its
        // pass; a pass left behind stays with the original.
        let copies: HashSet<&str> = result.created.branches.iter().map(String::as_str).collect();
        release_shared_partners(&mut cfg, &copies);
        self.commit_edited(cfg.clone(), true);
        let new_nodes: Vec<NodeId> = result
            .created
            .nodes
            .iter()
            .chain(&result.created.solid_nodes)
            .map(NodeId::from)
            .collect();
        let (branch_count, conductor_count) = (
            result.created.branches.len(),
            result.created.conductors.len(),
        );
        let mut parts = Vec::new();
        if !new_nodes.is_empty() {
            parts.push(plural(new_nodes.len(), "node", "nodes"));
        }
        if branch_count > 0 {
            parts.push(plural(branch_count, "branch", "branches"));
        }
        if conductor_count > 0 {
            parts.push(plural(conductor_count, "conductor", "conductors"));
        }
        if interface_count > 0 {
            parts.push(plural(interface_count, "interface", "interfaces"));
        }
        if shaft_count > 0 {
            parts.push(plural(shaft_count, "shaft", "shafts"));
        }
        if tank_count > 0 {
            parts.push(plural(tank_count, "tank", "tanks"));
        }
        self.notice = format!("Duplicated {}", parts.join(", "));
        self.select_created_nodes(&new_nodes);
        if matches!(self.selection, Selection::Tank(_))
            && let Some(id) = tank_selected
        {
            self.canvas_selection.clear();
            self.selection = Selection::Tank(id);
        }
        Some(DuplicateCounts {
            nodes: new_nodes.len(),
            branches: branch_count,
            conductors: conductor_count,
            interfaces: interface_count,
            shafts: shaft_count,
            tanks: tank_count,
        })
    }

    /// Canvas selection becomes the created nodes; exactly one created node
    /// also selects it in the inspector.
    fn select_created_nodes(&mut self, created: &[NodeId]) {
        self.canvas_selection = created.to_vec();
        if let [only] = created {
            let sel = if self.config.nodes.iter().any(|n| &n.id == only) {
                Selection::Node(only.clone())
            } else {
                Selection::SolidNode(only.clone())
            };
            self.selection = sel;
        }
    }

    /// Repeat the selected subgraph unit into `count` TOTAL chained instances:
    /// the seam branch (the single branch entering the unit: derived, or
    /// disambiguated by a `Multi` selection) is cloned per instance and the
    /// unit's exit crossings rewire to the last instance.  Crossing conductors
    /// are cloned "share"-style.  Returns the created counts, or `None` when
    /// the selection is not a repeatable unit: the reason goes to the notice
    /// and NO undo entry is created for a failed no-op.  A success is exactly
    /// one undo step and selects the created node ids.
    pub fn repeat_selection(
        &mut self,
        count: i64,
        link_params: bool,
        canvas_offset: Option<(f64, f64)>,
        physical_offset: Option<(f64, f64, f64)>,
    ) -> Option<RepeatCounts> {
        if count < 2 {
            self.notice =
                format!("Cannot repeat: count must be an integer of at least 2 (got {count})");
            return None;
        }
        let r = analyze_repeat_selection(&self.config, &self.selection, &self.canvas_selection);
        if !r.can_repeat {
            self.notice = format!(
                "Cannot repeat: {}",
                r.reason
                    .as_deref()
                    .unwrap_or("the selection is not a repeatable unit")
            );
            return None;
        }
        let (cx, cy) = canvas_offset.unwrap_or((30.0, 30.0));
        let mut opts = RepeatOptions::new(r.members.clone(), r.seam_branch.clone(), count);
        opts.link_params = link_params;
        opts.canvas_offset = Some(CanvasOffset { x: cx, y: cy });
        opts.physical_offset = physical_offset.map(|(x, y, z)| PhysicalOffset { x, y, z });
        opts.crossing_conductors = CrossingConductors::Share;
        let out = match repeat_unit(&self.config, &opts) {
            Ok(o) => o,
            Err(e) => {
                // A failed no-op burns no undo entry.
                self.notice = format!("Cannot repeat: {}", e.0);
                return None;
            }
        };
        self.commit_edited(out.config, true);
        let counts = counts_of(&out.created);
        // Exactly one created node selects it in the inspector (the count: 2
        // single-member case IS a duplicate); a multi-instance repeat keeps the
        // panel on the template, the sweepable / editable instance 1 whenever
        // parameters are linked.
        let created: Vec<NodeId> = out
            .created
            .nodes
            .iter()
            .chain(&out.created.solid_nodes)
            .map(NodeId::from)
            .collect();
        self.notice = format!("Repeated unit {count}×: {}", format_repeat_counts(&counts));
        self.select_created_nodes(&created);
        Some(counts)
    }

    /// Split one pipe / heatedPipe branch into `segments` equal series segments
    /// (core `split_pipe_branch`).  Same single-undo-step, selection and notice
    /// conventions as `repeat_selection`; failures return `None` without
    /// touching history.
    pub fn split_branch(
        &mut self,
        branch_id: &str,
        segments: i64,
        link_params: bool,
    ) -> Option<RepeatCounts> {
        let out = match split_pipe_branch(&self.config, branch_id, segments, link_params) {
            Ok(o) => o,
            Err(e) => {
                self.notice = format!("Cannot split branch: {}", e.0);
                return None;
            }
        };
        self.commit_edited(out.config, true);
        let counts = counts_of(&out.created);
        self.canvas_selection = out
            .created
            .nodes
            .iter()
            .chain(&out.created.solid_nodes)
            .map(NodeId::from)
            .collect();
        self.notice = format!(
            "Split {branch_id} into {segments} segments: {}",
            format_repeat_counts(&counts)
        );
        Some(counts)
    }

    /// Delete the current selection (canvas Delete / Backspace): a multi
    /// selection removes every member in ONE undo step.
    pub fn delete_selection(&mut self) -> bool {
        let sel = self.selection.clone();
        let canvas: Vec<NodeId> = self.canvas_selection.clone();
        let mut node_ids: Vec<String> = Vec::new();
        let mut branch_ids: Vec<String> = Vec::new();
        let mut conductor_ids: Vec<String> = Vec::new();
        let mut interface_ids: Vec<String> = Vec::new();
        let mut shaft_ids: Vec<String> = Vec::new();
        let mut tank_ids: Vec<String> = Vec::new();
        let mut note_ids: Vec<String> = Vec::new();
        let mut group_ids: Vec<String> = Vec::new();
        match &sel {
            Selection::None => {}
            Selection::Node(id) | Selection::SolidNode(id) => node_ids.push(id.to_string()),
            Selection::Branch(id) => branch_ids.push(id.to_string()),
            Selection::Conductor(id) => conductor_ids.push(id.to_string()),
            Selection::Interface(id) => interface_ids.push(id.to_string()),
            Selection::Shaft(id) => shaft_ids.push(id.clone()),
            Selection::Tank(id) => tank_ids.push(id.to_string()),
            Selection::Note(id) => note_ids.push(id.clone()),
            Selection::Group(id) => group_ids.push(id.clone()),
            Selection::Multi(items) => {
                use crate::state::selection::MultiItem as M;
                for item in items {
                    match item {
                        M::Node(id) | M::SolidNode(id) => node_ids.push(id.to_string()),
                        M::Branch(id) => branch_ids.push(id.to_string()),
                        M::Conductor(id) => conductor_ids.push(id.to_string()),
                        M::Interface(id) => interface_ids.push(id.to_string()),
                    }
                }
            }
        }
        for id in canvas {
            if !node_ids.iter().any(|n| *n == id) {
                node_ids.push(id.into_string());
            }
        }
        if node_ids.is_empty()
            && branch_ids.is_empty()
            && conductor_ids.is_empty()
            && interface_ids.is_empty()
            && shaft_ids.is_empty()
            && tank_ids.is_empty()
            && note_ids.is_empty()
            && group_ids.is_empty()
        {
            return false;
        }
        let changed = self.edit_deleting(
            &node_ids,
            &branch_ids,
            &conductor_ids,
            &interface_ids,
            &shaft_ids,
            &tank_ids,
            &note_ids,
            &group_ids,
        );
        for g in &group_ids {
            self.close_group_tab(g);
        }
        changed
    }

    fn edit_deleting(
        &mut self,
        nodes: &[String],
        branches: &[String],
        conductors: &[String],
        interfaces: &[String],
        shafts: &[String],
        tanks: &[String],
        notes: &[String],
        groups: &[String],
    ) -> bool {
        self.edit(|c: &mut NetworkConfig| {
            c.nodes.retain(|n| !nodes.iter().any(|v| *v == n.id));
            if let Some(s) = c.solid_nodes.as_mut() {
                s.retain(|n| !nodes.iter().any(|v| *v == n.id));
            }
            c.branches.retain(|b| {
                !branches.iter().any(|v| *v == b.id)
                    && !nodes.iter().any(|v| *v == b.from)
                    && !nodes.iter().any(|v| *v == b.to)
            });
            if let Some(k) = c.conductors.as_mut() {
                k.retain(|k| {
                    !conductors.iter().any(|v| *v == k.id)
                        && !nodes.iter().any(|v| *v == k.from)
                        && !nodes.iter().any(|v| *v == k.to)
                });
            }
            if let Some(i) = c.interfaces.as_mut() {
                i.retain(|i| {
                    !interfaces.iter().any(|v| *v == i.id)
                        && !nodes.iter().any(|v| *v == i.from)
                        && !nodes.iter().any(|v| *v == i.to)
                });
            }
            if let Some(s) = c.shafts.as_mut() {
                s.retain(|s| !shafts.contains(&s.id));
                if s.is_empty() {
                    c.shafts = None;
                }
            }
            prune_shafts(c);
            prune_hx_partners(c);
            if let Some(t) = c.tanks.as_mut() {
                t.retain(|t| !tanks.iter().any(|v| *v == t.id));
            }
            prune_tanks(c);
            if let Some(j) = c.junctions.as_mut() {
                j.retain(|j| !nodes.iter().any(|v| *v == j.node));
                if j.is_empty() {
                    c.junctions = None;
                }
            }
            if let Some(n) = c.notes.as_mut() {
                n.retain(|n| !notes.contains(&n.id));
            }
            for gid in groups {
                if let Some(g) = c.groups.as_mut() {
                    g.retain(|g| &g.id != gid);
                }
                for n in c
                    .nodes
                    .iter_mut()
                    .filter(|n| n.group.as_deref() == Some(gid))
                {
                    n.group = None;
                }
                for n in c
                    .solid_nodes
                    .iter_mut()
                    .flatten()
                    .filter(|n| n.group.as_deref() == Some(gid))
                {
                    n.group = None;
                }
                for n in c
                    .notes
                    .iter_mut()
                    .flatten()
                    .filter(|n| n.group.as_deref() == Some(gid))
                {
                    n.group = None;
                }
            }
        })
    }
}

fn counts_of(c: &CreatedIds) -> RepeatCounts {
    RepeatCounts {
        nodes: c.nodes.len(),
        solid_nodes: c.solid_nodes.len(),
        branches: c.branches.len(),
        conductors: c.conductors.len(),
    }
}
