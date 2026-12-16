use egui::{Id, RichText, Ui};
use openflume_core::model_advisor::suggest_solver_settings;
use openflume_core::schema::{
    Globalization, JacobianKind, SolveMode, SteadySolverKind, TimeStepping,
};

use crate::state::setup_summary::{default_globalization, relaxation_help, relaxation_placeholder};
use crate::state::store::Store;
use crate::ui::form::{self, Number};
use crate::ui::icons::{Icon, icon_text_button};
use crate::ui::inspector::widgets::{self, section, select};
use crate::ui::setup::number;
use crate::ui::theme;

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

pub fn show(ui: &mut Ui, store: &mut Store) {
    let cfg = store.config().clone();
    let s = &cfg.settings;

    // Suggested settings: never applied silently.
    let suggestion = suggest_solver_settings(&cfg);
    if !suggestion.rationale.is_empty() {
        egui::Frame::group(ui.style())
            .fill(theme::with_alpha(theme::INFO, 24))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Suggested for this model").strong());
                    if icon_text_button(ui, Icon::Check, "Apply all").clicked() {
                        let patch = suggestion.patch.clone();
                        store.update_settings(|st| patch.apply_to(st));
                    }
                });
                for r in &suggestion.rationale {
                    ui.label(
                        RichText::new(format!("{} → {}", r.field, r.suggestion))
                            .monospace()
                            .small(),
                    );
                    ui.label(RichText::new(&r.reason).small().color(theme::TEXT_3));
                }
            });
        ui.add_space(6.0);
    }

    section(ui, "Mode");
    if let Some(mode) = select(
        ui,
        Id::new("settings-mode"),
        "Mode",
        &s.mode,
        &[
            (SolveMode::Steady, "Steady"),
            (SolveMode::Transient, "Transient"),
        ],
    ) {
        store.update_settings(|st| st.mode = mode);
    }

    section(ui, "Convergence");
    if let Some(Some(v)) = number(
        ui,
        Id::new("settings-tol"),
        "Tolerance",
        Number::plain(Some(s.tolerance), "")
            .required()
            .check(form::positive),
    ) {
        store.update_settings(|st| st.tolerance = v);
    }
    if let Some(Some(v)) = number(
        ui,
        Id::new("settings-maxit"),
        "Max Iterations",
        Number::plain(Some(f64::from(s.max_iterations)), "")
            .required()
            .check(iteration_count),
    ) {
        store.update_settings(|st| st.max_iterations = v as u32);
    }
    let placeholder = relaxation_placeholder();
    if let Some(v) = number(
        ui,
        Id::new("settings-relax"),
        "Relaxation",
        Number::plain(s.relaxation, &placeholder).check(relaxation_range),
    ) {
        store.update_settings(|st| st.relaxation = v);
    }
    widgets::hint(ui, &relaxation_help());

    section(ui, "Time stepping");
    if s.mode == SolveMode::Steady {
        ui.label(
            RichText::new("Time stepping applies to transient solves only.")
                .small()
                .color(theme::TEXT_3),
        );
    } else {
        let stepping = s.time_stepping.unwrap_or(TimeStepping::Fixed);
        if let Some(t) = select(
            ui,
            Id::new("settings-time-stepping"),
            "Time stepping",
            &stepping,
            &[
                (TimeStepping::Fixed, "Fixed dt"),
                (TimeStepping::Adaptive, "Adaptive"),
            ],
        ) {
            store.update_settings(|st| {
                st.time_stepping = (t == TimeStepping::Adaptive).then_some(t)
            });
        }
        if stepping == TimeStepping::Fixed {
            if let Some(v) = number(
                ui,
                Id::new("settings-dt"),
                "Time Step (dt) [s]",
                Number::plain(s.dt, "").check(form::positive),
            ) {
                store.update_settings(|st| st.dt = v);
            }
            if let Some(v) = number(
                ui,
                Id::new("settings-end"),
                "End Time [s]",
                Number::plain(s.end_time, "").check(form::positive),
            ) {
                store.update_settings(|st| st.end_time = v);
            }
        } else {
            if let Some(v) = number(
                ui,
                Id::new("settings-end"),
                "End Time [s]",
                Number::plain(s.end_time, "").check(form::positive),
            ) {
                store.update_settings(|st| st.end_time = v);
            }
            let a = s
                .adaptive
                .clone()
                .unwrap_or(openflume_core::schema::AdaptiveSettings {
                    dt_initial: None,
                    dt_min: 1e-9,
                    dt_max: 1.0,
                    rel_tol: 1e-3,
                    abs_tol_p: None,
                    abs_tol_t: None,
                    abs_tol_mdot: None,
                    safety: None,
                });
            macro_rules! adaptive {
                ($label:expr, $id:expr, $get:expr, $set:expr, $req:expr) => {
                    let n = Number::plain($get, "");
                    let n = if $req { n.required() } else { n };
                    if let Some(v) = number(ui, Id::new($id), $label, n) {
                        let mut next = a.clone();
                        let apply: &dyn Fn(
                            &mut openflume_core::schema::AdaptiveSettings,
                            Option<f64>,
                        ) = &$set;
                        apply(&mut next, v);
                        if !$req || v.is_some() {
                            store.update_settings(|st| st.adaptive = Some(next));
                        }
                    }
                };
            }
            adaptive!(
                "Min dt",
                "a-dtmin",
                Some(a.dt_min),
                |a, v| a.dt_min = v.unwrap_or(a.dt_min),
                true
            );
            adaptive!(
                "Max dt",
                "a-dtmax",
                Some(a.dt_max),
                |a, v| a.dt_max = v.unwrap_or(a.dt_max),
                true
            );
            adaptive!(
                "Initial dt",
                "a-dt0",
                a.dt_initial,
                |a, v| a.dt_initial = v,
                false
            );
            adaptive!(
                "Relative tolerance",
                "a-rtol",
                Some(a.rel_tol),
                |a, v| a.rel_tol = v.unwrap_or(a.rel_tol),
                true
            );
            adaptive!(
                "Safety factor",
                "a-safety",
                a.safety,
                |a, v| a.safety = v,
                false
            );
            adaptive!(
                "Absolute pressure tolerance",
                "a-atolp",
                a.abs_tol_p,
                |a, v| a.abs_tol_p = v,
                false
            );
            adaptive!(
                "Absolute temperature tolerance",
                "a-atolt",
                a.abs_tol_t,
                |a, v| a.abs_tol_t = v,
                false
            );
        }
    }

    ui.add_space(6.0);
    egui::CollapsingHeader::new("Advanced numerics — Newton strategy")
        .id_salt("settings-numerics")
        .show(ui, |ui| {
            let steady = s.steady_solver.unwrap_or(SteadySolverKind::Ptc);
            if s.mode == SolveMode::Steady
                && let Some(k) = select(
                    ui,
                    Id::new("settings-steady-solver"),
                    "Steady solver",
                    &steady,
                    &[
                        (SteadySolverKind::Ptc, "Pseudo-transient continuation (PTC)"),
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
            if let Some(g) = select(
                ui,
                Id::new("settings-glob"),
                "Globalization",
                &glob,
                &[
                    (Globalization::TrustRegion, tr.as_str()),
                    (Globalization::LineSearch, ls.as_str()),
                ],
            ) {
                store.update_settings(|st| st.globalization = (g != default).then_some(g));
            }
            widgets::hint(
                ui,
                "Only real-fluid (enthalpy-state) networks use the trust region; other networks take line-search steps either way.",
            );
            let jac = s.jacobian.unwrap_or(JacobianKind::Hybrid);
            if let Some(j) = select(
                ui,
                Id::new("settings-jac"),
                "Jacobian",
                &jac,
                &[
                    (JacobianKind::Hybrid, "Hybrid analytic / FD (default)"),
                    (JacobianKind::Fd, "Finite difference"),
                ],
            ) {
                store.update_settings(|st| st.jacobian = (j != JacobianKind::Hybrid).then_some(j));
            }
            if let Some(on) = widgets::checkbox(
                ui,
                "Re-certify after coupling (experimental)",
                s.certify_after_coupling == Some(true),
            ) {
                store.update_settings(|st| st.certify_after_coupling = on.then_some(true));
            }
        });
}
