//! Conductor panel: identity, endpoints, kind and kind-specific parameters,
//! including the convection heat-transfer model editor.

use egui::{Id, RichText, Ui};
use openflume_core::schema::{
    ConductionK, ConductorType, Correlation, CorrelationModel, HeatPipeFluid, HeatPipeSpec,
    HeatPipeWick, Param, SolidPropertySpec, SolveMode,
};
use openflume_core::solid_properties::SolidProperty;
use serde_json::{Value, json};

use super::node::schedule;
use super::param_row;
use super::solid_property::solid_property_field;
use super::widgets::{self, labelled, section, select};
use crate::state::component_registry::{CONDUCTORS, default_conductor};
use crate::state::connection_rules::{
    ConductorKind, compatible_conductor_kinds, compatible_conductor_node_ids,
};
use crate::state::fields::{
    FieldDef, conductor_fields, get_param, heat_pipe_field_applies, param_to_json, set_field,
    set_nested_field,
};
use crate::state::store::Store;
use crate::state::units::QuantityKind as Q;
use crate::ui::ctx::FieldCtx;
use crate::ui::theme;

const K_FORMULA: FieldDef = FieldDef::new("k", "k", Q::ThermalConductivity, 1.0);

fn kind_of(name: &str) -> Option<ConductorKind> {
    crate::state::connection_rules::CONDUCTOR_KINDS
        .iter()
        .copied()
        .find(|k| k.as_str() == name)
}

fn endpoint(
    ui: &mut Ui,
    ctx: &FieldCtx,
    salt: &str,
    label: &str,
    current: &str,
    opposite: &str,
    kind: ConductorKind,
) -> Option<String> {
    let mut ids = compatible_conductor_node_ids(ctx.config, kind, opposite);
    if !ids.contains(&current.to_string()) {
        ids.insert(0, current.to_string());
    }
    let opts: Vec<(String, String)> = ids.into_iter().map(|i| (i.clone(), i)).collect();
    let refs: Vec<(String, &str)> = opts.iter().map(|(v, l)| (v.clone(), l.as_str())).collect();
    select(
        ui,
        Id::unique((salt, label)),
        label,
        &current.to_string(),
        &refs,
    )
}

pub fn show(ui: &mut Ui, store: &mut Store, ctx: &FieldCtx, id: &str) {
    let Some(c) = ctx
        .config
        .conductors
        .iter()
        .flatten()
        .find(|c| c.id == id)
        .cloned()
    else {
        ui.label("This conductor no longer exists.");
        return;
    };
    let salt = format!("conductor-{id}");
    let kind_name = c.spec.kind();
    let Some(kind) = kind_of(kind_name) else {
        return;
    };

    section(ui, "Identity");
    labelled(ui, "Label", |ui| {
        if let Some(text) = widgets::text_commit(
            ui,
            Id::unique((&salt, "label")),
            c.label.as_deref().unwrap_or(""),
            ui.available_width(),
            id,
        ) {
            let label = (!text.trim().is_empty()).then(|| text.trim().to_string());
            store.update_conductor(id, |k| k.label = label);
        }
    });
    if let Some(from) = endpoint(ui, ctx, &salt, "From", c.from.as_str(), c.to.as_str(), kind) {
        store.update_conductor(id, |k| k.from = from.into());
    }
    if let Some(to) = endpoint(ui, ctx, &salt, "To", c.to.as_str(), c.from.as_str(), kind) {
        store.update_conductor(id, |k| k.to = to.into());
    }
    let allowed = compatible_conductor_kinds(ctx.config, c.from.as_str(), c.to.as_str());
    let kinds: Vec<(String, &str)> = CONDUCTORS
        .iter()
        .filter(|d| kind_of(d.id).is_some_and(|k| allowed.contains(&k)) || d.id == kind_name)
        .map(|d| (d.id.to_string(), d.label))
        .collect();
    if let Some(new_kind) = select(
        ui,
        Id::unique((&salt, "kind")),
        "Kind",
        &kind_name.to_string(),
        &kinds,
    ) && let Some(spec) = default_conductor(&new_kind)
    {
        store.update_conductor(id, |k| k.spec = spec);
    }

    section(ui, "Parameters");
    if let ConductorType::Conduction { k, .. } = &c.spec {
        match k {
            ConductionK::Formula { expr } => {
                if let Some(Some(v)) = param_row(
                    ui,
                    &salt,
                    ctx,
                    &K_FORMULA,
                    &format!("conductor '{id}'.k"),
                    Some(&Param::expr(expr.clone())),
                ) {
                    store.update_conductor(id, |c| {
                        if let ConductorType::Conduction { k, .. } = &mut c.spec {
                            *k = match v {
                                Param::Value(x) => ConductionK::from(x),
                                Param::Expr { expr } => ConductionK::Formula { expr },
                            };
                        }
                    });
                }
            }
            ConductionK::Property(spec) => {
                let transient = ctx.config.settings.mode == SolveMode::Transient;
                if let Some(new) = solid_property_field(
                    ui,
                    Id::unique((&salt, "k")),
                    ctx,
                    "k",
                    SolidProperty::K,
                    spec,
                    &format!("conductor '{id}'"),
                    transient,
                ) {
                    store.update_conductor(id, |c| {
                        if let ConductorType::Conduction { k, .. } = &mut c.spec {
                            *k = ConductionK::Property(new);
                        }
                    });
                }
                if matches!(spec, SolidPropertySpec::Constant(_))
                    && ui.small_button("Bind k to a formula").clicked()
                {
                    store.update_conductor(id, |c| {
                        if let ConductorType::Conduction { k, .. } = &mut c.spec {
                            *k = ConductionK::Formula { expr: "1".into() };
                        }
                    });
                }
            }
        }
    }
    if let ConductorType::HeatPipe(hp) = &c.spec {
        heat_pipe_choices(ui, store, id, &salt, hp);
    }
    for def in conductor_fields(kind_name) {
        if let ConductorType::HeatPipe(hp) = &c.spec
            && !heat_pipe_field_applies(hp.wick_type, def.key)
        {
            continue;
        }
        let value = get_param(&c.spec, def.key);
        if let Some(change) = param_row(
            ui,
            &salt,
            ctx,
            def,
            &format!("conductor '{id}'.{}", def.key),
            value.as_ref(),
        ) {
            let json = change.as_ref().map(param_to_json);
            store.update_conductor(id, |k| {
                let _ = set_field(&mut k.spec, def.key, json);
            });
        }
    }
    if let ConductorType::Convection { h, correlation, .. } = &c.spec {
        convection_model(ui, store, ctx, id, &salt, h.as_ref(), correlation.as_ref());
    }
    if let ConductorType::Thermoelectric(te) = &c.spec {
        widgets::hint(
            ui,
            "Give either the Seebeck coefficient, resistance and conductance, or the four ratings. From is the cold side.",
        );
        if ctx.config.settings.mode == SolveMode::Transient {
            section(ui, "Current schedule");
            schedule(
                ui,
                store,
                ctx,
                &salt,
                "current-schedule",
                te.current_schedule.as_deref(),
                ("Time", Q::Time),
                ("Current (A)", Q::Dimensionless),
                |s, rows| {
                    s.update_conductor(id, |k| {
                        if let ConductorType::Thermoelectric(t) = &mut k.spec {
                            t.current_schedule = rows;
                        }
                    });
                },
            );
        }
    }
}

/// Working fluid and wick type of a heat pipe.  Switching the wick fills the
/// fields the new wick requires with typical values when they are unset.
fn heat_pipe_choices(ui: &mut Ui, store: &mut Store, id: &str, salt: &str, hp: &HeatPipeSpec) {
    let fluids: Vec<(HeatPipeFluid, &str)> = HeatPipeFluid::ALL
        .iter()
        .map(|f| (*f, heat_pipe_fluid_label(*f)))
        .collect();
    if let Some(fluid) = select(
        ui,
        Id::unique((salt, "hp-fluid")),
        "Working fluid",
        &hp.fluid,
        &fluids,
    ) {
        store.update_conductor(id, |k| {
            if let ConductorType::HeatPipe(h) = &mut k.spec {
                h.fluid = fluid;
            }
        });
    }
    let wicks: Vec<(HeatPipeWick, &str)> = vec![
        (HeatPipeWick::Screen, "Screen mesh"),
        (HeatPipeWick::SinteredPowder, "Sintered powder"),
        (HeatPipeWick::Custom, "Measured properties"),
    ];
    if let Some(wick) = select(
        ui,
        Id::unique((salt, "hp-wick")),
        "Wick",
        &hp.wick_type,
        &wicks,
    ) {
        store.update_conductor(id, |k| {
            if let ConductorType::HeatPipe(h) = &mut k.spec {
                h.wick_type = wick;
                let fill = |slot: &mut Option<Param>, v: f64| {
                    if slot.is_none() {
                        *slot = Some(Param::Value(v));
                    }
                };
                match wick {
                    HeatPipeWick::Screen => {
                        fill(&mut h.mesh_number, 3937.0);
                        fill(&mut h.wire_diameter, 1e-4);
                        fill(&mut h.wick_solid_conductivity, 390.0);
                    }
                    HeatPipeWick::SinteredPowder => {
                        fill(&mut h.particle_diameter, 1e-4);
                        fill(&mut h.porosity, 0.5);
                        fill(&mut h.wick_solid_conductivity, 390.0);
                    }
                    HeatPipeWick::Custom => {
                        fill(&mut h.permeability, 1e-11);
                        fill(&mut h.pore_radius, 5e-5);
                        fill(&mut h.wick_effective_conductivity, 40.0);
                    }
                }
            }
        });
    }
}

fn heat_pipe_fluid_label(f: HeatPipeFluid) -> &'static str {
    match f {
        HeatPipeFluid::Water => "Water",
        HeatPipeFluid::Ammonia => "Ammonia",
        HeatPipeFluid::Methanol => "Methanol",
        HeatPipeFluid::Ethanol => "Ethanol",
        HeatPipeFluid::Propane => "Propane",
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Model {
    SpecifiedH,
    Correlation(CorrelationModel),
}

fn model_of(corr: Option<&Correlation>) -> Model {
    corr.map_or(Model::SpecifiedH, |c| Model::Correlation(c.model))
}

fn describe(model: Model) -> (&'static str, &'static str) {
    match model {
        Model::SpecifiedH => (
            "Specified h (constant or equation)",
            "A fixed coefficient, or a static formula of the model.",
        ),
        Model::Correlation(CorrelationModel::DittusBoelter) => (
            "Dittus–Boelter",
            "Single-phase turbulent forced convection.",
        ),
        Model::Correlation(CorrelationModel::Miropolskii) => (
            "Miropolskii film boiling",
            "Post-CHF film boiling (real fluid).",
        ),
        Model::Correlation(CorrelationModel::DarrHartwig) => (
            "Darr–Hartwig chilldown",
            "LH2 flow boiling regime map; outside LH2 vertical upflow it is outside the published envelope.",
        ),
        Model::Correlation(CorrelationModel::TtWf) => (
            "TT-WF chilldown",
            "Proposed two-temperature wetted-fraction closure (transient, solid wall with thermal mass).",
        ),
        Model::Correlation(CorrelationModel::Custom) => (
            "Custom h expression",
            "A user h expression evaluated each step.",
        ),
    }
}

const CORR_FIELDS: [(&str, &str, Q); 7] = [
    ("diameter", "Correlation diameter", Q::Length),
    ("flowArea", "Flow area (optional)", Q::Area),
    ("axialPosition", "Axial position z", Q::Length),
    (
        "inletLiquidReynolds",
        "Inlet liquid Reynolds (optional)",
        Q::Dimensionless,
    ),
    ("segmentLength", "Segment length Δz", Q::Length),
    (
        "frontEnergyFactor",
        "Front energy factor C_q (optional)",
        Q::Dimensionless,
    ),
    (
        "rewetHysteresisOffsetK",
        "Rewet hysteresis ΔT_h (optional)",
        Q::Dimensionless,
    ),
];

fn convection_model(
    ui: &mut Ui,
    store: &mut Store,
    ctx: &FieldCtx,
    id: &str,
    salt: &str,
    h: Option<&Param>,
    corr: Option<&Correlation>,
) {
    section(ui, "Heat-transfer model");
    let cur = model_of(corr);
    let models = [
        (Model::SpecifiedH, describe(Model::SpecifiedH).0),
        (
            Model::Correlation(CorrelationModel::DittusBoelter),
            describe(Model::Correlation(CorrelationModel::DittusBoelter)).0,
        ),
        (
            Model::Correlation(CorrelationModel::Miropolskii),
            describe(Model::Correlation(CorrelationModel::Miropolskii)).0,
        ),
        (
            Model::Correlation(CorrelationModel::DarrHartwig),
            describe(Model::Correlation(CorrelationModel::DarrHartwig)).0,
        ),
        (
            Model::Correlation(CorrelationModel::TtWf),
            describe(Model::Correlation(CorrelationModel::TtWf)).0,
        ),
        (
            Model::Correlation(CorrelationModel::Custom),
            describe(Model::Correlation(CorrelationModel::Custom)).0,
        ),
    ];
    if let Some(next) = select(ui, Id::unique((salt, "model")), "Model", &cur, &models) {
        store.update_conductor(id, |c| {
            let ConductorType::Convection { h, correlation, .. } = &mut c.spec else {
                return;
            };
            match next {
                Model::SpecifiedH => {
                    *correlation = None;
                    h.get_or_insert(Param::Value(100.0));
                }
                Model::Correlation(m) => {
                    let diameter = correlation
                        .as_ref()
                        .and_then(|c| c.diameter.clone())
                        .or(Some(Param::Value(0.02)));
                    *correlation = Some(Correlation {
                        model: m,
                        diameter,
                        flow_area: None,
                        expression: (m == CorrelationModel::Custom).then(|| "100".to_string()),
                        params: None,
                        axial_position: None,
                        inlet_liquid_reynolds: None,
                        segment_length: None,
                        front_energy_factor: None,
                        rewet_hysteresis_offset_k: None,
                        fluid_front: None,
                    });
                    *h = None;
                }
            }
        });
    }
    widgets::hint(ui, describe(cur).1);
    match corr {
        None => {
            let def = FieldDef::new("h", "h", Q::HeatTransferCoeff, 1.0);
            if let Some(Some(v)) = param_row(ui, salt, ctx, &def, &format!("conductor '{id}'.h"), h)
            {
                store.update_conductor(id, |c| {
                    if let ConductorType::Convection { h, .. } = &mut c.spec {
                        *h = Some(v);
                    }
                });
            }
            widgets::hint(ui, "Wrap an equation in max(…) for a floor of your own.");
        }
        Some(corr) => {
            if corr.model == CorrelationModel::Custom {
                labelled(ui, "h expression (W/m²K)", |ui| {
                    if let Some(text) = widgets::text_commit(
                        ui,
                        Id::unique((salt, "hexpr")),
                        corr.expression.as_deref().unwrap_or(""),
                        ui.available_width(),
                        "e.g. 0.023 * (G * D / mu)^0.8 * k / D",
                    ) {
                        set_corr(store, id, "expression", Some(json!(text)));
                    }
                });
            }
            let wants_axial = matches!(
                corr.model,
                CorrelationModel::DarrHartwig | CorrelationModel::TtWf
            );
            let wants_segment = corr.model == CorrelationModel::TtWf;
            let wants_front_factors = corr.model == CorrelationModel::TtWf;
            for (key, label, quantity) in CORR_FIELDS {
                let show = match key {
                    "diameter" | "flowArea" => true,
                    "axialPosition" | "inletLiquidReynolds" => wants_axial,
                    "segmentLength" => wants_segment,
                    _ => wants_front_factors,
                };
                if !show {
                    continue;
                }
                let value = get_param(corr, key);
                let optional = key != "diameter" || corr.model == CorrelationModel::Custom;
                let mut def = FieldDef::new(key, label, quantity, 1e-3);
                if optional {
                    def = def.optional();
                }
                if key == "rewetHysteresisOffsetK" {
                    def = def.with_note("K");
                }
                if let Some(change) = param_row(
                    ui,
                    salt,
                    ctx,
                    &def,
                    &format!("conductor '{id}'.correlation.{key}"),
                    value.as_ref(),
                ) {
                    set_corr(store, id, key, change.as_ref().map(param_to_json));
                }
            }
            if corr.model == CorrelationModel::TtWf
                && let Some(on) = widgets::checkbox(
                    ui,
                    "Cryogenic fluid-front transport",
                    corr.fluid_front == Some(true),
                )
            {
                set_corr(store, id, "fluidFront", on.then(|| json!(true)));
            }
        }
    }
    let _ = (
        RichText::new(""),
        theme::TEXT_1,
        set_nested_field::<ConductorType>
            as fn(&mut ConductorType, &str, &str, Option<Value>) -> Result<(), String>,
    );
}

fn set_corr(store: &mut Store, id: &str, key: &str, value: Option<Value>) {
    store.update_conductor(id, |c| {
        let ConductorType::Convection {
            correlation: Some(corr),
            ..
        } = &mut c.spec
        else {
            return;
        };
        let _ = set_field(corr, key, value);
    });
}
