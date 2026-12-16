use egui::{Id, RichText, TextEdit, Ui};
use openflume_core::fluids::catalogue::{
    CURATED_REAL_FLUIDS, FLUID_CATALOGUE, Transport, canonicalize_fluid_name,
};
use openflume_core::fluids::{DEFAULT_REAL_FLUID_BACKEND, PropertyBackend};
use openflume_core::schema::{FluidModelKind, FluidParamValue, FluidSpec};

use crate::state::fluids_ui::{
    coolant_row_of, coolant_rows, coolant_spec_issues, fluid_param_defs, fluid_spec_label,
    model_preset, next_named_fluid_name, pick_coolant, preset_params, spec_for_model,
};
use crate::state::store::Store;
use crate::state::units::format_number;
use crate::ui::form::Number;
use crate::ui::icons::{Icon, icon_text_button};
use crate::ui::inspector::widgets::{self, section, select};
use crate::ui::setup::number;
use crate::ui::theme;

#[derive(Clone, PartialEq, Eq)]
enum Target {
    Default,
    Named(String),
}

fn spec_of<'a>(
    cfg: &'a openflume_core::schema::NetworkConfig,
    t: &Target,
) -> Option<&'a FluidSpec> {
    match t {
        Target::Default => Some(&cfg.fluid),
        Target::Named(n) => cfg.fluids.as_ref()?.get(n),
    }
}

fn set_spec(store: &mut Store, t: &Target, spec: FluidSpec) {
    match t {
        Target::Default => {
            store.update_fluid(|f| *f = spec);
        }
        Target::Named(n) => {
            store.set_named_fluid(n, spec);
        }
    }
}

fn card(ui: &mut Ui, store: &mut Store, t: Target) {
    let Some(spec) = spec_of(store.config(), &t).cloned() else {
        return;
    };
    let key = match &t {
        Target::Default => "default".to_string(),
        Target::Named(n) => n.clone(),
    };
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.horizontal(|ui| match &t {
            Target::Default => {
                ui.label(RichText::new("Default fluid").strong());
                ui.label(RichText::new(fluid_spec_label(&spec)).color(theme::TEXT_3));
            }
            Target::Named(name) => {
                if let Some(next) =
                    widgets::text_commit(ui, Id::new(("fluid-name", &key)), name, 130.0, "name")
                {
                    store.rename_named_fluid(name, &next);
                }
                if icon_text_button(ui, Icon::Delete, "Delete")
                    .on_hover_text(format!("Delete {name}"))
                    .clicked()
                {
                    store.remove_named_fluid(name);
                }
            }
        });
        let models = [
            (FluidModelKind::Incompressible, "Incompressible"),
            (FluidModelKind::IdealGas, "Ideal Gas"),
            (FluidModelKind::ExpandableLiquid, "Expandable Liquid"),
            (FluidModelKind::RealFluid, "Real fluid (CoolProp)"),
            (
                FluidModelKind::IncompCoolant,
                "Incompressible coolant (CoolProp INCOMP)",
            ),
        ];
        if let Some(m) = select(
            ui,
            Id::new(("fluid-model", &key)),
            "Model",
            &spec.model,
            &models,
        ) {
            set_spec(store, &t, spec_for_model(m));
            return;
        }
        if spec.model == FluidModelKind::RealFluid {
            real_fluid(ui, store, &t, &key, &spec);
        } else if spec.model == FluidModelKind::IncompCoolant {
            incomp_coolant(ui, store, &t, &key, &spec);
        } else {
            analytic(ui, store, &t, &key, &spec);
        }
    });
}

fn analytic(ui: &mut Ui, store: &mut Store, t: &Target, key: &str, spec: &FluidSpec) {
    let custom = spec.preset.is_none();
    let preset = model_preset(spec.model);
    let choices = [
        (false, preset.map_or("Preset", |(_, l)| l)),
        (true, "Custom"),
    ];
    if let Some(is_custom) = select(
        ui,
        Id::new(("fluid-preset", key)),
        "Preset",
        &custom,
        &choices,
    ) {
        if is_custom {
            // Seed the preset constants into editable fields.
            let seeded: indexmap::IndexMap<String, FluidParamValue> =
                preset_params(spec.model, preset.map(|p| p.0))
                    .into_iter()
                    .map(|(k, _, v)| (k.to_string(), FluidParamValue::Number(v)))
                    .collect();
            set_spec(
                store,
                t,
                FluidSpec {
                    model: spec.model,
                    preset: None,
                    params: Some(seeded),
                },
            );
        } else {
            set_spec(store, t, spec_for_model(spec.model));
        }
        return;
    }
    if custom {
        for def in fluid_param_defs(spec.model) {
            let cur = spec
                .params
                .as_ref()
                .and_then(|p| p.get(def.key))
                .and_then(FluidParamValue::as_number);
            if let Some(Some(v)) = number(
                ui,
                Id::new(("fluid-param", key, def.key)),
                def.label,
                Number::plain(cur, "").required(),
            ) {
                let mut next = spec.clone();
                next.params
                    .get_or_insert_with(Default::default)
                    .insert(def.key.to_string(), FluidParamValue::Number(v));
                set_spec(store, t, next);
            }
        }
    } else {
        for (_, label, value) in preset_params(spec.model, spec.preset) {
            ui.label(
                RichText::new(format!("{label}: {}", format_number(value)))
                    .small()
                    .color(theme::TEXT_2),
            );
        }
    }
}

fn real_fluid(ui: &mut Ui, store: &mut Store, t: &Target, key: &str, spec: &FluidSpec) {
    let current = spec
        .params
        .as_ref()
        .and_then(|p| p.get("fluidName"))
        .and_then(FluidParamValue::as_text)
        .unwrap_or("")
        .to_string();
    let canonical = canonicalize_fluid_name(&current);
    let search_id = Id::new(("fluid-search", key));
    let mut search: String = ui.data_mut(|d| d.get_temp(search_id)).unwrap_or_default();
    ui.horizontal(|ui| {
        ui.label(RichText::new("CoolProp fluid").small().color(theme::TEXT_2));
        match canonical {
            Some(n) => ui.label(RichText::new(n).strong()),
            None => ui.label(
                RichText::new(format!("{current:?} is not in the catalogue")).color(theme::DANGER),
            ),
        };
    });
    property_backend(ui, store, t, key, spec);
    ui.add(
        TextEdit::singleline(&mut search)
            .hint_text("Search name, alias or CAS…")
            .desired_width(220.0),
    );
    ui.data_mut(|d| d.insert_temp(search_id, search.clone()));
    let q = search.trim().to_lowercase();
    let matches = |e: &openflume_core::fluids::catalogue::CatalogueEntry| {
        q.is_empty()
            || e.name.to_lowercase().contains(&q)
            || e.cas.to_lowercase().contains(&q)
            || e.aliases.iter().any(|a| a.to_lowercase().contains(&q))
    };
    let mut pick: Option<&'static str> = None;
    egui::ScrollArea::vertical()
        .max_height(180.0)
        .id_salt(("fluid-list", key))
        .show(ui, |ui| {
            let mut row = |ui: &mut Ui, e: &openflume_core::fluids::catalogue::CatalogueEntry| {
                let no_transport =
                    e.viscosity != Transport::Yes || e.conductivity != Transport::Yes;
                let text = if no_transport {
                    format!("{} ⚠ no transport model", e.name)
                } else {
                    e.name.to_string()
                };
                if ui
                    .selectable_label(canonical == Some(e.name), text)
                    .clicked()
                {
                    pick = Some(e.name);
                }
            };
            if q.is_empty() {
                ui.label(RichText::new("Favorites").size(10.0).color(theme::TEXT_3));
                for fav in CURATED_REAL_FLUIDS {
                    if let Some(e) = FLUID_CATALOGUE.iter().find(|e| e.name == fav) {
                        row(ui, e);
                    }
                }
                ui.label(
                    RichText::new(format!("All fluids ({})", FLUID_CATALOGUE.len()))
                        .size(10.0)
                        .color(theme::TEXT_3),
                );
            }
            for e in FLUID_CATALOGUE.iter().filter(|e| matches(e)) {
                row(ui, e);
            }
        });
    if let Some(name) = pick {
        let mut next = spec.clone();
        next.params
            .get_or_insert_with(Default::default)
            .insert("fluidName".into(), FluidParamValue::Text(name.to_string()));
        set_spec(store, t, next);
    }
    if let Some(entry) =
        canonical.and_then(openflume_core::fluids::catalogue::get_fluid_catalogue_entry)
        && (entry.viscosity != Transport::Yes || entry.conductivity != Transport::Yes)
    {
        let external = spec
            .params
            .as_ref()
            .and_then(|p| p.get("transport"))
            .and_then(FluidParamValue::as_text)
            == Some("external");
        if let Some(on) = widgets::checkbox(
            ui,
            "Network carries its own transport (transport: external)",
            external,
        ) {
            let mut next = spec.clone();
            let params = next.params.get_or_insert_with(Default::default);
            if on {
                params.insert("transport".into(), FluidParamValue::Text("external".into()));
            } else {
                params.shift_remove("transport");
            }
            set_spec(store, t, next);
        }
        widgets::error_line(
            ui,
            "This fluid has no built-in viscosity / conductivity model; declare external transport or choose another fluid.",
        );
    }
}

/// `params.backend` of a real fluid.  The default (tabular) is persisted as
/// an absent key, so choosing it removes the key and the file stays as it
/// would be without the selector; "heos" is written explicitly.
fn property_backend(ui: &mut Ui, store: &mut Store, t: &Target, key: &str, spec: &FluidSpec) {
    let explicit = PropertyBackend::from_params(spec.params.as_ref()).ok();
    let current = explicit.unwrap_or(DEFAULT_REAL_FLUID_BACKEND);
    let choices = [
        (PropertyBackend::Tabular, "tabular (default)"),
        (PropertyBackend::Heos, "heos (direct EOS)"),
    ];
    if let Some(b) = select(
        ui,
        Id::new(("fluid-backend", key)),
        "Property backend",
        &current,
        &choices,
    ) && b != current
    {
        let mut next = spec.clone();
        let params = next.params.get_or_insert_with(Default::default);
        if b == DEFAULT_REAL_FLUID_BACKEND {
            params.shift_remove(PropertyBackend::PARAM);
        } else {
            params.insert(
                PropertyBackend::PARAM.into(),
                FluidParamValue::Text(b.as_str().into()),
            );
        }
        set_spec(store, t, next);
    }
    if current == PropertyBackend::Heos {
        widgets::hint(
            ui,
            "HEOS flashes the equation of state at every call: for near-critical work and reference checks. Slower than the tables.",
        );
    }
}

/// The INCOMP coolant picker: search over names and descriptions, the
/// "Incompressible coolants" list (solutions, then pure heat-transfer
/// fluids) with basis and T range, the concentration with its basis and
/// range, and the spec's validation messages.
fn incomp_coolant(ui: &mut Ui, store: &mut Store, t: &Target, key: &str, spec: &FluidSpec) {
    let current = coolant_row_of(spec);
    ui.horizontal(|ui| {
        ui.label(RichText::new("Coolant").small().color(theme::TEXT_2));
        ui.label(RichText::new(fluid_spec_label(spec)).strong());
    });
    if let Some(row) = &current {
        widgets::hint(
            ui,
            &format!(
                "{} · T {}–{} K",
                row.description,
                format_number(row.t_range.0),
                format_number(row.t_range.1)
            ),
        );
    }
    let search_id = Id::new(("coolant-search", key));
    let mut search: String = ui.data_mut(|d| d.get_temp(search_id)).unwrap_or_default();
    ui.add(
        TextEdit::singleline(&mut search)
            .hint_text("Search coolants (MEG, glycol, Therminol…)")
            .desired_width(220.0),
    );
    ui.data_mut(|d| d.insert_temp(search_id, search.clone()));
    let rows = coolant_rows(&search);
    let mut pick = None;
    egui::ScrollArea::vertical()
        .max_height(180.0)
        .id_salt(("coolant-list", key))
        .show(ui, |ui| {
            ui.label(
                RichText::new(format!("Incompressible coolants ({})", rows.len()))
                    .size(10.0)
                    .color(theme::TEXT_3),
            );
            let mut pure_header = false;
            for row in &rows {
                if row.basis.is_none() && !pure_header {
                    pure_header = true;
                    ui.label(
                        RichText::new("Pure heat-transfer fluids")
                            .size(10.0)
                            .color(theme::TEXT_3),
                    );
                }
                let selected = current.as_ref().is_some_and(|c| c.name == row.name);
                let text = format!("{} — {}", row.name, row.description);
                if ui
                    .selectable_label(selected, text)
                    .on_hover_text(format!(
                        "{}; T {}–{} K",
                        row.concentration_hint(),
                        format_number(row.t_range.0),
                        format_number(row.t_range.1)
                    ))
                    .clicked()
                {
                    pick = Some(row.clone());
                }
            }
        });
    if let Some(row) = pick {
        set_spec(store, t, pick_coolant(spec, &row));
        return;
    }
    if let Some(row) = current.as_ref().filter(|r| r.x_range.is_some()) {
        let cur = spec
            .params
            .as_ref()
            .and_then(|p| p.get("concentration"))
            .and_then(FluidParamValue::as_number);
        let label = format!("Concentration ({})", row.basis.unwrap_or("fraction"));
        let hint = row.concentration_hint();
        if let Some(Some(v)) = number(
            ui,
            Id::new(("coolant-x", key)),
            &label,
            Number::plain(cur, &hint).required(),
        ) {
            let mut next = spec.clone();
            next.params
                .get_or_insert_with(Default::default)
                .insert("concentration".into(), FluidParamValue::Number(v));
            set_spec(store, t, next);
        }
        widgets::hint(
            ui,
            &format!("Fraction, not percent: {}", row.concentration_hint()),
        );
    }
    for issue in coolant_spec_issues(spec) {
        widgets::error_line(ui, &issue);
    }
}

pub fn show(ui: &mut Ui, store: &mut Store) {
    section(ui, "Fluid roster");
    card(ui, store, Target::Default);
    let names: Vec<String> = store
        .config()
        .fluids
        .iter()
        .flat_map(|f| f.keys().cloned())
        .collect();
    for n in names {
        ui.add_space(4.0);
        card(ui, store, Target::Named(n));
    }
    ui.add_space(6.0);
    if icon_text_button(ui, Icon::Add, "Add fluid")
        .on_hover_text("Append a named, isolated fluid continuum")
        .clicked()
    {
        let name = next_named_fluid_name(store.config());
        store.set_named_fluid(&name, spec_for_model(FluidModelKind::Incompressible));
    }
    widgets::hint(
        ui,
        "Unlike fluids couple only thermally, through solids. A node picks its fluid in the inspector.",
    );
}
