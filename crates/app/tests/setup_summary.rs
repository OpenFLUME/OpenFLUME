//! `state::setup_summary`: the "no effect" rules of Setup → Physics / Solver
//! (TypeScript `PhysicsTab` and `stepControls.ts`) and the page summaries.
mod common;

use common::*;
use openflume_app::state::setup_summary::*;
use openflume_core::schema::{Globalization, MomentumFluxScheme, SolveMode};

#[test]
fn the_scheme_and_audit_apply_exactly_when_the_solver_reads_them() {
    let mut s = cfg("t").settings;
    for momentum in [None, Some(true)] {
        for scheme in [None, Some(MomentumFluxScheme::Central)] {
            for mode in [SolveMode::Steady, SolveMode::Transient] {
                s.momentum_flux = momentum;
                s.momentum_flux_scheme = scheme;
                s.mode = mode;
                let a = physics_applicability(&s);
                let on = momentum == Some(true);
                assert_eq!(a.scheme.is_none(), on);
                assert_eq!(
                    a.audit.is_none(),
                    on && scheme.is_some() && mode == SolveMode::Steady
                );
            }
        }
    }
}

#[test]
fn solver_controls_follow_the_mode() {
    let mut s = cfg("t").settings;
    s.mode = SolveMode::Steady;
    let a = solver_applicability(&s);
    assert!(a.steady_solver.is_none());
    assert!(a.time_stepping.is_some() && a.certify_after_coupling.is_some());
    assert_eq!(default_globalization(s.mode), Globalization::TrustRegion);
    s.mode = SolveMode::Transient;
    let a = solver_applicability(&s);
    assert!(a.steady_solver.is_some());
    assert!(a.time_stepping.is_none() && a.certify_after_coupling.is_none());
    assert_eq!(default_globalization(s.mode), Globalization::LineSearch);
    // An explicit line search is the transient default, not an override.
    s.globalization = Some(Globalization::LineSearch);
    assert_eq!(numerics_overrides(&s), 0);
    s.globalization = Some(Globalization::TrustRegion);
    assert_eq!(numerics_overrides(&s), 1);
}

#[test]
fn the_formulation_summary_names_the_flag_combination() {
    let mut c = cfg("t");
    assert_eq!(formulation_summary(&c).headline, "No flux terms (default)");
    // incompressible water: no equation-of-state caveat
    assert!(!formulation_summary(&c).detail.contains("equation of state"));
    c.settings.momentum_flux = Some(true);
    c.settings.kinetic_energy = Some(true);
    let s = formulation_summary(&c);
    assert_eq!(s.headline, "Quasi-1-D compressible");
    assert!(s.detail.starts_with("Limited-upwind"));
}
