//! Validate-then-solve, the one entry point the CLI, sweeps and the Python
//! extension share (the old Node bridge's `solve` method).

use openflume_core::schema::{
    ConductorType, CorrelationModel, NetworkConfig, NodeKind, SolidKind, SolveMode, SteadyResult,
    TransientResult,
};
use openflume_core::solver::{CancelToken, SteadyOptions, solve_steady};
use openflume_core::transient::{TransientOptions, solve_transient};
use openflume_core::validate::validate_network;
use serde_json::Value;

use crate::error::SolveError;

/// A finished solve of either mode.
// One result is alive per solve, so the size gap between the variants costs
// nothing; boxing would only add indirection to every match.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone)]
pub enum Solution {
    Steady(SteadyResult),
    Transient(TransientResult),
}

impl Solution {
    #[must_use]
    pub fn mode(&self) -> SolveMode {
        match self {
            Solution::Steady(_) => SolveMode::Steady,
            Solution::Transient(_) => SolveMode::Transient,
        }
    }

    #[must_use]
    pub fn converged(&self) -> bool {
        match self {
            Solution::Steady(r) => r.converged,
            Solution::Transient(r) => r.converged,
        }
    }

    /// True when the solve stopped early: cancelled, or ended by a user-logic
    /// stop rule. A cancelled solve returns its best (steady) or partial
    /// (transient) state.
    #[must_use]
    pub fn aborted(&self) -> bool {
        match self {
            Solution::Steady(r) => r.aborted.unwrap_or(false),
            Solution::Transient(r) => r.aborted.unwrap_or(false),
        }
    }

    /// The core's JSON result object (camelCase, SI). Non-finite numbers
    /// become `null`: JSON cannot carry them.
    #[must_use]
    pub fn to_value(&self) -> Value {
        match self {
            Solution::Steady(r) => serde_json::to_value(r),
            Solution::Transient(r) => serde_json::to_value(r),
        }
        .expect("results serialize")
    }
}

#[must_use]
pub fn mode_name(mode: SolveMode) -> &'static str {
    match mode {
        SolveMode::Steady => "steady",
        SolveMode::Transient => "transient",
    }
}

#[must_use]
pub fn parse_mode(text: &str) -> Option<SolveMode> {
    match text {
        "steady" => Some(SolveMode::Steady),
        "transient" => Some(SolveMode::Transient),
        _ => None,
    }
}

/// What a solve in another mode than `settings.mode` leaves out of a model.
///
/// The model is validated in its own `settings.mode` ([`solve`]), so a
/// steady solve of a transient model accepts the features only a transient
/// solve models, and a transient solve of a steady model runs without the
/// transient-only checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModeOverrideLoss {
    /// Steady of a transient model: controllers do not act.
    Controllers,
    /// Steady of a transient model: gas cushions are not modeled.
    GasCushions,
    /// Steady of a transient model: thermoelectric `currentSchedule`s.
    CurrentSchedules,
    /// Steady of a transient model: the TT-WF wetted-fraction state stays
    /// at its initial value.
    TtWf,
    /// Steady of a transient model: interface mass, damping and friction.
    InterfaceDynamics,
    /// Transient of a steady model: internal-node volume and initial state.
    NodeVolumeChecks,
    /// Transient of a steady model: solid-node mass and cp.
    SolidCapacityChecks,
    /// Transient of a steady model: shaft inertia.
    ShaftInertiaChecks,
}

impl ModeOverrideLoss {
    pub const ALL: [ModeOverrideLoss; 8] = [
        ModeOverrideLoss::Controllers,
        ModeOverrideLoss::GasCushions,
        ModeOverrideLoss::CurrentSchedules,
        ModeOverrideLoss::TtWf,
        ModeOverrideLoss::InterfaceDynamics,
        ModeOverrideLoss::NodeVolumeChecks,
        ModeOverrideLoss::SolidCapacityChecks,
        ModeOverrideLoss::ShaftInertiaChecks,
    ];

    /// The phrase the warning lists.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            ModeOverrideLoss::Controllers => "controllers",
            ModeOverrideLoss::GasCushions => "gas cushions",
            ModeOverrideLoss::CurrentSchedules => "thermoelectric current schedules",
            ModeOverrideLoss::TtWf => "TT-WF wetted-fraction evolution",
            ModeOverrideLoss::InterfaceDynamics => "interface dynamics",
            ModeOverrideLoss::NodeVolumeChecks => "internal node volumes and initial states",
            ModeOverrideLoss::SolidCapacityChecks => "solid node mass and cp",
            ModeOverrideLoss::ShaftInertiaChecks => "shaft inertia",
        }
    }

    /// The mode whose solve loses this.
    #[must_use]
    pub fn solve_mode(self) -> SolveMode {
        match self {
            ModeOverrideLoss::Controllers
            | ModeOverrideLoss::GasCushions
            | ModeOverrideLoss::CurrentSchedules
            | ModeOverrideLoss::TtWf
            | ModeOverrideLoss::InterfaceDynamics => SolveMode::Steady,
            ModeOverrideLoss::NodeVolumeChecks
            | ModeOverrideLoss::SolidCapacityChecks
            | ModeOverrideLoss::ShaftInertiaChecks => SolveMode::Transient,
        }
    }

    /// Whether `config` has the feature this names.
    fn present(self, config: &NetworkConfig) -> bool {
        let conductors = || config.conductors.iter().flatten();
        let solids = || {
            config
                .solid_nodes
                .iter()
                .flatten()
                .filter(|s| s.solid_type == SolidKind::Solid)
        };
        match self {
            ModeOverrideLoss::Controllers => config.controllers.as_ref().is_some_and(|c| !c.is_empty()),
            ModeOverrideLoss::GasCushions => config.nodes.iter().any(|n| n.gas_cushion.is_some()),
            ModeOverrideLoss::CurrentSchedules => conductors().any(|c| {
                matches!(&c.spec, ConductorType::Thermoelectric(te) if te.current_schedule.is_some())
            }),
            ModeOverrideLoss::TtWf => conductors().any(|c| {
                matches!(
                    &c.spec,
                    ConductorType::Convection { correlation: Some(corr), .. }
                        if corr.model == CorrelationModel::TtWf
                )
            }),
            ModeOverrideLoss::InterfaceDynamics => {
                config.interfaces.as_ref().is_some_and(|i| !i.is_empty())
            }
            ModeOverrideLoss::NodeVolumeChecks => config
                .nodes
                .iter()
                .any(|n| n.node_type == NodeKind::Internal),
            ModeOverrideLoss::SolidCapacityChecks => solids().next().is_some(),
            ModeOverrideLoss::ShaftInertiaChecks => {
                config.shafts.as_ref().is_some_and(|s| !s.is_empty())
            }
        }
    }
}

/// What solving `config` in `mode` leaves out, in [`ModeOverrideLoss::ALL`]
/// order: empty when `mode` is the model's own `settings.mode`.
#[must_use]
pub fn mode_override_losses(config: &NetworkConfig, mode: SolveMode) -> Vec<ModeOverrideLoss> {
    if mode == config.settings.mode {
        return Vec::new();
    }
    ModeOverrideLoss::ALL
        .into_iter()
        .filter(|l| l.solve_mode() == mode && l.present(config))
        .collect()
}

/// The one-line warning for solving `config` in `mode` against its
/// `settings.mode`, or `None` when the override leaves nothing out.
#[must_use]
pub fn mode_override_warning(config: &NetworkConfig, mode: SolveMode) -> Option<String> {
    let losses = mode_override_losses(config, mode);
    let names: Vec<&str> = losses.iter().map(|l| l.as_str()).collect();
    if names.is_empty() {
        return None;
    }
    Some(match mode {
        SolveMode::Steady => {
            let list = match names.as_slice() {
                [rest @ .., last] if !rest.is_empty() => {
                    format!("{} and {last}", rest.join(", "))
                }
                _ => names.join(""),
            };
            format!("solving this transient model in steady mode ignores its {list}")
        }
        // The check names contain "and", so they are listed with semicolons.
        SolveMode::Transient => format!(
            "solving this steady model in transient mode skips the transient-only checks of: {}",
            names.join("; ")
        ),
    })
}

/// A progress report: a steady outer iteration or an accepted transient step.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Progress {
    Steady {
        iteration: usize,
        residual: f64,
    },
    Transient {
        step: usize,
        /// Known for fixed stepping only.
        total_steps: Option<usize>,
        time: f64,
        end_time: f64,
        dt: Option<f64>,
    },
}

/// Options of [`solve`].
#[derive(Default)]
pub struct SolveOptions<'a> {
    /// Overrides `settings.mode`.
    pub mode: Option<SolveMode>,
    pub on_progress: Option<Box<dyn FnMut(Progress) + 'a>>,
    /// Cooperative cancellation: a cancelled solve returns `aborted: true`.
    pub cancel: Option<CancelToken>,
}

/// Validate and solve `config`. `options.mode` overrides `settings.mode` as
/// the solver to run; the model is validated as written, in its own
/// `settings.mode`, by this function and again by the solver entry point.
///
/// The result is returned even when it did not converge: the solver reports
/// its best state either way, so check [`Solution::converged`].
pub fn solve(config: &NetworkConfig, options: SolveOptions<'_>) -> Result<Solution, SolveError> {
    let errors = validate_network(config);
    if !errors.is_empty() {
        return Err(SolveError::Validation(errors));
    }
    let SolveOptions {
        mode,
        on_progress,
        cancel,
    } = options;
    let mode = mode.unwrap_or(config.settings.mode);
    match mode {
        SolveMode::Steady => {
            let mut on_progress = on_progress;
            let opts = SteadyOptions {
                on_progress: on_progress.as_mut().map(|cb| {
                    Box::new(move |p: openflume_core::solver::steady::SteadyProgress| {
                        cb(Progress::Steady {
                            iteration: p.iteration,
                            residual: p.residual,
                        })
                    }) as Box<dyn FnMut(_)>
                }),
                should_abort: None,
                cancel,
            };
            Ok(Solution::Steady(solve_steady(config, opts)?))
        }
        SolveMode::Transient => {
            let mut on_progress = on_progress;
            let opts = TransientOptions {
                on_progress: on_progress.as_mut().map(|cb| {
                    Box::new(move |p: &openflume_core::transient::TransientProgress| {
                        cb(Progress::Transient {
                            step: p.step,
                            total_steps: p.total_steps,
                            time: p.time,
                            end_time: p.end_time,
                            dt: p.dt,
                        })
                    }) as Box<dyn FnMut(&_)>
                }),
                progress_interval: None,
                should_abort: None,
                cancel,
            };
            Ok(Solution::Transient(solve_transient(config, opts)?))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example(slug: &str) -> NetworkConfig {
        crate::examples::load(crate::examples::find(slug).unwrap()).unwrap()
    }

    #[test]
    fn every_loss_belongs_to_one_override() {
        for l in ModeOverrideLoss::ALL {
            assert!(!l.as_str().is_empty());
            let _ = l.solve_mode();
        }
        assert_eq!(
            ModeOverrideLoss::ALL
                .iter()
                .filter(|l| l.solve_mode() == SolveMode::Steady)
                .count(),
            5
        );
    }

    #[test]
    fn the_models_own_mode_loses_nothing() {
        for slug in ["electric-pump-feed-speed-ramp", "heat-pipe-cold-plate"] {
            let c = example(slug);
            assert!(
                mode_override_losses(&c, c.settings.mode).is_empty(),
                "{slug}"
            );
            assert!(
                mode_override_warning(&c, c.settings.mode).is_none(),
                "{slug}"
            );
        }
    }

    /// The steady warning lists what the model has, in `ALL` order.
    #[test]
    fn the_steady_warning_lists_every_feature_the_model_has() {
        let mut c = example("electric-pump-feed-speed-ramp");
        assert_eq!(
            mode_override_warning(&c, SolveMode::Steady).as_deref(),
            Some("solving this transient model in steady mode ignores its controllers")
        );
        c.interfaces = example("piston-tank-blowdown").interfaces;
        let cushion = example("entrapped-air-line")
            .nodes
            .into_iter()
            .find_map(|n| n.gas_cushion)
            .unwrap();
        c.nodes[0].gas_cushion = Some(cushion);
        assert_eq!(
            mode_override_losses(&c, SolveMode::Steady),
            [
                ModeOverrideLoss::Controllers,
                ModeOverrideLoss::GasCushions,
                ModeOverrideLoss::InterfaceDynamics
            ]
        );
        assert_eq!(
            mode_override_warning(&c, SolveMode::Steady).as_deref(),
            Some(
                "solving this transient model in steady mode ignores its controllers, gas cushions and interface dynamics"
            )
        );
    }

    #[test]
    fn the_transient_warning_lists_the_checks_the_model_has() {
        let c = example("heat-pipe-cold-plate");
        assert_eq!(
            mode_override_warning(&c, SolveMode::Transient).as_deref(),
            Some(
                "solving this steady model in transient mode skips the transient-only checks of: internal node volumes and initial states; solid node mass and cp"
            )
        );
        let c = example("water-distribution-network");
        assert_eq!(
            mode_override_losses(&c, SolveMode::Transient),
            [ModeOverrideLoss::NodeVolumeChecks]
        );
    }
}
