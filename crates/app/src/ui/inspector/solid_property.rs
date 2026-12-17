//! Solid property specification editor (cp and k): constant, catalogue
//! material, temperature table, temperature equation, time table.

use egui::{Id, RichText, TextEdit, Ui};
use openflume_core::schema::SolidPropertySpec;
use openflume_core::solid_properties::{
    SOLID_MATERIAL_NAMES, SolidProperty, solid_material, validate_solid_property_spec,
};

use super::widgets::{self, labelled, select};
use crate::state::units::QuantityKind;
use crate::ui::ctx::FieldCtx;
use crate::ui::theme;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Constant,
    Material,
    Table,
    Equation,
    TimeTable,
}

fn mode_of(spec: &SolidPropertySpec) -> Mode {
    match spec {
        SolidPropertySpec::Constant(_) => Mode::Constant,
        SolidPropertySpec::Material { .. } => Mode::Material,
        SolidPropertySpec::Table { .. } => Mode::Table,
        SolidPropertySpec::Expression { .. } => Mode::Equation,
        SolidPropertySpec::TimeTable { .. } => Mode::TimeTable,
    }
}

fn default_for(
    mode: Mode,
    property: SolidProperty,
    previous: &SolidPropertySpec,
) -> SolidPropertySpec {
    let constant = match previous {
        SolidPropertySpec::Constant(v) => *v,
        _ => {
            if property == SolidProperty::Cp {
                500.0
            } else {
                15.0
            }
        }
    };
    match mode {
        Mode::Constant => SolidPropertySpec::Constant(constant),
        Mode::Material => SolidPropertySpec::Material {
            material: SOLID_MATERIAL_NAMES[0].to_string(),
        },
        Mode::Table => SolidPropertySpec::Table {
            table: vec![[77.0, constant], [300.0, constant]],
        },
        Mode::Equation => SolidPropertySpec::Expression {
            expression: constant.to_string(),
            t_range: [20.0, 400.0],
        },
        Mode::TimeTable => SolidPropertySpec::TimeTable {
            time_table: vec![[0.0, constant], [1.0, constant]],
        },
    }
}

/// Edit one solid property.  `allow_time_table` is true only when time-varying
/// values are legal (transient mode).  Returns the new spec when it changed.
#[allow(clippy::too_many_arguments)]
pub fn solid_property_field(
    ui: &mut Ui,
    id: Id,
    ctx: &FieldCtx,
    label: &str,
    property: SolidProperty,
    spec: &SolidPropertySpec,
    owner: &str,
    allow_time_table: bool,
) -> Option<SolidPropertySpec> {
    let quantity = if property == SolidProperty::Cp {
        QuantityKind::SpecificHeat
    } else {
        QuantityKind::ThermalConductivity
    };
    let mut out = None;
    let mut modes = vec![
        (Mode::Constant, "Constant"),
        (Mode::Material, "Material"),
        (Mode::Table, "Temperature table"),
        (Mode::Equation, "Temperature equation"),
    ];
    if allow_time_table || mode_of(spec) == Mode::TimeTable {
        modes.push((Mode::TimeTable, "Time table"));
    }
    if let Some(m) = select(
        ui,
        id.with("mode"),
        &format!("{label} specification mode"),
        &mode_of(spec),
        &modes,
    ) {
        out = Some(default_for(m, property, spec));
    }
    match spec {
        SolidPropertySpec::Constant(v) => {
            if let Some(change) = widgets::unit_number(
                ui,
                id.with("const"),
                ctx,
                label,
                quantity,
                None,
                Some(*v),
                false,
            ) && let widgets::NumberChange::Set(x) = change
            {
                out = Some(SolidPropertySpec::Constant(x));
            }
        }
        SolidPropertySpec::Material { material } => {
            let names: Vec<(String, &str)> = SOLID_MATERIAL_NAMES
                .iter()
                .map(|n| (n.to_string(), *n))
                .collect();
            if let Some(m) = select(ui, id.with("mat"), "Material", material, &names) {
                out = Some(SolidPropertySpec::Material { material: m });
            }
            if let Some(m) = solid_material(material) {
                let [lo, hi] = m.provenance.validity_range_k;
                widgets::hint(ui, &format!("Valid {lo}–{hi} K · {}", m.provenance.source));
            }
        }
        SolidPropertySpec::Table { table } => {
            let (k_kind, k_label) = if property == SolidProperty::Cp {
                (QuantityKind::SpecificHeat, "cp")
            } else {
                (QuantityKind::ThermalConductivity, "k")
            };
            if let Some(rows) = widgets::schedule_editor(
                ui,
                id.with("table"),
                ctx,
                table,
                ("Temperature", QuantityKind::Temperature),
                (k_label, k_kind),
            ) {
                out = Some(SolidPropertySpec::Table { table: rows });
            }
        }
        SolidPropertySpec::TimeTable { time_table } => {
            let (k_kind, k_label) = if property == SolidProperty::Cp {
                (QuantityKind::SpecificHeat, "cp")
            } else {
                (QuantityKind::ThermalConductivity, "k")
            };
            if let Some(rows) = widgets::schedule_editor(
                ui,
                id.with("ttable"),
                ctx,
                time_table,
                ("Time", QuantityKind::Time),
                (k_label, k_kind),
            ) {
                out = Some(SolidPropertySpec::TimeTable { time_table: rows });
            }
        }
        SolidPropertySpec::Expression {
            expression,
            t_range,
        } => {
            labelled(ui, &format!("{label} = f(T)  (SI, T in K)"), |ui| {
                if let Some(text) = widgets::text_commit(
                    ui,
                    id.with("expr"),
                    expression,
                    ui.available_width(),
                    "e.g. 400 + 0.1 * T",
                ) {
                    out = Some(SolidPropertySpec::Expression {
                        expression: text,
                        t_range: *t_range,
                    });
                }
            });
            let mut range = *t_range;
            let mut changed = false;
            ui.horizontal(|ui| {
                for (i, name) in ["T min (K)", "T max (K)"].into_iter().enumerate() {
                    let mut text = range[i].to_string();
                    ui.label(RichText::new(name).small().color(theme::TEXT_2));
                    let r = crate::ui::components::text_edit(
                        ui,
                        TextEdit::singleline(&mut text).id(id.with(("range", i))),
                        64.0,
                    );
                    if r.lost_focus()
                        && let Ok(v) = text.parse::<f64>()
                        && v != range[i]
                    {
                        range[i] = v;
                        changed = true;
                    }
                }
            });
            if changed {
                out = Some(SolidPropertySpec::Expression {
                    expression: expression.clone(),
                    t_range: range,
                });
            }
        }
    }
    let shown = out.as_ref().unwrap_or(spec);
    for e in validate_solid_property_spec(Some(shown), property, owner) {
        widgets::error_line(ui, &e);
    }
    out
}
