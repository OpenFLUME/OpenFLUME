//! `settings.mode == transient` requirements: `dt`/`endTime` for fixed
//! stepping, or the `adaptive` block (dtMin/dtMax/relTol/dtInitial) plus
//! `endTime` for adaptive stepping.  Also the transient solver control
//! `maxOuterIterations` (checked in every mode so a typo is reported even
//! when the model is solved steady).  `closureFluidState` is a closed enum
//! here, so the TypeScript membership check has no counterpart.

use crate::schema::{ResolvedNetworkConfig, SolveMode, TimeStepping};

pub fn validate_transient_settings(config: &ResolvedNetworkConfig) -> Vec<String> {
    let mut errors: Vec<String> = Vec::new();
    let settings = &config.settings;
    if let Some(n) = settings.max_outer_iterations
        && n < 1
    {
        errors.push(format!(
            "settings.maxOuterIterations must be a positive integer (got {n})"
        ));
    }
    if settings.mode != SolveMode::Transient {
        return errors;
    }

    if settings.time_stepping == Some(TimeStepping::Adaptive) {
        match &settings.adaptive {
            None => {
                errors.push("Adaptive time stepping requires settings.adaptive block".to_string())
            }
            Some(a) => {
                if a.dt_min <= 0.0 {
                    errors.push("settings.adaptive.dtMin must be positive".to_string());
                }
                if a.dt_max <= 0.0 {
                    errors.push("settings.adaptive.dtMax must be positive".to_string());
                }
                if a.dt_min >= a.dt_max {
                    errors.push("settings.adaptive.dtMin must be less than dtMax".to_string());
                }
                if a.rel_tol <= 0.0 {
                    errors.push("settings.adaptive.relTol must be positive".to_string());
                }
                if a.dt_initial.is_some_and(|v| v <= 0.0) {
                    errors.push("settings.adaptive.dtInitial must be positive".to_string());
                }
            }
        }
    } else {
        match settings.dt {
            None => errors.push("Transient mode requires settings.dt".to_string()),
            Some(dt) if dt <= 0.0 => errors.push("settings.dt must be positive".to_string()),
            Some(_) => {}
        }
    }
    match settings.end_time {
        None => errors.push("Transient mode requires settings.endTime".to_string()),
        Some(t) if t <= 0.0 => errors.push("settings.endTime must be positive".to_string()),
        Some(_) => {}
    }

    errors
}
