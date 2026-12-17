//! Setup → Extensibility: the registers, logic rules and controllers, as
//! JSON editors (the shapes are documented in docs/user-manual.md §3).

use egui::{Id, TextEdit, Ui};
use openflume_core::schema::NetworkConfig;
use serde_json::Value;

use crate::state::settings_json::{AdvancedSection, parse_advanced_config_json};
use crate::state::store::Store;
use crate::ui::components::{self, ButtonKind, ControlSize};
use crate::ui::form;
use crate::ui::icons::Icon;
use crate::ui::theme;

fn current_json(cfg: &NetworkConfig, section: AdvancedSection) -> String {
    let v = match section {
        AdvancedSection::Registers => {
            serde_json::to_value(cfg.registers.clone().unwrap_or_default())
        }
        AdvancedSection::Logic => serde_json::to_value(cfg.logic.clone().unwrap_or_default()),
        AdvancedSection::Controllers => {
            serde_json::to_value(cfg.controllers.clone().unwrap_or_default())
        }
    };
    serde_json::to_string_pretty(&v.unwrap_or(Value::Null)).unwrap_or_default()
}

/// One section decoded into its model type.
enum Decoded {
    Registers(indexmap::IndexMap<String, f64>),
    Logic(Vec<openflume_core::schema::LogicRule>),
    Controllers(Vec<openflume_core::schema::ControllerConfig>),
}

/// The schema check after the JSON check: valid JSON of the wrong shape is
/// reported and NOT applied.  (Before, a shape error cleared the section:
/// the edit wrote `from_value(..).ok()`, which is `None`, then reported.)
fn decode(sec: AdvancedSection, value: Value) -> Result<Decoded, String> {
    let e = |e: serde_json::Error| e.to_string();
    Ok(match sec {
        AdvancedSection::Registers => Decoded::Registers(serde_json::from_value(value).map_err(e)?),
        AdvancedSection::Logic => Decoded::Logic(serde_json::from_value(value).map_err(e)?),
        AdvancedSection::Controllers => {
            Decoded::Controllers(serde_json::from_value(value).map_err(e)?)
        }
    })
}

fn editor(ui: &mut Ui, store: &mut Store, sec: AdvancedSection, title: &str, help: &str) {
    let model = current_json(store.config(), sec);
    let id = Id::unique(("advanced-json", sec.label()));
    let draft_id = id.with("draft");
    let mut draft: String = ui
        .data_mut(|d| d.get_temp(draft_id))
        .unwrap_or_else(|| model.clone());
    let dirty = draft != model && ui.memory(|m| m.has_focus(id));
    // The draft follows the model while the editor is not being edited.
    let dirty_flag: bool = ui
        .data_mut(|d| d.get_temp(id.with("dirty")))
        .unwrap_or(false);
    if !dirty && !dirty_flag {
        draft = model.clone();
    }
    form::section(ui, title, Some(help), |ui| {
        editor_body(ui, store, sec, id, &model, &mut draft, dirty_flag);
    });
    ui.data_mut(|d| d.insert_temp(draft_id, draft));
}

fn editor_body(
    ui: &mut Ui,
    store: &mut Store,
    sec: AdvancedSection,
    id: Id,
    model: &str,
    draft: &mut String,
    dirty_flag: bool,
) {
    let err_id = id.with("err");
    let resp = crate::ui::components::text_edit(
        ui,
        TextEdit::multiline(draft)
            .id(id)
            .code_editor()
            .desired_rows(8),
        ui.available_width().min(form::row_width()),
    )
    .accessible_name(format!("{} JSON", sec.label()));
    if resp.changed() {
        ui.data_mut(|d| d.insert_temp(id.with("dirty"), *draft != model));
    }
    let err: Option<String> = ui.data_mut(|d| d.get_temp(err_id));
    form::gap(ui, theme::FORM_GAP_ROW);
    ui.horizontal(|ui| {
        if components::button(
            ui,
            ButtonKind::Secondary,
            ControlSize::Xs,
            None,
            &format!("Apply {} JSON", sec.label().to_lowercase()),
        )
        .clicked()
        {
            match parse_advanced_config_json(sec, draft).and_then(|v| decode(sec, v)) {
                Ok(section) => {
                    store.edit(|cfg| match section {
                        Decoded::Registers(m) => cfg.registers = Some(m).filter(|m| !m.is_empty()),
                        Decoded::Logic(v) => cfg.logic = Some(v).filter(|v| !v.is_empty()),
                        Decoded::Controllers(v) => {
                            cfg.controllers = Some(v).filter(|v| !v.is_empty())
                        }
                    });
                    ui.data_mut(|d| {
                        d.remove::<String>(err_id);
                        d.insert_temp(id.with("dirty"), false);
                    });
                }
                Err(e) => ui.data_mut(|d| {
                    d.insert_temp(err_id, e);
                }),
            }
        }
        if dirty_flag
            && components::button(
                ui,
                ButtonKind::Ghost,
                ControlSize::Xs,
                Some(Icon::Undo),
                "Revert",
            )
            .clicked()
        {
            *draft = model.to_string();
            ui.data_mut(|d| {
                d.remove::<String>(err_id);
                d.insert_temp(id.with("dirty"), false);
            });
        }
    });
    if let Some(e) = err {
        form::gap(ui, theme::FORM_GAP_HELP);
        form::wrapped(ui, theme::form_error(&e));
    }
}

pub fn show(ui: &mut Ui, store: &mut Store) {
    form::description(
        ui,
        "Registers, rules and controllers that act while the model solves. Each editor is \
         applied as a whole; a JSON or schema error is reported and nothing changes.",
    );
    editor(
        ui,
        store,
        AdvancedSection::Registers,
        "Registers",
        "An object of finite numbers: initial values readable as reg('name') or as bare \
         identifiers in formulas and logic.",
    );
    editor(
        ui,
        store,
        AdvancedSection::Logic,
        "Logic rules",
        "Rules { id, on?, when, set?, stop?, reason? }. when is an expression such as \
         node('tank').P > P_high && ventOpen == 0; on is a lifecycle event: init, \
         stepStart, stepRejected, stepAccepted, converged or solveEnd.",
    );
    editor(
        ui,
        store,
        AdvancedSection::Controllers,
        "Controllers",
        "Transient solves only. A pid controller (setpoint, gains { kp, ki, kd }, sense, \
         output, optional limits and initialOutput) runs on stepAccepted; a register \
         controller copies a register to its output at stepStart.",
    );
}
