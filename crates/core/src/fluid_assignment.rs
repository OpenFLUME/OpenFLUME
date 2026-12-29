//! `FluidAssignment` answers "which fluid serves node/branch X".
//!
//! v1 (no `maps`) is SINGLE-FLUID-BACKED: the whole network shares the one
//! fluid built from `config.fluid`, so both lookups return that same instance
//! (identity — `assignment.branch(id)` and `assignment.node(id)` are the same
//! `&M` as [`FluidAssignment::default_fluid`]).
//!
//! v2 (with `maps`) resolves per-node named fluids from `config.fluids`.
//! Branches inherit the fluid of their `from` node; validation requires the
//! `to` node to match, so the two ends never disagree.
//!
//! Unknown ids fail loudly (a lookup with an id outside the network is a
//! solver bug, not physics).
//!
//! # The model type is a parameter
//!
//! This module is generic over the model type `M` (the solver instantiates it
//! with its shared fluid-model handle, e.g. `Arc<dyn FluidModel>`), so it
//! depends only on the schema. The spec-resolution helpers below
//! ([`resolve_fluid_spec`], [`each_fluid_spec`], …) work purely on
//! `schema::FluidSpec`.

use std::collections::{HashMap, HashSet};

use crate::fluids::PropertyBackend;
use crate::schema::{
    BranchId, FluidModelKind, FluidNode, FluidParamValue, FluidSpec, NetworkConfig, NodeId,
};

/// A lookup used an id outside the network.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FluidAssignmentError {
    #[error("FluidAssignment: unknown node \"{0}\"")]
    UnknownNode(NodeId),
    #[error("FluidAssignment: unknown branch \"{0}\"")]
    UnknownBranch(BranchId),
}

/// Optional per-node / per-branch maps for multi-fluid networks.
#[derive(Debug, Clone)]
pub struct FluidAssignmentMaps<M> {
    /// Named fluid models keyed by `config.fluids` name.
    pub named: HashMap<String, M>,
    /// nodeId → named fluid key (absent → default).
    pub node_fluid: HashMap<NodeId, String>,
    /// branchId → from-node id (used to resolve branch fluid).
    pub branch_from: HashMap<BranchId, NodeId>,
}

impl<M> Default for FluidAssignmentMaps<M> {
    fn default() -> Self {
        FluidAssignmentMaps {
            named: HashMap::new(),
            node_fluid: HashMap::new(),
            branch_from: HashMap::new(),
        }
    }
}

/// Which fluid serves each node and branch of a network.
#[derive(Debug, Clone)]
pub struct FluidAssignment<M> {
    fluid: M,
    node_ids: HashSet<NodeId>,
    branch_ids: HashSet<BranchId>,
    maps: Option<FluidAssignmentMaps<M>>,
}

/// Create a fluid assignment for a network. `nodes` / `branches` are the
/// authoritative id sets (from the parsed config) and are used to reject
/// lookups with unknown ids. Pass `maps: None` (or an empty named map with no
/// node refs) to keep the single-fluid identity behaviour.
pub fn create_fluid_assignment<M, N, B, S1, S2>(
    fluid: M,
    nodes: N,
    branches: B,
    maps: Option<FluidAssignmentMaps<M>>,
) -> FluidAssignment<M>
where
    N: IntoIterator<Item = S1>,
    B: IntoIterator<Item = S2>,
    S1: Into<NodeId>,
    S2: Into<BranchId>,
{
    FluidAssignment {
        fluid,
        node_ids: nodes.into_iter().map(Into::into).collect(),
        branch_ids: branches.into_iter().map(Into::into).collect(),
        maps,
    }
}

impl<M> FluidAssignment<M> {
    /// The network-default fluid (the one built from `config.fluid`).
    pub fn default_fluid(&self) -> &M {
        &self.fluid
    }

    fn fluid_for_node(&self, id: &str) -> &M {
        if let Some(maps) = &self.maps
            && let Some(name) = maps.node_fluid.get(id)
            && !name.is_empty()
            && let Some(model) = maps.named.get(name)
        {
            return model;
        }
        &self.fluid
    }

    /// Fluid serving the given fluid node.
    pub fn node(&self, id: &str) -> Result<&M, FluidAssignmentError> {
        if !self.node_ids.contains(id) {
            return Err(FluidAssignmentError::UnknownNode(id.into()));
        }
        Ok(self.fluid_for_node(id))
    }

    /// The named model `name` (multi-fluid networks only).
    pub fn named(&self, name: &str) -> Option<&M> {
        self.maps.as_ref()?.named.get(name)
    }

    /// Replace the named model `name` in place (the live named-model map —
    /// the solver swaps a reacting junction's product gas between outer
    /// iterations).  No-op without named fluids.
    pub fn set_named(&mut self, name: &str, model: M) {
        if let Some(maps) = self.maps.as_mut() {
            maps.named.insert(name.to_string(), model);
        }
    }

    /// Fluid serving the given branch.
    pub fn branch(&self, id: &str) -> Result<&M, FluidAssignmentError> {
        if !self.branch_ids.contains(id) {
            return Err(FluidAssignmentError::UnknownBranch(id.into()));
        }
        if let Some(maps) = &self.maps
            && let Some(from) = maps.branch_from.get(id)
        {
            return Ok(self.fluid_for_node(from.as_str()));
        }
        Ok(&self.fluid)
    }
}

/// Named fluid key on a node, or `None` for the network default.
pub fn resolved_fluid_name(node: &FluidNode) -> Option<&str> {
    node.fluid.as_deref().filter(|name| !name.is_empty())
}

/// Fluid spec serving a node. Missing named refs fall back to the default
/// (`validate_network` reports the dangling name separately).
pub fn resolve_fluid_spec<'a>(config: &'a NetworkConfig, node: &FluidNode) -> &'a FluidSpec {
    resolve_named_fluid_spec(config, resolved_fluid_name(node))
}

/// [`resolve_fluid_spec`] for a bare fluid name (`None` = default).
pub fn resolve_named_fluid_spec<'a>(
    config: &'a NetworkConfig,
    name: Option<&str>,
) -> &'a FluidSpec {
    let Some(name) = name.filter(|n| !n.is_empty()) else {
        return &config.fluid;
    };
    config
        .fluids
        .as_ref()
        .and_then(|fluids| fluids.get(name))
        .unwrap_or(&config.fluid)
}

/// The component names of the named fluid `name` when it is a
/// `realMixture` (as listed; validation checks them).
pub fn mixture_components<'a>(config: &'a NetworkConfig, name: &str) -> Option<&'a [String]> {
    let spec = config.fluids.as_ref()?.get(name)?;
    if spec.model != FluidModelKind::RealMixture {
        return None;
    }
    Some(
        crate::fluids::RealMixtureParams::read(spec.params.as_ref())
            .components()
            .unwrap_or(&[]),
    )
}

/// Whether a branch may join a node of fluid `a` to a node of fluid `b`
/// (named keys, `""` for the default): the same fluid, or a `realMixture`
/// and one of its components.
pub fn fluids_may_join(config: &NetworkConfig, a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let lists = |mix: &str, pure: &str| {
        !pure.is_empty()
            && mixture_components(config, mix).is_some_and(|c| c.iter().any(|n| n == pure))
    };
    lists(a, b) || lists(b, a)
}

/// Default plus every named extra, in map-iteration order.
pub fn each_fluid_spec(config: &NetworkConfig) -> Vec<(Option<&str>, &FluidSpec)> {
    let mut out = vec![(None, &config.fluid)];
    if let Some(fluids) = &config.fluids {
        for (name, spec) in fluids {
            out.push((Some(name.as_str()), spec));
        }
    }
    out
}

/// Set `params.backend` on every `realFluid` spec of the config (the default,
/// every named fluid and every variant's `patch.fluid`) and return how many
/// specs it touched.  Other models are left alone.  A variant that replaces
/// `fluids` through `patch.fields` is not rewritten: apply this to the
/// resolved config of a variant run.
///
/// Used where one backend must hold for a whole run regardless of what the
/// file says: the CLI's `solve --backend`, and the TypeScript-parity test
/// suites, which pin `"heos"` because their goldens are HEOS/CoolProp
/// results.
pub fn set_real_fluid_backend(config: &mut NetworkConfig, backend: PropertyBackend) -> usize {
    let mut specs: Vec<&mut FluidSpec> = vec![&mut config.fluid];
    if let Some(fluids) = &mut config.fluids {
        specs.extend(fluids.values_mut());
    }
    if let Some(variants) = &mut config.variants {
        specs.extend(
            variants
                .iter_mut()
                .filter_map(|v| v.patch.as_mut()?.fluid.as_mut()),
        );
    }
    let mut n = 0;
    for spec in specs {
        if spec.model == FluidModelKind::RealFluid {
            spec.params.get_or_insert_with(Default::default).insert(
                PropertyBackend::PARAM.to_string(),
                FluidParamValue::Text(backend.as_str().to_string()),
            );
            n += 1;
        }
    }
    n
}

/// True when the config declares a named-fluids map or any node names a fluid.
pub fn network_has_named_fluid_assignment(config: &NetworkConfig) -> bool {
    if config.fluids.as_ref().is_some_and(|f| !f.is_empty()) {
        return true;
    }
    config
        .nodes
        .iter()
        .any(|n| resolved_fluid_name(n).is_some())
}

/// True when the default or any named spec is a CoolProp real fluid.
pub fn network_uses_real_fluid(config: &NetworkConfig) -> bool {
    if config.fluid.model == FluidModelKind::RealFluid {
        return true;
    }
    config
        .fluids
        .iter()
        .flat_map(|f| f.values())
        .any(|spec| spec.model == FluidModelKind::RealFluid)
}
