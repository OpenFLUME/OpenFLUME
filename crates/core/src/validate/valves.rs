//! Advisory valve findings: the model runs, but a closed valve leaks more
//! than a closed valve should.  Not errors; `validate_network` never returns
//! them.

use super::issue::ValidationIssue;
use crate::components::valve::CLOSED_FLOOR_AREA;
use crate::param_bindings::resolve_network_parameters_typed;
use crate::schema::{BranchComponent, BranchId, ControllerOutputTarget, NetworkConfig, Param};

/// Closed-valve leak, as a fraction of the open flow at the same pressure
/// drop, above which a valve without `leakage` is flagged: 1e-4, the
/// 0.01 % of rated capacity of ANSI/FCI 70-2-2013, *Control Valve Seat
/// Leakage*, Class IV, the tightest class rated as a fraction of capacity.
pub const LEAKAGE_WARNING_FRACTION: f64 = 1e-4;

/// The open-valve `C_d A` and `leakage` of a `valve` or `dynamicCheckValve`.
fn valve_params(component: &BranchComponent) -> Option<(&Param, &Param, &Option<Param>)> {
    match component {
        BranchComponent::Valve {
            area, cd, leakage, ..
        }
        | BranchComponent::DynamicCheckValve {
            area, cd, leakage, ..
        } => Some((area, cd, leakage)),
        _ => None,
    }
}

/// Whether the branch `id` can reach position 0, where the floor sets its
/// flow.
///
/// A dynamic check valve seats whenever the pressure difference falls
/// below its cracking pressure.  A valve closes when its `position` (after
/// formula resolution) is 0, when a `positionSchedule` point is 0 (the
/// schedule is piecewise linear on \[0, 1\], so its minimum is a point), or
/// when a `valvePosition` controller drives it without a `limits.min` above
/// 0: the runtime clamps the output to \[0, 1\] and nothing else bounds it
/// (the rule of [`super::controllers::controller_warnings`] for pumps).
fn can_close(config: &NetworkConfig, id: &BranchId, component: &BranchComponent) -> bool {
    match component {
        BranchComponent::DynamicCheckValve { .. } => true,
        BranchComponent::Valve {
            position,
            position_schedule,
            ..
        } => {
            position.value().is_some_and(|p| p <= 0.0)
                || position_schedule
                    .iter()
                    .flatten()
                    .any(|[_, p]| *p <= 0.0)
                || config.controllers.iter().flatten().any(|c| {
                    matches!(c.output(), ControllerOutputTarget::ValvePosition { id: target } if target == id)
                        && !c.limits().is_some_and(|l| l.min > 0.0)
                })
        }
        _ => false,
    }
}

/// Valves and dynamic check valves without `leakage` that can close (a
/// dynamic check valve always; a valve at `position` 0, with a
/// `positionSchedule` point at 0, or under a `valvePosition` controller
/// without a `limits.min` above 0) and whose closed effective area, the absolute floor
/// [`CLOSED_FLOOR_AREA`], is more than [`LEAKAGE_WARNING_FRACTION`] of their
/// open `C_d A`.  The orifice flow scales with the effective area, so the
/// floor passes `CLOSED_FLOOR_AREA / (C_d A)` of the open flow at the same
/// pressure drop: any valve with `C_d A` below 1e-5 m².  A valve that never
/// closes never sees its floor and is not flagged.
///
/// A model whose formula bindings do not resolve has no warnings here;
/// validation reports the binding errors.
pub fn valve_leakage_warnings(config: &NetworkConfig) -> Vec<ValidationIssue> {
    let formulas = config.branches.iter().any(|b| match &b.component {
        BranchComponent::Valve {
            area,
            cd,
            position,
            leakage,
            ..
        } => {
            area.is_expr()
                || cd.is_expr()
                || position.is_expr()
                || leakage.as_ref().is_some_and(Param::is_expr)
        }
        BranchComponent::DynamicCheckValve {
            area, cd, leakage, ..
        } => area.is_expr() || cd.is_expr() || leakage.as_ref().is_some_and(Param::is_expr),
        _ => false,
    });
    let resolution;
    let config = if formulas {
        match resolve_network_parameters_typed(config) {
            Ok(r) => {
                resolution = r;
                &*resolution.config
            }
            Err(_) => return Vec::new(),
        }
    } else {
        config
    };
    let mut out = Vec::new();
    for b in &config.branches {
        let Some((area, cd, None)) = valve_params(&b.component) else {
            continue;
        };
        let (Some(area), Some(cd)) = (area.value(), cd.value()) else {
            continue;
        };
        let cd_a = cd * area;
        if !(cd_a.is_finite() && cd_a > 0.0) {
            continue;
        }
        let fraction = CLOSED_FLOOR_AREA / cd_a;
        if fraction > LEAKAGE_WARNING_FRACTION && can_close(config, &b.id, &b.component) {
            out.push(ValidationIssue::ValveFloorLeaks {
                branch: b.id.clone(),
                kind: b.component.kind(),
                leak: percent_text(fraction),
            });
        }
    }
    out
}

/// A fraction as a percentage to two significant figures (`3.5 %`,
/// `0.14 %`, `14 %`).
fn percent_text(fraction: f64) -> String {
    let percent = 100.0 * fraction;
    let rounded: f64 = format!("{percent:.1e}").parse().unwrap_or(percent);
    format!("{rounded} %")
}
