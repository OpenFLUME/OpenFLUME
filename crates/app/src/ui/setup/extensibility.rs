use egui::{Id, RichText, TextEdit, Ui};
use openflume_core::schema::NetworkConfig;
use serde_json::Value;

use crate::state::settings_json::{AdvancedSection, parse_advanced_config_json};
use crate::state::store::Store;
use crate::ui::icons::{Icon, icon_text_button};
use crate::ui::inspector::widgets::{hint, section};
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

fn editor(ui: &mut Ui, store: &mut Store, sec: AdvancedSection, help: &str) {
    let model = current_json(store.config(), sec);
    let id = Id::new(("advanced-json", sec.label()));
    let draft_id = id.with("draft");
    let err_id = id.with("err");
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
    section(ui, sec.label());
    let resp = ui.add(
        TextEdit::multiline(&mut draft)
            .id(id)
            .code_editor()
            .desired_rows(8)
            .desired_width(f32::INFINITY),
    );
    if resp.changed() {
        ui.data_mut(|d| d.insert_temp(id.with("dirty"), draft != model));
    }
    let err: Option<String> = ui.data_mut(|d| d.get_temp(err_id));
    ui.horizontal(|ui| {
        if ui.button(format!("Apply {} JSON", sec.label())).clicked() {
            match parse_advanced_config_json(sec, &draft) {
                Ok(value) => {
                    let ok = store.edit(|cfg| match sec {
                        AdvancedSection::Registers => {
                            cfg.registers = serde_json::from_value(value.clone())
                                .ok()
                                .filter(|m: &indexmap::IndexMap<String, f64>| !m.is_empty())
                        }
                        AdvancedSection::Logic => {
                            cfg.logic = serde_json::from_value(value.clone())
                                .ok()
                                .filter(|v: &Vec<_>| !v.is_empty())
                        }
                        AdvancedSection::Controllers => {
                            cfg.controllers = serde_json::from_value(value.clone())
                                .ok()
                                .filter(|v: &Vec<_>| !v.is_empty())
                        }
                    });
                    // Schema errors (valid JSON, wrong shape) are reported, not applied.
                    let reparsed = match sec {
                        AdvancedSection::Registers => {
                            serde_json::from_value::<indexmap::IndexMap<String, f64>>(value.clone())
                                .err()
                                .map(|e| e.to_string())
                        }
                        AdvancedSection::Logic => serde_json::from_value::<
                            Vec<openflume_core::schema::LogicRule>,
                        >(value.clone())
                        .err()
                        .map(|e| e.to_string()),
                        AdvancedSection::Controllers => serde_json::from_value::<
                            Vec<openflume_core::schema::ControllerConfig>,
                        >(value.clone())
                        .err()
                        .map(|e| e.to_string()),
                    };
                    match reparsed {
                        Some(e) => ui.data_mut(|d| d.insert_temp(err_id, e)),
                        None => {
                            ui.data_mut(|d| {
                                d.remove::<String>(err_id);
                                d.insert_temp(id.with("dirty"), false);
                            });
                            let _ = ok;
                        }
                    }
                }
                Err(e) => ui.data_mut(|d| d.insert_temp(err_id, e)),
            }
        }
        if dirty_flag && icon_text_button(ui, Icon::Undo, "Revert").clicked() {
            draft = model.clone();
            ui.data_mut(|d| {
                d.remove::<String>(err_id);
                d.insert_temp(id.with("dirty"), false);
            });
        }
    });
    if let Some(e) = err {
        ui.label(RichText::new(e).small().color(theme::DANGER));
    }
    hint(ui, help);
    ui.data_mut(|d| d.insert_temp(draft_id, draft));
}

pub fn show(ui: &mut Ui, store: &mut Store) {
    editor(
        ui,
        store,
        AdvancedSection::Registers,
        "An object of finite numbers: initial values readable as reg('name') in formulas and logic.",
    );
    editor(
        ui,
        store,
        AdvancedSection::Logic,
        "Declarative rules: { id, on?, when, set?, stop?, reason? }.",
    );
    editor(
        ui,
        store,
        AdvancedSection::Controllers,
        "PID and register controllers (transient solves only).",
    );
}
