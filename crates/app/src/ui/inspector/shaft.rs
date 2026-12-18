//! Shaft panel (manual §3.15): identity, the member machines with their gear
//! ratios, the rotor parameters (formula-capable), the motor-torque
//! schedule, the model's validation messages for the shaft, and the torque
//! balance of the last run.
//!
//! Also the "Shaft" section of a pump, turbine or compressor branch: which
//! shaft drives it, or a button that puts it on a new one.

use egui::{Id, RichText, Ui};
use openflume_core::param_bindings::resolve_network_parameters_typed;
use openflume_core::schema::{BranchComponent, BranchId, ShaftConfig, SolveMode};
use openflume_core::validate::shafts::validate_shafts;

use super::param_row;
use super::widgets::{self, NumberChange, hint, labelled, section, unit_number};
use crate::state::fields::FieldDef;
use crate::state::format::format_with_unit;
use crate::state::selection::Selection;
use crate::state::shaft_ui::{
    eligible_members, is_machine, message_is_about, shaft_of, shaft_reading,
};
use crate::state::store::{RunStatus, Store};
use crate::state::units::QuantityKind as Q;
use crate::state::validation::{match_field_from_error, match_selection_from_error};
use crate::ui::components::{self as c, ButtonKind, ControlSize};
use crate::ui::ctx::FieldCtx;
use crate::ui::icons::Icon;
use crate::ui::results::widgets::pill;
use crate::ui::theme;
use crate::ui::tokens::space;

pub const SPEED: FieldDef =
    FieldDef::new("speed", "Speed", Q::Dimensionless, 100.0).with_note("rpm");
pub const INERTIA: FieldDef = FieldDef::new("inertia", "Inertia", Q::Dimensionless, 0.001)
    .optional()
    .with_note("kg·m²");
pub const FRICTION_TORQUE: FieldDef =
    FieldDef::new("frictionTorque", "Bearing friction", Q::Dimensionless, 0.01)
        .optional()
        .with_note("N·m");
pub const DAMPING: FieldDef = FieldDef::new("damping", "Damping", Q::Dimensionless, 0.001)
    .optional()
    .with_note("N·m·s/rad");
pub const MOTOR_TORQUE: FieldDef =
    FieldDef::new("motorTorque", "Motor torque", Q::Dimensionless, 0.1)
        .optional()
        .with_note("N·m");

fn label_of(label: &Option<String>, id: &str) -> String {
    label
        .clone()
        .filter(|l| !l.is_empty())
        .unwrap_or_else(|| id.to_string())
}

pub fn show(ui: &mut Ui, store: &mut Store, ctx: &FieldCtx, id: &str) {
    let Some(shaft) = ctx
        .config
        .shafts
        .iter()
        .flatten()
        .find(|s| s.id == id)
        .cloned()
    else {
        ui.label("This shaft no longer exists.");
        return;
    };
    let salt = format!("shaft-{id}");

    section(ui, "Identity");
    labelled(ui, "Label", |ui| {
        if let Some(text) = widgets::text_commit(
            ui,
            Id::unique((&salt, "label")),
            shaft.label.as_deref().unwrap_or(""),
            ui.available_width(),
            id,
        ) {
            let label = (!text.trim().is_empty()).then(|| text.trim().to_string());
            store.update_shaft(id, |s| s.label = label);
        }
    });

    members(ui, store, ctx, &salt, &shaft);
    rotor(ui, store, ctx, &salt, &shaft);

    // The checks read formula-bound fields: they run on the resolved
    // numbers, as the solver would see them.  A formula error is reported
    // by the field it belongs to.
    if let Ok(resolved) = resolve_network_parameters_typed(ctx.config) {
        for issue in validate_shafts(&resolved.config) {
            let message = issue.to_string();
            if message_is_about(&message, id) {
                widgets::error_line(ui, &message);
                // A message about a member is fixed on the member.
                if let Some(Selection::Branch(b)) = match_selection_from_error(&message, ctx.config)
                    && c::button(
                        ui,
                        ButtonKind::Ghost,
                        ControlSize::Xs,
                        None,
                        &format!("Fix on {b}"),
                    )
                    .clicked()
                {
                    store.jump_to_issue(&message);
                }
            }
        }
    }
    results(ui, store, ctx, &shaft);
}

fn members(ui: &mut Ui, store: &mut Store, ctx: &FieldCtx, salt: &str, shaft: &ShaftConfig) {
    let id = shaft.id.as_str();
    section(ui, "Members");
    hint(
        ui,
        "Each machine turns at gear ratio × shaft speed; its torque reaches the shaft \
         multiplied by the same ratio.",
    );
    for m in &shaft.members {
        let branch = ctx.config.branches.iter().find(|b| b.id == m.branch);
        let name = branch.map_or_else(
            || format!("{} (missing)", m.branch),
            |b| {
                format!(
                    "{} · {}",
                    label_of(&b.label, b.id.as_str()),
                    crate::state::component_registry::component_label(b.component.type_name())
                )
            },
        );
        ui.horizontal(|ui| {
            if c::icon_button(
                ui,
                ControlSize::Xs,
                Icon::Remove,
                &format!("Take {} off the shaft", m.branch),
            )
            .clicked()
            {
                store.remove_shaft_member(id, m.branch.as_str());
            }
            if c::button(ui, ButtonKind::Ghost, ControlSize::Xs, None, &name)
                .on_hover_text("Select this branch")
                .clicked()
            {
                store.set_selection(Selection::Branch(m.branch.clone()));
            }
        });
        if let Some(change) = unit_number(
            ui,
            Id::unique((salt, "gear", m.branch.as_str())),
            ctx,
            &format!("Gear ratio {}", m.branch),
            Q::Dimensionless,
            None,
            m.gear_ratio,
            true,
        ) {
            let ratio = match change {
                NumberChange::Set(v) => Some(v),
                NumberChange::Clear => None,
            };
            store.set_shaft_gear_ratio(id, m.branch.as_str(), ratio);
        }
    }
    if shaft.members.is_empty() {
        hint(ui, "No members yet: add a pump, turbine or compressor.");
    }
    let candidates: Vec<(Option<BranchId>, String)> = std::iter::once((None, "Add member…".into()))
        .chain(eligible_members(ctx.config).into_iter().map(|b| {
            (
                Some(b.id.clone()),
                format!(
                    "{} · {}",
                    label_of(&b.label, b.id.as_str()),
                    crate::state::component_registry::component_label(b.component.type_name())
                ),
            )
        }))
        .collect();
    if candidates.len() > 1 {
        let options: Vec<(Option<BranchId>, &str)> = candidates
            .iter()
            .map(|(v, l)| (v.clone(), l.as_str()))
            .collect();
        if let Some(Some(branch)) =
            widgets::select(ui, Id::unique((salt, "add")), "Add", &None, &options)
            && let Err(e) = store.add_shaft_member(id, branch.as_str())
        {
            store.set_notice(e);
        }
    } else {
        hint(
            ui,
            "Every pump, turbine and compressor is on a shaft already (a machine sits on one).",
        );
    }
}

fn rotor(ui: &mut Ui, store: &mut Store, ctx: &FieldCtx, salt: &str, shaft: &ShaftConfig) {
    let id = shaft.id.as_str();
    section(ui, "Rotor");
    let path = |key: &str| format!("shaft '{id}'.{key}");
    if let Some(Some(v)) = param_row(ui, salt, ctx, &SPEED, &path("speed"), Some(&shaft.speed)) {
        store.update_shaft(id, |s| s.speed = v);
    }
    hint(
        ui,
        "The initial speed of a transient solve; the starting guess of a steady one.",
    );
    if let Some(v) = param_row(
        ui,
        salt,
        ctx,
        &INERTIA,
        &path("inertia"),
        shaft.inertia.as_ref(),
    ) {
        store.update_shaft(id, |s| s.inertia = v);
    }
    if let Some(v) = param_row(
        ui,
        salt,
        ctx,
        &FRICTION_TORQUE,
        &path("frictionTorque"),
        shaft.friction_torque.as_ref(),
    ) {
        store.update_shaft(id, |s| s.friction_torque = v);
    }
    if let Some(v) = param_row(
        ui,
        salt,
        ctx,
        &DAMPING,
        &path("damping"),
        shaft.damping.as_ref(),
    ) {
        store.update_shaft(id, |s| s.damping = v);
    }
    if let Some(v) = param_row(
        ui,
        salt,
        ctx,
        &MOTOR_TORQUE,
        &path("motorTorque"),
        shaft.motor_torque.as_ref(),
    ) {
        store.update_shaft(id, |s| s.motor_torque = v);
    }
    if ctx.config.settings.mode == SolveMode::Transient {
        section(ui, "Motor torque schedule");
        hint(
            ui,
            "[t, torque] points (N·m); when present they replace Motor torque.",
        );
        super::node::schedule(
            ui,
            store,
            ctx,
            salt,
            "motor-schedule",
            shaft.motor_torque_schedule.as_deref(),
            ("Time", Q::Time),
            ("Torque", Q::Dimensionless),
            |s, rows| {
                s.update_shaft(id, |sh| sh.motor_torque_schedule = rows);
            },
        );
    }
}

fn kv(ui: &mut Ui, key: &str, value: &str, stale: bool) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(key).small().color(theme::TEXT_3));
        ui.label(RichText::new(value).color(if stale { theme::TEXT_3 } else { theme::TEXT_1 }));
    });
}

fn torque(v: f64) -> String {
    format!("{} N·m", crate::state::format::format_sig(v, 4))
}

/// The torque balance of the last (or the running) solve.
fn results(ui: &mut Ui, store: &Store, ctx: &FieldCtx, shaft: &ShaftConfig) {
    let r = store.results();
    let active = if r.run_status == RunStatus::Running {
        r.live_result.as_deref()
    } else {
        r.result.as_deref()
    };
    let Some(reading) = active.and_then(|a| shaft_reading(a, &shaft.id, r.time_index)) else {
        return;
    };
    let stale = store.result_stale();
    let prefs = Some(ctx.prefs);
    ui.add_space(space::S03);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!("TORQUE BALANCE{}", reading.step_label))
                .small()
                .strong()
                .color(theme::TEXT_3),
        );
        if stale {
            pill(ui, "stale", theme::WARN);
        }
    });
    kv(
        ui,
        "Speed",
        &format!("{} rpm", crate::state::format::format_sig(reading.speed, 5)),
        stale,
    );
    for m in &reading.members {
        kv(
            ui,
            &format!("{} torque", m.branch),
            &torque(m.torque),
            stale,
        );
        kv(
            ui,
            &format!("{} power", m.branch),
            &format_with_unit(m.power, Q::Power, prefs, 4),
            stale,
        );
    }
    kv(ui, "Motor torque", &torque(reading.motor_torque), stale);
    kv(ui, "Losses", &torque(reading.loss_torque), stale);
    kv(ui, "Net torque", &torque(reading.net_torque), stale);
    if let Some(n) = reading.iterations {
        kv(ui, "Speed iterations", &n.to_string(), stale);
    }
}

/// The "Shaft" section of a pump, turbine or compressor branch.
pub fn branch_section(ui: &mut Ui, store: &mut Store, ctx: &FieldCtx, branch: &str) {
    let Some(b) = ctx.config.branches.iter().find(|b| b.id == branch) else {
        return;
    };
    if !is_machine(&b.component) {
        return;
    }
    section(ui, "Shaft");
    match shaft_of(ctx.config, branch) {
        Some(s) => {
            let name = label_of(&s.label, &s.id);
            let ratio = s
                .members
                .iter()
                .find(|m| m.branch == branch)
                .and_then(|m| m.gear_ratio)
                .unwrap_or(1.0);
            labelled(ui, "Driven by", |ui| {
                if c::button(ui, ButtonKind::Ghost, ControlSize::Xs, None, &name)
                    .on_hover_text("Select the shaft")
                    .clicked()
                {
                    store.set_selection(Selection::Shaft(s.id.clone()));
                }
            });
            hint(
                ui,
                &format!(
                    "The shaft sets this machine's speed (gear ratio {}): its own speed \
                     field is the initial value only.",
                    crate::state::format::format_sig(ratio, 4)
                ),
            );
            // The member's own validation messages, each with a way to its field.
            let prefix = format!("Pump {branch} on shaft ");
            let messages: Vec<String> = resolve_network_parameters_typed(ctx.config)
                .map(|r| validate_shafts(&r.config))
                .unwrap_or_default()
                .into_iter()
                .map(|i| i.to_string())
                .filter(|m| m.starts_with(&prefix))
                .collect();
            for (n, message) in messages.iter().enumerate() {
                widgets::error_line(ui, message);
                let field =
                    match_field_from_error(message, ctx.config, &Selection::Branch(branch.into()));
                if let Some(path) = field
                    && ui
                        .push_id(n, |ui| {
                            c::button(
                                ui,
                                ButtonKind::Ghost,
                                ControlSize::Xs,
                                None,
                                "Enter locked-rotor values",
                            )
                        })
                        .inner
                        .clicked()
                {
                    store.request_field_focus(path);
                }
            }
        }
        None => {
            if let BranchComponent::Pump {
                rated_speed,
                locked_rotor_k,
                locked_rotor_area,
                ..
            } = &b.component
                && (rated_speed.is_none()
                    || locked_rotor_k.is_none()
                    || locked_rotor_area.is_none())
            {
                hint(
                    ui,
                    "A pump on a shaft needs a rated speed (linking sets one at the shaft's \
                     speed) and Locked-rotor K and area, which you enter.",
                );
            }
            if c::button(
                ui,
                ButtonKind::Ghost,
                ControlSize::Xs,
                Some(Icon::Link),
                "Put on a new shaft",
            )
            .clicked()
                && let Err(e) = store.create_shaft(&[branch.into()])
            {
                store.set_notice(e);
            }
        }
    }
}
