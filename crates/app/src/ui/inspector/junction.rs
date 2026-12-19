//! Reacting-junction editor and results of an internal fluid node
//! (docs/combustion.md).
//!
//! A checkbox declares the node a junction (a combustor: reactant streams of
//! unlike fluids combine into one product gas), and the conditional form edits
//! the thermochemistry model, propellants, efficiency, the product fluid and the
//! role of each inbound branch.  Once a run has solved it, the readout shows the
//! chamber pressure, O/F, per-role flows and the CEA product-gas state.

use egui::{Id, RichText, Ui};
use openflume_core::schema::{
    CombustionPropellants, FluidNode, JunctionConfig, JunctionModelConfig, JunctionModelKind, Param,
};

use super::widgets::{self, hint, labelled, plain_number, section, select};
use crate::state::format::{format_sig, format_with_unit};
use crate::state::junction_ui::{
    can_declare_junction, default_model, inbound_branches, junction_reading, model_label,
    model_roles, new_junction, product_fluid_choices, propellant_choices, propellant_name,
    with_role,
};
use crate::state::store::{RunStatus, Store};
use crate::state::units::QuantityKind as Q;
use crate::ui::ctx::FieldCtx;
use crate::ui::results::widgets::pill;
use crate::ui::theme;
use crate::ui::tokens::space;

/// The editor (internal nodes only).
pub fn editor(ui: &mut Ui, store: &mut Store, ctx: &FieldCtx, node: &FluidNode) {
    let id = node.id.as_str();
    let salt = format!("junction-{id}");
    let junction = ctx
        .config
        .junctions
        .iter()
        .flatten()
        .find(|j| j.node == id)
        .cloned();
    let can_create = can_declare_junction(ctx.config);

    section(ui, "Reacting junction");
    let mut checked = junction.is_some();
    let toggled = crate::ui::components::checkbox_enabled(
        ui,
        &mut checked,
        "Reacting junction (combustor)",
        junction.is_some() || can_create,
    )
    .changed();
    if toggled {
        if checked {
            if let Some(j) = new_junction(ctx.config, id) {
                store.upsert_junction(j);
            }
        } else {
            store.remove_junction(id);
        }
    }
    let Some(junction) = junction else {
        if !can_create {
            hint(
                ui,
                "Requires a named idealGas fluid to act as the combustion product (its \
                 R/γ/μ/cp are rewritten from the thermochemistry lookup), or a named \
                 thermallyPerfectGas fluid for a fuel–air burner. Add one under Setup → Fluids \
                 first.",
            );
        }
        return;
    };

    let commit = |store: &mut Store, f: &mut dyn FnMut(&mut JunctionConfig)| {
        let mut next = junction.clone();
        f(&mut next);
        if next != junction {
            store.upsert_junction(next);
        }
    };

    labelled(ui, "Junction label", |ui| {
        if let Some(text) = widgets::text_commit(
            ui,
            Id::unique((&salt, "label")),
            junction.label.as_deref().unwrap_or(""),
            ui.available_width(),
            &junction.id,
        ) {
            let label = (!text.trim().is_empty()).then(|| text.trim().to_string());
            commit(store, &mut |j| j.label = label.clone());
        }
    });
    let kind = junction.model.kind();
    let kinds: Vec<(JunctionModelKind, &str)> = JunctionModelKind::ALL
        .iter()
        .map(|k| (*k, model_label(*k)))
        .collect();
    if let Some(next) = select(
        ui,
        Id::unique((&salt, "model")),
        "Thermochemistry model",
        &kind,
        &kinds,
    ) && next != kind
    {
        let product = product_fluid_choices(ctx.config, next).into_iter().next();
        commit(store, &mut |j| {
            j.model = default_model(next);
            j.inlets.clear();
            if let Some(name) = &product {
                j.product_fluid = name.clone();
            }
        });
    }
    match junction.model.clone() {
        JunctionModelConfig::CeaTable {
            propellants,
            efficiency,
        } => cea_table_fields(ui, store, &salt, &commit, propellants, efficiency),
        JunctionModelConfig::FuelAir { .. } => {
            fuel_air_fields(ui, store, &salt, &commit, &junction.model)
        }
    }
    let fluids = product_fluid_choices(ctx.config, kind);
    let fluid_opts: Vec<(String, &str)> = fluids.iter().map(|n| (n.clone(), n.as_str())).collect();
    if let Some(name) = select(
        ui,
        Id::unique((&salt, "product")),
        "Product fluid",
        &junction.product_fluid,
        &fluid_opts,
    ) {
        commit(store, &mut |j| j.product_fluid = name.clone());
    }

    ui.add_space(space::S02);
    ui.label(
        RichText::new("INLET ROLES")
            .small()
            .strong()
            .color(theme::TEXT_3),
    );
    let inbound = inbound_branches(ctx.config, id);
    if inbound.is_empty() {
        hint(
            ui,
            "No branch ends at this node yet. Draw the reactant feed branches into it, then \
             assign each one a role here.",
        );
    }
    let roles = model_roles(&junction.model);
    for (branch, name) in &inbound {
        let current: Option<String> = junction
            .inlets
            .iter()
            .find(|i| &i.branch == branch)
            .map(|i| i.role.clone());
        let mut options: Vec<(Option<String>, &str)> = vec![(None, "Not an inlet")];
        options.extend(roles.iter().map(|r| (Some((*r).to_string()), *r)));
        if let Some(role) = select(
            ui,
            Id::unique((&salt, "role", branch)),
            name,
            &current,
            &options,
        ) {
            let next = with_role(&junction, branch, role.as_deref());
            store.upsert_junction(next);
        }
    }
    hint(
        ui,
        match kind {
            JunctionModelKind::CeaTable => {
                "The node's energy equation becomes the thermochemical closure h = efficiency · \
                 h(T0(Pc, O/F)) solved inside the Newton system; the product fluid's gas properties \
                 refresh from the same lookup. Requires kinetic energy enabled (steady or transient; see \
                 docs/combustion.md), and every role above must be covered by at least one inlet. In \
                 transient mode this node also needs a positive volume for its mass-storage term."
            }
            JunctionModelKind::FuelAir => {
                "The fuel enters this node as a source of mass ṁf and of enthalpy ṁf·(efficiency · \
                 LHV + h_f); the node keeps its ordinary mass and energy equations. The product \
                 fluid's fuel–air ratio refreshes from the solved flows. Requires kinetic energy \
                 enabled and at least one air inlet carrying a thermallyPerfectGas fluid."
            }
        },
    );
}

type Commit<'a> = dyn Fn(&mut Store, &mut dyn FnMut(&mut JunctionConfig)) + 'a;

fn cea_table_fields(
    ui: &mut Ui,
    store: &mut Store,
    salt: &str,
    commit: &Commit<'_>,
    propellants: CombustionPropellants,
    efficiency: Option<f64>,
) {
    let props: Vec<(CombustionPropellants, &str)> = propellant_choices()
        .into_iter()
        .map(|p| (p, propellant_name(p)))
        .collect();
    if let Some(p) = select(
        ui,
        Id::unique((salt, "propellants")),
        "Propellants",
        &propellants,
        &props,
    ) {
        commit(store, &mut |j| {
            j.model = JunctionModelConfig::CeaTable {
                propellants: p,
                efficiency,
            }
        });
    }
    if let Some(v) = plain_number(
        ui,
        Id::unique((salt, "efficiency")),
        "Efficiency (enthalpy rise, 0–1]",
        efficiency,
        "1",
    ) {
        commit(store, &mut |j| {
            j.model = JunctionModelConfig::CeaTable {
                propellants,
                efficiency: v,
            }
        });
    }
}

fn fuel_air_fields(
    ui: &mut Ui,
    store: &mut Store,
    salt: &str,
    commit: &Commit<'_>,
    model: &JunctionModelConfig,
) {
    let JunctionModelConfig::FuelAir {
        fuel_flow,
        lower_heating_value,
        efficiency,
        fuel_enthalpy,
    } = model.clone()
    else {
        return;
    };
    let set = |store: &mut Store, f: &dyn Fn(&mut JunctionModelConfig)| {
        commit(store, &mut |j| f(&mut j.model));
    };
    match fuel_flow {
        Param::Value(v) => {
            if let Some(Some(next)) = plain_number(
                ui,
                Id::unique((salt, "fuelFlow")),
                "Fuel flow (kg/s)",
                Some(v),
                "0",
            ) {
                set(store, &|m| {
                    if let JunctionModelConfig::FuelAir { fuel_flow, .. } = m {
                        *fuel_flow = Param::Value(next);
                    }
                });
            }
        }
        Param::Expr { expr } => {
            labelled(ui, "Fuel flow (kg/s)", |ui| {
                ui.label(format!("{{ {expr} }}"));
            });
        }
    }
    if let Some(Some(next)) = plain_number(
        ui,
        Id::unique((salt, "lhv")),
        "Lower heating value (J/kg)",
        Some(lower_heating_value),
        "4.32e7",
    ) {
        set(store, &|m| {
            if let JunctionModelConfig::FuelAir {
                lower_heating_value,
                ..
            } = m
            {
                *lower_heating_value = next;
            }
        });
    }
    if let Some(next) = plain_number(
        ui,
        Id::unique((salt, "efficiency")),
        "Combustion efficiency (0–1]",
        efficiency,
        "1",
    ) {
        set(store, &|m| {
            if let JunctionModelConfig::FuelAir { efficiency, .. } = m {
                *efficiency = next;
            }
        });
    }
    if let Some(next) = plain_number(
        ui,
        Id::unique((salt, "fuelEnthalpy")),
        "Fuel sensible enthalpy (J/kg, from 298.15 K)",
        fuel_enthalpy,
        "0",
    ) {
        set(store, &|m| {
            if let JunctionModelConfig::FuelAir { fuel_enthalpy, .. } = m {
                *fuel_enthalpy = next;
            }
        });
    }
}

fn kv(ui: &mut Ui, key: &str, value: &str, stale: bool) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(key).small().color(theme::TEXT_3));
        ui.label(RichText::new(value).color(if stale { theme::TEXT_3 } else { theme::TEXT_1 }));
    });
}

/// The junction summary of the displayed (or live, while running) result, read
/// at the selected time step.  Renders nothing without a matching junction.
pub fn results(ui: &mut Ui, store: &Store, ctx: &FieldCtx, node_id: &str) {
    let Some(junction) = ctx
        .config
        .junctions
        .iter()
        .flatten()
        .find(|j| j.node == node_id)
    else {
        return;
    };
    let r = store.results();
    let running = r.run_status == RunStatus::Running;
    let active = if running {
        r.live_result.as_deref()
    } else {
        r.result.as_deref()
    };
    let Some(reading) = active.and_then(|a| junction_reading(a, &junction.id, r.time_index)) else {
        return;
    };
    let s = &reading.summary;
    let stale = store.result_stale();
    let prefs = Some(ctx.prefs);
    ui.add_space(space::S03);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!("JUNCTION SUMMARY{}", reading.step_label))
                .small()
                .strong()
                .color(theme::TEXT_3),
        );
        if s.clamped_pc || s.clamped_of {
            pill(ui, "clamped", theme::WARN);
        }
        if stale {
            pill(ui, "stale", theme::WARN);
        }
    });
    kv(
        ui,
        "Chamber pressure (Pc)",
        &format_with_unit(s.pc, Q::Pressure, prefs, 4),
        stale,
    );
    kv(
        ui,
        "Product temperature",
        &format_with_unit(s.product_temperature, Q::Temperature, prefs, 4),
        stale,
    );
    if let Some(of) = s.of {
        kv(ui, "O/F", &format_sig(of, 4), stale);
    }
    if let Some(far) = s.fuel_air_ratio {
        kv(ui, "Fuel–air ratio", &format_sig(far, 4), stale);
    }
    let burner = s.fuel_air_ratio.is_some();
    for (role, v) in &s.mdot_by_role {
        kv(
            ui,
            &format!("mdot ({role})"),
            &format_with_unit(*v, Q::MassFlow, prefs, 4),
            stale,
        );
    }
    kv(
        ui,
        "mdot total",
        &format_with_unit(s.mdot_total, Q::MassFlow, prefs, 4),
        stale,
    );
    if !burner {
        kv(
            ui,
            "Adiabatic T0 (CEA)",
            &format_with_unit(s.gas.t0, Q::Temperature, prefs, 4),
            stale,
        );
    }
    kv(ui, "gamma", &format_sig(s.gas.gamma, 4), stale);
    kv(
        ui,
        "R",
        &format_with_unit(s.gas.r, Q::SpecificHeat, prefs, 4),
        stale,
    );
    kv(
        ui,
        "cp",
        &format_with_unit(s.gas.cp, Q::SpecificHeat, prefs, 4),
        stale,
    );
    kv(
        ui,
        "mu",
        &format_with_unit(s.gas.mu, Q::Viscosity, prefs, 4),
        stale,
    );
    if !burner {
        kv(
            ui,
            "c* (CEA)",
            &format_with_unit(s.gas.cstar, Q::Velocity, prefs, 4),
            stale,
        );
    }
}
