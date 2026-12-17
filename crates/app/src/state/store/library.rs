//! The component library as the store sees it: the current snapshot, the armed
//! library tool, and the actions that embed a library component into the model
//! (port of the library parts of `store.ts`).

use openflume_core::schema::{Branch, BranchComponent, Param};

use super::Store;
use crate::state::component_library::{
    ComponentLibrary, ResolvedTool, component_instance_defaults, declared_defaults,
    resolve_branch_tool,
};
use crate::state::connection_rules::fluid_branch_endpoint_error;
use crate::state::ids::create_id;
use crate::state::selection::Selection;

impl Store {
    pub fn library(&self) -> &ComponentLibrary {
        &self.library
    }

    /// Publish a new library snapshot.  An armed library tool whose component
    /// vanished is disarmed synchronously, so no stale tool can create a branch.
    pub fn set_library(&mut self, library: ComponentLibrary) {
        self.library = library;
        if matches!(
            resolve_branch_tool(self.view.branch_tool.as_deref(), &self.library.components),
            ResolvedTool::StaleLocal(_)
        ) {
            self.view.branch_tool = None;
            self.view.pending_source_node_id = None;
        }
    }

    /// Embed (or re-embed) the library's copy of `key` into the model and reset
    /// every branch that uses it to the library's declared parameters, keeping
    /// the values the branch already had.  One undo step.  This is the explicit
    /// "update from local library" path: embedded source is never replaced
    /// silently.  Returns false when `key` is not in the library.
    pub fn update_embedded_component_from_local(&mut self, key: &str) -> bool {
        let Some(local) = self.library.find(key).cloned() else {
            return false;
        };
        self.edit(|c| {
            c.component_library
                .get_or_insert_with(Default::default)
                .insert(key.to_string(), local.library_entry());
            for branch in &mut c.branches {
                if let BranchComponent::UserComponent {
                    component, params, ..
                } = &mut branch.component
                    && component == key
                {
                    *params = Some(declared_defaults(&local.metadata, params.as_ref()));
                }
            }
        })
    }

    /// Point a branch at library component `key` (the inspector's "Local
    /// Component" select): keeps the area and any same-named parameter values,
    /// and embeds the source, as one undo step.
    pub fn use_local_component(&mut self, branch_id: &str, key: &str) -> bool {
        let Some(local) = self.library.find(key).cloned() else {
            return false;
        };
        self.edit(|c| {
            c.component_library
                .get_or_insert_with(Default::default)
                .insert(key.to_string(), local.library_entry());
            if let Some(b) = c.branches.iter_mut().find(|b| b.id == branch_id) {
                let (area, current) = match &b.component {
                    BranchComponent::UserComponent { area, params, .. } => {
                        (area.clone(), params.clone())
                    }
                    _ => (None, None),
                };
                b.component = BranchComponent::UserComponent {
                    component: key.to_string(),
                    params: Some(declared_defaults(&local.metadata, current.as_ref())),
                    area: area.or(Some(Param::Value(0.001))),
                };
            }
        })
    }

    /// Create a branch from an armed tool id: a built-in component type or a
    /// library tool (`userComponent:<key>`).  A library component is embedded
    /// with the branch in one undo step.
    pub fn connect_branch_with_tool(
        &mut self,
        from: &str,
        to: &str,
        tool: &str,
    ) -> Result<openflume_core::schema::BranchId, String> {
        let resolved = resolve_branch_tool(Some(tool), &self.library.components);
        let local = match resolved {
            ResolvedTool::Local(l) => l.clone(),
            ResolvedTool::StaleLocal(key) => {
                return Err(format!(
                    "Local component \"{}\" is no longer available; refresh the library and select it again",
                    key.as_deref().unwrap_or("unknown")
                ));
            }
            ResolvedTool::Builtin(t) => {
                let t = t.to_string();
                return self.connect_branch(from, to, &t);
            }
            ResolvedTool::None => return self.connect_branch(from, to, "pipe"),
        };
        if let Some(err) = fluid_branch_endpoint_error(&self.config, from, to) {
            return Err(err.to_string());
        }
        let taken = self
            .config
            .branches
            .iter()
            .map(|b| b.id.to_string())
            .collect();
        let id = create_id("b", &taken);
        let component = component_instance_defaults(&local);
        self.add_branch(
            Branch {
                id: id.as_str().into(),
                label: None,
                from: from.into(),
                to: to.into(),
                initial_mdot: None,
                component,
            },
            Some((local.key.clone(), local.library_entry())),
        );
        let id = openflume_core::schema::BranchId::from(id);
        self.set_selection(Selection::Branch(id.clone()));
        Ok(id)
    }
}
