//! Entity edits, undo/redo and save bookkeeping.
//!
//! Every action takes a closure over the typed entity instead of a partial
//! "patch" object.  The closure runs on a clone of the resolved config; if it
//! changed nothing no undo entry is burned (a keystroke that re-commits an
//! identical value must not cost an undo slot), otherwise exactly one history
//! entry is pushed and the result is committed.

use openflume_core::schema::{
    Branch, Conductor, FluidNode, FluidSpec, Group, Interface, JunctionConfig, NetworkConfig, Note,
    ShaftConfig, SolidNode, SpeciesConfig, Tank, UserComponentLibraryEntry,
};

use std::sync::Arc;

use super::{SaveSnapshot, Store, resolve_active};
use crate::state::hx_ui::prune_hx_partners;
use crate::state::selection::{MultiItem, Selection};
use crate::state::shaft_ui::prune_shafts;
use crate::state::tank_ui::prune_tanks;

impl Store {
    /// The edit primitive: apply `f` to a clone of the resolved config and, if
    /// anything changed, push one undo entry and commit.  Returns whether a
    /// commit happened.
    pub fn edit(&mut self, f: impl FnOnce(&mut NetworkConfig)) -> bool {
        self.edit_with(true, f)
    }

    /// Like [`edit`](Self::edit) but the displayed result stays valid
    /// (`stale: false`): notes and reordering cannot change a solver answer.
    pub fn edit_without_staling(&mut self, f: impl FnOnce(&mut NetworkConfig)) -> bool {
        self.edit_with(false, f)
    }

    fn edit_with(&mut self, stale: bool, f: impl FnOnce(&mut NetworkConfig)) -> bool {
        let mut cfg = NetworkConfig::clone(&self.config);
        f(&mut cfg);
        self.commit_edited(cfg, stale)
    }

    /// Commit an already-edited clone of the resolved config as one undo step
    /// (no-op when equal to the current config).
    pub(super) fn commit_edited(&mut self, cfg: NetworkConfig, stale: bool) -> bool {
        if cfg == *self.config {
            return false;
        }
        let snapshot = (self.base.clone(), self.active_variant.clone());
        if !self.commit_config(cfg, stale) {
            return false;
        }
        // History is recorded only after the commit succeeded, so a refused
        // edit leaves the stacks untouched.
        self.past.push(super::HistoryEntry {
            base: snapshot.0,
            active_variant: snapshot.1,
        });
        if self.past.len() > super::HISTORY_CAP {
            self.past.remove(0);
        }
        self.future.clear();
        self.reconcile_selection();
        true
    }

    /// Drop selection of entities that no longer exist (a multi keeps its
    /// surviving members).
    pub(super) fn reconcile_selection(&mut self) {
        let sel = match &self.selection {
            Selection::Multi(items) => {
                let kept: Vec<MultiItem> = items
                    .iter()
                    .filter(|i| i.as_selection().exists_in(&self.config))
                    .cloned()
                    .collect();
                if kept.is_empty() {
                    Selection::None
                } else {
                    Selection::Multi(kept)
                }
            }
            other if other.exists_in(&self.config) => other.clone(),
            _ => Selection::None,
        };
        self.selection = sel;
        let nodes: std::collections::HashSet<&str> = self
            .config
            .nodes
            .iter()
            .map(|n| n.id.as_str())
            .chain(
                self.config
                    .solid_nodes
                    .iter()
                    .flatten()
                    .map(|n| n.id.as_str()),
            )
            .collect();
        self.canvas_selection
            .retain(|id| nodes.contains(id.as_str()));
    }

    // ── undo / redo ─────────────────────────────────────────────────────

    pub fn undo(&mut self) {
        let Some(prev) = self.past.pop() else { return };
        self.future.insert(
            0,
            super::HistoryEntry {
                base: self.base.clone(),
                active_variant: self.active_variant.clone(),
            },
        );
        self.future.truncate(super::HISTORY_CAP);
        self.restore(prev);
    }

    pub fn redo(&mut self) {
        if self.future.is_empty() {
            return;
        }
        let next = self.future.remove(0);
        self.past.push(super::HistoryEntry {
            base: self.base.clone(),
            active_variant: self.active_variant.clone(),
        });
        if self.past.len() > super::HISTORY_CAP {
            self.past.remove(0);
        }
        self.restore(next);
    }

    fn restore(&mut self, entry: super::HistoryEntry) {
        // A history entry always names a variant of its own file; fall back to
        // Base rather than panic if that ever fails to hold.
        let (active, config) = match resolve_active(&entry.base, entry.active_variant.as_deref()) {
            Ok(config) => (entry.active_variant, config),
            Err(_) => (
                None,
                resolve_active(&entry.base, None).expect("Base always resolves"),
            ),
        };
        self.base = entry.base;
        self.active_variant = active;
        self.config = Arc::new(config);
        self.selection = Selection::None;
        self.canvas_selection.clear();
        self.result_stale = true;
        self.dirty = true;
        self.revision += 1;
        self.sync_text();
        self.autosave();
    }

    // ── save bookkeeping ────────────────────────────────────────────────

    /// Take when a save STARTS; pass to [`mark_saved`](Self::mark_saved) when it
    /// completes.
    pub fn save_snapshot(&self) -> SaveSnapshot {
        SaveSnapshot(self.revision)
    }

    /// Clear the dirty flag only if the model is unchanged since the save
    /// snapshot (an edit made while the save dialog was open stays unsaved).
    pub fn mark_saved(&mut self, snapshot: SaveSnapshot) {
        if snapshot.0 == self.revision {
            self.dirty = false;
        }
    }

    /// Unconditionally clean (a fresh load).
    pub fn mark_clean(&mut self) {
        self.dirty = false;
    }

    // ── document-level edits ────────────────────────────────────────────

    /// Rename the network.  `meta` always edits the file, even while a variant
    /// is active.
    pub fn update_meta_name(&mut self, name: &str) -> bool {
        if self.config.meta.name == name {
            return false;
        }
        self.edit(|c| c.meta.name = name.to_string())
    }

    pub fn update_settings(
        &mut self,
        f: impl FnOnce(&mut openflume_core::schema::Settings),
    ) -> bool {
        self.edit(|c| f(&mut c.settings))
    }

    pub fn update_fluid(&mut self, f: impl FnOnce(&mut FluidSpec)) -> bool {
        self.edit(|c| f(&mut c.fluid))
    }

    /// Replace `config.species`.  `None` (or an empty roster) removes the block
    /// and every node `massFractions` entry that named a removed species.
    pub fn update_species(&mut self, species: Option<SpeciesConfig>) -> bool {
        self.edit(|cfg| {
            let species = species.filter(|s| !s.names.is_empty());
            let known: Option<std::collections::HashSet<String>> =
                species.as_ref().map(|s| s.names.iter().cloned().collect());
            cfg.species = species;
            for node in &mut cfg.nodes {
                let Some(fractions) = node.mass_fractions.as_mut() else {
                    continue;
                };
                match &known {
                    Some(k) => fractions.retain(|name, _| k.contains(name)),
                    None => fractions.clear(),
                }
                if fractions.is_empty() {
                    node.mass_fractions = None;
                }
            }
        })
    }

    /// Create or replace the named fluid `name` (multi-fluid networks).
    pub fn set_named_fluid(&mut self, name: &str, fluid: FluidSpec) -> bool {
        let name = name.trim();
        if name.is_empty() {
            return false;
        }
        self.edit(|cfg| {
            cfg.fluids
                .get_or_insert_with(Default::default)
                .insert(name.to_string(), fluid);
        })
    }

    /// Rename a named fluid and retarget every node reference in the same
    /// undoable edit.  No-op when the source is missing or the target name is
    /// empty / already taken.
    pub fn rename_named_fluid(&mut self, name: &str, next_name: &str) -> bool {
        let (src, dest) = (name.trim(), next_name.trim());
        if src.is_empty() || dest.is_empty() || src == dest {
            return false;
        }
        let fluids = self.config.fluids.as_ref();
        if !fluids.is_some_and(|f| f.contains_key(src) && !f.contains_key(dest)) {
            return false;
        }
        self.edit(|cfg| {
            if let Some(fluids) = cfg.fluids.take() {
                // Keep the roster order: the renamed entry stays in place.
                cfg.fluids = Some(
                    fluids
                        .into_iter()
                        .map(|(k, v)| {
                            if k == src {
                                (dest.to_string(), v)
                            } else {
                                (k, v)
                            }
                        })
                        .collect(),
                );
            }
            for n in &mut cfg.nodes {
                if n.fluid.as_deref() == Some(src) {
                    n.fluid = Some(dest.to_string());
                }
            }
        })
    }

    /// Delete a named fluid; nodes using it fall back to the default fluid.
    /// Deleting the last entry removes the `fluids` map entirely.
    pub fn remove_named_fluid(&mut self, name: &str) -> bool {
        let key = name.trim();
        if !self
            .config
            .fluids
            .as_ref()
            .is_some_and(|f| f.contains_key(key))
        {
            return false;
        }
        self.edit(|cfg| {
            if let Some(f) = cfg.fluids.as_mut() {
                f.shift_remove(key);
                if f.is_empty() {
                    cfg.fluids = None;
                }
            }
            for n in &mut cfg.nodes {
                if n.fluid.as_deref() == Some(key) {
                    n.fluid = None;
                }
            }
        })
    }

    // ── fluid nodes ─────────────────────────────────────────────────────

    pub fn add_node(&mut self, node: FluidNode) -> bool {
        self.edit(|c| c.nodes.push(node))
    }

    pub fn update_node(&mut self, id: &str, f: impl FnOnce(&mut FluidNode)) -> bool {
        self.edit(|c| {
            if let Some(n) = c.nodes.iter_mut().find(|n| n.id == id) {
                f(n);
            }
        })
    }

    /// Removing a node cascades to the branches, conductors, interfaces (and
    /// reacting junction) that touch it, to the shaft membership of those
    /// branches and to the tank it is a zone of.
    pub fn remove_node(&mut self, id: &str) -> bool {
        if !self.config.nodes.iter().any(|n| n.id == id) {
            return false;
        }
        self.edit(|c| {
            c.nodes.retain(|n| n.id != id);
            c.branches.retain(|b| b.from != id && b.to != id);
            if let Some(conductors) = c.conductors.as_mut() {
                conductors.retain(|k| k.from != id && k.to != id);
            }
            if let Some(interfaces) = c.interfaces.as_mut() {
                interfaces.retain(|i| i.from != id && i.to != id);
            }
            if let Some(junctions) = c.junctions.as_mut() {
                junctions.retain(|j| j.node != id);
                if junctions.is_empty() {
                    c.junctions = None;
                }
            }
            prune_shafts(c);
            prune_hx_partners(c);
            prune_tanks(c);
        })
    }

    /// Create or replace the reacting junction attached to `junction.node`
    /// (one per node).
    pub fn upsert_junction(&mut self, junction: JunctionConfig) -> bool {
        if !self.config.nodes.iter().any(|n| n.id == junction.node) {
            return false;
        }
        self.edit(|c| {
            let list = c.junctions.get_or_insert_with(Vec::new);
            match list.iter().position(|j| j.node == junction.node) {
                Some(i) => list[i] = junction,
                None => list.push(junction),
            }
        })
    }

    pub fn remove_junction(&mut self, node_id: &str) -> bool {
        if !self
            .config
            .junctions
            .iter()
            .flatten()
            .any(|j| j.node == node_id)
        {
            return false;
        }
        self.edit(|c| {
            if let Some(list) = c.junctions.as_mut() {
                list.retain(|j| j.node != node_id);
                if list.is_empty() {
                    c.junctions = None;
                }
            }
        })
    }

    // ── branches ────────────────────────────────────────────────────────

    /// Add a branch; `library_entry` embeds a user component alongside it.
    pub fn add_branch(
        &mut self,
        branch: Branch,
        library_entry: Option<(String, UserComponentLibraryEntry)>,
    ) -> bool {
        self.edit(|c| {
            if let Some((key, entry)) = library_entry {
                c.component_library
                    .get_or_insert_with(Default::default)
                    .insert(key, entry);
            }
            c.branches.push(branch);
        })
    }

    pub fn update_branch(&mut self, id: &str, f: impl FnOnce(&mut Branch)) -> bool {
        self.edit(|c| {
            if let Some(b) = c.branches.iter_mut().find(|b| b.id == id) {
                f(b);
            }
        })
    }

    /// Removing a branch takes it off its shaft (and removes a shaft left
    /// without members).
    pub fn remove_branch(&mut self, id: &str) -> bool {
        self.edit(|c| {
            c.branches.retain(|b| b.id != id);
            prune_shafts(c);
            prune_hx_partners(c);
        })
    }

    // ── solid nodes and conductors ──────────────────────────────────────

    pub fn add_solid_node(&mut self, node: SolidNode) -> bool {
        self.edit(|c| c.solid_nodes.get_or_insert_with(Vec::new).push(node))
    }

    pub fn update_solid_node(&mut self, id: &str, f: impl FnOnce(&mut SolidNode)) -> bool {
        self.edit(|c| {
            if let Some(n) = c.solid_nodes.iter_mut().flatten().find(|n| n.id == id) {
                f(n);
            }
        })
    }

    /// Removing a solid node cascades to its conductors and to the tank
    /// wall bands it is the solid of.
    pub fn remove_solid_node(&mut self, id: &str) -> bool {
        if !self.config.solid_nodes.iter().flatten().any(|n| n.id == id) {
            return false;
        }
        self.edit(|c| {
            if let Some(s) = c.solid_nodes.as_mut() {
                s.retain(|n| n.id != id);
            }
            if let Some(k) = c.conductors.as_mut() {
                k.retain(|k| k.from != id && k.to != id);
            }
            prune_tanks(c);
        })
    }

    pub fn add_conductor(&mut self, conductor: Conductor) -> bool {
        self.edit(|c| c.conductors.get_or_insert_with(Vec::new).push(conductor))
    }

    pub fn update_conductor(&mut self, id: &str, f: impl FnOnce(&mut Conductor)) -> bool {
        self.edit(|c| {
            if let Some(k) = c.conductors.iter_mut().flatten().find(|k| k.id == id) {
                f(k);
            }
        })
    }

    /// Removing a conductor clears it from a tank wall band that names it.
    pub fn remove_conductor(&mut self, id: &str) -> bool {
        self.edit(|c| {
            if let Some(k) = c.conductors.as_mut() {
                k.retain(|k| k.id != id);
            }
            prune_tanks(c);
        })
    }

    // ── interfaces ──────────────────────────────────────────────────────

    pub fn add_interface(&mut self, interface: Interface) -> bool {
        self.edit(|c| c.interfaces.get_or_insert_with(Vec::new).push(interface))
    }

    pub fn update_interface(&mut self, id: &str, f: impl FnOnce(&mut Interface)) -> bool {
        self.edit(|c| {
            if let Some(i) = c.interfaces.iter_mut().flatten().find(|i| i.id == id) {
                f(i);
            }
        })
    }

    pub fn remove_interface(&mut self, id: &str) -> bool {
        self.edit(|c| {
            if let Some(i) = c.interfaces.as_mut() {
                i.retain(|i| i.id != id);
            }
        })
    }

    // ── shafts ──────────────────────────────────────────────────────────

    pub fn add_shaft(&mut self, shaft: ShaftConfig) -> bool {
        self.edit(|c| c.shafts.get_or_insert_with(Vec::new).push(shaft))
    }

    pub fn update_shaft(&mut self, id: &str, f: impl FnOnce(&mut ShaftConfig)) -> bool {
        self.edit(|c| {
            if let Some(s) = c.shafts.iter_mut().flatten().find(|s| s.id == id) {
                f(s);
            }
        })
    }

    /// Remove a shaft; its machines stay, at their own speed fields.
    pub fn remove_shaft(&mut self, id: &str) -> bool {
        self.edit(|c| {
            if let Some(s) = c.shafts.as_mut() {
                s.retain(|s| s.id != id);
                if s.is_empty() {
                    c.shafts = None;
                }
            }
        })
    }

    // ── tanks ───────────────────────────────────────────────────────────

    pub fn add_tank(&mut self, tank: Tank) -> bool {
        self.edit(|c| c.tanks.get_or_insert_with(Vec::new).push(tank))
    }

    pub fn update_tank(&mut self, id: &str, f: impl FnOnce(&mut Tank)) -> bool {
        self.edit(|c| {
            if let Some(t) = c.tanks.iter_mut().flatten().find(|t| t.id == id) {
                f(t);
            }
        })
    }

    /// Remove a tank record; its two zones stay as ordinary internal nodes.
    pub fn remove_tank(&mut self, id: &str) -> bool {
        self.edit(|c| {
            if let Some(t) = c.tanks.as_mut() {
                t.retain(|t| t.id != id);
                if t.is_empty() {
                    c.tanks = None;
                }
            }
        })
    }

    // ── notes (annotations: never stale a displayed result) ─────────────

    pub fn add_note(&mut self, note: Note) -> bool {
        self.edit_without_staling(|c| c.notes.get_or_insert_with(Vec::new).push(note))
    }

    pub fn update_note(&mut self, id: &str, f: impl FnOnce(&mut Note)) -> bool {
        self.edit_without_staling(|c| {
            if let Some(n) = c.notes.iter_mut().flatten().find(|n| n.id == id) {
                f(n);
            }
        })
    }

    pub fn remove_note(&mut self, id: &str) -> bool {
        self.edit_without_staling(|c| {
            if let Some(n) = c.notes.as_mut() {
                n.retain(|n| n.id != id);
            }
        })
    }

    // ── groups ──────────────────────────────────────────────────────────

    pub fn update_group(&mut self, id: &str, f: impl FnOnce(&mut Group)) -> bool {
        self.edit(|c| {
            if let Some(g) = c.groups.iter_mut().flatten().find(|g| g.id == id) {
                f(g);
            }
        })
    }
}
