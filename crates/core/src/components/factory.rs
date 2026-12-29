//! Branch-component factory.
//!
//! Responsibilities, all in ONE place:
//!
//! 1. CENTRAL library preflight: every `userComponent` branch references a
//!    `componentLibrary` entry; all referenced entries are resolved up front
//!    so a missing/typo'd reference fails loudly BEFORE any branch is
//!    constructed (validation reports the same error earlier; this is the
//!    solver-side guard).
//! 2. PER-BRANCH instantiation: the definition backing each `userComponent`
//!    branch is compiled FRESH for that branch, so independent branches never
//!    share a compiled definition (see the purity contract on
//!    [`UserDefinedComponent`](super::UserDefinedComponent)).
//! 3. Construction itself is the exhaustive match in
//!    `registry::construct_branch_component`.

use super::BranchComponent;
use super::registry::{ConstructEnv, construct_branch_component};
use crate::closure_params::ResolvedClosureParams;
use crate::schema::{
    self, BranchId, ComponentSourceFormat, NetworkConfig, NodeId, ResolvedNetworkConfig,
    UserComponentLibraryEntry,
};
use crate::usercode::sandbox::{
    UserCodeError, UserComponentDefinition, compile_inline_pressure_drop, compile_user_component,
};

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum FactoryError {
    #[error("Branch {branch}: unknown componentLibrary entry \"{component}\"")]
    UnknownLibraryEntry { branch: BranchId, component: String },
    #[error(transparent)]
    UserCode(#[from] UserCodeError),
}

pub struct BuiltBranch {
    pub id: BranchId,
    pub from: NodeId,
    pub to: NodeId,
    pub component: Box<dyn BranchComponent>,
    pub inertia: Option<bool>,
    pub draw: schema::BranchDraw,
}

impl std::fmt::Debug for BuiltBranch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BuiltBranch")
            .field("id", &self.id)
            .field("from", &self.from)
            .field("to", &self.to)
            .field("component", &self.component.type_name())
            .field("inertia", &self.inertia)
            .field("draw", &self.draw)
            .finish()
    }
}

fn library_entry<'a>(
    config: &'a NetworkConfig,
    name: &str,
) -> Option<&'a UserComponentLibraryEntry> {
    config.component_library.as_ref()?.get(name)
}

/// Central preflight: verify that every `userComponent` branch references an
/// existing `componentLibrary` entry, BEFORE any branch (or user code) is
/// instantiated.  Fails on the first missing reference, naming the branch.
fn preflight_library_references(config: &NetworkConfig) -> Result<(), FactoryError> {
    for b in &config.branches {
        if let schema::BranchComponent::UserComponent { component, .. } = &b.component
            && library_entry(config, component).is_none()
        {
            return Err(FactoryError::UnknownLibraryEntry {
                branch: b.id.clone(),
                component: component.clone(),
            });
        }
    }
    Ok(())
}

/// Compile a FRESH definition for ONE branch from the `name` library entry.
fn instantiate_user_definition(
    config: &NetworkConfig,
    name: &str,
) -> Result<UserComponentDefinition, UserCodeError> {
    // Presence was verified by `preflight_library_references`.
    let entry = library_entry(config, name).ok_or_else(|| {
        UserCodeError::new(
            name,
            crate::usercode::sandbox::UserCodePhase::Define,
            "unknown componentLibrary entry",
        )
    })?;
    let source_id = format!("componentLibrary/{name}");
    match entry.format {
        Some(ComponentSourceFormat::Inline) => {
            let inline = compile_inline_pressure_drop(&entry.code, &source_id)?;
            Ok(UserComponentDefinition::from_inline(name, inline))
        }
        _ => compile_user_component(&entry.code, &source_id),
    }
}

/// Instantiate the `BranchComponent` for every configured branch (in order).
pub fn build_branch_components(
    config: &ResolvedNetworkConfig,
    closure_params: &ResolvedClosureParams,
) -> Result<Vec<BuiltBranch>, FactoryError> {
    let config: &NetworkConfig = config;
    preflight_library_references(config)?;

    let user_definition = |name: &str| instantiate_user_definition(config, name);
    let mut out = Vec::with_capacity(config.branches.len());
    for b in &config.branches {
        let env = ConstructEnv::new(b.id.as_str(), closure_params, &user_definition);
        let built = construct_branch_component(&b.component, &env)?;
        out.push(BuiltBranch {
            id: b.id.clone(),
            from: b.from.clone(),
            to: b.to.clone(),
            component: built.component,
            inertia: built.inertia,
            draw: b.draw.unwrap_or_default(),
        });
    }
    Ok(out)
}
