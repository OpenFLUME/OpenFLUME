//! Setup → Solver: mode and time window, convergence, and (under Advanced)
//! the adaptive error control and the Newton strategy.
//!
//! Order follows use: mode, end time and step are what most models set;
//! tolerance and relaxation come next; the Newton strategy and the error
//! control floors are for a solve that will not converge.

use egui::{Id, Ui};
use openflume_core::model_advisor::suggest_solver_settings;
use openflume_core::schema::{
    AdaptiveSettings, Globalization, JacobianKind, SolveMode, SteadySolverKind, TimeStepping,
};

use crate::state::setup_summary::{
    SuggestionPage, default_globalization, numerics_overrides, overrides_status, page_suggestion,
    relaxation_help, relaxation_placeholder, solver_applicability, solver_summary,
    suggestion_label,
};
use crate::state::store::Store;
use crate::state::units::{QuantityKind, UnitPreferences};
use crate::ui::form::{self, Number, Row, Suggestion};

fn relaxation_range(v: f64) -> Result<(), &'static str> {
    if v > 0.0 && v <= 1.0 {
        Ok(())
    } else {
        Err("Relaxation must be in (0, 1].")
    }
}

fn iteration_count(v: f64) -> Result<(), &'static str> {
    if v >= 1.0 && v.fract() == 0.0 && v <= f64::from(u32::MAX) {
        Ok(())
    } else {
        Err("Must be a whole number of at least 1.")
    }
}

/// The adaptive block the fields show when the model has none: the values a
/// new block is created with on the first edit.
fn adaptive_seed() -> AdaptiveSettings {
    AdaptiveSettings {
        dt_initial: None,
        dt_min: 1e-9,
        dt_max: 1.0,
        rel_tol: 1e-3,
        abs_tol_p: None,
        abs_tol_t: None,
        abs_tol_mdot: None,
        safety: None,
    }
}

fn suggestions(ui: &mut Ui, store: &mut Store) {
    let s = page_suggestion(
        &suggest_solver_settings(store.config()),
        SuggestionPage::Solver,
    );
    let items: Vec<Suggestion<'_>> = s
        .rationale
        .iter()
        .map(|r| Suggestion {
            label: suggestion_label(&r.field),
            value: &r.suggestion,
            reason: &r.reason,
        })
        .collect();
    if form::suggestions(ui, &items, "Apply suggestions") {
        let patch = s.patch.clone();
        store.update_settings(|st| patch.apply_to(st));
    }
}

/// One field of the adaptive block.  Edits write the whole block (seeded
/// with the shown values when the model has none).
fn adaptive_row(
    ui: &mut Ui,
    store: &mut Store,
    row: Row<'_>,
    id: &str,
    n: Number<'_>,
    set: fn(&mut AdaptiveSettings, Option<f64>),
) {
    if let Some(v) = row.number(ui, Id::new(id), n) {
        let mut next = store
            .config()
            .settings
            .adaptive
            .clone()
            .unwrap_or_else(adaptive_seed);
        set(&mut next, v);
        store.update_settings(|st| st.adaptive = Some(next));
    }
}

fn time_section(ui: &mut Ui, store: &mut Store, prefs: &UnitPreferences) {
    let s = store.config().settings.clone();
    let applies = solver_applicability(&s);
    let steady = applies.time_stepping.is_some();
    form::section(
        ui,
        "Mode and time",
        Some("What is solved, and over which time window."),
        |ui| {
            if let Some(mode) = Row::new("Mode")
                .help(
                    "Steady finds the operating point. Transient marches from the initial state \
                     to the end time.",
                )
                .select(
                    ui,
                    Id::new("settings-mode"),
                    &s.mode,
                    &[
                        (SolveMode::Steady, "Steady"),
                        (SolveMode::Transient, "Transient"),
                    ],
                )
            {
                store.update_settings(|st| st.mode = mode);
            }
            if let Some(reason) = applies.time_stepping {
                form::inactive_note(ui, reason);
            }
            if let Some(v) = Row::new("End time").inactive(steady).number(
                ui,
                Id::new("settings-end"),
                Number::plain(s.end_time, "")
                    .quantity(QuantityKind::Time, prefs)
                    .check(form::positive),
            ) {
                store.update_settings(|st| st.end_time = v);
            }
            let stepping = s.time_stepping.unwrap_or(TimeStepping::Fixed);
            if let Some(t) = Row::new("Stepping")
                .help(
                    "Adaptive sizes each step from a step-doubling error estimate, so steps \
                     are small only during fast events.",
                )
                .inactive(steady)
                .select(
                    ui,
                    Id::new("settings-time-stepping"),
                    &stepping,
                    &[
                        (TimeStepping::Fixed, "Fixed dt"),
                        (TimeStepping::Adaptive, "Adaptive"),
                    ],
                )
            {
                store.update_settings(|st| {
                    st.time_stepping = (t == TimeStepping::Adaptive).then_some(t);
                    // The adaptive fields show the seed values: store them,
                    // so what the page shows is what the solver reads.
                    if t == TimeStepping::Adaptive && st.adaptive.is_none() {
                        st.adaptive = Some(adaptive_seed());
                    }
                });
            }
            if stepping == TimeStepping::Fixed {
                if let Some(v) = Row::new("Time step").inactive(steady).number(
                    ui,
                    Id::new("settings-dt"),
                    Number::plain(s.dt, "")
                        .quantity(QuantityKind::Time, prefs)
                        .check(form::positive),
                ) {
                    store.update_settings(|st| st.dt = v);
                }
                return;
            }
            let a = s.adaptive.clone().unwrap_or_else(adaptive_seed);
            let time = |v, p| {
                Number::plain(v, p)
                    .quantity(QuantityKind::Time, prefs)
                    .check(form::positive)
            };
            adaptive_row(
                ui,
                store,
                Row::new("Initial dt")
                    .help(
                        "Empty starts from Time step if one is set, else from √(min dt · max dt).",
                    )
                    .inactive(steady),
                "a-dt0",
                time(a.dt_initial, ""),
                |a, v| a.dt_initial = v,
            );
            adaptive_row(
                ui,
                store,
                Row::new("Min dt").inactive(steady),
                "a-dtmin",
                time(Some(a.dt_min), "").required(),
                |a, v| a.dt_min = v.unwrap_or(a.dt_min),
            );
            adaptive_row(
                ui,
                store,
                Row::new("Max dt").inactive(steady),
                "a-dtmax",
                time(Some(a.dt_max), "").required(),
                |a, v| a.dt_max = v.unwrap_or(a.dt_max),
            );
            adaptive_row(
                ui,
                store,
                Row::new("Relative tolerance")
                    .help("Local error target per step, relative to each state's magnitude.")
                    .inactive(steady),
                "a-rtol",
                Number::plain(Some(a.rel_tol), "")
                    .required()
                    .check(form::positive),
                |a, v| a.rel_tol = v.unwrap_or(a.rel_tol),
            );
        },
    );
}

/// The rarely changed floors of the adaptive error controller.
fn error_control(ui: &mut Ui, store: &mut Store) {
    let s = store.config().settings.clone();
    let a = s.adaptive.clone().unwrap_or_else(adaptive_seed);
    let changed = [
        a.safety.is_some(),
        a.abs_tol_p.is_some(),
        a.abs_tol_t.is_some(),
    ]
    .into_iter()
    .filter(|b| *b)
    .count();
    form::advanced(
        ui,
        "settings-error-control",
        "Error control",
        &overrides_status(changed, "Defaults"),
        changed > 0,
        |ui| {
            form::description(
                ui,
                "Each state's error is scaled by abs + rel · |y|, so the absolute floors stop \
                 tiny pressures and temperatures from driving dt down needlessly.",
            );
            adaptive_row(
                ui,
                store,
                Row::new("Safety factor").help("The step-size factor is safety · err^(−1/2)."),
                "a-safety",
                Number::plain(a.safety, "0.9 (default)").check(form::positive),
                |a, v| a.safety = v,
            );
            adaptive_row(
                ui,
                store,
                Row::new("Pressure floor").unit("Pa"),
                "a-atolp",
                Number::plain(a.abs_tol_p, "100 (default)").check(form::positive),
                |a, v| a.abs_tol_p = v,
            );
            adaptive_row(
                ui,
                store,
                Row::new("Temperature floor").unit("K"),
                "a-atolt",
                Number::plain(a.abs_tol_t, "0.01 (default)").check(form::positive),
                |a, v| a.abs_tol_t = v,
            );
        },
    );
}

fn convergence(ui: &mut Ui, store: &mut Store) {
    let s = store.config().settings.clone();
    form::section(
        ui,
        "Convergence",
        Some("When a Newton solve, or a transient step, counts as converged."),
        |ui| {
            if let Some(Some(v)) = Row::new("Tolerance")
                .help(
                    "Newton stops when the residual norm ‖R‖₂ (mixed kg/s, Pa and W) falls \
                     below this.",
                )
                .number(
                    ui,
                    Id::new("settings-tol"),
                    Number::plain(Some(s.tolerance), "")
                        .required()
                        .check(form::positive),
                )
            {
                store.update_settings(|st| st.tolerance = v);
            }
            if let Some(Some(v)) = Row::new("Max iterations")
                .help(
                    "Newton iterations allowed per solve (per step in transient) before it fails.",
                )
                .number(
                    ui,
                    Id::new("settings-maxit"),
                    Number::plain(Some(f64::from(s.max_iterations)), "")
                        .required()
                        .check(iteration_count),
                )
            {
                store.update_settings(|st| st.max_iterations = v as u32);
            }
            let placeholder = relaxation_placeholder();
            let help = relaxation_help();
            if let Some(v) = Row::new("Relaxation").help(&help).number(
                ui,
                Id::new("settings-relax"),
                Number::plain(s.relaxation, &placeholder).check(relaxation_range),
            ) {
                store.update_settings(|st| st.relaxation = v);
            }
        },
    );
}

fn newton_strategy(ui: &mut Ui, store: &mut Store) {
    let s = store.config().settings.clone();
    let applies = solver_applicability(&s);
    let overrides = numerics_overrides(&s);
    form::advanced(
        ui,
        "settings-numerics",
        "Newton strategy",
        &overrides_status(overrides, "Defaults"),
        overrides > 0,
        |ui| {
            form::description(
                ui,
                "Defaults suit every shipped example. Change these only when a solve will not \
                 converge.",
            );
            let steady = s.steady_solver.unwrap_or(SteadySolverKind::Ptc);
            if let Some(k) = Row::new("Steady solver")
                .help(
                    "When a Newton step does not reduce the residual, PTC adds 1/Δτ to the weak \
                     diagonals and retries with a smaller Δτ. Real-fluid networks only.",
                )
                .no_effect(applies.steady_solver)
                .select(
                    ui,
                    Id::new("settings-steady-solver"),
                    &steady,
                    &[
                        (SteadySolverKind::Ptc, "Pseudo-transient (default)"),
                        (SteadySolverKind::Direct, "Direct Newton"),
                    ],
                )
            {
                store.update_settings(|st| {
                    st.steady_solver = (k != SteadySolverKind::Ptc).then_some(k)
                });
            }
            // The default depends on the mode (trust region steady, line
            // search transient), so "(default)" follows the mode and only a
            // choice that differs from it is stored.  Both are valid in
            // either mode, as in the TypeScript app.
            let default = default_globalization(s.mode);
            let glob = s.globalization.unwrap_or(default);
            let label = |g: Globalization, text: &'static str| -> String {
                if g == default {
                    format!("{text} (default)")
                } else {
                    text.to_string()
                }
            };
            let tr = label(Globalization::TrustRegion, "Trust region");
            let ls = label(Globalization::LineSearch, "Line search");
            if let Some(g) = Row::new("Globalization")
                .help(
                    "Trust region takes a dogleg step inside an adaptive radius; line search \
                     halves the Newton step until the residual falls. Only real-fluid \
                     (enthalpy-state) networks use the trust region; others take line-search \
                     steps either way.",
                )
                .select(
                    ui,
                    Id::new("settings-glob"),
                    &glob,
                    &[
                        (Globalization::TrustRegion, tr.as_str()),
                        (Globalization::LineSearch, ls.as_str()),
                    ],
                )
            {
                store.update_settings(|st| st.globalization = (g != default).then_some(g));
            }
            let jac = s.jacobian.unwrap_or(JacobianKind::Hybrid);
            if let Some(j) = Row::new("Jacobian")
                .help(
                    "Hybrid takes exact dual-number derivatives wherever the residual is \
                     differentiable and finite differences only where it is not.",
                )
                .select(
                    ui,
                    Id::new("settings-jac"),
                    &jac,
                    &[
                        (JacobianKind::Hybrid, "Hybrid analytic / FD (default)"),
                        (JacobianKind::Fd, "Finite difference"),
                    ],
                )
            {
                store.update_settings(|st| st.jacobian = (j != JacobianKind::Hybrid).then_some(j));
            }
            if let Some(on) = Row::new("Coupling check")
                .help(
                    "Experimental. Re-measures the transient real-fluid residual after the wall \
                     solve and h-map refresh. Leave off unless you are chasing a dome-edge stall.",
                )
                .no_effect(applies.certify_after_coupling)
                .checkbox(
                    ui,
                    "Re-certify after coupling",
                    s.certify_after_coupling == Some(true),
                )
            {
                store.update_settings(|st| st.certify_after_coupling = on.then_some(true));
            }
        },
    );
}

pub fn show(ui: &mut Ui, store: &mut Store) {
    let prefs = store.prefs.units.clone();
    let summary = solver_summary(&store.config().settings);
    form::summary(ui, &summary.headline, &summary.detail);
    suggestions(ui, store);
    time_section(ui, store, &prefs);
    convergence(ui, store);
    let s = &store.config().settings;
    if s.mode == SolveMode::Transient && s.time_stepping == Some(TimeStepping::Adaptive) {
        error_control(ui, store);
    }
    newton_strategy(ui, store);
}
