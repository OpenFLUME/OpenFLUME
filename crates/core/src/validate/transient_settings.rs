//! `settings.mode == transient` requirements: `dt`/`endTime` for fixed
//! stepping, or the `adaptive` block (dtMin/dtMax/relTol/dtInitial) plus
//! `endTime` for adaptive stepping.  Also the transient solver control
//! `maxOuterIterations` (checked in every mode so a typo is reported even
//! when the model is solved steady).  `closureFluidState` is a closed enum
//! here, so the TypeScript membership check has no counterpart.
//!
//! Rust-side addition: a non-finite `endTime`/`dt`, or a fixed step count
//! `round(endTime / dt)` above [`MAX_TRANSIENT_STEPS`], is rejected here so
//! it reaches the user as a normal validation message instead of a failed
//! allocation (the TypeScript let a JS array grow until the tab hung).

use super::issue::{IssueField, IssueList, ValidationIssue};
use crate::schema::{ResolvedNetworkConfig, SolveMode, TimeStepping};
#[cfg(doc)]
use crate::transient::MAX_TRANSIENT_STEPS;
use crate::transient::fixed_step_count;

pub fn validate_transient_settings(config: &ResolvedNetworkConfig) -> Vec<ValidationIssue> {
    let mut errors: Vec<ValidationIssue> = Vec::new();
    let settings = &config.settings;
    if let Some(n) = settings.max_outer_iterations
        && n < 1
    {
        errors.push_field(
            IssueField::Settings,
            format!("settings.maxOuterIterations must be a positive integer (got {n})"),
        );
    }
    if settings.mode != SolveMode::Transient {
        return errors;
    }

    if settings.time_stepping == Some(TimeStepping::Adaptive) {
        match &settings.adaptive {
            None => errors
                .push_other("Adaptive time stepping requires settings.adaptive block".to_string()),
            Some(a) => {
                if a.dt_min <= 0.0 {
                    errors.push_field(
                        IssueField::Settings,
                        "settings.adaptive.dtMin must be positive".to_string(),
                    );
                }
                if a.dt_max <= 0.0 {
                    errors.push_field(
                        IssueField::Settings,
                        "settings.adaptive.dtMax must be positive".to_string(),
                    );
                }
                if a.dt_min >= a.dt_max {
                    errors.push_field(
                        IssueField::Settings,
                        "settings.adaptive.dtMin must be less than dtMax".to_string(),
                    );
                }
                if a.rel_tol <= 0.0 {
                    errors.push_field(
                        IssueField::Settings,
                        "settings.adaptive.relTol must be positive".to_string(),
                    );
                }
                if a.dt_initial.is_some_and(|v| v <= 0.0) {
                    errors.push_field(
                        IssueField::Settings,
                        "settings.adaptive.dtInitial must be positive".to_string(),
                    );
                }
            }
        }
    } else {
        match settings.dt {
            None => errors.push_other("Transient mode requires settings.dt".to_string()),
            Some(dt) if dt <= 0.0 => errors.push_field(
                IssueField::Settings,
                "settings.dt must be positive".to_string(),
            ),
            Some(_) => {}
        }
    }
    match settings.end_time {
        None => errors.push_other("Transient mode requires settings.endTime".to_string()),
        Some(t) if t <= 0.0 => errors.push_field(
            IssueField::Settings,
            "settings.endTime must be positive".to_string(),
        ),
        Some(_) => {}
    }
    if settings.time_stepping == Some(TimeStepping::Adaptive) {
        if let Some(t) = settings.end_time
            && !t.is_finite()
        {
            errors.push_field(
                IssueField::Settings,
                format!("settings.endTime must be finite (got {t})"),
            );
        }
    } else if let (Some(dt), Some(t)) = (settings.dt, settings.end_time)
        && !(dt <= 0.0)
        && !(t <= 0.0)
        && let Err(e) = fixed_step_count(t, dt)
    {
        errors.push_field(IssueField::Settings, e.to_string());
    }

    errors
}
