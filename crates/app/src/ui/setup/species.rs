use egui::{Id, RichText, Ui};
use openflume_core::schema::{ArrheniusReaction, FluidModelKind, SpeciesConfig};

use crate::state::store::Store;
use crate::ui::form::Number;
use crate::ui::icons::{Icon, icon_button_small, icon_text_button};
use crate::ui::inspector::widgets::{self, section, select, text_commit};
use crate::ui::setup::{number, number_cell};
use crate::ui::theme;

fn species_blocked(cfg: &openflume_core::schema::NetworkConfig) -> Option<&'static str> {
    // Species transport needs a single ideal-gas continuum.
    if cfg.fluid.model != FluidModelKind::IdealGas {
        return Some("Species transport requires the default fluid to be an ideal gas.");
    }
    if cfg.fluids.as_ref().is_some_and(|f| !f.is_empty()) {
        return Some("Species transport cannot be combined with named fluids.");
    }
    None
}

pub fn show(ui: &mut Ui, store: &mut Store) {
    let cfg = store.config().clone();
    let blocked = species_blocked(&cfg);
    section(ui, "Species transport");
    match (&cfg.species, blocked) {
        (None, Some(why)) => {
            ui.label(RichText::new(why).color(theme::TEXT_3));
            return;
        }
        (None, None) => {
            if ui.button("Enable species transport").clicked() {
                store.update_species(Some(SpeciesConfig {
                    names: vec!["N2".into()],
                    molecular_weights: vec![0.028],
                    cp: None,
                    formation_enthalpy: None,
                    viscosity: None,
                    reactions: None,
                }));
            }
            return;
        }
        _ => {}
    }
    let Some(sp) = cfg.species.clone() else {
        return;
    };
    if ui.button("Disable species transport").clicked() {
        store.update_species(None);
        return;
    }
    if let Some(why) = blocked {
        widgets::error_line(ui, why);
    }
    // The roster comes from the file: report ragged arrays instead of
    // assuming every array is as long as `names`.
    for issue in openflume_core::validate::species::species_shape_issues(&sp) {
        widgets::error_line(ui, &issue.to_string());
    }

    ui.label(RichText::new("Species roster").small().color(theme::TEXT_2));
    let mut remove = None;
    egui::Grid::new("species-table")
        .num_columns(3)
        .spacing([8.0, 4.0])
        .show(ui, |ui| {
            ui.label(RichText::new("Name").small());
            ui.label(RichText::new("M (kg/mol)").small());
            ui.end_row();
            for (i, name) in sp.names.iter().enumerate() {
                if let Some(n) = text_commit(ui, Id::new(("sp-name", i)), name, 90.0, "") {
                    let mut next = sp.clone();
                    let n = n.trim().to_string();
                    if let Some(slot) = next.names.get_mut(i)
                        && !n.is_empty()
                    {
                        *slot = n;
                        store.update_species(Some(next));
                    }
                }
                if let Some(Some(v)) = plain_number_inline(
                    ui,
                    Id::new(("sp-mw", i)),
                    sp.molecular_weights.get(i).copied(),
                ) {
                    let mut next = sp.clone();
                    if let Some(slot) = next.molecular_weights.get_mut(i) {
                        *slot = v;
                        store.update_species(Some(next));
                    }
                }
                if icon_button_small(ui, Icon::Delete, &format!("Remove {name}")).clicked() {
                    remove = Some(i);
                }
                ui.end_row();
            }
        });
    if let Some(i) = remove {
        let mut next = sp.clone();
        next.names.remove(i);
        if i < next.molecular_weights.len() {
            next.molecular_weights.remove(i);
        }
        for col in [
            &mut next.cp,
            &mut next.formation_enthalpy,
            &mut next.viscosity,
        ]
        .into_iter()
        .flatten()
        {
            if i < col.len() {
                col.remove(i);
            }
        }
        store.update_species(Some(next));
        return;
    }
    if icon_text_button(ui, Icon::Add, "Add species").clicked() {
        let mut next = sp.clone();
        next.names.push(format!("S{}", next.names.len() + 1));
        next.molecular_weights.push(0.028);
        for col in [
            &mut next.cp,
            &mut next.formation_enthalpy,
            &mut next.viscosity,
        ]
        .into_iter()
        .flatten()
        {
            col.push(0.0);
        }
        store.update_species(Some(next));
    }

    // Optional whole-column properties (the solver rejects ragged sets).
    for (label, key) in [
        ("Specific heat cp (J/kg/K)", 0),
        ("Formation enthalpy (J/kg)", 1),
        ("Viscosity (Pa·s)", 2),
    ] {
        let col = match key {
            0 => &sp.cp,
            1 => &sp.formation_enthalpy,
            _ => &sp.viscosity,
        };
        let mut on = col.is_some();
        if ui.checkbox(&mut on, label).changed() {
            let mut next = sp.clone();
            let default = match key {
                0 => vec![1000.0; sp.names.len()],
                1 => vec![0.0; sp.names.len()],
                _ => vec![1.8e-5; sp.names.len()],
            };
            let slot = match key {
                0 => &mut next.cp,
                1 => &mut next.formation_enthalpy,
                _ => &mut next.viscosity,
            };
            *slot = on.then_some(default);
            store.update_species(Some(next));
        }
        if let Some(col) = col {
            ui.horizontal_wrapped(|ui| {
                for (i, v) in col.iter().enumerate() {
                    if let Some(Some(x)) =
                        plain_number_inline(ui, Id::new(("sp-col", key, i)), Some(*v))
                    {
                        let mut next = sp.clone();
                        let slot = match key {
                            0 => &mut next.cp,
                            1 => &mut next.formation_enthalpy,
                            _ => &mut next.viscosity,
                        };
                        if let Some(cell) = slot.as_mut().and_then(|s| s.get_mut(i)) {
                            *cell = x;
                        }
                        store.update_species(Some(next));
                    }
                }
            });
        }
    }

    section(ui, "Reactions");
    let reactions = sp.reactions.clone().unwrap_or_default();
    if reactions.is_empty() {
        ui.label(RichText::new("No reactions.").small().color(theme::TEXT_3));
    }
    for (ri, r) in reactions.iter().enumerate() {
        egui::Frame::group(ui.style()).show(ui, |ui| {
            let eq = |m: &indexmap::IndexMap<String, f64>| {
                m.iter()
                    .map(|(k, v)| {
                        if *v == 1.0 {
                            k.clone()
                        } else {
                            format!("{v} {k}")
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(" + ")
            };
            ui.label(
                RichText::new(format!("{} → {}", eq(&r.reactants), eq(&r.products))).monospace(),
            );
            for (key, label, cur) in [
                ("A", "Pre-exponential A", r.a),
                ("b", "Temperature exponent b", r.b),
                ("Ea", "Activation energy Ea (J/mol)", r.ea),
            ] {
                if let Some(Some(v)) = number(
                    ui,
                    Id::new(("rx", ri, key)),
                    label,
                    Number::plain(Some(cur), "").required(),
                ) {
                    let mut next = sp.clone();
                    if let Some(rx) = next.reactions.as_mut().and_then(|rs| rs.get_mut(ri)) {
                        match key {
                            "A" => rx.a = v,
                            "b" => rx.b = v,
                            _ => rx.ea = v,
                        }
                    }
                    store.update_species(Some(next));
                }
            }
            if let Some(v) = number(
                ui,
                Id::new(("rx", ri, "h")),
                "Heat of reaction (J/kg)",
                Number::plain(r.heat_of_reaction, ""),
            ) {
                let mut next = sp.clone();
                if let Some(rx) = next.reactions.as_mut().and_then(|rs| rs.get_mut(ri)) {
                    rx.heat_of_reaction = v;
                }
                store.update_species(Some(next));
            }
            // Stoichiometry: one coefficient per declared species.
            for side in ["Reactants", "Products"] {
                ui.label(RichText::new(side).small().color(theme::TEXT_3));
                ui.horizontal_wrapped(|ui| {
                    for name in &sp.names {
                        let map = if side == "Reactants" {
                            &r.reactants
                        } else {
                            &r.products
                        };
                        let cur = map.get(name).copied();
                        if let Some(v) = number(
                            ui,
                            Id::new(("rx-st", ri, side, name)),
                            name,
                            Number::plain(cur, "0"),
                        ) {
                            let mut next = sp.clone();
                            if let Some(rx) = next.reactions.as_mut().and_then(|rs| rs.get_mut(ri))
                            {
                                let m = if side == "Reactants" {
                                    &mut rx.reactants
                                } else {
                                    &mut rx.products
                                };
                                match v.filter(|x| *x > 0.0) {
                                    Some(x) => {
                                        m.insert(name.clone(), x);
                                    }
                                    None => {
                                        m.shift_remove(name);
                                    }
                                }
                            }
                            store.update_species(Some(next));
                        }
                    }
                });
            }
            if ui
                .small_button(format!("Remove reaction {}", ri + 1))
                .clicked()
            {
                let mut next = sp.clone();
                if let Some(rs) = next.reactions.as_mut() {
                    rs.remove(ri);
                    if rs.is_empty() {
                        next.reactions = None;
                    }
                }
                store.update_species(Some(next));
            }
        });
    }
    if icon_text_button(ui, Icon::Add, "Add reaction").clicked() {
        let mut next = sp.clone();
        let first = sp.names.first().cloned().unwrap_or_default();
        next.reactions
            .get_or_insert_with(Vec::new)
            .push(ArrheniusReaction {
                reactants: [(first.clone(), 1.0)].into_iter().collect(),
                products: [(first, 1.0)].into_iter().collect(),
                a: 1.0,
                b: 0.0,
                ea: 0.0,
                heat_of_reaction: None,
            });
        store.update_species(Some(next));
    }
    let _ = select::<bool>;
}

/// A required number in a table cell; the vertical keeps a rejection
/// message inside the cell instead of in the next grid column.
fn plain_number_inline(ui: &mut Ui, id: Id, value: Option<f64>) -> Option<Option<f64>> {
    ui.vertical(|ui| number_cell(ui, id, &Number::plain(value, "").required(), 80.0))
        .inner
}
