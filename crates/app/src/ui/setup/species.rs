//! Setup → Species: multi-species transport (the roster and its optional
//! property columns) and the Arrhenius reactions.
//!
//! The roster comes from the file, so every per-species array is read with
//! `get` (a hand-edited file can be ragged; validation names the arrays).

use egui::{Id, Ui};
use indexmap::IndexMap;
use openflume_core::schema::{ArrheniusReaction, FluidModelKind, NetworkConfig, SpeciesConfig};

use crate::state::store::Store;
use crate::ui::components::{self, ButtonKind, ControlSize, TagKind};
use crate::ui::form::{self, Number, Row};
use crate::ui::icons::{Icon, icon_button_small};
use crate::ui::setup::number_cell;
use crate::ui::theme;
use crate::ui::tokens::space;

/// Width of a number cell in the roster table and the stoichiometry rows.
const CELL: f32 = theme::FORM_NUMBER_WIDTH * 0.75;

fn species_blocked(cfg: &NetworkConfig) -> Option<&'static str> {
    // Species transport needs a single ideal-gas continuum.
    if cfg.fluid.model != FluidModelKind::IdealGas {
        return Some("Species transport requires the default fluid to be an ideal gas.");
    }
    if cfg.fluids.as_ref().is_some_and(|f| !f.is_empty()) {
        return Some("Species transport cannot be combined with named fluids.");
    }
    None
}

/// An optional whole-column property: label, header, unit, seed value.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Column {
    Cp,
    FormationEnthalpy,
    Viscosity,
}

impl Column {
    const ALL: [Column; 3] = [Column::Cp, Column::FormationEnthalpy, Column::Viscosity];

    fn label(self) -> &'static str {
        match self {
            Column::Cp => "Specific heat",
            Column::FormationEnthalpy => "Formation enthalpy",
            Column::Viscosity => "Viscosity",
        }
    }

    fn header(self) -> &'static str {
        match self {
            Column::Cp => "cp (J/kg/K)",
            Column::FormationEnthalpy => "Δh_f (J/kg)",
            Column::Viscosity => "μ (Pa·s)",
        }
    }

    /// The value a new cell starts at (as in the 0.4 editor).
    fn seed(self) -> f64 {
        match self {
            Column::Cp => 1000.0,
            Column::FormationEnthalpy => 0.0,
            Column::Viscosity => 1.8e-5,
        }
    }

    fn of(self, sp: &SpeciesConfig) -> &Option<Vec<f64>> {
        match self {
            Column::Cp => &sp.cp,
            Column::FormationEnthalpy => &sp.formation_enthalpy,
            Column::Viscosity => &sp.viscosity,
        }
    }

    fn of_mut(self, sp: &mut SpeciesConfig) -> &mut Option<Vec<f64>> {
        match self {
            Column::Cp => &mut sp.cp,
            Column::FormationEnthalpy => &mut sp.formation_enthalpy,
            Column::Viscosity => &mut sp.viscosity,
        }
    }
}

/// The first `S<n>` not already a species name.
fn next_species_name(names: &[String]) -> String {
    (names.len() + 1..)
        .map(|i| format!("S{i}"))
        .find(|c| !names.contains(c))
        .unwrap_or_default()
}

/// Rename a species everywhere the roster names it (its reactions), so a
/// rename never leaves a reaction pointing at a species that is gone.
fn rename_species(sp: &mut SpeciesConfig, i: usize, to: &str) {
    let Some(slot) = sp.names.get_mut(i) else {
        return;
    };
    let from = std::mem::replace(slot, to.to_string());
    for rx in sp.reactions.iter_mut().flatten() {
        for side in [&mut rx.reactants, &mut rx.products] {
            if let Some(v) = side.shift_remove(&from) {
                side.insert(to.to_string(), v);
            }
        }
    }
}

/// Remove species `i` from every array that has it and from the reactions;
/// a reaction left with an empty side goes too.
fn remove_species(sp: &mut SpeciesConfig, i: usize) {
    let Some(name) = (i < sp.names.len()).then(|| sp.names.remove(i)) else {
        return;
    };
    if i < sp.molecular_weights.len() {
        sp.molecular_weights.remove(i);
    }
    for c in Column::ALL {
        if let Some(col) = c.of_mut(sp)
            && i < col.len()
        {
            col.remove(i);
        }
    }
    if let Some(rs) = sp.reactions.as_mut() {
        for rx in rs.iter_mut() {
            rx.reactants.shift_remove(&name);
            rx.products.shift_remove(&name);
        }
        rs.retain(|rx| !rx.reactants.is_empty() && !rx.products.is_empty());
        if rs.is_empty() {
            sp.reactions = None;
        }
    }
}

fn add_species(sp: &mut SpeciesConfig) {
    sp.names.push(next_species_name(&sp.names));
    sp.molecular_weights.push(0.028);
    for c in Column::ALL {
        if let Some(col) = c.of_mut(sp) {
            col.push(c.seed());
        }
    }
}

fn equation(r: &ArrheniusReaction) -> String {
    let side = |m: &IndexMap<String, f64>| {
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
    format!("{} → {}", side(&r.reactants), side(&r.products))
}

/// A required number in a table cell; the vertical keeps a rejection
/// message inside the cell instead of in the next grid column.
fn cell(ui: &mut Ui, id: Id, value: Option<f64>) -> Option<Option<f64>> {
    ui.vertical(|ui| number_cell(ui, id, &Number::plain(value, "").required(), CELL))
        .inner
}

fn transport(ui: &mut Ui, store: &mut Store, cfg: &NetworkConfig) -> Option<SpeciesConfig> {
    let blocked = species_blocked(cfg);
    form::section(
        ui,
        "Species transport",
        Some("Composition within one ideal gas: each node carries mass fractions."),
        |ui| {
            let Some(sp) = cfg.species.clone() else {
                Row::new("State").show(ui, |ui, _| components::tag(ui, TagKind::Gray, "Off"));
                form::note(
                    ui,
                    "The network solves one homogeneous fluid with the single-species energy \
                     equation.",
                );
                if let Some(why) = blocked {
                    form::error(ui, why);
                } else {
                    form::aligned(ui, |ui| {
                        if components::button(
                            ui,
                            ButtonKind::Secondary,
                            ControlSize::Xs,
                            Some(Icon::Add),
                            "Enable species transport",
                        )
                        .clicked()
                        {
                            store.update_species(Some(SpeciesConfig {
                                names: vec!["N2".into(), "O2".into()],
                                molecular_weights: vec![0.0280134, 0.0319988],
                                cp: None,
                                formation_enthalpy: None,
                                viscosity: None,
                                reactions: None,
                            }));
                        }
                    });
                }
                return None;
            };
            Row::new("State")
                .unit(format!("{} species", sp.names.len()))
                .show(ui, |ui, _| components::tag(ui, TagKind::Green, "On"));
            if let Some(why) = blocked {
                form::error(ui, why);
            }
            // The roster comes from the file: report ragged arrays instead of
            // assuming every array is as long as `names`.
            for issue in openflume_core::validate::species::species_shape_issues(&sp) {
                form::error(ui, &issue.to_string());
            }
            if cfg.settings.kinetic_energy == Some(true) {
                form::note(
                    ui,
                    "With Kinetic energy on, species networks keep the segregated \
                     stagnation-enthalpy update: composition is not a coupled Newton unknown.",
                );
            }
            let mut off = false;
            form::aligned(ui, |ui| {
                off = components::button(
                    ui,
                    ButtonKind::DangerGhost,
                    ControlSize::Xs,
                    None,
                    "Disable species transport",
                )
                .on_hover_text("Removes the roster, the reactions and every node's mass fractions")
                .clicked();
            });
            if off {
                store.update_species(None);
                return None;
            }
            Some(sp)
        },
    )
}

fn roster(ui: &mut Ui, store: &mut Store, sp: &SpeciesConfig) -> bool {
    let mut changed = false;
    form::section(
        ui,
        "Roster",
        Some("A property column is all or nothing; a partial column is rejected."),
        |ui| {
            Row::new("Optional columns").show(ui, |ui, _| {
                ui.horizontal_wrapped(|ui| {
                    for c in Column::ALL {
                        let mut on = c.of(sp).is_some();
                        if components::checkbox(ui, &mut on, c.label()).changed() {
                            let mut next = sp.clone();
                            *c.of_mut(&mut next) = on.then(|| vec![c.seed(); sp.names.len()]);
                            store.update_species(Some(next));
                            changed = true;
                        }
                    }
                });
            });
            if changed {
                return;
            }
            let shown: Vec<Column> = Column::ALL
                .into_iter()
                .filter(|c| c.of(sp).is_some())
                .collect();
            let mut remove = None;
            egui::Grid::new("species-table")
                .num_columns(3 + shown.len())
                .spacing([space::S03, space::S02])
                .show(ui, |ui| {
                    ui.label(theme::form_caption("Species"));
                    ui.label(theme::form_caption("M (kg/mol)"));
                    for c in &shown {
                        ui.label(theme::form_caption(c.header()));
                    }
                    ui.end_row();
                    for (i, name) in sp.names.iter().enumerate() {
                        if let Some(n) = ui.name_inputs(format!("Species {}", i + 1), |ui| {
                            form::text_input(ui, Id::unique(("sp-name", i)), name, CELL, "")
                        }) {
                            let n = n.trim();
                            if !n.is_empty() && !sp.names.iter().any(|x| x == n) {
                                let mut next = sp.clone();
                                rename_species(&mut next, i, n);
                                store.update_species(Some(next));
                                changed = true;
                            }
                        }
                        if let Some(Some(v)) = ui.name_inputs(format!("{name} M (kg/mol)"), |ui| {
                            cell(
                                ui,
                                Id::unique(("sp-mw", i)),
                                sp.molecular_weights.get(i).copied(),
                            )
                        }) {
                            let mut next = sp.clone();
                            if let Some(slot) = next.molecular_weights.get_mut(i) {
                                *slot = v;
                                store.update_species(Some(next));
                                changed = true;
                            }
                        }
                        for c in &shown {
                            let cur = c.of(sp).as_ref().and_then(|col| col.get(i)).copied();
                            if let Some(Some(v)) = ui
                                .name_inputs(format!("{name} {}", c.header()), |ui| {
                                    cell(ui, Id::unique(("sp-col", c.label(), i)), cur)
                                })
                            {
                                let mut next = sp.clone();
                                if let Some(slot) =
                                    c.of_mut(&mut next).as_mut().and_then(|col| col.get_mut(i))
                                {
                                    *slot = v;
                                    store.update_species(Some(next));
                                    changed = true;
                                }
                            }
                        }
                        if icon_button_small(ui, Icon::Delete, &format!("Remove {name}")).clicked()
                        {
                            remove = Some(i);
                        }
                        ui.end_row();
                    }
                });
            if let Some(i) = remove {
                let mut next = sp.clone();
                remove_species(&mut next, i);
                store.update_species(Some(next));
                changed = true;
                return;
            }
            form::gap(ui, theme::FORM_GAP_ROW);
            if components::button(
                ui,
                ButtonKind::Ghost,
                ControlSize::Xs,
                Some(Icon::Add),
                "Add species",
            )
            .clicked()
            {
                let mut next = sp.clone();
                add_species(&mut next);
                store.update_species(Some(next));
                changed = true;
            }
        },
    );
    changed
}

/// Write `f`'s change to reaction `ri` (when it still exists).
fn edit_reaction(
    store: &mut Store,
    sp: &SpeciesConfig,
    ri: usize,
    f: impl FnOnce(&mut ArrheniusReaction),
) {
    let mut next = sp.clone();
    if let Some(rx) = next.reactions.as_mut().and_then(|rs| rs.get_mut(ri)) {
        f(rx);
        store.update_species(Some(next));
    }
}

fn reactions(ui: &mut Ui, store: &mut Store, sp: &SpeciesConfig) {
    form::section(
        ui,
        "Reactions",
        Some(
            "Arrhenius rate k = A · T^b · exp(−Ea / RT), integrated per node with a stiff \
             BDF1 sub-step.",
        ),
        |ui| {
            let reactions = sp.reactions.clone().unwrap_or_default();
            if reactions.is_empty() {
                form::note(
                    ui,
                    "No reactions: species are transported without chemistry.",
                );
            }
            for (ri, r) in reactions.iter().enumerate() {
                ui.push_id(("reaction", ri), |ui| reaction(ui, store, sp, ri, r));
            }
            form::gap(ui, theme::FORM_GAP_ROW);
            if components::button_enabled(
                ui,
                ButtonKind::Ghost,
                ControlSize::Xs,
                Some(Icon::Add),
                "Add reaction",
                sp.names.len() >= 2,
            )
            .clicked()
            {
                let mut next = sp.clone();
                let a = sp.names.first().cloned().unwrap_or_default();
                let b = sp.names.get(1).cloned().unwrap_or_else(|| a.clone());
                next.reactions
                    .get_or_insert_with(Vec::new)
                    .push(ArrheniusReaction {
                        reactants: [(a, 1.0)].into_iter().collect(),
                        products: [(b, 1.0)].into_iter().collect(),
                        a: 1e10,
                        b: 0.0,
                        ea: 1e5,
                        heat_of_reaction: None,
                    });
                store.update_species(Some(next));
            }
            if sp.names.len() < 2 {
                form::note(
                    ui,
                    "A reaction needs at least two species to convert between.",
                );
            }
        },
    );
}

fn reaction(ui: &mut Ui, store: &mut Store, sp: &SpeciesConfig, ri: usize, r: &ArrheniusReaction) {
    form::subheading(ui, &format!("Reaction {}: {}", ri + 1, equation(r)), None);
    for (key, label, unit, cur) in [
        ("A", "Pre-exponential A", "", r.a),
        ("b", "Temperature exponent b", "", r.b),
        ("Ea", "Activation energy Ea", "J/mol", r.ea),
    ] {
        if let Some(Some(v)) = Row::new(label).unit(unit).number(
            ui,
            Id::unique(("rx", ri, key)),
            Number::plain(Some(cur), "").required(),
        ) {
            edit_reaction(store, sp, ri, |rx| match key {
                "A" => rx.a = v,
                "b" => rx.b = v,
                _ => rx.ea = v,
            });
        }
    }
    if let Some(v) = Row::new("Heat of reaction")
        .unit("J/kg")
        .help("Enthalpy change per kilogram of mixture; empty for an athermal reaction.")
        .number(
            ui,
            Id::unique(("rx", ri, "h")),
            Number::plain(r.heat_of_reaction, ""),
        )
    {
        edit_reaction(store, sp, ri, |rx| rx.heat_of_reaction = v);
    }
    // Stoichiometry: one coefficient per declared species, so a reaction
    // can never name a species the roster does not have.
    for (side, reactants) in [("Reactants", true), ("Products", false)] {
        let row = Row::new(side);
        let row = if reactants {
            row.help("Leave a coefficient blank when the species does not take part.")
        } else {
            row
        };
        row.show(ui, |ui, _| {
            ui.horizontal_wrapped(|ui| {
                for name in &sp.names {
                    let map = if reactants { &r.reactants } else { &r.products };
                    ui.label(theme::form_caption(name));
                    let id = Id::unique(("rx-st", ri, side, name));
                    if let Some(v) =
                        number_cell(ui, id, &Number::plain(map.get(name).copied(), "–"), CELL)
                    {
                        let name = name.clone();
                        edit_reaction(store, sp, ri, |rx| {
                            let m = if reactants {
                                &mut rx.reactants
                            } else {
                                &mut rx.products
                            };
                            match v.filter(|x| *x > 0.0) {
                                Some(x) => {
                                    m.insert(name, x);
                                }
                                None => {
                                    m.shift_remove(&name);
                                }
                            }
                        });
                    }
                }
            });
        });
    }
    form::aligned(ui, |ui| {
        if components::button(
            ui,
            ButtonKind::DangerGhost,
            ControlSize::Xs,
            Some(Icon::Delete),
            &format!("Remove reaction {}", ri + 1),
        )
        .clicked()
        {
            let mut next = sp.clone();
            if let Some(rs) = next.reactions.as_mut() {
                if ri < rs.len() {
                    rs.remove(ri);
                }
                if rs.is_empty() {
                    next.reactions = None;
                }
            }
            store.update_species(Some(next));
        }
    });
}

pub fn show(ui: &mut Ui, store: &mut Store) {
    let cfg = store.config_arc();
    let Some(sp) = transport(ui, store, &cfg) else {
        return;
    };
    if roster(ui, store, &sp) {
        return;
    }
    reactions(ui, store, &sp);
}
