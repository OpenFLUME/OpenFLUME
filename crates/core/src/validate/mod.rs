//! Network validation — public entry point.
//!
//! The implementation lives in one module per concern, run in this order by
//! [`validate_resolved_network`] (later sections depend on id sets built by
//! earlier ones — nodes / solid nodes / branches feed the topology model and
//! the reference checks in conductors and controllers):
//!
//! | module                | concern                                                   |
//! | --------------------- | --------------------------------------------------------- |
//! | [`fluid_spec`]        | default + named fluid model / catalogue checks            |
//! | [`mixtures`]          | `realMixture` specs, node compositions, unsupported uses  |
//! | [`nodes`]             | fluid-node ids, groups, boundary completeness             |
//! | [`incomp`]            | `incompCoolant` spec and node states inside the fits      |
//! | [`solid_nodes`]       | solid/ambient node ids and transient requirements         |
//! | [`species`]           | species/chemistry arrays and reaction checks              |
//! | [`transient_settings`]| `settings.dt` / `adaptive` / `endTime`                    |
//! | [`branches`]          | branch endpoints and per-component-type ranges            |
//! | [`capillary`]         | capillary-channel ranges and wetting rules                |
//! | [`conductors`]        | conductor endpoints and per-kind checks                   |
//! | [`interfaces`]        | interface ranges, stroke and chambers; wall compliance    |
//! | [`tanks`]             | two-zone tank nodes, fluids, geometry and laws            |
//! | [`logic`]             | register + `LogicRule` expression checks                  |
//! | [`controllers`]       | PID/register controller reference and range checks        |
//! | [`junctions`]         | reacting-junction reference / type / fluid checks         |
//! | [`shafts`]            | shaft ids, members, rotor parameters, pumpSpeed conflicts |
//! | [`component_library`] | declarative component-library syntax checks               |
//! | [`external_transport`]| consumers of fluids declared `params.transport = "external"` |
//! | [`expressions`]       | shared parse-only `check_expression` helper               |
//!
//! Every validator returns typed [`ValidationIssue`]s (empty = no errors from
//! that section); this file only threads the id sets between them and
//! concatenates.  [`validate_network`] and [`validate_resolved_network`] render
//! them as strings, which are user-facing: wording, ordering and paths are
//! pinned by the TypeScript goldens.  The typed forms
//! ([`validate_network_issues`]) also say which entity or document field an
//! issue concerns, which is how the `.fn` text parser puts a message on the
//! right line.
//!
//! # Typed checks
//!
//! The persisted schema is typed, so values outside the declared types (a
//! non-number, an unknown `model`/`kind`/`type` tag, a hook event or controller
//! trigger outside its union, an `inertia` flag on a non-pipe) are rejected by
//! the decoder (`config::decode_network_config`) and have no check here.
//! Range, reference and cross-field checks keep their NaN behavior (`!(x > 0)`
//! is not `x <= 0`).

// NaN-aware guards: `!(x > 0.0)` is deliberately not `x <= 0.0`, and `x < 0.0
// || x > 1.0` is not `!(0.0..=1.0).contains(&x)` (NaN passes the range checks
// and fails the negated forms).
#![allow(clippy::neg_cmp_op_on_partial_ord, clippy::manual_range_contains)]

pub mod branches;
pub mod capillary;
pub mod component_library;
pub mod conductors;
pub mod controllers;
pub mod expressions;
pub mod external_transport;
pub mod fluid_spec;
pub mod incomp;
pub mod interfaces;
pub mod issue;
pub mod junctions;
pub mod logic;
pub mod mixtures;
pub mod nodes;
pub mod references;
pub mod shafts;
pub mod solid_nodes;
pub mod solver_settings;
pub mod species;
pub mod tanks;
pub mod transient_settings;
pub mod valves;

use std::collections::HashSet;

use crate::closure_params::validate_closure_params;
use crate::param_bindings::resolve_network_parameters_typed;
use crate::schema::{NetworkConfig, ResolvedNetworkConfig};
use crate::topology::create_topology_model;

use crate::schema::NodeId;
pub use issue::{
    EntityKind, IssueField, MixtureCompositionProblem, MixtureSpecProblem, ValidationIssue,
};

/// Semantically validate a decoded network configuration: "can the solver
/// run this?".  Returns one message per problem; empty means runnable.
///
/// Checks boundary-condition completeness (every boundary node anchors
/// pressure and temperature), id uniqueness across fluid/solid nodes,
/// branches, conductors, and groups, reference integrity (branch/conductor
/// endpoints, node groups, species names, component-library and controller
/// targets), per-component parameter ranges, schedule ordering, mode-specific
/// requirements (node volumes and solid masses in transient mode), and
/// fluid-model/feature compatibility (e.g. species requires `idealGas`,
/// `cavitatingVenturi` requires `realFluid`).
///
/// The input must already be structurally sound — pass untrusted data
/// through `config::decode_network_config` first so structural problems
/// surface as decode errors at the boundary.
///
/// Formula bindings (`param_bindings`, `Param::Expr` fields) are resolved
/// FIRST: any formula error is returned as-is and no semantic checks run,
/// otherwise all checks below run against the resolved numeric clone — so
/// range/reference errors always describe the numbers the solver would see.
/// Resolution never calls back into this function (no recursion).
#[must_use]
pub fn validate_network(config: &NetworkConfig) -> Vec<String> {
    issue::issue_messages(validate_network_issues(config))
}

/// [`validate_network`] with typed issues: the same problems in the same
/// order, each carrying what it is about.
#[must_use]
pub fn validate_network_issues(config: &NetworkConfig) -> Vec<ValidationIssue> {
    match resolve_network_parameters_typed(config) {
        Err(errors) => errors
            .into_iter()
            .map(|e| ValidationIssue::Other(e.to_string()))
            .collect(),
        Ok(resolution) => validate_resolved_network_issues(&resolution.config),
    }
}

/// Semantic validation of a config whose formula bindings are already
/// resolved (all `Param` fields are plain numbers).
#[must_use]
pub fn validate_resolved_network(config: &ResolvedNetworkConfig) -> Vec<String> {
    issue::issue_messages(validate_resolved_network_issues(config))
}

/// [`validate_resolved_network`] with typed issues.
#[must_use]
pub fn validate_resolved_network_issues(config: &ResolvedNetworkConfig) -> Vec<ValidationIssue> {
    let mut errors: Vec<ValidationIssue> = Vec::new();

    if config.nodes.is_empty() {
        errors.push(ValidationIssue::NoNodes);
        return errors;
    }

    errors.extend(fluid_spec::validate_fluids(config));
    errors.extend(mixtures::validate_mixtures(config));

    let nodes::NodeValidation {
        errors: node_errors,
        node_ids,
        boundary_ids,
        group_ids,
    } = nodes::validate_nodes(config);
    errors.extend(node_errors);
    errors.extend(ValidationIssue::others(incomp::validate_incomp_nodes(
        config,
    )));

    let solid_nodes::SolidNodeValidation {
        errors: solid_errors,
        solid_node_ids,
        ..
    } = solid_nodes::validate_solid_nodes(config, &node_ids, &group_ids);
    errors.extend(solid_errors);

    // Endpoint classification is single-sourced in `topology` (shared with
    // the UI connection rules): fluid-node ids vs thermal-node ids.
    let topology = create_topology_model(node_ids.iter().cloned(), solid_node_ids.iter().cloned());

    if boundary_ids.is_empty() {
        errors.push(ValidationIssue::NoBoundaryNodes);
    }

    errors.extend(species::validate_species(config));
    errors.extend(transient_settings::validate_transient_settings(config));

    let branches::BranchValidation {
        errors: branch_errors,
        branch_ids,
    } = branches::validate_branches(config, &topology);
    errors.extend(branch_errors);
    errors.extend(ValidationIssue::others(
        capillary::validate_capillary_network(config),
    ));

    errors.extend(conductors::validate_conductors(config, &topology));
    errors.extend(interfaces::validate_interfaces(config));
    errors.extend(tanks::validate_tanks(config));

    errors.extend(logic::validate_registers_and_logic(config));

    let all_node_ids: HashSet<&NodeId> = node_ids.iter().chain(solid_node_ids.iter()).collect();
    errors.extend(controllers::validate_controllers(
        config,
        &controllers::ControllerValidationIds {
            node_ids: &node_ids,
            boundary_ids: &boundary_ids,
            branch_ids: &branch_ids,
            all_node_ids: &all_node_ids,
        },
    ));

    errors.extend(junctions::validate_junctions(
        config,
        &junctions::JunctionValidationIds {
            node_ids: &node_ids,
            boundary_ids: &boundary_ids,
            branch_ids: &branch_ids,
        },
    ));

    errors.extend(component_library::validate_component_library(config));

    errors.extend(shafts::validate_shafts(config));

    errors.extend(ValidationIssue::others(
        external_transport::validate_external_transport(config),
    ));

    if let Some(closure_params) = &config.closure_params {
        errors.extend(ValidationIssue::others(validate_closure_params(
            closure_params,
        )));
    }

    // Graph-wide: meaningful only once every branch and node is well formed.
    if errors.is_empty() {
        errors.extend(valves::validate_steady_isolation(config));
    }

    errors
}

/// `JSON.stringify` of a string, for messages that quote user text.
pub(crate) fn json_string(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| format!("\"{s}\""))
}

/// True when every consecutive pair of `[time, value]` points has
/// non-decreasing time (the schedule-ordering rule shared by node, solid,
/// valve and flow-source schedules).
pub(crate) fn times_non_decreasing(points: &[[f64; 2]]) -> bool {
    points.windows(2).all(|w| !(w[1][0] < w[0][0]))
}
