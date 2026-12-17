//! Simulation variants: sparse patches over the base network (see
//! `openflume_core::variants`).  The file body is the implicit Base variant;
//! creating, renaming, duplicating and deleting variants are undoable file
//! edits, switching is not (it changes the view of the file, not the file).

use std::collections::HashSet;

use openflume_core::schema::{NetworkConfig, VariantSpec};
use openflume_core::variants::{apply_variant, diff_variant};

use super::{Store, resolve_active};
use crate::state::ids::create_id;

impl Store {
    pub fn variants(&self) -> &[VariantSpec] {
        self.base.variants.as_deref().unwrap_or(&[])
    }

    pub fn variant(&self, id: &str) -> Option<&VariantSpec> {
        self.variants().iter().find(|v| v.id == id)
    }

    fn next_variant_id(&self) -> String {
        let taken: HashSet<String> = self.variants().iter().map(|v| v.id.clone()).collect();
        create_id("VAR", &taken)
    }

    /// Install a new file body (already derived by the caller) as one undo step.
    fn commit_file(&mut self, next: NetworkConfig, active: Option<String>) {
        self.push_history();
        self.base = std::sync::Arc::new(next);
        self.active_variant = active;
        self.config = std::sync::Arc::new(
            resolve_active(&self.base, self.active_variant.as_deref())
                .or_else(|_| {
                    self.active_variant = None;
                    resolve_active(&self.base, None)
                })
                .expect("Base always resolves"),
        );
        self.dirty = true;
        self.revision += 1;
        self.sync_text();
        self.autosave();
    }

    /// Switch which variant `config` resolves to.  Unknown ids and the current
    /// variant are no-ops.  The selection is kept if it still exists and the
    /// canvas refits (`config_epoch`).
    pub fn set_active_variant(&mut self, id: Option<&str>) {
        if id == self.active_variant.as_deref() {
            return;
        }
        if let Some(id) = id
            && self.variant(id).is_none()
        {
            return;
        }
        let Ok(config) = resolve_active(&self.base, id) else {
            return;
        };
        self.active_variant = id.map(str::to_string);
        self.config = std::sync::Arc::new(config);
        // The displayed result belongs to whichever variant produced it.
        self.clear_displayed_result();
        if !self.selection.exists_in(&self.config) {
            self.selection = crate::state::selection::Selection::None;
        }
        self.reconcile_selection();
        self.config_epoch += 1;
        self.revision += 1;
    }

    /// New variant seeded from what is on screen: creating one while another is
    /// active branches from that variant, not from Base.  Activates it.
    pub fn create_variant(&mut self, name: &str) -> String {
        let config = self.config.clone();
        self.create_variant_from(name, &config)
    }

    /// New variant whose patch is the difference between the base network and
    /// `config`.  Activates it.
    pub fn create_variant_from(&mut self, name: &str, config: &NetworkConfig) -> String {
        let id = self.next_variant_id();
        let patch = apply_variant(&self.base, None)
            .ok()
            .and_then(|base_only| diff_variant(&base_only, config));
        let mut next = NetworkConfig::clone(&self.base);
        next.variants
            .get_or_insert_with(Vec::new)
            .push(VariantSpec {
                id: id.clone(),
                name: name.to_string(),
                patch,
            });
        self.commit_file(next, Some(id.clone()));
        self.clear_displayed_result();
        id
    }

    /// Trimmed; empty or unchanged names are ignored.
    pub fn rename_variant(&mut self, id: &str, name: &str) -> bool {
        let trimmed = name.trim();
        let Some(existing) = self.variant(id) else {
            return false;
        };
        if trimmed.is_empty() || trimmed == existing.name {
            return false;
        }
        let mut next = NetworkConfig::clone(&self.base);
        for v in next.variants.iter_mut().flatten() {
            if v.id == id {
                v.name = trimmed.to_string();
            }
        }
        let active = self.active_variant.clone();
        self.commit_file(next, active);
        true
    }

    /// Copy an existing variant (Base when `id` is `None`); the copy is named
    /// `<name> copy` and activated.
    pub fn duplicate_variant(&mut self, id: Option<&str>) -> String {
        let source = id.and_then(|id| self.variant(id)).cloned();
        let new_id = self.next_variant_id();
        let mut next = NetworkConfig::clone(&self.base);
        next.variants
            .get_or_insert_with(Vec::new)
            .push(VariantSpec {
                id: new_id.clone(),
                name: format!(
                    "{} copy",
                    source.as_ref().map_or("Base", |s| s.name.as_str())
                ),
                patch: source.and_then(|s| s.patch),
            });
        self.commit_file(next, Some(new_id.clone()));
        self.clear_displayed_result();
        new_id
    }

    /// Delete a variant; if it was active, fall back to Base.
    pub fn delete_variant(&mut self, id: &str) -> bool {
        if self.variant(id).is_none() {
            return false;
        }
        let mut next = NetworkConfig::clone(&self.base);
        if let Some(list) = next.variants.as_mut() {
            list.retain(|v| v.id != id);
            if list.is_empty() {
                next.variants = None;
            }
        }
        let was_active = self.active_variant.as_deref() == Some(id);
        let active = if was_active {
            None
        } else {
            self.active_variant.clone()
        };
        self.commit_file(next, active);
        self.drop_runs_of_variant(id, was_active);
        if was_active {
            self.result_stale = false;
        }
        self.reconcile_selection();
        true
    }
}
