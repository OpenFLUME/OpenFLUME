//! What the Setup → Physics and Setup → Solver pages say about the current
//! settings: the one-line summaries at the top of each page and which
//! controls have an effect in the current configuration.
//!
//! The applicability rules are those of the solver, not of the form: a
//! control is "no effect" exactly when the setting it writes is ignored by
//! `openflume_core::solver::step_controls` (or the momentum-flux / audit
//! code) for the current flags, as in the TypeScript app's `PhysicsTab` and
//! `stepControls.ts`.

use openflume_core::schema::{
    FluidModelKind, Globalization, JacobianKind, MomentumFluxScheme, NetworkConfig, Settings,
    SolveMode, SteadySolverKind, TimeStepping,
};

use crate::state::units::format_number;

/// A page summary: a short headline and a sentence of consequence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub headline: String,
    pub detail: String,
}

/// Why a Physics control has no effect, or `None` when it applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PhysicsApplicability {
    /// The momentum-flux scheme selects how the momentum-flux term is
    /// discretised, so it needs that term.
    pub scheme: Option<&'static str>,
    /// The second-law audit only has expansion-shock roots to choose between
    /// under the central scheme, and it runs post hoc on a steady solve.
    pub audit: Option<&'static str>,
}

pub fn physics_applicability(s: &Settings) -> PhysicsApplicability {
    let momentum = s.momentum_flux == Some(true);
    let central = s.momentum_flux_scheme == Some(MomentumFluxScheme::Central);
    PhysicsApplicability {
        scheme: (!momentum).then_some("enable Momentum flux to choose a scheme."),
        audit: (!(momentum && central && s.mode == SolveMode::Steady)).then_some(
            "the audit applies to steady solves using Momentum flux with the central scheme.",
        ),
    }
}

/// True when the fluid EOS itself is not the algebraic incompressible model
/// (the default fluid or any named fluid).  Only used so the summary does not
/// imply the fluid is incompressible when the flux flags are simply off: the
/// flags are supported for every fluid model and are independent of the
/// fluid's equation of state.
pub fn has_compressible_fluid(cfg: &NetworkConfig) -> bool {
    std::iter::once(&cfg.fluid)
        .chain(cfg.fluids.iter().flat_map(|f| f.values()))
        .any(|f| {
            !matches!(
                f.model,
                FluidModelKind::Incompressible | FluidModelKind::IncompCoolant
            )
        })
}

/// The momentum / energy formulation the flag combination selects, so the
/// interaction of the flags reads without the manual (`formulationSummary`).
pub fn formulation_summary(cfg: &NetworkConfig) -> Summary {
    let s = &cfg.settings;
    let momentum = s.momentum_flux == Some(true);
    let energy = s.kinetic_energy == Some(true);
    let (headline, detail) = match (momentum, energy) {
        (true, true) => {
            let scheme = if s.momentum_flux_scheme == Some(MomentumFluxScheme::Central) {
                "Central (exact integral)"
            } else {
                "Limited-upwind"
            };
            (
                "Quasi-1-D compressible".to_string(),
                format!(
                    "{scheme} momentum faces with stagnation-enthalpy transport. Fanno and \
                     Rayleigh choking and tapered nozzles are in scope."
                ),
            )
        }
        (true, false) => (
            "Convective acceleration only".to_string(),
            "Branch momentum carries the flow-acceleration term, but energy transport stays \
             static-enthalpy. Add Kinetic energy for a full quasi-1-D formulation."
                .to_string(),
        ),
        (false, true) => (
            "Stagnation-enthalpy transport only".to_string(),
            "Branches carry h + V²/2 without the momentum-flux term. Add Momentum flux for a \
             full quasi-1-D formulation."
                .to_string(),
        ),
        (false, false) => {
            let mut d = "Branch momentum is closed algebraically and energy transport uses \
                         static enthalpy. Exact at constant density; negligible error at low \
                         Mach."
                .to_string();
            if has_compressible_fluid(cfg) {
                d.push_str(
                    " The fluid model itself is still compressible: these flags only control \
                     the branch momentum / energy discretisation, not the equation of state.",
                );
            }
            ("No flux terms (default)".to_string(), d)
        }
    };
    Summary { headline, detail }
}

/// Why a Solver control has no effect, or `None` when it applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SolverApplicability {
    /// Time stepping, dt and end time: transient solves only.
    pub time_stepping: Option<&'static str>,
    /// PTC vs direct Newton exists only for steady solves.
    pub steady_solver: Option<&'static str>,
    /// Re-certification after the wall / h-map coupling is transient-only.
    pub certify_after_coupling: Option<&'static str>,
}

pub fn solver_applicability(s: &Settings) -> SolverApplicability {
    let steady = s.mode == SolveMode::Steady;
    SolverApplicability {
        time_stepping: steady.then_some(
            "steady solves have no time axis. Switch Mode to Transient to set a time step and \
             end time.",
        ),
        steady_solver: (!steady).then_some("steady mode only."),
        certify_after_coupling: steady.then_some("transient mode only."),
    }
}

/// The globalization a solve uses when the setting is absent: trust region
/// for steady solves (far from the root the dogleg's step-length control earns
/// its keep), line search for transient steps (they start at the previous
/// accepted state).  Mirrors `steady_step_controls` / `transient_step_controls`.
pub fn default_globalization(mode: SolveMode) -> Globalization {
    match mode {
        SolveMode::Steady => Globalization::TrustRegion,
        SolveMode::Transient => Globalization::LineSearch,
    }
}

/// The relaxation a solve uses when the setting is absent (no
/// under-relaxation): `settings.relaxation ?? 1.0` in both
/// `steady_step_controls` and `transient_step_controls` (as in
/// `stepControls.ts`).  New models are seeded with an explicit 0.9 (the
/// store's blank document, as in the TypeScript `store.ts`), which is why
/// the field often shows 0.9; that is a starting value, not the default.
pub const DEFAULT_RELAXATION: f64 = 1.0;

/// The Relaxation field's placeholder: what an empty field means.
pub fn relaxation_placeholder() -> String {
    format!("{} (default)", format_number(DEFAULT_RELAXATION))
}

/// The Relaxation field's help: what the factor does and what applies when
/// it is unset.
pub fn relaxation_help() -> String {
    format!(
        "Scales every Newton step, in (0, 1]. Empty uses {} (full steps) for steady and \
         transient solves alike; new models start at 0.9. While a real-fluid transient has a \
         node in the two-phase dome, its enthalpy update uses the smaller of this and 0.1.",
        format_number(DEFAULT_RELAXATION)
    )
}

/// How many of the Newton-strategy settings differ from their defaults: the
/// count the collapsed "Advanced numerics" header shows.
pub fn numerics_overrides(s: &Settings) -> usize {
    [
        s.steady_solver.is_some_and(|k| k != SteadySolverKind::Ptc),
        s.globalization
            .is_some_and(|g| g != default_globalization(s.mode)),
        s.jacobian.is_some_and(|j| j != JacobianKind::Hybrid),
        s.certify_after_coupling == Some(true),
    ]
    .into_iter()
    .filter(|b| *b)
    .count()
}

/// The solver configuration in one line (`Steady · PTC, trust region`) and
/// the convergence controls in a second.
pub fn solver_summary(s: &Settings) -> Summary {
    let glob = match s.globalization.unwrap_or(default_globalization(s.mode)) {
        Globalization::TrustRegion => "trust region",
        Globalization::LineSearch => "line search",
    };
    let headline = match s.mode {
        SolveMode::Steady => {
            let solver = match s.steady_solver.unwrap_or(SteadySolverKind::Ptc) {
                SteadySolverKind::Ptc => "pseudo-transient continuation",
                SteadySolverKind::Direct => "direct Newton",
            };
            format!("Steady · {solver}, {glob}")
        }
        SolveMode::Transient => {
            let end = s.end_time.map(|t| format!(" to {} s", format_number(t)));
            match s.time_stepping.unwrap_or(TimeStepping::Fixed) {
                TimeStepping::Fixed => {
                    let dt = s.dt.map_or("dt unset".to_string(), |d| {
                        format!("dt {} s", format_number(d))
                    });
                    let steps = match (s.dt, s.end_time) {
                        (Some(dt), Some(end)) if dt > 0.0 && end > 0.0 => {
                            format!(" ({} steps)", format_number((end / dt).ceil()))
                        }
                        _ => String::new(),
                    };
                    format!(
                        "Transient · fixed {dt}{}{steps}, {glob}",
                        end.unwrap_or_default()
                    )
                }
                TimeStepping::Adaptive => {
                    format!("Transient · adaptive dt{}, {glob}", end.unwrap_or_default())
                }
            }
        }
    };
    let relax = s.relaxation.unwrap_or(DEFAULT_RELAXATION);
    let detail = format!(
        "Tolerance {} · at most {} iterations{} · relaxation {}",
        format_number(s.tolerance),
        s.max_iterations,
        if s.mode == SolveMode::Transient {
            " per step"
        } else {
            ""
        },
        if relax < 1.0 {
            format_number(relax)
        } else {
            "off".to_string()
        }
    );
    Summary { headline, detail }
}
