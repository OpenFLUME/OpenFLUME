use egui::{Id, RichText, Ui};
use openflume_core::schema::{ClosureParams, MomentumFluxScheme, SolveMode};
use serde_json::{Map, Value};

use crate::state::store::Store;
use crate::ui::form::Number;
use crate::ui::inspector::widgets::{self, section, select};
use crate::ui::setup::number;
use crate::ui::theme;

/// One calibration constant: group key, field key, label, published default.
type Closure = (&'static str, &'static str, &'static str, f64);

const DITTUS: [Closure; 3] = [
    (
        "dittusBoelter",
        "leadingCoefficient",
        "Leading coefficient C",
        0.023,
    ),
    (
        "dittusBoelter",
        "reynoldsExponent",
        "Reynolds exponent m",
        0.8,
    ),
    (
        "dittusBoelter",
        "prandtlExponent",
        "Prandtl exponent n",
        0.4,
    ),
];
const MIROPOLSKII: [Closure; 6] = [
    (
        "miropolskii",
        "leadingCoefficient",
        "Leading coefficient",
        0.023,
    ),
    ("miropolskii", "reynoldsExponent", "Reynolds exponent", 0.8),
    ("miropolskii", "prandtlExponent", "Prandtl exponent", 0.8),
    ("miropolskii", "yCoefficient", "Y coefficient", 1.0),
    ("miropolskii", "yDensityExponent", "Y density exponent", 0.0),
    ("miropolskii", "yQualityExponent", "Y quality exponent", 0.0),
];
const SWAMEE: [Closure; 4] = [
    (
        "swameeJain",
        "leadingCoefficient",
        "Leading coefficient",
        0.25,
    ),
    ("swameeJain", "roughnessDivisor", "Roughness divisor", 3.7),
    (
        "swameeJain",
        "reynoldsCoefficient",
        "Reynolds coefficient",
        5.74,
    ),
    ("swameeJain", "reynoldsExponent", "Reynolds exponent", 0.9),
];

/// Set or clear ONE closure constant.  Clearing the last member of a group drops
/// the group and dropping the last group removes `closureParams` entirely, so an
/// unspecified config stays bit-identical to one that never carried the field.
fn set_closure(store: &mut Store, group: &str, key: Option<&str>, value: Option<f64>) {
    store.edit(|cfg| {
        let mut map: Map<String, Value> =
            match cfg.closure_params.as_ref().map(serde_json::to_value) {
                Some(Ok(Value::Object(m))) => m,
                _ => Map::new(),
            };
        match key {
            None => match value {
                Some(v) => {
                    map.insert(group.to_string(), serde_json::json!(v));
                }
                None => {
                    map.shift_remove(group);
                }
            },
            Some(key) => {
                let mut members = match map.shift_remove(group) {
                    Some(Value::Object(m)) => m,
                    _ => Map::new(),
                };
                match value {
                    Some(v) => {
                        members.insert(key.to_string(), serde_json::json!(v));
                    }
                    None => {
                        members.shift_remove(key);
                    }
                }
                if !members.is_empty() {
                    map.insert(group.to_string(), Value::Object(members));
                }
            }
        }
        cfg.closure_params = if map.is_empty() {
            None
        } else {
            serde_json::from_value::<ClosureParams>(Value::Object(map)).ok()
        };
    });
}

fn closure_value(
    cfg: &openflume_core::schema::NetworkConfig,
    group: &str,
    key: &str,
) -> Option<f64> {
    let v = serde_json::to_value(cfg.closure_params.as_ref()?).ok()?;
    v.get(group)?.get(key)?.as_f64()
}

fn closure_group(ui: &mut Ui, store: &mut Store, title: &str, rows: &[Closure]) {
    ui.label(RichText::new(title).small().color(theme::TEXT_2));
    for (group, key, label, default) in rows {
        let cur = closure_value(store.config(), group, key);
        let hint = format!("{default} (published)");
        if let Some(v) = number(
            ui,
            Id::new(("closure", group, key)),
            label,
            Number::plain(cur, &hint),
        ) {
            set_closure(store, group, Some(key), v);
        }
    }
}

pub fn show(ui: &mut Ui, store: &mut Store) {
    let s = store.config().settings.clone();
    section(ui, "Compressible formulation");
    if let Some(on) = widgets::checkbox(
        ui,
        "Momentum flux (convective-acceleration term)",
        s.momentum_flux == Some(true),
    ) {
        store.update_settings(|st| st.momentum_flux = on.then_some(true));
    }
    if let Some(on) = widgets::checkbox(
        ui,
        "Kinetic energy (stagnation-enthalpy transport)",
        s.kinetic_energy == Some(true),
    ) {
        store.update_settings(|st| st.kinetic_energy = on.then_some(true));
    }
    let name = match (
        s.momentum_flux == Some(true),
        s.kinetic_energy == Some(true),
    ) {
        (true, true) => "Quasi-1-D compressible: momentum flux + kinetic energy",
        (true, false) => "Momentum flux only (no kinetic-energy term)",
        (false, true) => "Kinetic energy only (no momentum-flux term)",
        (false, false) => "Algebraic momentum + static enthalpy (default)",
    };
    ui.label(RichText::new(name).small().color(theme::TEXT_2));

    ui.add_enabled_ui(s.momentum_flux == Some(true), |ui| {
        let scheme = s.momentum_flux_scheme.unwrap_or(MomentumFluxScheme::Upwind);
        if let Some(m) = select(
            ui,
            Id::new("settings-momentum-scheme"),
            "Momentum-flux scheme",
            &scheme,
            &[
                (MomentumFluxScheme::Upwind, "Limited upwind (default)"),
                (MomentumFluxScheme::Central, "Central"),
            ],
        ) {
            store.update_settings(|st| {
                st.momentum_flux_scheme = (m != MomentumFluxScheme::Upwind).then_some(m)
            });
        }
    });
    let central_steady = s.momentum_flux == Some(true)
        && s.momentum_flux_scheme == Some(MomentumFluxScheme::Central)
        && s.mode == SolveMode::Steady;
    ui.add_enabled_ui(central_steady, |ui| {
        if let Some(on) = widgets::checkbox(
            ui,
            "Second-law admissibility audit (transonic)",
            s.transonic_admissibility != Some(false),
        ) {
            store.update_settings(|st| st.transonic_admissibility = (!on).then_some(false));
        }
    });

    section(ui, "Closure calibration");
    let any = store.config().closure_params.is_some();
    ui.label(
        RichText::new(if any {
            "Custom constants set"
        } else {
            "All published values"
        })
        .small()
        .color(theme::TEXT_3),
    );
    egui::CollapsingHeader::new("Closure constants").id_salt("settings-closure").default_open(any).show(ui, |ui| {
        closure_group(ui, store, "Dittus–Boelter", &DITTUS);
        closure_group(ui, store, "Miropolskii", &MIROPOLSKII);
        closure_group(ui, store, "Swamee–Jain", &SWAMEE);
        let cur = store.config().closure_params.as_ref().and_then(|c| c.solid_cp_scale);
        if let Some(v) = number(ui, Id::new("closure-cpscale"), "Solid cp scale", Number::plain(cur, "1 (published)")) {
            set_closure(store, "solidCpScale", None, v);
        }
        widgets::hint(ui, "Each field shows its published default; clearing a field returns to it. Solver numerics are not reachable from here.");
    });
}
