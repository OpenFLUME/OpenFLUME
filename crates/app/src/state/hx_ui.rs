//! The pure half of the heat-exchanger editor (manual §4.3.20): a
//! `heatExchanger` branch and the branch its `otherBranch` names are one
//! device with two passes.  Which branches may be the other pass, the
//! cascade when a pass goes away or is copied alone, the validation
//! messages about the pairing and the solved exchanger's readout.

use std::collections::HashSet;

use openflume_core::schema::{BranchComponent, BranchId, HeatExchangerResult, NetworkConfig};
use openflume_core::validate::issue::ComponentProblem;
use openflume_core::validate::{ValidationIssue, validate_network_issues};

use super::format::{format_sig, format_with_unit};
use super::solve::SolveOutput;
use super::units::{QuantityKind, UnitPreferences};

/// The message for a branch that cannot be an exchanger's other pass because
/// it is an exchanger itself.
pub const PARTNER_IS_EXCHANGER: &str =
    "The other stream is an ordinary branch: pick a pipe, resistance, valve or other branch";

/// The message for a click on something other than a branch while an
/// exchanger waits for its other stream.
pub const PICK_A_BRANCH: &str = "Click the branch that carries the exchanger's other stream";

/// The `otherBranch` of exchanger `branch` (`None` when it is no exchanger or
/// names nothing).
pub fn partner_of<'a>(config: &'a NetworkConfig, branch: &str) -> Option<&'a str> {
    let b = config.branches.iter().find(|b| b.id == branch)?;
    match &b.component {
        BranchComponent::HeatExchanger { other_branch, .. }
            if !other_branch.as_str().is_empty() =>
        {
            Some(other_branch.as_str())
        }
        _ => None,
    }
}

/// The exchanger whose other pass is `branch` (the first, when several
/// claim it).
pub fn exchanger_of<'a>(config: &'a NetworkConfig, branch: &str) -> Option<&'a str> {
    config.branches.iter().find_map(|b| match &b.component {
        BranchComponent::HeatExchanger { other_branch, .. } if other_branch == branch => {
            Some(b.id.as_str())
        }
        _ => None,
    })
}

/// Every exchanger with the branch it names, in model order (the named
/// branch may not exist).
pub fn exchanger_pairs(config: &NetworkConfig) -> Vec<(&str, &str)> {
    config
        .branches
        .iter()
        .filter_map(|b| match &b.component {
            BranchComponent::HeatExchanger { other_branch, .. }
                if !other_branch.as_str().is_empty() =>
            {
                Some((b.id.as_str(), other_branch.as_str()))
            }
            _ => None,
        })
        .collect()
}

/// Why `candidate` cannot be the other pass of exchanger `hx` (`None` when
/// it can): it must exist, differ from `hx`, be no exchanger, and be no
/// other exchanger's pass.
pub fn partner_error(config: &NetworkConfig, hx: &str, candidate: &str) -> Option<String> {
    let Some(b) = config.branches.iter().find(|b| b.id == candidate) else {
        return Some(format!("Branch {candidate} does not exist"));
    };
    if candidate == hx {
        return Some("The other stream must be a different branch".into());
    }
    if matches!(b.component, BranchComponent::HeatExchanger { .. }) {
        return Some(PARTNER_IS_EXCHANGER.into());
    }
    config
        .branches
        .iter()
        .find(|e| {
            e.id != hx
                && matches!(&e.component,
                    BranchComponent::HeatExchanger { other_branch, .. } if other_branch == candidate)
        })
        .map(|e| format!("Branch {candidate} is already the other stream of {}", e.id))
}

/// The branches that may be the other pass of `hx`, in model order.
pub fn eligible_partners<'a>(config: &'a NetworkConfig, hx: &str) -> Vec<&'a BranchId> {
    config
        .branches
        .iter()
        .filter(|b| partner_error(config, hx, b.id.as_str()).is_none())
        .map(|b| &b.id)
        .collect()
}

/// Clear the `otherBranch` of every exchanger whose other pass is gone (the
/// field is required, so validation then asks for one).
pub fn prune_hx_partners(config: &mut NetworkConfig) {
    let branches: HashSet<String> = config.branches.iter().map(|b| b.id.to_string()).collect();
    for b in &mut config.branches {
        if let BranchComponent::HeatExchanger { other_branch, .. } = &mut b.component
            && !other_branch.as_str().is_empty()
            && !branches.contains(other_branch.as_str())
        {
            *other_branch = BranchId::from("");
        }
    }
}

/// A copied exchanger whose other pass was not copied with it would share
/// that pass with the original (one pass serves one exchanger): clear the
/// copy's `otherBranch`, so it asks for its own.  `copies` are the new
/// branch ids.
pub fn release_shared_partners(config: &mut NetworkConfig, copies: &HashSet<&str>) {
    let mut claimed: HashSet<String> = HashSet::new();
    for b in config
        .branches
        .iter()
        .filter(|b| !copies.contains(b.id.as_str()))
    {
        if let BranchComponent::HeatExchanger { other_branch, .. } = &b.component {
            claimed.insert(other_branch.to_string());
        }
    }
    for b in &mut config.branches {
        if !copies.contains(b.id.as_str()) {
            continue;
        }
        if let BranchComponent::HeatExchanger { other_branch, .. } = &mut b.component
            && !other_branch.as_str().is_empty()
            && !claimed.insert(other_branch.to_string())
        {
            *other_branch = BranchId::from("");
        }
    }
}

/// Is this a problem with the pairing of the two passes (rather than with
/// the exchanger's own fields)?
fn is_pairing_problem(problem: &ComponentProblem) -> bool {
    matches!(
        problem,
        ComponentProblem::HxOtherBranchMissing { .. }
            | ComponentProblem::HxOtherBranchUnset
            | ComponentProblem::HxOtherBranchSelf
            | ComponentProblem::HxOtherBranchIsExchanger { .. }
            | ComponentProblem::HxOtherBranchShared { .. }
            | ComponentProblem::HxOutletBoundary { .. }
    )
}

/// The validation messages about exchanger `hx` and its pairing: shown on
/// the exchanger's panel and, for the pairing, on its other pass's.
pub fn exchanger_messages(config: &NetworkConfig, hx: &str, pairing_only: bool) -> Vec<String> {
    validate_network_issues(config)
        .into_iter()
        .filter(|issue| match issue {
            ValidationIssue::Component { id, problem, .. } => {
                id == hx && (!pairing_only || is_pairing_problem(problem))
            }
            _ => false,
        })
        .map(|i| i.to_string())
        .collect()
}

/// A solved exchanger (steady results only: the transient result records
/// no exchanger state).
pub fn hx_reading<'a>(result: &'a SolveOutput, hx: &str) -> Option<&'a HeatExchangerResult> {
    match result {
        SolveOutput::Steady(r) => r.heat_exchangers.as_ref()?.get(hx),
        SolveOutput::Transient(_) => None,
    }
}

/// The canvas hover card of exchanger `hx`: its two passes and, with a
/// steady result, the duty, effectiveness, NTU and approach temperature.
pub fn hx_card_rows(
    config: &NetworkConfig,
    result: Option<&SolveOutput>,
    units: &UnitPreferences,
    hx: &str,
) -> Vec<(&'static str, String)> {
    let mut rows = vec![(
        "Passes",
        format!("{hx} ↔ {}", partner_of(config, hx).unwrap_or("none")),
    )];
    let Some(r) = result.and_then(|r| hx_reading(r, hx)) else {
        return rows;
    };
    rows.push((
        "Duty",
        format_with_unit(r.duty, QuantityKind::Power, Some(units), 4),
    ));
    rows.push(("Effectiveness", format_sig(r.effectiveness, 3)));
    rows.push(("NTU", format_sig(r.ntu, 3)));
    if let Some(a) = r.approach_temperature {
        rows.push(("Approach", format!("{} K", format_sig(a, 3))));
    }
    if r.temperature_cross {
        rows.push(("Temperature cross", "yes".into()));
    }
    rows
}
