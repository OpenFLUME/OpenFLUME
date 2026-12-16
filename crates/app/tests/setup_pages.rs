//! The Setup pages on the design system (`ui::form`), through `egui_kittest`:
//!
//! * every setting on every page is reachable and editable: each case
//!   drives one control as a user would and checks the model;
//! * the "No effect now" controls are disabled exactly when the
//!   applicability rules (`state::setup_summary`, the TypeScript
//!   `PhysicsTab` / `stepControls.ts`) say the setting is ignored;
//! * no overlapping controls or labels, nothing past the window edge, at
//!   1440 × 900, 1024 × 700 and 760 × 520;
//! * no widget ID clashes; the pages go idle.
mod common;

use common::*;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use openflume_app::state::setup_summary::{physics_applicability, solver_applicability};
use openflume_app::state::store::Store;
use openflume_app::state::workspace::{AppTab, SettingsTab};
use openflume_app::ui::StudioApp;
use openflume_core::schema::{
    FluidModelKind, FluidParamValue, Globalization, JacobianKind, MomentumFluxScheme,
    NetworkConfig, SolveMode, SpeciesConfig, SteadySolverKind, TimeStepping,
};
use serde_json::json;

type H = Harness<'static, StudioApp>;

const PAGES: [SettingsTab; 6] = [
    SettingsTab::Solver,
    SettingsTab::Physics,
    SettingsTab::Fluids,
    SettingsTab::Species,
    SettingsTab::Units,
    SettingsTab::Extensibility,
];

fn harness_sized(mut store: Store, tab: SettingsTab, w: f32, h: f32) -> H {
    store.set_active_tab(AppTab::Config);
    store.set_settings_tab(tab);
    let app = StudioApp::with_store(Box::new(TestPlatform::default()), store);
    let mut h = Harness::builder()
        .with_size(egui::vec2(w, h))
        .with_step_dt(1.0 / 60.0)
        .with_max_steps(120)
        .build_state(
            |ctx, app: &mut StudioApp| {
                ctx.options_mut(|o| o.warn_on_id_clash = true);
                let mut frame = eframe::Frame::_new_kittest();
                eframe::App::update(app, ctx, &mut frame);
            },
            app,
        );
    h.run_steps(4);
    h
}

/// A window tall enough that no page needs to scroll.
fn harness(store: Store, tab: SettingsTab) -> H {
    harness_sized(store, tab, 1440.0, 3600.0)
}

fn config(h: &H) -> &NetworkConfig {
    h.state().store.config()
}

// ── driving controls ───────────────────────────────────────────────────

/// One user action on a page.
#[derive(Clone, Copy)]
enum Act {
    /// Toggle the checkbox with this text.
    Check(&'static str),
    /// Open the (topmost) select labelled `.0` and pick `.1`.
    Select(&'static str, &'static str),
    /// Open the `.1`-th (top to bottom) select labelled `.0`, pick `.2`.
    SelectNth(&'static str, usize, &'static str),
    /// Type `.2` into the `.1`-th (top to bottom) number or text field
    /// labelled `.0`, then Enter.
    Type(&'static str, usize, &'static str),
    /// Type `.1` into the (topmost) field showing `.0` (table cells).
    Retype(&'static str, &'static str),
    /// Click the button, chip or list row with this label (the topmost).
    Click(&'static str),
    /// Open the Advanced group whose header starts with this title.
    Open(&'static str),
}

fn nth_by_role(h: &H, role: Role, label: &str, nth: usize) -> egui::Rect {
    let mut nodes: Vec<egui::Rect> = h
        .get_all_by_role_and_label(role, label)
        .map(|n| n.rect())
        .collect();
    nodes.sort_by(|a, b| a.top().total_cmp(&b.top()));
    *nodes
        .get(nth)
        .unwrap_or_else(|| panic!("no {role:?} #{nth} labelled {label:?}"))
}

fn click_at(h: &mut H, pos: egui::Pos2) {
    h.hover_at(pos);
    h.step();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        h.step();
    }
    h.step();
}

fn type_text(h: &mut H, at: egui::Rect, text: &str) {
    click_at(h, at.center());
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    if text.is_empty() {
        h.key_press(egui::Key::Backspace);
    } else {
        h.event(egui::Event::Text(text.to_string()));
    }
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
}

fn act(h: &mut H, a: Act) {
    match a {
        Act::Check(text) => {
            h.get_by_role_and_label(Role::CheckBox, text).click();
            h.run_steps(3);
        }
        Act::Select(label, option) => act(h, Act::SelectNth(label, 0, option)),
        Act::SelectNth(label, nth, option) => {
            let at = nth_by_role(h, Role::ComboBox, label, nth);
            click_at(h, at.center());
            h.run_steps(3);
            let at = h
                .get_all_by_label(option)
                .find(|n| n.accesskit_node().role() != Role::ComboBox)
                .unwrap_or_else(|| panic!("no option {option:?} in {label:?}"))
                .rect();
            click_at(h, at.center());
            h.run_steps(3);
        }
        Act::Type(label, nth, text) => {
            let at = nth_by_role(h, Role::TextInput, label, nth);
            type_text(h, at, text);
        }
        Act::Retype(value, text) => {
            let at = h
                .get_all_by(|n| n.role() == Role::TextInput && n.value().as_deref() == Some(value))
                .map(|n| n.rect())
                .min_by(|a, b| a.top().total_cmp(&b.top()))
                .unwrap_or_else(|| panic!("no field showing {value:?}"));
            type_text(h, at, text);
        }
        Act::Click(label) => {
            // the topmost one (a favourite fluid is listed twice)
            let at = h
                .get_all_by_label(label)
                .map(|n| n.rect())
                .min_by(|a, b| a.top().total_cmp(&b.top()))
                .unwrap_or_else(|| panic!("nothing labelled {label:?}"));
            click_at(h, at.center());
            h.run_steps(3);
        }
        Act::Open(title) => {
            h.get_by_label_contains(title).click();
            h.run_steps(4);
        }
    }
}

// ── fixtures ───────────────────────────────────────────────────────────

fn gas() -> NetworkConfig {
    let mut c = cfg("t");
    c.fluid = decode_fluid(json!({ "model": "idealGas", "preset": "air" }));
    c
}

fn decode_fluid(v: serde_json::Value) -> openflume_core::schema::FluidSpec {
    serde_json::from_value(v).expect("fixture fluid decodes")
}

fn transient(stepping: Option<TimeStepping>) -> Store {
    let mut c = cfg("t");
    c.settings.mode = SolveMode::Transient;
    c.settings.dt = Some(0.1);
    c.settings.end_time = Some(2.0);
    c.settings.time_stepping = stepping;
    if stepping == Some(TimeStepping::Adaptive) {
        c.settings.adaptive =
            serde_json::from_value(json!({ "dtMin": 1e-6, "dtMax": 0.5, "relTol": 1e-3 })).ok();
    }
    store_with(c)
}

fn central_steady() -> Store {
    let mut c = gas();
    c.settings.momentum_flux = Some(true);
    c.settings.momentum_flux_scheme = Some(MomentumFluxScheme::Central);
    store_with(c)
}

fn momentum_on() -> Store {
    let mut c = gas();
    c.settings.momentum_flux = Some(true);
    store_with(c)
}

fn real_fluid(name: &str) -> Store {
    let mut c = cfg("t");
    c.fluid = decode_fluid(json!({ "model": "realFluid", "params": { "fluidName": name } }));
    store_with(c)
}

fn species() -> Store {
    let mut c = gas();
    c.species = Some(SpeciesConfig {
        names: vec!["N2".into(), "O2".into()],
        molecular_weights: vec![0.0281, 0.0321],
        cp: Some(vec![1041.0, 919.0]),
        formation_enthalpy: None,
        viscosity: None,
        reactions: serde_json::from_value(json!([
            { "reactants": { "N2": 1 }, "products": { "O2": 1 }, "A": 7, "b": 0.5, "Ea": 1234 }
        ]))
        .ok(),
    });
    store_with(c)
}

fn closure(c: &NetworkConfig, group: &str, key: Option<&str>) -> Option<f64> {
    let v = serde_json::to_value(c.closure_params.as_ref()?).ok()?;
    let g = v.get(group)?;
    match key {
        Some(k) => g.get(k)?.as_f64(),
        None => g.as_f64(),
    }
}

fn param<'a>(c: &'a NetworkConfig, key: &str) -> Option<&'a FluidParamValue> {
    c.fluid.params.as_ref()?.get(key)
}

/// A catalogue fluid with no viscosity model (the transport checkbox case).
fn no_transport_fluid() -> &'static str {
    openflume_core::fluids::catalogue::FLUID_CATALOGUE
        .iter()
        .find(|e| e.viscosity != openflume_core::fluids::catalogue::Transport::Yes)
        .map(|e| e.name)
        .expect("the catalogue has a fluid without viscosity")
}

struct Case {
    name: &'static str,
    page: SettingsTab,
    store: fn() -> Store,
    acts: &'static [Act],
    check: fn(&NetworkConfig) -> bool,
}

const fn case(
    name: &'static str,
    page: SettingsTab,
    store: fn() -> Store,
    acts: &'static [Act],
    check: fn(&NetworkConfig) -> bool,
) -> Case {
    Case {
        name,
        page,
        store,
        acts,
        check,
    }
}

use Act::*;
use SettingsTab as T;

/// Every persisted setting a Setup page edits, one case each.
const CASES: &[Case] = &[
    // ── Physics ─────────────────────────────────────────────────────────
    case(
        "momentum flux",
        T::Physics,
        || store_with(gas()),
        &[Check("Include momentum flux")],
        |c| c.settings.momentum_flux == Some(true),
    ),
    case(
        "kinetic energy",
        T::Physics,
        || store_with(gas()),
        &[Check("Include kinetic energy")],
        |c| c.settings.kinetic_energy == Some(true),
    ),
    case(
        "flux scheme",
        T::Physics,
        momentum_on,
        &[Select("Flux scheme", "Central")],
        |c| c.settings.momentum_flux_scheme == Some(MomentumFluxScheme::Central),
    ),
    case(
        "admissibility audit",
        T::Physics,
        central_steady,
        &[Check("Second-law audit")],
        |c| c.settings.transonic_admissibility == Some(false),
    ),
    case(
        "dittus C",
        T::Physics,
        store,
        &[
            Open("Closure calibration"),
            Type("Leading coefficient C", 0, "0.03"),
        ],
        |c| closure(c, "dittusBoelter", Some("leadingCoefficient")) == Some(0.03),
    ),
    case(
        "dittus m",
        T::Physics,
        store,
        &[
            Open("Closure calibration"),
            Type("Reynolds exponent m", 0, "0.7"),
        ],
        |c| closure(c, "dittusBoelter", Some("reynoldsExponent")) == Some(0.7),
    ),
    case(
        "dittus n",
        T::Physics,
        store,
        &[
            Open("Closure calibration"),
            Type("Prandtl exponent n", 0, "0.3"),
        ],
        |c| closure(c, "dittusBoelter", Some("prandtlExponent")) == Some(0.3),
    ),
    case(
        "miropolskii C",
        T::Physics,
        store,
        &[
            Open("Closure calibration"),
            Type("Leading coefficient C", 1, "0.031"),
        ],
        |c| closure(c, "miropolskii", Some("leadingCoefficient")) == Some(0.031),
    ),
    case(
        "miropolskii m",
        T::Physics,
        store,
        &[
            Open("Closure calibration"),
            Type("Reynolds exponent m", 1, "0.71"),
        ],
        |c| closure(c, "miropolskii", Some("reynoldsExponent")) == Some(0.71),
    ),
    case(
        "miropolskii n",
        T::Physics,
        store,
        &[
            Open("Closure calibration"),
            Type("Prandtl exponent n", 1, "0.31"),
        ],
        |c| closure(c, "miropolskii", Some("prandtlExponent")) == Some(0.31),
    ),
    case(
        "miropolskii c_Y",
        T::Physics,
        store,
        &[
            Open("Closure calibration"),
            Type("Y coefficient c_Y", 0, "0.2"),
        ],
        |c| closure(c, "miropolskii", Some("yCoefficient")) == Some(0.2),
    ),
    case(
        "miropolskii a",
        T::Physics,
        store,
        &[
            Open("Closure calibration"),
            Type("Y density exponent a", 0, "0.5"),
        ],
        |c| closure(c, "miropolskii", Some("yDensityExponent")) == Some(0.5),
    ),
    case(
        "miropolskii b",
        T::Physics,
        store,
        &[
            Open("Closure calibration"),
            Type("Y quality exponent b", 0, "0.6"),
        ],
        |c| closure(c, "miropolskii", Some("yQualityExponent")) == Some(0.6),
    ),
    case(
        "swamee C",
        T::Physics,
        store,
        &[
            Open("Closure calibration"),
            Type("Leading coefficient C", 2, "0.26"),
        ],
        |c| closure(c, "swameeJain", Some("leadingCoefficient")) == Some(0.26),
    ),
    case(
        "swamee d",
        T::Physics,
        store,
        &[
            Open("Closure calibration"),
            Type("Roughness divisor d", 0, "3.6"),
        ],
        |c| closure(c, "swameeJain", Some("roughnessDivisor")) == Some(3.6),
    ),
    case(
        "swamee c_Re",
        T::Physics,
        store,
        &[
            Open("Closure calibration"),
            Type("Reynolds coefficient c_Re", 0, "5.7"),
        ],
        |c| closure(c, "swameeJain", Some("reynoldsCoefficient")) == Some(5.7),
    ),
    case(
        "swamee m",
        T::Physics,
        store,
        &[
            Open("Closure calibration"),
            Type("Reynolds exponent m", 2, "0.91"),
        ],
        |c| closure(c, "swameeJain", Some("reynoldsExponent")) == Some(0.91),
    ),
    case(
        "solid cp scale",
        T::Physics,
        store,
        &[Open("Closure calibration"), Type("cp scale", 0, "1.1")],
        |c| closure(c, "solidCpScale", None) == Some(1.1),
    ),
    // ── Solver ──────────────────────────────────────────────────────────
    case(
        "mode",
        T::Solver,
        store,
        &[Select("Mode", "Transient")],
        |c| c.settings.mode == SolveMode::Transient,
    ),
    case(
        "end time",
        T::Solver,
        || transient(None),
        &[Type("End time", 0, "3")],
        |c| c.settings.end_time == Some(3.0),
    ),
    case(
        "stepping",
        T::Solver,
        || transient(None),
        &[Select("Stepping", "Adaptive")],
        |c| {
            // the block the fields show is stored with the choice
            c.settings.time_stepping == Some(TimeStepping::Adaptive)
                && c.settings.adaptive.is_some()
        },
    ),
    case(
        "time step",
        T::Solver,
        || transient(None),
        &[Type("Time step", 0, "0.05")],
        |c| c.settings.dt == Some(0.05),
    ),
    case(
        "initial dt",
        T::Solver,
        || transient(Some(TimeStepping::Adaptive)),
        &[Type("Initial dt", 0, "0.01")],
        |c| c.settings.adaptive.as_ref().and_then(|a| a.dt_initial) == Some(0.01),
    ),
    case(
        "min dt",
        T::Solver,
        || transient(Some(TimeStepping::Adaptive)),
        &[Type("Min dt", 0, "0.00001")],
        |c| c.settings.adaptive.as_ref().map(|a| a.dt_min) == Some(1e-5),
    ),
    case(
        "max dt",
        T::Solver,
        || transient(Some(TimeStepping::Adaptive)),
        &[Type("Max dt", 0, "0.25")],
        |c| c.settings.adaptive.as_ref().map(|a| a.dt_max) == Some(0.25),
    ),
    case(
        "relative tolerance",
        T::Solver,
        || transient(Some(TimeStepping::Adaptive)),
        &[Type("Relative tolerance", 0, "0.0005")],
        |c| c.settings.adaptive.as_ref().map(|a| a.rel_tol) == Some(5e-4),
    ),
    case(
        "safety factor",
        T::Solver,
        || transient(Some(TimeStepping::Adaptive)),
        &[Open("Error control"), Type("Safety factor", 0, "0.8")],
        |c| c.settings.adaptive.as_ref().and_then(|a| a.safety) == Some(0.8),
    ),
    case(
        "pressure floor",
        T::Solver,
        || transient(Some(TimeStepping::Adaptive)),
        &[Open("Error control"), Type("Pressure floor", 0, "50")],
        |c| c.settings.adaptive.as_ref().and_then(|a| a.abs_tol_p) == Some(50.0),
    ),
    case(
        "temperature floor",
        T::Solver,
        || transient(Some(TimeStepping::Adaptive)),
        &[Open("Error control"), Type("Temperature floor", 0, "0.02")],
        |c| c.settings.adaptive.as_ref().and_then(|a| a.abs_tol_t) == Some(0.02),
    ),
    case(
        "tolerance",
        T::Solver,
        store,
        &[Type("Tolerance", 0, "0.0001")],
        |c| c.settings.tolerance == 1e-4,
    ),
    case(
        "max iterations",
        T::Solver,
        store,
        &[Type("Max iterations", 0, "321")],
        |c| c.settings.max_iterations == 321,
    ),
    case(
        "relaxation",
        T::Solver,
        store,
        &[Type("Relaxation", 0, "0.6")],
        |c| c.settings.relaxation == Some(0.6),
    ),
    case(
        "steady solver",
        T::Solver,
        store,
        &[
            Open("Newton strategy"),
            Select("Steady solver", "Direct Newton"),
        ],
        |c| c.settings.steady_solver == Some(SteadySolverKind::Direct),
    ),
    case(
        "globalization",
        T::Solver,
        store,
        &[
            Open("Newton strategy"),
            Select("Globalization", "Line search"),
        ],
        |c| c.settings.globalization == Some(Globalization::LineSearch),
    ),
    case(
        "jacobian",
        T::Solver,
        store,
        &[
            Open("Newton strategy"),
            Select("Jacobian", "Finite difference"),
        ],
        |c| c.settings.jacobian == Some(JacobianKind::Fd),
    ),
    case(
        "re-certify",
        T::Solver,
        || transient(None),
        &[Open("Newton strategy"), Check("Re-certify after coupling")],
        |c| c.settings.certify_after_coupling == Some(true),
    ),
    // ── Fluids ──────────────────────────────────────────────────────────
    case(
        "fluid model",
        T::Fluids,
        store,
        &[Select("Model", "Ideal Gas")],
        |c| c.fluid.model == FluidModelKind::IdealGas,
    ),
    case(
        "fluid preset",
        T::Fluids,
        store,
        &[Select("Preset", "Custom")],
        |c| c.fluid.preset.is_none() && param(c, "rho").is_some(),
    ),
    case(
        "fluid constant",
        T::Fluids,
        store,
        &[Select("Preset", "Custom"), Type("Density rho", 0, "990")],
        |c| param(c, "rho") == Some(&FluidParamValue::Number(990.0)),
    ),
    case(
        "coolprop fluid",
        T::Fluids,
        || real_fluid("Nitrogen"),
        &[Click("Oxygen")],
        |c| param(c, "fluidName") == Some(&FluidParamValue::Text("Oxygen".into())),
    ),
    case(
        "property backend",
        T::Fluids,
        || real_fluid("Nitrogen"),
        &[Select("Property backend", "heos (direct EOS)")],
        |c| param(c, "backend") == Some(&FluidParamValue::Text("heos".into())),
    ),
    case(
        "external transport",
        T::Fluids,
        || real_fluid(no_transport_fluid()),
        &[Check(
            "Network carries its own transport (transport: external)",
        )],
        |c| param(c, "transport") == Some(&FluidParamValue::Text("external".into())),
    ),
    case(
        "coolant",
        T::Fluids,
        || {
            let mut c = cfg("t");
            c.fluid = openflume_app::state::fluids_ui::coolant_spec("MPG", Some(0.3));
            store_with(c)
        },
        &[Type("Concentration (mass fraction)", 0, "0.4")],
        |c| param(c, "concentration") == Some(&FluidParamValue::Number(0.4)),
    ),
    case("add fluid", T::Fluids, store, &[Click("Add fluid")], |c| {
        c.fluids.as_ref().is_some_and(|f| f.len() == 1)
    }),
    case(
        "rename fluid",
        T::Fluids,
        store,
        &[Click("Add fluid"), Type("Name", 0, "coolant")],
        |c| c.fluids.as_ref().is_some_and(|f| f.contains_key("coolant")),
    ),
    case(
        "delete fluid",
        T::Fluids,
        store,
        &[Click("Add fluid"), Click("Delete fluid")],
        |c| c.fluids.as_ref().is_none_or(|f| f.is_empty()),
    ),
    case(
        "named fluid model",
        T::Fluids,
        store,
        &[Click("Add fluid"), SelectNth("Model", 1, "Ideal Gas")],
        |c| {
            c.fluid.model == FluidModelKind::Incompressible
                && c.fluids
                    .as_ref()
                    .is_some_and(|f| f.values().all(|s| s.model == FluidModelKind::IdealGas))
        },
    ),
    case(
        "fluid preset back",
        T::Fluids,
        || {
            let mut c = cfg("t");
            c.fluid = decode_fluid(
                json!({ "model": "incompressible", "params": { "rho": 990, "mu": 0.001, "cp": 4180 } }),
            );
            store_with(c)
        },
        &[Select("Preset", "Water")],
        |c| c.fluid.preset.is_some() && c.fluid.params.is_none(),
    ),
    // ── Species ─────────────────────────────────────────────────────────
    case(
        "enable species",
        T::Species,
        || store_with(gas()),
        &[Click("Enable species transport")],
        |c| c.species.as_ref().is_some_and(|s| s.names == ["N2", "O2"]),
    ),
    case(
        "disable species",
        T::Species,
        species,
        &[Click("Disable species transport")],
        |c| c.species.is_none(),
    ),
    case(
        "species column",
        T::Species,
        species,
        &[Check("Viscosity")],
        |c| c.species.as_ref().and_then(|s| s.viscosity.clone()) == Some(vec![1.8e-5, 1.8e-5]),
    ),
    case(
        "species name",
        T::Species,
        species,
        &[Retype("O2", "Ar")],
        |c| {
            // the rename reaches the reaction too
            c.species.as_ref().is_some_and(|s| {
                s.names == ["N2", "Ar"]
                    && s.reactions
                        .as_ref()
                        .is_some_and(|r| r[0].products.contains_key("Ar"))
            })
        },
    ),
    case(
        "molecular weight",
        T::Species,
        species,
        &[Retype("0.0321", "0.04")],
        |c| {
            c.species
                .as_ref()
                .is_some_and(|s| s.molecular_weights == [0.0281, 0.04])
        },
    ),
    case(
        "species cp",
        T::Species,
        species,
        &[Retype("919", "920")],
        |c| c.species.as_ref().and_then(|s| s.cp.clone()) == Some(vec![1041.0, 920.0]),
    ),
    case(
        "add species",
        T::Species,
        species,
        &[Click("Add species")],
        |c| {
            c.species.as_ref().is_some_and(|s| {
                s.names.len() == 3 && s.cp.as_ref().is_some_and(|cp| cp[2] == 1000.0)
            })
        },
    ),
    case(
        "remove species",
        T::Species,
        species,
        &[Click("Remove O2")],
        |c| {
            // the reaction lost its product side and went with it
            c.species
                .as_ref()
                .is_some_and(|s| s.names == ["N2"] && s.reactions.is_none())
        },
    ),
    case(
        "pre-exponential",
        T::Species,
        species,
        &[Type("Pre-exponential A", 0, "8")],
        |c| {
            c.species
                .as_ref()
                .and_then(|s| s.reactions.as_ref())
                .is_some_and(|r| r[0].a == 8.0)
        },
    ),
    case(
        "temperature exponent",
        T::Species,
        species,
        &[Type("Temperature exponent b", 0, "0.25")],
        |c| {
            c.species
                .as_ref()
                .and_then(|s| s.reactions.as_ref())
                .is_some_and(|r| r[0].b == 0.25)
        },
    ),
    case(
        "activation energy",
        T::Species,
        species,
        &[Type("Activation energy Ea", 0, "4321")],
        |c| {
            c.species
                .as_ref()
                .and_then(|s| s.reactions.as_ref())
                .is_some_and(|r| r[0].ea == 4321.0)
        },
    ),
    case(
        "heat of reaction",
        T::Species,
        species,
        &[Type("Heat of reaction", 0, "5000")],
        |c| {
            c.species
                .as_ref()
                .and_then(|s| s.reactions.as_ref())
                .is_some_and(|r| r[0].heat_of_reaction == Some(5000.0))
        },
    ),
    case(
        "stoichiometry",
        T::Species,
        species,
        &[Retype("1", "2")],
        |c| {
            // the first coefficient field is the N2 reactant
            c.species
                .as_ref()
                .and_then(|s| s.reactions.as_ref())
                .is_some_and(|r| r[0].reactants["N2"] == 2.0)
        },
    ),
    case(
        "add reaction",
        T::Species,
        species,
        &[Click("Add reaction")],
        |c| {
            c.species
                .as_ref()
                .and_then(|s| s.reactions.as_ref())
                .is_some_and(|r| r.len() == 2)
        },
    ),
    case(
        "remove reaction",
        T::Species,
        species,
        &[Click("Remove reaction 1")],
        |c| c.species.as_ref().is_some_and(|s| s.reactions.is_none()),
    ),
];

#[test]
fn every_setup_setting_is_reachable_and_edits_the_model() {
    for c in CASES {
        let mut h = harness((c.store)(), c.page);
        for a in c.acts {
            act(&mut h, *a);
        }
        assert!(
            (c.check)(config(&h)),
            "{}: the model did not change as expected",
            c.name
        );
        ok(&h.state().store);
    }
}

/// The display preferences are not part of the model: Units edits the
/// store's unit preferences.
#[test]
fn units_presets_and_per_quantity_units_are_editable() {
    use openflume_app::state::units::{QuantityKind, active_unit_preset};
    let mut h = harness(store(), T::Units);
    act(&mut h, Click("US customary"));
    assert_eq!(
        active_unit_preset(&h.state().store.prefs.units),
        "US customary"
    );
    act(&mut h, Select("Pressure", "bar"));
    assert_eq!(
        h.state().store.prefs.units.get(QuantityKind::Pressure),
        "bar"
    );
    assert_eq!(active_unit_preset(&h.state().store.prefs.units), "Custom");
    assert!(
        h.query_all_by_label("Custom").count() >= 1,
        "the Custom tag"
    );
}

/// Registers, logic and controllers are applied as a whole; valid JSON of
/// the wrong shape is reported and changes nothing (it used to clear the
/// section).
#[test]
fn extensibility_applies_valid_json_and_refuses_a_wrong_shape() {
    let mut c = cfg("t");
    c.registers = Some([("keep".to_string(), 1.0)].into_iter().collect());
    let mut h = harness(store_with(c), T::Extensibility);
    let editor = |h: &H, nth: usize| {
        let mut r: Vec<egui::Rect> = h
            .get_all_by_role(Role::MultilineTextInput)
            .map(|n| n.rect())
            .collect();
        r.sort_by(|a, b| a.top().total_cmp(&b.top()));
        r[nth]
    };
    let replace = |h: &mut H, nth: usize, text: &str| {
        let at = editor(h, nth);
        click_at(h, at.center());
        h.run_steps(2);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.run_steps(1);
        h.event(egui::Event::Text(text.to_string()));
        h.run_steps(2);
    };
    replace(&mut h, 0, r#"{"keep": "not a number"}"#);
    act(&mut h, Click("Apply Registers JSON"));
    assert_eq!(
        config(&h).registers.as_ref().map(|r| r["keep"]),
        Some(1.0),
        "a schema error leaves the section as it was"
    );
    replace(&mut h, 0, r#"{"a": 2}"#);
    act(&mut h, Click("Apply Registers JSON"));
    assert_eq!(config(&h).registers.as_ref().map(|r| r["a"]), Some(2.0));
    replace(
        &mut h,
        1,
        r#"[{"id": "r", "on": "stepStart", "when": "t > 1", "set": {"a": "3"}}]"#,
    );
    act(&mut h, Click("Apply Logic Rules JSON"));
    assert_eq!(config(&h).logic.as_ref().map(Vec::len), Some(1));
    replace(&mut h, 2, "[]");
    act(&mut h, Click("Apply Controllers JSON"));
    assert!(config(&h).controllers.is_none());
    ok(&h.state().store);
}

/// The suggestion callouts apply the advisor's patch for their own page
/// only: Physics writes the flux flags, Solver the rest.
#[test]
fn suggestions_apply_only_the_fields_of_their_page() {
    use openflume_core::model_advisor::suggest_solver_settings;
    // A scheduled valve: the advisor wants a transient solve.
    let mut store = Store::in_memory();
    store.load_example(
        openflume_app::state::examples::example_by_slug("lox-rp-1-thruster-combustor")
            .unwrap()
            .load()
            .unwrap(),
    );
    store.update_settings(|s| {
        s.momentum_flux = None;
        s.kinetic_energy = None;
    });
    let before = store.config().settings.clone();
    let wanted = suggest_solver_settings(store.config());
    assert!(
        wanted.patch.momentum_flux == Some(true),
        "fixture: the advisor suggests momentum flux for this model"
    );
    let mut h = harness(store, T::Physics);
    h.get_by_label("Suggested for this model");
    act(&mut h, Click("Apply suggestions"));
    let s = &config(&h).settings;
    assert_eq!(s.momentum_flux, Some(true));
    assert_eq!(s.kinetic_energy, Some(true));
    assert_eq!(s.mode, before.mode);
    assert_eq!(s.relaxation, before.relaxation);
    assert_eq!(s.max_iterations, before.max_iterations);
    assert!(h.query_by_label("Suggested for this model").is_none());
}

// ── "No effect now" ────────────────────────────────────────────────────

fn disabled(h: &H, role: Role, label: &str) -> bool {
    h.get_by_role_and_label(role, label)
        .accesskit_node()
        .is_disabled()
}

#[test]
fn physics_controls_are_disabled_exactly_when_the_solver_ignores_them() {
    for momentum in [None, Some(true)] {
        for scheme in [None, Some(MomentumFluxScheme::Central)] {
            for mode in [SolveMode::Steady, SolveMode::Transient] {
                let mut c = gas();
                c.settings.momentum_flux = momentum;
                c.settings.momentum_flux_scheme = scheme;
                c.settings.mode = mode;
                if mode == SolveMode::Transient {
                    c.settings.dt = Some(0.1);
                    c.settings.end_time = Some(1.0);
                }
                let a = physics_applicability(&c.settings);
                let h = harness(store_with(c), T::Physics);
                let what = format!("{momentum:?} {scheme:?} {mode:?}");
                assert_eq!(
                    disabled(&h, Role::ComboBox, "Flux scheme"),
                    a.scheme.is_some(),
                    "scheme, {what}"
                );
                assert_eq!(
                    disabled(&h, Role::CheckBox, "Second-law audit"),
                    a.audit.is_some(),
                    "audit, {what}"
                );
                for reason in [a.scheme, a.audit].into_iter().flatten() {
                    assert!(
                        h.query_all_by_label_contains(reason).count() >= 1,
                        "reason {reason:?} shown, {what}"
                    );
                }
                // the flux flags always apply
                assert!(!disabled(&h, Role::CheckBox, "Include momentum flux"));
                assert!(!disabled(&h, Role::CheckBox, "Include kinetic energy"));
            }
        }
    }
}

#[test]
fn solver_controls_are_disabled_exactly_when_the_solver_ignores_them() {
    for mode in [SolveMode::Steady, SolveMode::Transient] {
        for stepping in [None, Some(TimeStepping::Adaptive)] {
            let mut store = transient(stepping);
            store.update_settings(|s| s.mode = mode);
            let a = solver_applicability(&store.config().settings);
            let mut h = harness(store, T::Solver);
            act(&mut h, Open("Newton strategy"));
            let what = format!("{mode:?} {stepping:?}");
            assert_eq!(
                disabled(&h, Role::ComboBox, "Steady solver"),
                a.steady_solver.is_some(),
                "steady solver, {what}"
            );
            assert_eq!(
                disabled(&h, Role::CheckBox, "Re-certify after coupling"),
                a.certify_after_coupling.is_some(),
                "re-certify, {what}"
            );
            let time = a.time_stepping.is_some();
            assert_eq!(disabled(&h, Role::TextInput, "End time"), time, "{what}");
            assert_eq!(disabled(&h, Role::ComboBox, "Stepping"), time, "{what}");
            let step_fields: &[&str] = if stepping == Some(TimeStepping::Adaptive) {
                &["Initial dt", "Min dt", "Max dt", "Relative tolerance"]
            } else {
                &["Time step"]
            };
            for f in step_fields {
                assert_eq!(disabled(&h, Role::TextInput, f), time, "{f}, {what}");
            }
            for reason in [a.steady_solver, a.certify_after_coupling, a.time_stepping]
                .into_iter()
                .flatten()
            {
                assert!(
                    h.query_all_by_label_contains(reason).count() >= 1,
                    "reason {reason:?} shown, {what}"
                );
            }
            // always applicable
            for f in ["Tolerance", "Max iterations", "Relaxation"] {
                assert!(!disabled(&h, Role::TextInput, f), "{f}, {what}");
            }
            assert!(!disabled(&h, Role::ComboBox, "Mode"));
            assert!(!disabled(&h, Role::ComboBox, "Globalization"));
            assert!(!disabled(&h, Role::ComboBox, "Jacobian"));
        }
    }
}

// ── layout, ID clashes, idle ───────────────────────────────────────────

/// A model that exercises each page (most rows shown, groups open).
fn rich(page: SettingsTab) -> Store {
    let mut s = match page {
        T::Physics => central_steady(),
        T::Solver => transient(Some(TimeStepping::Adaptive)),
        T::Fluids => {
            let mut s = real_fluid(no_transport_fluid());
            s.set_named_fluid(
                "glycol",
                openflume_app::state::fluids_ui::coolant_spec("MPG", Some(0.9)),
            );
            s
        }
        T::Species => species(),
        _ => {
            let mut s = Store::in_memory();
            s.load_example(
                openflume_app::state::examples::example_by_slug(
                    "extension-cryo-tank-vent-control-transient",
                )
                .unwrap()
                .load()
                .unwrap(),
            );
            s
        }
    };
    s.edit(|c| {
        c.closure_params = serde_json::from_value(json!({ "solidCpScale": 1.05 })).ok();
        c.settings.globalization = Some(Globalization::TrustRegion);
        if let Some(a) = c.settings.adaptive.as_mut() {
            a.safety = Some(0.85);
        }
    });
    s
}

const SIZES: [(f32, f32); 3] = [(1440.0, 900.0), (1024.0, 700.0), (760.0, 520.0)];

/// The rectangles a user reads or clicks on the Setup page (below the page
/// tabs, right of the left dock), with their role and label.
fn page_items(h: &H) -> Vec<(Role, String, egui::Rect)> {
    // the page's "Solver" tab (the outline has a "Solver" row further left)
    let tabs = h
        .query_all_by_label("Solver")
        .map(|n| n.rect())
        .max_by(|a, b| a.left().total_cmp(&b.left()))
        .expect("the Setup page tabs");
    let screen = h.ctx.content_rect();
    // The part of each widget its clip rect leaves visible (a row scrolled
    // out of a list still has an accessibility node with its full rect).
    let visible: std::collections::HashMap<u64, egui::Rect> = h.ctx.viewport(|v| {
        v.this_pass
            .widgets
            .layers()
            .flat_map(|(_, ws)| ws.iter())
            .map(|w| (w.id.value(), w.interact_rect))
            .collect()
    });
    h.get_all_by(|n| {
        matches!(
            n.role(),
            Role::Label
                | Role::TextInput
                | Role::MultilineTextInput
                | Role::ComboBox
                | Role::CheckBox
                | Role::Button
        )
    })
    .filter_map(|n| {
        let full = n.rect();
        let r = visible
            .get(&n.accesskit_node().id().0)
            .map_or(full, |v| v.intersect(full));
        let inside = r.left() >= tabs.left() - 1.0 && r.top() >= tabs.top() - 1.0;
        // what the page scroll area clips away is not shown
        let shown = r.bottom() <= screen.bottom() && r.width() > 0.0 && r.height() > 0.0;
        (inside && shown).then(|| {
            let a = n.accesskit_node();
            (a.role(), a.label().unwrap_or_default(), r)
        })
    })
    .collect()
}

#[test]
fn no_setup_page_overlaps_or_overflows_at_any_window_size() {
    for page in PAGES {
        for (w, ht) in SIZES {
            let h = harness_sized(rich(page), page, w, ht);
            let items = page_items(&h);
            assert!(items.len() > 3, "{page:?} {w}: nothing found");
            let screen = h.ctx.content_rect();
            for (role, label, r) in &items {
                assert!(
                    r.right() <= screen.right() + 0.5,
                    "{page:?} at {w}×{ht}: {role:?} {label:?} runs past the window edge ({r:?})"
                );
            }
            for (i, (ra, la, a)) in items.iter().enumerate() {
                for (rb, lb, b) in &items[i + 1..] {
                    let overlap = a.intersect(*b);
                    let area = overlap.width().max(0.0) * overlap.height().max(0.0);
                    assert!(
                        area <= 1.0 || a.contains_rect(*b) || b.contains_rect(*a),
                        "{page:?} at {w}×{ht}: {ra:?} {la:?} {a:?} overlaps {rb:?} {lb:?} {b:?}"
                    );
                }
            }
        }
    }
}

fn id_clashes(h: &H) -> Vec<String> {
    h.output()
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.job.text.contains('🔥') => {
                Some(t.galley.job.text.clone())
            }
            _ => None,
        })
        .collect()
}

#[test]
fn no_setup_page_has_an_id_clash_and_each_goes_idle() {
    for page in PAGES {
        let mut h = harness_sized(rich(page), page, 1440.0, 900.0);
        if page == T::Physics {
            act(&mut h, Open("Closure calibration"));
        }
        if page == T::Solver {
            act(&mut h, Open("Newton strategy"));
        }
        assert!(id_clashes(&h).is_empty(), "{page:?}: {:?}", id_clashes(&h));
        // past the live-validation debounce (300 ms of wall clock)
        std::thread::sleep(std::time::Duration::from_millis(400));
        let frames = h
            .try_run()
            .unwrap_or_else(|e| panic!("{page:?} keeps repainting: {e:?}"));
        // one frame and egui asks for no more, as before the migration
        assert!(frames <= 1, "{page:?}: {frames} frames to go idle");
    }
}
