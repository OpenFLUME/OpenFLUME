//! Setup → Fluids: the default fluid and the named continua, each a form
//! section with the same editor (model, then preset / custom constants, the
//! CoolProp catalogue, or the INCOMP coolant picker).

use egui::{Id, TextEdit, Ui, vec2};
use openflume_core::fluids::catalogue::{
    CURATED_REAL_FLUIDS, CatalogueEntry, FLUID_CATALOGUE, Transport, canonicalize_fluid_name,
    get_fluid_catalogue_entry,
};
use openflume_core::fluids::{
    DEFAULT_REAL_FLUID_BACKEND, PropertyBackend, RealMixtureParams, TpgParams,
};
use openflume_core::schema::{FluidModelKind, FluidParamValue, FluidSpec, NetworkConfig};

use crate::state::fluids_ui::{
    coolant_row_of, coolant_rows, coolant_spec_issues, fluid_param_defs, fluid_spec_label,
    mixture_spec, model_preset, next_named_fluid_name, pick_coolant, preset_params, spec_for_model,
    tpg_spec,
};
use crate::state::store::Store;
use crate::state::units::format_number;
use crate::ui::components::{self, ButtonKind, ControlSize};
use crate::ui::form::{self, Number, Row};
use crate::ui::icons::Icon;
use crate::ui::theme;
use crate::ui::tokens::size;

/// Height of the catalogue and coolant lists: eight rows.
const LIST_HEIGHT: f32 = size::CONTROL_XS * 8.0;

#[derive(Clone, PartialEq, Eq)]
enum Target {
    Default,
    Named(String),
}

fn spec_of<'a>(cfg: &'a NetworkConfig, t: &Target) -> Option<&'a FluidSpec> {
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

const MODELS: [(FluidModelKind, &str); 6] = [
    (FluidModelKind::Incompressible, "Incompressible"),
    (FluidModelKind::IdealGas, "Ideal gas"),
    (FluidModelKind::ExpandableLiquid, "Expandable liquid"),
    (FluidModelKind::RealFluid, "Real fluid (CoolProp)"),
    (
        FluidModelKind::IncompCoolant,
        "Incompressible coolant (CoolProp INCOMP)",
    ),
    (
        FluidModelKind::ThermallyPerfectGas,
        "Thermally perfect gas (NASA polynomials)",
    ),
];

/// The models a fluid may take: a mixture only as a named fluid, since its
/// components are other named fluids.
fn model_options(t: &Target) -> Vec<(FluidModelKind, &'static str)> {
    let mut out = MODELS.to_vec();
    if matches!(t, Target::Named(_)) {
        out.push((
            FluidModelKind::RealMixture,
            "Mixture of real fluids (Dalton)",
        ));
    }
    out
}

/// The components of a mixture: a checkbox per other named real fluid.
fn mixture(ui: &mut Ui, store: &mut Store, t: &Target, key: &str, spec: &FluidSpec) {
    let params = RealMixtureParams::read(spec.params.as_ref());
    let current: Vec<String> = params
        .components()
        .map(<[String]>::to_vec)
        .unwrap_or_default();
    let candidates: Vec<String> = store
        .config()
        .fluids
        .iter()
        .flatten()
        .filter(|(name, s)| name.as_str() != key && s.model == FluidModelKind::RealFluid)
        .map(|(name, _)| name.clone())
        .collect();
    if candidates.is_empty() {
        Row::new("Components").value(ui, "Add the component fluids as named real fluids first.");
        return;
    }
    for (i, name) in candidates.iter().enumerate() {
        let label = if i == 0 { "Components" } else { "" };
        let checked = current.contains(name);
        let row = Row::new(label);
        let row = if i == 0 {
            row.help("Named real fluids mixed by Dalton's rule. Nodes of this fluid give massFractions by component name.")
        } else {
            row
        };
        if let Some(on) = row.checkbox(ui, name, checked) {
            let next: Vec<String> = candidates
                .iter()
                .filter(|c| if *c == name { on } else { current.contains(c) })
                .cloned()
                .collect();
            set_spec(store, t, mixture_spec(next));
        }
    }
}

/// The help of the Model select: what the chosen equation of state is.
fn model_help(m: FluidModelKind) -> &'static str {
    match m {
        FluidModelKind::Incompressible => "Constant density, viscosity and cp.",
        FluidModelKind::IdealGas => "P = ρRT with constant γ, viscosity and cp.",
        FluidModelKind::ExpandableLiquid => {
            "Density ρ₀ (1 − β (T − T₀)): a liquid with thermal expansion."
        }
        FluidModelKind::RealFluid => {
            "NIST-grade properties from the CoolProp Helmholtz equations of state."
        }
        FluidModelKind::IncompCoolant => {
            "CoolProp's INCOMP fits for heat-transfer fluids and aqueous solutions."
        }
        FluidModelKind::ThermallyPerfectGas => {
            "Ideal gas with cp(T) from the NASA Glenn polynomials: dry air, or Jet-A combustion products at a fuel–air ratio."
        }
        FluidModelKind::RealMixture => {
            "Dalton mixture of named real fluids, each at its partial density; nodes carry the composition."
        }
    }
}

fn fluid(ui: &mut Ui, store: &mut Store, t: Target) {
    let Some(spec) = spec_of(store.config(), &t).cloned() else {
        return;
    };
    let key = match &t {
        Target::Default => "default".to_string(),
        Target::Named(n) => n.clone(),
    };
    let (title, description) = match &t {
        Target::Default => (
            "Default fluid".to_string(),
            "Nodes with no fluid assignment.".to_string(),
        ),
        Target::Named(n) => (
            n.clone(),
            format!("Named fluid · {}", fluid_spec_label(&spec)),
        ),
    };
    form::section(ui, &title, Some(&description), |ui| {
        if let Target::Named(name) = &t
            && let Some(next) =
                Row::new("Name").text(ui, Id::unique(("fluid-name", &key)), name, "name")
        {
            store.rename_named_fluid(name, &next);
            return;
        }
        if let Some(m) = Row::new("Model").help(model_help(spec.model)).select(
            ui,
            Id::unique(("fluid-model", &key)),
            &spec.model,
            &model_options(&t),
        ) {
            set_spec(store, &t, spec_for_model(m));
            return;
        }
        match spec.model {
            FluidModelKind::RealFluid => real_fluid(ui, store, &t, &key, &spec),
            FluidModelKind::IncompCoolant => incomp_coolant(ui, store, &t, &key, &spec),
            FluidModelKind::ThermallyPerfectGas => thermally_perfect(ui, store, &t, &key, &spec),
            FluidModelKind::RealMixture => mixture(ui, store, &t, &key, &spec),
            _ => analytic(ui, store, &t, &key, &spec),
        }
        if let Target::Named(name) = &t {
            form::aligned(ui, |ui| {
                if components::button(
                    ui,
                    ButtonKind::DangerGhost,
                    ControlSize::Xs,
                    Some(Icon::Delete),
                    "Delete fluid",
                )
                .on_hover_text(format!("Delete {name}"))
                .clicked()
                {
                    store.remove_named_fluid(name);
                }
            });
        }
    });
}

/// The SI unit of an analytic fluid constant (they are typed and stored in
/// SI, not converted to the display units).
fn param_unit(key: &str) -> &'static str {
    match key {
        "rho" | "rho0" => "kg/m³",
        "mu" => "Pa·s",
        "cp" | "R" => "J/(kg·K)",
        "beta" => "1/K",
        "T0" => "K",
        _ => "",
    }
}

fn thermally_perfect(ui: &mut Ui, store: &mut Store, t: &Target, key: &str, spec: &FluidSpec) {
    let tpg = TpgParams::read(spec.params.as_ref());
    if let Some(Some(v)) = Row::new("Fuel–air ratio")
        .help("Mass of Jet-A burnt per mass of dry air; 0 is air. A fuel–air burner junction sets it.")
        .number(
            ui,
            Id::unique(("fluid-far", key)),
            Number::plain(tpg.far().ok(), "").required(),
        )
    {
        set_spec(store, t, tpg_spec(v));
    }
}

fn analytic(ui: &mut Ui, store: &mut Store, t: &Target, key: &str, spec: &FluidSpec) {
    let custom = spec.preset.is_none();
    let preset = model_preset(spec.model);
    let choices = [
        (false, preset.map_or("Preset", |(_, l)| l)),
        (true, "Custom"),
    ];
    if let Some(is_custom) = Row::new("Preset")
        .help("Custom starts from the preset's constants.")
        .select(ui, Id::unique(("fluid-preset", key)), &custom, &choices)
    {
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
            if let Some(Some(v)) = Row::new(def.label).unit(param_unit(def.key)).number(
                ui,
                Id::unique(("fluid-param", key, def.key)),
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
        for (k, label, value) in preset_params(spec.model, spec.preset) {
            Row::new(label)
                .unit(param_unit(k))
                .value(ui, &format_number(value));
        }
    }
}

/// A search field and a scrolled list in the control column; `rows` draws
/// the list and returns the pick.
fn picker<T>(
    ui: &mut Ui,
    search_id: Id,
    list_id: (&str, &str),
    hint: &str,
    rows: impl FnOnce(&mut Ui, &str) -> Option<T>,
) -> Option<T> {
    let mut search: String = ui.data_mut(|d| d.get_temp(search_id)).unwrap_or_default();
    // never below a select's width, never past the help line cap
    let w = theme::FORM_HELP_MAX_WIDTH.min(ui.available_width().max(theme::FORM_CONTROL_WIDTH));
    let out = form::aligned(ui, |ui| {
        let w = w.min(ui.available_width());
        crate::ui::components::text_edit(
            ui,
            TextEdit::singleline(&mut search)
                .id(search_id.with("field"))
                .hint_text(hint)
                .min_size(vec2(w, size::CONTROL_XS)),
            w,
        );
        egui::ScrollArea::vertical()
            .max_height(LIST_HEIGHT)
            .max_width(w)
            .id_salt(list_id)
            .show(ui, |ui| {
                ui.set_width(w);
                rows(ui, &search)
            })
            .inner
    });
    ui.data_mut(|d| d.insert_temp(search_id, search));
    form::gap(ui, theme::FORM_GAP_ROW);
    out
}

fn list_heading(ui: &mut Ui, text: &str) {
    ui.label(theme::form_caption(text));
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
    let entry = canonical.and_then(get_fluid_catalogue_entry);
    let row = Row::new("CoolProp fluid");
    match (canonical, entry) {
        (None, _) => {
            let shown = if current.is_empty() {
                "(none)"
            } else {
                current.as_str()
            };
            row.value(ui, shown);
            form::error(
                ui,
                &format!(
                    "Saved fluid \"{shown}\" is not a CoolProp HEOS fluid: pick one from the \
                     list to fix the configuration."
                ),
            );
        }
        (Some(n), e) => {
            let row = if e.is_some_and(|e| !e.pure) {
                row.help("A pseudo-pure mixture.")
            } else {
                row
            };
            row.value(ui, n);
        }
    }
    let matches = |e: &CatalogueEntry, q: &str| {
        q.is_empty()
            || e.name.to_lowercase().contains(q)
            || e.cas.to_lowercase().contains(q)
            || e.aliases.iter().any(|a| a.to_lowercase().contains(q))
    };
    let pick = picker(
        ui,
        Id::unique(("fluid-search", key)),
        ("fluid-list", key),
        "Search name, alias or CAS…",
        |ui, search| {
            let q = search.trim().to_lowercase();
            let mut pick: Option<&'static str> = None;
            // A favourite is listed twice (Favorites, All fluids): the
            // row id carries the list it is in.
            let mut row = |ui: &mut Ui, list: &str, e: &CatalogueEntry| {
                let no_transport =
                    e.viscosity != Transport::Yes || e.conductivity != Transport::Yes;
                let selected = canonical == Some(e.name);
                if components::list_row(
                    ui,
                    ui.scope_id().with(("fluid-row", list, e.name)),
                    0,
                    no_transport.then_some(Icon::Warning),
                    e.name,
                    no_transport.then_some("no transport model"),
                    selected,
                )
                .clicked()
                {
                    pick = Some(e.name);
                }
            };
            if q.is_empty() {
                list_heading(ui, "Favorites");
                for fav in CURATED_REAL_FLUIDS {
                    if let Some(e) = FLUID_CATALOGUE.iter().find(|e| e.name == fav) {
                        row(ui, "favorites", e);
                    }
                }
                list_heading(ui, &format!("All fluids ({})", FLUID_CATALOGUE.len()));
            }
            for e in FLUID_CATALOGUE.iter().filter(|e| matches(e, &q)) {
                row(ui, "all", e);
            }
            pick
        },
    );
    if let Some(name) = pick {
        let mut next = spec.clone();
        next.params
            .get_or_insert_with(Default::default)
            .insert("fluidName".into(), FluidParamValue::Text(name.to_string()));
        set_spec(store, t, next);
        return;
    }
    property_backend(ui, store, t, key, spec);
    if let Some(entry) = entry
        && (entry.viscosity != Transport::Yes || entry.conductivity != Transport::Yes)
    {
        let external = spec
            .params
            .as_ref()
            .and_then(|p| p.get("transport"))
            .and_then(FluidParamValue::as_text)
            == Some("external");
        let what = if entry.conductivity != Transport::Yes {
            "viscosity or thermal-conductivity"
        } else {
            "viscosity"
        };
        let help = format!(
            "{} has no {what} model in CoolProp HEOS: without external transport a solve \
             would use zero transport (no friction, no convection).",
            entry.name
        );
        if let Some(on) = Row::new("Transport").help(&help).checkbox(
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
        if !external {
            form::error(
                ui,
                "This fluid has no built-in viscosity / conductivity model; declare external \
                 transport or choose another fluid.",
            );
        }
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
    let help = match current {
        PropertyBackend::Tabular => {
            "Bicubic (P, h) tables built from HEOS around the visited states: 0.3–1.1 µs per \
             lookup against 4–40 µs, within about 1e-7 in T and ρ. The near-critical band \
             goes to HEOS."
        }
        _ => {
            "HEOS flashes the equation of state at every call: for near-critical work and \
             reference checks. Slower than the tables."
        }
    };
    if let Some(b) = Row::new("Property backend").help(help).select(
        ui,
        Id::unique(("fluid-backend", key)),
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
}

/// The INCOMP coolant picker: search over names and descriptions, the
/// "Incompressible coolants" list (solutions, then pure heat-transfer
/// fluids) with basis and T range, the concentration with its basis and
/// range, and the spec's validation messages.
fn incomp_coolant(ui: &mut Ui, store: &mut Store, t: &Target, key: &str, spec: &FluidSpec) {
    let current = coolant_row_of(spec);
    let row = Row::new("Coolant");
    let help = current.as_ref().map(|r| {
        format!(
            "{} · T {}–{} K",
            r.description,
            format_number(r.t_range.0),
            format_number(r.t_range.1)
        )
    });
    match &help {
        Some(h) => row.help(h),
        None => row,
    }
    .value(ui, &fluid_spec_label(spec));
    let pick = picker(
        ui,
        Id::unique(("coolant-search", key)),
        ("coolant-list", key),
        "Search coolants (MEG, glycol, Therminol…)",
        |ui, search| {
            let rows = coolant_rows(search);
            let mut pick = None;
            list_heading(ui, &format!("Incompressible coolants ({})", rows.len()));
            let mut pure_header = false;
            for row in &rows {
                if row.basis.is_none() && !pure_header {
                    pure_header = true;
                    list_heading(ui, "Pure heat-transfer fluids");
                }
                let selected = current.as_ref().is_some_and(|c| c.name == row.name);
                if components::list_row(
                    ui,
                    ui.scope_id().with(("coolant-row", row.name)),
                    0,
                    None,
                    row.name,
                    Some(row.description),
                    selected,
                )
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
            pick
        },
    );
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
        let help = format!("Fraction, not percent: {hint}");
        if let Some(Some(v)) = Row::new(&label).help(&help).number(
            ui,
            Id::unique(("coolant-x", key)),
            Number::plain(cur, &hint).required(),
        ) {
            let mut next = spec.clone();
            next.params
                .get_or_insert_with(Default::default)
                .insert("concentration".into(), FluidParamValue::Number(v));
            set_spec(store, t, next);
        }
    }
    for issue in coolant_spec_issues(spec) {
        form::error(ui, &issue);
    }
}

pub fn show(ui: &mut Ui, store: &mut Store) {
    form::description(
        ui,
        "Named fluids are isolated continua: a branch may only join nodes of the same fluid. \
         Couple unlike fluids through a solid wall; a node picks its fluid in the inspector.",
    );
    fluid(ui, store, Target::Default);
    let names: Vec<String> = store
        .config()
        .fluids
        .iter()
        .flat_map(|f| f.keys().cloned())
        .collect();
    for n in names {
        fluid(ui, store, Target::Named(n));
    }
    form::gap(ui, theme::FORM_GAP_SECTION);
    if components::button(
        ui,
        ButtonKind::Secondary,
        ControlSize::Xs,
        Some(Icon::Add),
        "Add fluid",
    )
    .on_hover_text("Append a named, isolated fluid continuum")
    .clicked()
    {
        let name = next_named_fluid_name(store.config());
        store.set_named_fluid(&name, spec_for_model(FluidModelKind::Incompressible));
    }
}
