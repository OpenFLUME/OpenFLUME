//! Branch panel: identity, endpoints, component type and its parameters.

use egui::{Id, RichText, Ui};
use openflume_core::schema::{
    BoilingModel, BranchComponent, BranchDraw, ChannelEnd, DrawEnd, DrawPhase, Extrapolate,
    HeatExchangerArrangement, InjectorModel, Param, ResistanceK, StopValve, TurbineFlowModel,
};
use serde_json::{Value, json};

use super::param_row;
use super::widgets::{
    self, NumberChange, ParamChange, labelled, plain_number, section, select, unit_number,
};
use openflume_core::validate::branches::draw_supported;

use crate::state::component_registry::{
    BRANCH_COMPONENTS, ComponentCategory, component_def, migrate_component,
};
use crate::state::fields::{
    FieldDef, FieldKind, branch_fields, get_field, get_number, get_param, param_to_json, set_field,
};
use crate::state::store::Store;
use crate::state::units::QuantityKind as Q;
use crate::ui::ctx::FieldCtx;
use crate::ui::theme;

/// Write a field change into a branch's component through its JSON form.
pub(super) fn apply_component_field(
    store: &mut Store,
    id: &str,
    def: &FieldDef,
    change: Option<Param>,
) {
    let value = match change {
        None => None,
        Some(p) if def.kind != FieldKind::Param && p.is_expr() => return,
        Some(p) => Some(param_to_json(&p)),
    };
    store.update_branch(id, |b| {
        let _ = set_field(&mut b.component, def.key, value);
    });
}

fn set_json(store: &mut Store, id: &str, key: &str, value: Option<Value>) {
    store.update_branch(id, |b| {
        let _ = set_field(&mut b.component, key, value);
    });
}

/// Endpoint select: every fluid node, tagged with its subnetwork.
pub(super) fn endpoint_select(
    ui: &mut Ui,
    ctx: &FieldCtx,
    salt: &str,
    label: &str,
    current: &str,
) -> Option<String> {
    let options: Vec<(String, String)> = ctx
        .config
        .nodes
        .iter()
        .map(|n| {
            let name = n
                .label
                .as_deref()
                .filter(|l| !l.is_empty() && *l != n.id)
                .map(|l| format!("{} — {l}", n.id))
                .unwrap_or_else(|| n.id.to_string());
            (
                n.id.to_string(),
                match &n.group {
                    Some(g) => format!("[{g}] {name}"),
                    None => name,
                },
            )
        })
        .collect();
    let refs: Vec<(String, &str)> = options
        .iter()
        .map(|(v, l)| (v.clone(), l.as_str()))
        .collect();
    select(
        ui,
        Id::unique((salt, label)),
        label,
        &current.to_string(),
        &refs,
    )
}

pub fn show(ui: &mut Ui, store: &mut Store, ctx: &FieldCtx, id: &str) {
    let Some(branch) = ctx.config.branches.iter().find(|b| b.id == id).cloned() else {
        ui.label("This branch no longer exists.");
        return;
    };
    let salt = format!("branch-{id}");
    let type_name = branch.component.type_name();

    section(ui, "Identity");
    labelled(ui, "Label", |ui| {
        if let Some(text) = widgets::text_commit(
            ui,
            Id::unique((&salt, "label")),
            branch.label.as_deref().unwrap_or(""),
            ui.available_width(),
            id,
        ) {
            let label = (!text.trim().is_empty()).then(|| text.trim().to_string());
            store.update_branch(id, |b| b.label = label);
        }
    });
    if let Some(from) = endpoint_select(ui, ctx, &salt, "From", branch.from.as_str()) {
        store.update_branch(id, |b| b.from = from.into());
    }
    if let Some(to) = endpoint_select(ui, ctx, &salt, "To", branch.to.as_str()) {
        store.update_branch(id, |b| b.to = to.into());
    }
    if from_to_same(branch.from.as_str(), branch.to.as_str()) {
        widgets::error_line(ui, "A fluid branch requires two different fluid nodes");
    }
    let guess_hint = if matches!(
        branch.component,
        BranchComponent::RectChannel { .. } | BranchComponent::CapillaryChannel { .. }
    ) {
        "Auto (1e-9 kg/s)"
    } else {
        "Auto (0.1 kg/s)"
    };
    let _ = guess_hint;
    if let Some(change) = unit_number(
        ui,
        Id::unique((&salt, "mdot")),
        ctx,
        "Initial flow guess",
        Q::MassFlow,
        None,
        branch.initial_mdot,
        true,
    ) {
        store.update_branch(id, |b| {
            b.initial_mdot = match change {
                NumberChange::Set(v) => Some(v),
                NumberChange::Clear => None,
            }
        });
    }
    widgets::hint(
        ui,
        "Warm start only (except a transient pipe with fluid inertia, where it is mdot at t = 0).",
    );

    if draw_supported(branch.component.kind()) || branch.draw.is_some() {
        draw_section(ui, store, id, &salt, branch.draw);
    }

    section(ui, "Component");
    let mut options: Vec<(&str, String)> = Vec::new();
    for cat in [
        ComponentCategory::Common,
        ComponentCategory::Advanced,
        ComponentCategory::Custom,
    ] {
        for d in BRANCH_COMPONENTS.iter().filter(|d| d.category == cat) {
            options.push((d.id, format!("{} · {}", cat.label(), d.label)));
        }
    }
    let refs: Vec<(String, &str)> = options
        .iter()
        .map(|(v, l)| (v.to_string(), l.as_str()))
        .collect();
    if let Some(new_type) = select(
        ui,
        Id::unique((&salt, "type")),
        "Component type",
        &type_name.to_string(),
        &refs,
    ) && let Some(next) = migrate_component(&new_type, &branch.component)
    {
        store.update_branch(id, |b| b.component = next);
    }
    if let Some(def) = component_def(type_name) {
        ui.label(RichText::new(def.label).small().color(theme::TEXT_3));
    }

    for def in branch_fields(type_name) {
        let value = match def.kind {
            FieldKind::Param => get_param(&branch.component, def.key),
            _ => get_number(&branch.component, def.key).map(Param::Value),
        };
        let value = if def.kind == FieldKind::AngleDegrees && value.is_none() {
            Some(Param::Value(90.0))
        } else {
            value
        };
        if let Some(change) = param_row(
            ui,
            &salt,
            ctx,
            def,
            &format!("branch '{id}'.{}", def.key),
            value.as_ref(),
        ) {
            apply_component_field(store, id, def, change);
        }
    }

    match &branch.component {
        BranchComponent::Pipe {
            friction_factor,
            diameter_out,
            inertia,
            diameter,
            ..
        } => {
            pipe_extras(
                ui,
                store,
                ctx,
                id,
                &salt,
                *friction_factor,
                *diameter_out,
                *inertia,
                diameter,
            );
        }
        BranchComponent::HeatedPipe { boiling_model, .. } => {
            let opts = [
                (None, "UA·ΔT only"),
                (Some(BoilingModel::Miropolskii), "Miropolskii film boiling"),
            ];
            if let Some(m) = select(
                ui,
                Id::unique((&salt, "boil")),
                "Boiling model",
                boiling_model,
                &opts,
            ) {
                set_json(store, id, "boilingModel", m.map(|_| json!("miropolskii")));
            }
        }
        BranchComponent::Injector { model, .. } => {
            let opts = [
                (None, "Dyer NHNE (default)"),
                (Some(InjectorModel::Dyer), "Dyer NHNE"),
                (Some(InjectorModel::Spi), "Single-phase incompressible"),
                (Some(InjectorModel::Hem), "Homogeneous equilibrium"),
            ];
            if let Some(m) = select(
                ui,
                Id::unique((&salt, "injector-model")),
                "Flow model",
                model,
                &opts,
            ) {
                set_json(store, id, "model", m.map(|m| json!(m.as_str())));
            }
        }
        BranchComponent::Turbine {
            map, flow_model, ..
        } => {
            if let Some(m) = map {
                ui.label(format!(
                    "Map: {} speed lines × {} pressure ratios",
                    m.speeds.len(),
                    m.pressure_ratios.len()
                ));
            } else {
                let opts = [
                    (Some(TurbineFlowModel::Ellipse), "Stodola ellipse"),
                    (Some(TurbineFlowModel::Nozzle), "Choked nozzle"),
                ];
                if let Some(m) = select(
                    ui,
                    Id::unique((&salt, "turbine-flow-model")),
                    "Flow model",
                    flow_model,
                    &opts,
                ) {
                    set_json(store, id, "flowModel", m.map(|m| json!(m.as_str())));
                }
            }
        }
        BranchComponent::Compressor { map, .. } => {
            ui.label(format!(
                "Map: {} speed lines × {} β lines",
                map.speeds.len(),
                map.betas.len()
            ));
            if let Some(src) = &map.source {
                ui.label(RichText::new(src).small().weak());
            }
        }
        BranchComponent::Valve {
            position_schedule, ..
        } => {
            ui.label(
                RichText::new("Position schedule")
                    .small()
                    .color(theme::TEXT_2),
            );
            if let Some(rows) = widgets::schedule_editor(
                ui,
                Id::unique((&salt, "pos-sched")),
                ctx,
                position_schedule.as_deref().unwrap_or(&[]),
                ("Time", Q::Time),
                ("Position", Q::Dimensionless),
            ) {
                set_json(
                    store,
                    id,
                    "positionSchedule",
                    (!rows.is_empty()).then(|| json!(rows)),
                );
            }
        }
        BranchComponent::FlowSource {
            mass_flow_schedule, ..
        } => {
            ui.label(
                RichText::new("Mass-flow schedule")
                    .small()
                    .color(theme::TEXT_2),
            );
            if let Some(rows) = widgets::schedule_editor(
                ui,
                Id::unique((&salt, "mdot-sched")),
                ctx,
                mass_flow_schedule.as_deref().unwrap_or(&[]),
                ("Time", Q::Time),
                ("Mass flow", Q::MassFlow),
            ) {
                set_json(
                    store,
                    id,
                    "massFlowSchedule",
                    (!rows.is_empty()).then(|| json!(rows)),
                );
            }
        }
        BranchComponent::Pump { curve, .. } => {
            ui.label(RichText::new("Pump curve").small().color(theme::TEXT_2));
            if let Some(rows) = widgets::schedule_editor(
                ui,
                Id::unique((&salt, "curve")),
                ctx,
                curve,
                ("Flow", Q::VolumetricFlow),
                ("ΔP rise", Q::Pressure),
            ) {
                set_json(store, id, "curve", Some(json!(rows)));
            }
        }
        BranchComponent::DpTable {
            points,
            extrapolate,
        } => {
            ui.label(
                RichText::new("ΔP(mdot) points")
                    .small()
                    .color(theme::TEXT_2),
            );
            if let Some(rows) = widgets::schedule_editor(
                ui,
                Id::unique((&salt, "dp")),
                ctx,
                points,
                ("Mass flow", Q::MassFlow),
                ("ΔP", Q::Pressure),
            ) {
                set_json(store, id, "points", Some(json!(rows)));
            }
            let opts = [
                (None, "Clamp (default)"),
                (Some(Extrapolate::Clamp), "Clamp"),
                (Some(Extrapolate::Linear), "Linear"),
            ];
            if let Some(m) = select(
                ui,
                Id::unique((&salt, "extrap")),
                "Extrapolation",
                extrapolate,
                &opts,
            ) {
                set_json(
                    store,
                    id,
                    "extrapolate",
                    m.map(|m| {
                        json!(if m == Extrapolate::Linear {
                            "linear"
                        } else {
                            "clamp"
                        })
                    }),
                );
            }
        }
        BranchComponent::CustomResistance { k, diameter, .. } => {
            custom_resistance(ui, store, ctx, id, &salt, k, diameter.as_ref());
        }
        BranchComponent::CapillaryChannel {
            initial_fill_from,
            stop_valve,
            initial_fill,
            ..
        } => {
            capillary_extras(
                ui,
                store,
                ctx,
                id,
                &salt,
                *initial_fill_from,
                stop_valve.as_ref(),
                initial_fill.as_ref(),
            );
        }
        BranchComponent::HeatExchanger {
            other_branch,
            arrangement,
            segments,
            ..
        } => heat_exchanger_extras(
            ui,
            store,
            ctx,
            id,
            &salt,
            other_branch.as_str(),
            *arrangement,
            *segments,
        ),
        BranchComponent::UserComponent {
            component, params, ..
        } => user_component(ui, store, ctx, id, &salt, component, params.as_ref()),
        _ => {}
    }
    super::shaft::branch_section(ui, store, ctx, id);
    super::hx::partner_section(ui, store, ctx, id);
    let _ = ParamChange::Clear;
}

/// Heat exchanger: the other stream's branch, the flow arrangement and the
/// zone count of the segmented mode.
#[allow(clippy::too_many_arguments)]
/// Which saturated phase each end takes from a two-phase node
/// (`Branch::draw`), for the components whose flow law reads it.
fn draw_section(ui: &mut Ui, store: &mut Store, id: &str, salt: &str, draw: Option<BranchDraw>) {
    section(ui, "Phase draw");
    let opts = [
        (None, "Mixture (node state)"),
        (Some(DrawPhase::Liquid), "Saturated liquid"),
        (Some(DrawPhase::Vapor), "Saturated vapor"),
    ];
    for (end, label) in [
        (DrawEnd::From, "From end takes"),
        (DrawEnd::To, "To end takes"),
    ] {
        let current = draw.and_then(|d| d.at(end));
        if let Some(phase) = select(
            ui,
            Id::unique((salt, "draw", end.as_str())),
            label,
            &current,
            &opts,
        ) {
            store.update_branch(id, |b| {
                let mut draw = b.draw.unwrap_or_default();
                match end {
                    DrawEnd::From => draw.from = phase,
                    DrawEnd::To => draw.to = phase,
                }
                b.draw = (draw != BranchDraw::default()).then_some(draw);
            });
        }
    }
    widgets::hint(
        ui,
        "Flow leaving a two-phase realFluid node through this end takes one saturated phase: liquid for an outlet below the level, vapor for a vent. Transient solves only.",
    );
}

fn heat_exchanger_extras(
    ui: &mut Ui,
    store: &mut Store,
    ctx: &FieldCtx,
    id: &str,
    salt: &str,
    other_branch: &str,
    arrangement: HeatExchangerArrangement,
    segments: Option<u32>,
) {
    super::hx::other_stream(ui, store, ctx, id, salt, other_branch);
    let arrangements: Vec<(HeatExchangerArrangement, &str)> = HeatExchangerArrangement::ALL
        .iter()
        .map(|a| (*a, a.label()))
        .collect();
    if let Some(a) = select(
        ui,
        Id::unique((salt, "hx-arr")),
        "Arrangement",
        &arrangement,
        &arrangements,
    ) {
        set_json(store, id, "arrangement", Some(json!(a.as_str())));
        if !a.supports_segments() {
            set_json(store, id, "segments", None);
        }
    }
    if arrangement.supports_segments()
        && let Some(change) = plain_number(
            ui,
            Id::unique((salt, "hx-seg")),
            "Zones",
            segments.map(f64::from),
            "Lumped ε-NTU",
        )
    {
        let value = change
            .filter(|v| v.fract() == 0.0 && *v >= 1.0 && *v <= f64::from(u32::MAX))
            .map(|v| json!(v as u32));
        set_json(store, id, "segments", value);
    }
    widgets::hint(
        ui,
        "Zones splits the exchanger into equal-duty zones with local fluid properties. Use it for cryogens, near-critical fluids and boiling streams.",
    );
}

/// The "Local component" editor: pick from the library, see drift against the
/// embedded copy, edit the declared parameters.  Reads the stored descriptor and
/// never executes embedded source.
fn user_component(
    ui: &mut Ui,
    store: &mut Store,
    ctx: &FieldCtx,
    id: &str,
    salt: &str,
    component: &str,
    params: Option<&indexmap::IndexMap<String, f64>>,
) {
    use crate::state::component_library::{LibraryStatus, resolve_user_component_descriptor};
    let library = store.library().clone();
    let descriptor = resolve_user_component_descriptor(
        component,
        ctx.config.component_library.as_ref(),
        &library.components,
    );

    let mut options: Vec<(String, &str)> = vec![(String::new(), "Select a local component")];
    options.extend(
        library
            .components
            .iter()
            .map(|c| (c.key.clone(), c.display_label())),
    );
    // A key the library does not have (embedded only) stays selectable so the
    // select shows what the branch references.
    let embedded_only = !component.is_empty() && !library.has_key(component);
    if embedded_only {
        options.push((component.to_string(), component));
    }
    if let Some(key) = select(
        ui,
        Id::unique((salt, "ucomp")),
        "Local component",
        &component.to_string(),
        &options,
    ) && !key.is_empty()
    {
        store.use_local_component(id, &key);
    }
    if library.status == LibraryStatus::Unavailable {
        widgets::hint(ui, "Local component library unavailable.");
    }
    if component.is_empty() {
        // Nothing chosen yet.
    } else if descriptor.source == crate::state::component_library::DescriptorSource::Missing {
        widgets::error_line(
            ui,
            "This component is not embedded in the model and is not in the local library.",
        );
    }
    if descriptor.drift && descriptor.local.is_some() {
        widgets::hint(
            ui,
            "Embedded component differs from the local library. Existing parameters use the \
             embedded source.",
        );
        if ui.button("Update to local source").clicked() {
            store.update_embedded_component_from_local(component);
        }
    }
    if let Some(error) = &descriptor.error {
        widgets::error_line(
            ui,
            &format!("Embedded component metadata could not be read: {error}"),
        );
    }
    for spec in descriptor
        .metadata
        .iter()
        .flat_map(|m| m.params.iter().flatten())
    {
        let current = params
            .and_then(|p| p.get(&spec.name))
            .copied()
            .unwrap_or(spec.default);
        let label = spec
            .label
            .as_deref()
            .filter(|l| !l.is_empty())
            .unwrap_or(&spec.name);
        let hint = spec.unit.as_deref().unwrap_or("");
        if let Some(change) = plain_number(
            ui,
            Id::unique((salt, "uparam", &spec.name)),
            label,
            Some(current),
            hint,
        ) {
            // Blank resets to the declared default; values clamp to the
            // parameter's min / max.
            let mut v = change.unwrap_or(spec.default);
            if let Some(lo) = spec.min {
                v = v.max(lo);
            }
            if let Some(hi) = spec.max {
                v = v.min(hi);
            }
            let mut next = params.cloned().unwrap_or_default();
            next.insert(spec.name.clone(), v);
            set_json(store, id, "params", Some(json!(next)));
        }
    }
    if let Some(unit_note) = descriptor
        .metadata
        .as_ref()
        .and_then(|m| m.description.as_deref())
    {
        widgets::hint(ui, unit_note);
    }
}

fn from_to_same(a: &str, b: &str) -> bool {
    a == b
}

#[allow(clippy::too_many_arguments)]
fn pipe_extras(
    ui: &mut Ui,
    store: &mut Store,
    ctx: &FieldCtx,
    id: &str,
    salt: &str,
    friction_factor: Option<f64>,
    diameter_out: Option<f64>,
    inertia: Option<bool>,
    diameter: &Param,
) {
    // Friction closure: Swamee–Jain correlation or a constant Darcy factor that
    // bypasses it (0 is a frictionless pipe, so it needs its own mode).
    let constant = friction_factor.is_some();
    if let Some(c) = select(
        ui,
        Id::unique((salt, "fmode")),
        "Friction",
        &constant,
        &[(false, "Correlation (Swamee–Jain)"), (true, "Constant f")],
    ) {
        set_json(store, id, "frictionFactor", c.then(|| json!(0.02)));
    }
    if let Some(f) = friction_factor {
        if let Some(Some(v)) = plain_number(
            ui,
            Id::unique((salt, "f")),
            "Darcy friction factor f",
            Some(f),
            "",
        ) {
            set_json(store, id, "frictionFactor", Some(json!(v.max(0.0))));
        }
        widgets::hint(
            ui,
            if f == 0.0 {
                "Zero f is a frictionless pipe."
            } else {
                "Used at every Reynolds number (the textbook Fanno / Rayleigh convention)."
            },
        );
    } else {
        widgets::hint(
            ui,
            "Swamee–Jain above the transition, 64/Re laminar, smoothly blended between.",
        );
    }
    let tapered = diameter_out.is_some();
    if let Some(on) = widgets::checkbox(ui, "Tapered outlet", tapered) {
        let default = diameter.value().unwrap_or(0.01);
        set_json(store, id, "diameterOut", on.then(|| json!(default)));
    }
    if tapered {
        if let Some(change) = unit_number(
            ui,
            Id::unique((salt, "dout")),
            ctx,
            "Outlet diameter",
            Q::Length,
            None,
            diameter_out,
            false,
        ) && let NumberChange::Set(v) = change
        {
            set_json(store, id, "diameterOut", Some(json!(v)));
        }
        let quasi = ctx.config.settings.momentum_flux == Some(true)
            && ctx.config.settings.kinetic_energy == Some(true);
        widgets::hint(
            ui,
            if quasi {
                "Friction uses the mean diameter. The endpoint areas feed the acceleration and kinetic-energy terms."
            } else {
                "Friction uses the mean diameter. Enable Momentum flux and Kinetic energy in Setup → Physics for the endpoint areas to drive the acceleration and kinetic-energy terms."
            },
        );
    }
    if let Some(on) = widgets::checkbox(ui, "Include fluid inertia", inertia == Some(true)) {
        set_json(store, id, "inertia", on.then(|| json!(true)));
    }
}

fn custom_resistance(
    ui: &mut Ui,
    store: &mut Store,
    ctx: &FieldCtx,
    id: &str,
    salt: &str,
    k: &ResistanceK,
    diameter: Option<&Param>,
) {
    match k {
        ResistanceK::Constant(v) => {
            if let Some(Some(x)) =
                plain_number(ui, Id::unique((salt, "k")), "K factor", Some(*v), "")
            {
                set_json(store, id, "k", Some(json!(x)));
            }
            if ui.button("Make K depend on Reynolds").clicked() {
                set_json(
                    store,
                    id,
                    "k",
                    Some(json!({ "kTable": [[1.0, *v], [1e5, *v]] })),
                );
                if diameter.is_none() {
                    set_json(store, id, "diameter", Some(json!(0.02)));
                }
            }
        }
        ResistanceK::Table { k_table } => {
            ui.label(RichText::new("K(Re) points").small().color(theme::TEXT_2));
            if let Some(rows) = widgets::schedule_editor(
                ui,
                Id::unique((salt, "ktable")),
                ctx,
                k_table,
                ("Re", Q::Dimensionless),
                ("K", Q::Dimensionless),
            ) {
                set_json(store, id, "k", Some(json!({ "kTable": rows })));
            }
            let last = k_table.last().map(|r| r[1]).unwrap_or(1.0);
            widgets::hint(
                ui,
                &format!(
                    "{} points · last K {}",
                    k_table.len(),
                    crate::state::format::format_sig(last, 4)
                ),
            );
            if ui.button("Replace with constant K").clicked() {
                set_json(store, id, "k", Some(json!(last)));
            }
            let def = FieldDef::new("diameter", "Diameter", Q::Length, 1e-3).optional();
            if let Some(change) = param_row(
                ui,
                salt,
                ctx,
                &def,
                &format!("branch '{id}'.diameter"),
                diameter,
            ) {
                set_json(store, id, "diameter", change.as_ref().map(param_to_json));
            }
            widgets::hint(
                ui,
                "Required: the table is a function of Reynolds number, which needs the hydraulic diameter.",
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn capillary_extras(
    ui: &mut Ui,
    store: &mut Store,
    ctx: &FieldCtx,
    id: &str,
    salt: &str,
    initial_fill_from: Option<ChannelEnd>,
    stop_valve: Option<&StopValve>,
    initial_fill: Option<&Param>,
) {
    let def = FieldDef::new("initialFill", "Initial fill", Q::Dimensionless, 0.1)
        .optional()
        .with_note("0–1");
    if let Some(change) = param_row(
        ui,
        salt,
        ctx,
        &def,
        &format!("branch '{id}'.initialFill"),
        initial_fill,
    ) {
        set_json(store, id, "initialFill", change.as_ref().map(param_to_json));
    }
    let ends = [(ChannelEnd::From, "From node"), (ChannelEnd::To, "To node")];
    let cur = initial_fill_from.unwrap_or(ChannelEnd::From);
    if let Some(e) = select(
        ui,
        Id::unique((salt, "fillfrom")),
        "Initial liquid enters from",
        &cur,
        &ends,
    ) {
        set_json(
            store,
            id,
            "initialFillFrom",
            Some(json!(if e == ChannelEnd::To { "to" } else { "from" })),
        );
    }
    if let Some(on) = widgets::checkbox(ui, "Stop (burst) valve", stop_valve.is_some()) {
        set_json(store, id, "stopValve", on.then(|| json!({})));
    }
    if let Some(sv) = stop_valve {
        let end = sv.end.unwrap_or(ChannelEnd::To);
        if let Some(e) = select(
            ui,
            Id::unique((salt, "svend")),
            "Stop valve end",
            &end,
            &ends,
        ) {
            let mut v = serde_json::to_value(sv).unwrap_or(json!({}));
            v["end"] = json!(if e == ChannelEnd::To { "to" } else { "from" });
            set_json(store, id, "stopValve", Some(v));
        }
        if let Some(change) = unit_number(
            ui,
            Id::unique((salt, "svang")),
            ctx,
            "Sidewall expansion angle",
            Q::Angle,
            None,
            sv.expansion_angle.map(|d| d.to_radians()),
            true,
        ) {
            let mut v = serde_json::to_value(sv).unwrap_or(json!({}));
            match change {
                NumberChange::Set(rad) => v["expansionAngle"] = json!(rad.to_degrees()),
                NumberChange::Clear => {
                    v.as_object_mut().map(|o| o.remove("expansionAngle"));
                }
            }
            set_json(store, id, "stopValve", Some(v));
        }
        if let Some(change) = unit_number(
            ui,
            Id::unique((salt, "svburst")),
            ctx,
            "Burst pressure override",
            Q::Pressure,
            None,
            sv.burst_pressure,
            true,
        ) {
            let mut v = serde_json::to_value(sv).unwrap_or(json!({}));
            match change {
                NumberChange::Set(p) => v["burstPressure"] = json!(p),
                NumberChange::Clear => {
                    v.as_object_mut().map(|o| o.remove("burstPressure"));
                }
            }
            set_json(store, id, "stopValve", Some(v));
        }
    }
    let _ = get_field(&0.0f64, "x");
}
