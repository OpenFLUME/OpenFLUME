//! Setup → Physics: the branch momentum / energy formulation, transonic
//! handling, and (under Advanced) the closure calibration constants.
//!
//! Order follows use: the two flux flags are what most models change, the
//! scheme and the audit only matter once momentum flux is on, and the
//! closure constants are a calibration surface few users ever touch.

use egui::{Id, Ui};
use openflume_core::closure_params::DEFAULT_CLOSURE_PARAMS;
use openflume_core::model_advisor::suggest_solver_settings;
use openflume_core::schema::{ClosureParams, MomentumFluxScheme, NetworkConfig};
use serde_json::{Map, Value};

use crate::state::setup_summary::{
    SuggestionPage, closure_overrides, formulation_summary, overrides_status, page_suggestion,
    physics_applicability, suggestion_label,
};
use crate::state::store::Store;
use crate::state::units::format_number;
use crate::ui::form::{self, Number, Row, Suggestion};

/// One closure correlation: its persisted group key, title, a note with the
/// correlation, and its constants (field key, label).
struct Correlation {
    group: &'static str,
    title: &'static str,
    note: &'static str,
    keys: &'static [(&'static str, &'static str)],
}

const CORRELATIONS: [Correlation; 3] = [
    Correlation {
        group: "dittusBoelter",
        title: "Dittus–Boelter",
        note: "Single-phase forced convection: Nu = C · Re^m · Pr^n.",
        keys: &[
            ("leadingCoefficient", "Leading coefficient C"),
            ("reynoldsExponent", "Reynolds exponent m"),
            ("prandtlExponent", "Prandtl exponent n"),
        ],
    },
    Correlation {
        group: "miropolskii",
        title: "Miropolskii",
        note: "Dispersed-flow film boiling (cryogenic chilldown): \
               Nu = C · [Re_g (x + (ρg/ρf)(1 − x))]^m · Pr_g^n · Y, \
               with Y = 1 − c_Y · (ρf/ρg − 1)^a · (1 − x)^b.",
        keys: &[
            ("leadingCoefficient", "Leading coefficient C"),
            ("reynoldsExponent", "Reynolds exponent m"),
            ("prandtlExponent", "Prandtl exponent n"),
            ("yCoefficient", "Y coefficient c_Y"),
            ("yDensityExponent", "Y density exponent a"),
            ("yQualityExponent", "Y quality exponent b"),
        ],
    },
    Correlation {
        group: "swameeJain",
        title: "Swamee–Jain",
        note: "Explicit Colebrook–White approximation of the Darcy factor: \
               f = C / log₁₀(ε/(d·D) + c_Re / Re^m)².",
        keys: &[
            ("leadingCoefficient", "Leading coefficient C"),
            ("roughnessDivisor", "Roughness divisor d"),
            ("reynoldsCoefficient", "Reynolds coefficient c_Re"),
            ("reynoldsExponent", "Reynolds exponent m"),
        ],
    },
];

/// The published value of a closure constant, read from the solver's own
/// defaults so the placeholder can never drift from what an empty field
/// means.
fn published(group: &str, key: Option<&str>) -> Option<f64> {
    let v = serde_json::to_value(DEFAULT_CLOSURE_PARAMS).ok()?;
    let g = v.get(group)?;
    match key {
        Some(k) => g.get(k)?.as_f64(),
        None => g.as_f64(),
    }
}

/// Set or clear ONE closure constant.  Clearing the last member of a group drops
/// the group and dropping the last group removes `closureParams` entirely, so an
/// unspecified config stays bit-identical to one that never carried the field.
fn set_closure(store: &mut Store, group: &str, key: Option<&str>, value: Option<f64>) {
    store.edit(|cfg| {
        let mut map: Map<String, Value> =
            match cfg.closure_params.as_ref().map(serde_json::to_value) {
                Some(Ok(Value::Object(m))) => m,
                _ => Map::new(),
            };
        match key {
            None => match value {
                Some(v) => {
                    map.insert(group.to_string(), serde_json::json!(v));
                }
                None => {
                    map.shift_remove(group);
                }
            },
            Some(key) => {
                let mut members = match map.shift_remove(group) {
                    Some(Value::Object(m)) => m,
                    _ => Map::new(),
                };
                match value {
                    Some(v) => {
                        members.insert(key.to_string(), serde_json::json!(v));
                    }
                    None => {
                        members.shift_remove(key);
                    }
                }
                if !members.is_empty() {
                    map.insert(group.to_string(), Value::Object(members));
                }
            }
        }
        cfg.closure_params = if map.is_empty() {
            None
        } else {
            serde_json::from_value::<ClosureParams>(Value::Object(map)).ok()
        };
    });
}

fn closure_value(cfg: &NetworkConfig, group: &str, key: Option<&str>) -> Option<f64> {
    let v = serde_json::to_value(cfg.closure_params.as_ref()?).ok()?;
    let g = v.get(group)?;
    match key {
        Some(k) => g.get(k)?.as_f64(),
        None => g.as_f64(),
    }
}

/// One closure constant: blank shows (and means) the published value; an
/// override names the published value beside the field.
fn closure_row(ui: &mut Ui, store: &mut Store, group: &str, key: Option<&str>, label: &str) {
    let cur = closure_value(store.config(), group, key);
    let default = published(group, key).map(format_number).unwrap_or_default();
    let unit = if cur.is_some() {
        format!("published {default}")
    } else {
        String::new()
    };
    if let Some(v) = Row::new(label).unit(unit).number(
        ui,
        Id::unique(("closure", group, key.unwrap_or(""))),
        Number::plain(cur, &default),
    ) {
        set_closure(store, group, key, v);
    }
}

fn suggestions(ui: &mut Ui, store: &mut Store) {
    let s = page_suggestion(
        &suggest_solver_settings(store.config()),
        SuggestionPage::Physics,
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

pub fn show(ui: &mut Ui, store: &mut Store) {
    let cfg = store.config_arc();
    let s = &cfg.settings;
    let summary = formulation_summary(&cfg);
    form::summary(ui, &summary.headline, &summary.detail);
    suggestions(ui, store);

    let applies = physics_applicability(s);
    form::section(
        ui,
        "Momentum and energy",
        Some("Which flux terms each branch carries."),
        |ui| {
            if let Some(on) = Row::new("Momentum flux")
                .help(
                    "Convective acceleration ΔP = (ṁ/A)² · (1/ρ_out − 1/ρ_in). \
                     Identically zero at constant density.",
                )
                .checkbox(ui, "Include momentum flux", s.momentum_flux == Some(true))
            {
                store.update_settings(|st| st.momentum_flux = on.then_some(true));
            }
            if let Some(on) = Row::new("Kinetic energy")
                .help(
                    "Branches transport ṁ · (h + V²/2). Required by reacting junctions; \
                     it is what gives real fluids their Mach coupling.",
                )
                .checkbox(ui, "Include kinetic energy", s.kinetic_energy == Some(true))
            {
                store.update_settings(|st| st.kinetic_energy = on.then_some(true));
            }
        },
    );

    form::section(
        ui,
        "Transonic handling",
        Some("How the momentum-flux term is discretized where the flow nears sonic speed."),
        |ui| {
            let scheme = s.momentum_flux_scheme.unwrap_or(MomentumFluxScheme::Upwind);
            if let Some(m) = Row::new("Flux scheme")
                .help(
                    "Limited upwind has no expansion-shock roots by construction and is \
                     seed-robust; its choked flow lands 2–6 % above the isentrope. Central is \
                     more accurate (< 1 %) where it converges to the physical root.",
                )
                .no_effect(applies.scheme)
                .select(
                    ui,
                    Id::unique("settings-momentum-scheme"),
                    &scheme,
                    &[
                        (MomentumFluxScheme::Upwind, "Limited upwind (default)"),
                        (MomentumFluxScheme::Central, "Central"),
                    ],
                )
            {
                store.update_settings(|st| {
                    st.momentum_flux_scheme = (m != MomentumFluxScheme::Upwind).then_some(m)
                });
            }
            if let Some(on) = Row::new("Admissibility")
                .help(
                    "Checks every converged ideal-gas branch: Δs = cp ln(T₂/T₁) − R ln(P₂/P₁) \
                     may not fall below the heat-extraction allowance. A violating root is \
                     re-seeded and re-solved. A clean residual is not proof of a physical \
                     answer here: leave it on.",
                )
                .no_effect(applies.audit)
                .checkbox(
                    ui,
                    "Second-law audit",
                    s.transonic_admissibility != Some(false),
                )
            {
                // On is the default, so only the opt-out is persisted.
                store.update_settings(|st| st.transonic_admissibility = (!on).then_some(false));
            }
        },
    );

    let overrides = closure_overrides(&cfg);
    form::advanced(
        ui,
        "settings-closure",
        "Closure calibration",
        &overrides_status(overrides, "All published values"),
        overrides > 0,
        |ui| {
            form::description(
                ui,
                "Empirical constants of the physical correlations. Leave a field blank to use \
                 the published value. Solver numerics are structurally unreachable from here.",
            );
            for c in &CORRELATIONS {
                form::subheading(ui, c.title, Some(c.note));
                for (key, label) in c.keys {
                    closure_row(ui, store, c.group, Some(key), label);
                }
            }
            form::subheading(
                ui,
                "Solid heat capacity",
                Some(
                    "A material property, not a closure constant: a uniform multiplier on every \
                     solid node's cp (constants and T-curves alike).",
                ),
            );
            closure_row(ui, store, "solidCpScale", None, "cp scale");
        },
    );
}
