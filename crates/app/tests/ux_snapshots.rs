//! Developer aid (from the design/ux branch): screenshots of the results
//! experience at the two reference window sizes of the UX redesign.
//! `OPENFLUME_UX_DIR=/path cargo test -p openflume-app --test ux_snapshots`
//! (a no-op without the variable, so CI never needs a GPU adapter).
mod common;

use common::*;
use egui_kittest::kittest::Queryable;
use openflume_app::state::selection::Selection;
use openflume_app::state::store::Store;
use openflume_app::state::workspace::AppTab;
use openflume_app::ui::StudioApp;

type H = egui_kittest::Harness<'static, StudioApp>;

fn harness(app: StudioApp, w: f32, h: f32) -> H {
    egui_kittest::Harness::builder()
        .with_size(egui::vec2(w, h))
        .build_state(
            |ctx, app: &mut StudioApp| {
                let mut frame = eframe::Frame::_new_kittest();
                eframe::App::update(app, ctx, &mut frame);
            },
            app,
        )
}

fn shot(h: &mut H, dir: &std::path::Path, name: &str) {
    h.run_steps(4);
    h.render()
        .expect("render")
        .save(dir.join(format!("{name}.png")))
        .unwrap();
}

fn dir() -> Option<std::path::PathBuf> {
    let d = std::path::PathBuf::from(std::env::var_os("OPENFLUME_UX_DIR")?);
    // `OPENFLUME_SYSTEM_FONTS=1`: render in this machine's UI font (the
    // native app's), not the bundled Inter the CI renders use.
    if std::env::var_os("OPENFLUME_SYSTEM_FONTS").is_some() {
        openflume_app::ui::fonts::use_system_fonts();
    }
    std::fs::create_dir_all(&d).unwrap();
    Some(d)
}

const SIZES: [(f32, f32, &str); 2] = [(1440.0, 900.0, "wide"), (1024.0, 700.0, "narrow")];

/// The element the "selected" shot picks: the first branch (steady), else a
/// mid-chain node or the first internal node (transient).
fn pick(store: &Store, steady: bool) -> Option<Selection> {
    let c = store.config();
    if steady {
        return c.branches.first().map(|b| Selection::Branch(b.id.clone()));
    }
    let internal: Vec<_> = c
        .nodes
        .iter()
        .filter(|n| n.node_type == openflume_core::schema::NodeKind::Internal)
        .collect();
    internal
        .get(internal.len() / 3)
        .map(|n| Selection::Node(n.id.clone()))
}

#[test]
fn ux_results_states() {
    let Some(dir) = dir() else { return };
    for (slug, short) in [
        ("three-pipe-junction", "steady"),
        ("tank-blowdown", "transient"),
        ("cryogenic-line-cooldown", "cryo"),
    ] {
        for (w, hgt, tag) in SIZES.into_iter().chain([(760.0, 520.0, "small")]) {
            let mut store = Store::in_memory();
            store.load_example(
                openflume_app::state::examples::example_by_slug(slug)
                    .unwrap()
                    .load()
                    .unwrap(),
            );
            let mut app = StudioApp::with_store(Box::new(TestPlatform::default()), store);
            app.set_run_for_tests(true);
            let mut h = harness(app, w, hgt);
            h.run_steps(3);
            // the canvas and the dock as the user lands on them after Run
            shot(&mut h, &dir, &format!("{short}-1-after-run-{tag}"));
            // an element selected: the inspector and the dock's preview
            if let Some(sel) = pick(&h.state().store, short == "steady") {
                h.state_mut().store.set_selection(sel);
                shot(&mut h, &dir, &format!("{short}-2-selected-{tag}"));
                h.state_mut().store.set_selection(Selection::None);
            }
            // the Results tab (the maximised dock)
            h.state_mut().store.set_active_tab(AppTab::Results);
            shot(&mut h, &dir, &format!("{short}-3-results-{tag}"));
        }
    }
}

/// The view tweaks: the 3D view's ground grid, the view options' eye
/// toggles, the view cluster (grid and global-map icons) and the colour
/// range popover, at the wide size.
#[test]
fn ux_view_tweaks() {
    use openflume_app::state::channels::ChannelField;
    use openflume_app::state::store::CanvasView;
    let Some(dir) = dir() else { return };
    let load = |slug: &str| {
        let mut store = Store::in_memory();
        store.load_example(
            openflume_app::state::examples::example_by_slug(slug)
                .unwrap()
                .load()
                .unwrap(),
        );
        StudioApp::with_store(Box::new(TestPlatform::default()), store)
    };
    let (w, hgt) = (1440.0, 900.0);

    let mut h = harness(
        load("spacecraft-radiator-panel-ammonia-loop-heat-pipe"),
        w,
        hgt,
    );
    h.run_steps(3);
    h.state_mut().store.set_canvas_view(CanvasView::Physical);
    shot(&mut h, &dir, "tweaks-3d-grid");
    h.state_mut().store.orbit_camera(-60.0, 60.0);
    shot(&mut h, &dir, "tweaks-3d-grid-orbited");
    // under the model: orbited below the horizon, and the Bottom preset
    h.state_mut().store.orbit_camera(0.0, -250.0);
    shot(&mut h, &dir, "tweaks-3d-below");
    h.state_mut()
        .store
        .set_camera3d(openflume_app::state::projection3d::ViewPreset::Bottom.camera());
    shot(&mut h, &dir, "tweaks-3d-bottom");
    h.state_mut().store.set_canvas_view(CanvasView::Schematic);
    shot(&mut h, &dir, "tweaks-2d-grid");
    let mut vis = h.state().store.prefs.canvas_visibility;
    vis.radiation = false;
    h.state_mut().store.set_canvas_visibility(vis);
    h.get_by_label_contains("View options").click();
    h.run_steps(3);
    shot(&mut h, &dir, "tweaks-eye-toggles");
    h.state_mut()
        .store
        .set_canvas_visibility(Default::default());
    h.key_press(egui::Key::Escape);
    h.state_mut().store.set_global_map_open(true);
    shot(&mut h, &dir, "tweaks-map-icon");
    h.state_mut().store.set_global_map_open(false);

    let mut h = harness(load("tank-blowdown"), w, hgt);
    h.state_mut().set_run_for_tests(true);
    h.run_steps(6);
    h.state_mut()
        .store
        .choose_color_by(Some(ChannelField::Temperature));
    h.run_steps(3);
    // the selection bar of a branch, led by its type
    let b = h.state().store.config().branches[0].id.clone();
    h.state_mut().store.set_selection(Selection::Branch(b));
    shot(&mut h, &dir, "tweaks-change-type");
    h.state_mut().store.set_selection(Selection::None);
    h.run_steps(3);
    h.get_by_label("Colour range").click();
    shot(&mut h, &dir, "tweaks-range-slider-auto");
    // a pinned sub-range part-way through the run
    let natural = h.state().store.results().result.is_some();
    assert!(natural);
    h.state_mut().store.set_time_index(Some(250));
    h.state_mut()
        .store
        .set_color_domain_override(Some(ChannelField::Temperature), Some((255.0, 290.0)));
    shot(&mut h, &dir, "tweaks-range-slider");
}

/// The table views: the Model table (⋯ → Table view) and, for a steady
/// run, the dock's tables with a selection far down the list, on a small, a
/// long and a large example at both reference sizes.  Files are
/// `table-<model|text|dock|results>-<case>-<size>.png` (the Text view is the
/// Model table's sibling dialog).
#[test]
fn ux_table_views() {
    let Some(dir) = dir() else { return };
    for (slug, short) in [
        ("three-pipe-junction", "steady"),
        ("cryogenic-line-cooldown", "cryo"),
        ("lox-rp-1-thruster-combustor", "lox"),
    ] {
        for (w, hgt, tag) in SIZES {
            let app = StudioApp::with_store(Box::new(TestPlatform::default()), example(slug));
            let mut h = harness(app, w, hgt);
            h.run_steps(3);
            h.get_by_label_contains("More canvas tools").click();
            h.run_steps(3);
            h.get_by_label("Table view").click();
            shot(&mut h, &dir, &format!("table-model-{short}-{tag}"));
            h.key_press(egui::Key::Escape);
            h.run_steps(2);
            h.state_mut().request_model_view_for_tests(true);
            shot(&mut h, &dir, &format!("table-text-{short}-{tag}"));
            h.key_press(egui::Key::Escape);
            if short == "cryo" {
                continue;
            }
            h.state_mut().set_run_for_tests(true);
            h.run_steps(6);
            let last = h
                .state()
                .store
                .config()
                .branches
                .last()
                .map(|b| b.id.clone());
            if let Some(b) = last {
                h.state_mut().store.set_selection(Selection::Branch(b));
            }
            shot(&mut h, &dir, &format!("table-dock-{short}-{tag}"));
            // The Results tab's tables, scrolled so the nodes table's
            // header is pinned over its rows.
            h.state_mut().store.set_selection(Selection::None);
            h.state_mut().store.set_active_tab(AppTab::Results);
            h.run_steps(3);
            let screen = h.ctx.content_rect();
            let wheel = |h: &mut H, dy: f32| {
                h.hover_at(screen.center());
                h.event(egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -dy),
                    modifiers: egui::Modifiers::NONE,
                });
                h.run_steps(6);
            };
            let at = h.get_by_label_contains("Result tables").rect();
            wheel(&mut h, at.top() - screen.center().y);
            h.get_by_label_contains("Result tables").click();
            h.run_steps(3);
            let header = h
                .get_all_by(|n| n.value().is_some_and(|v| v.starts_with("Pressure (")))
                .next()
                .map(|n| n.rect());
            if let Some(r) = header {
                wheel(&mut h, r.top() - screen.top() + 240.0);
            }
            shot(&mut h, &dir, &format!("table-results-{short}-{tag}"));
        }
    }
}

/// A store holding the shipped example `slug`.
fn example(slug: &str) -> Store {
    let mut store = Store::in_memory();
    store.load_example(
        openflume_app::state::examples::example_by_slug(slug)
            .unwrap()
            .load()
            .unwrap(),
    );
    store
}

/// The Setup pages, each on a model that exercises it, at both reference
/// sizes plus the small-window size of the layout tests.  Files are
/// `setup-<page>[-<state>]-<size>.png`.
#[test]
fn ux_setup_pages() {
    use openflume_app::state::workspace::SettingsTab;
    let Some(dir) = dir() else { return };
    let species = || {
        let mut s = example("tank-blowdown");
        s.update_species(Some(openflume_core::schema::SpeciesConfig {
            names: vec!["N2".into(), "O2".into()],
            molecular_weights: vec![0.028, 0.032],
            cp: Some(vec![1040.0, 918.0]),
            formation_enthalpy: None,
            viscosity: None,
            reactions: Some(vec![openflume_core::schema::ArrheniusReaction {
                reactants: [("N2".to_string(), 1.0)].into_iter().collect(),
                products: [("O2".to_string(), 1.0)].into_iter().collect(),
                a: 1.0,
                b: 0.0,
                ea: 0.0,
                heat_of_reaction: None,
            }]),
        }));
        s
    };
    let central = || {
        let mut s = example("lox-rp-1-thruster-combustor");
        s.update_settings(|st| {
            st.momentum_flux_scheme = Some(openflume_core::schema::MomentumFluxScheme::Central)
        });
        // one closure override, so the calibration group shows open
        s.edit(|c| {
            c.closure_params = serde_json::from_value(serde_json::json!({
                "dittusBoelter": { "leadingCoefficient": 0.025 }
            }))
            .ok()
        });
        s
    };
    // the thruster with its flux flags off: the advisor suggests them
    let suggested = || {
        let mut s = example("lox-rp-1-thruster-combustor");
        s.update_settings(|st| {
            st.momentum_flux = None;
            st.kinetic_energy = None;
        });
        s
    };
    let numerics = || {
        let mut s = example("tank-blowdown");
        // a non-default Newton strategy, so the group shows open
        s.update_settings(|st| {
            st.globalization = Some(openflume_core::schema::Globalization::TrustRegion)
        });
        s
    };
    let adaptive = || {
        let mut s = example("tank-blowdown");
        s.update_settings(|st| {
            st.time_stepping = Some(openflume_core::schema::TimeStepping::Adaptive)
        });
        s
    };
    type Case = (&'static str, SettingsTab, Box<dyn Fn() -> Store>);
    let cases: Vec<Case> = vec![
        (
            "physics",
            SettingsTab::Physics,
            Box::new(|| example("tank-blowdown")),
        ),
        ("physics-central", SettingsTab::Physics, Box::new(central)),
        (
            "physics-suggested",
            SettingsTab::Physics,
            Box::new(suggested),
        ),
        (
            "solver",
            SettingsTab::Solver,
            Box::new(|| example("three-pipe-junction")),
        ),
        (
            "solver-transient",
            SettingsTab::Solver,
            Box::new(|| example("tank-blowdown")),
        ),
        ("solver-adaptive", SettingsTab::Solver, Box::new(adaptive)),
        ("solver-numerics", SettingsTab::Solver, Box::new(numerics)),
        (
            "fluids",
            SettingsTab::Fluids,
            Box::new(|| example("lox-rp-1-thruster-combustor")),
        ),
        (
            "fluids-real",
            SettingsTab::Fluids,
            Box::new(|| example("extension-cryo-tank-vent-control-transient")),
        ),
        ("species", SettingsTab::Species, Box::new(species)),
        (
            "units",
            SettingsTab::Units,
            Box::new(|| example("three-pipe-junction")),
        ),
        (
            "extensibility",
            SettingsTab::Extensibility,
            Box::new(|| example("extension-cryo-tank-vent-control-transient")),
        ),
    ];
    // `OPENFLUME_UX_ONLY=physics` renders only the cases whose name starts
    // with it (a quicker loop while editing one page).
    let only = std::env::var("OPENFLUME_UX_ONLY").unwrap_or_default();
    for (name, tab, make) in cases.iter().filter(|c| c.0.starts_with(only.as_str())) {
        for (w, hgt, tag) in SIZES.into_iter().chain([(760.0, 520.0, "small")]) {
            let mut store = make();
            store.set_active_tab(AppTab::Config);
            store.set_settings_tab(*tab);
            let app = StudioApp::with_store(Box::new(TestPlatform::default()), store);
            let mut h = harness(app, w, hgt);
            shot(&mut h, &dir, &format!("setup-{name}-{tag}"));
        }
    }
}

/// Overlapping edges fanned out (the owner's report): the overlap fixture
/// (see `common::edge_overlap`), plain and with a bowed conductor selected,
/// and the dense shipped examples, at the wide size.  Files are
/// `edges-<case>-after.png` (the `-before` renders were taken from the
/// commit before edge routing with this same test).
#[test]
fn ux_edge_routing() {
    use openflume_app::state::store::CanvasView;
    let Some(dir) = dir() else { return };
    let (w, hgt) = (1440.0, 900.0);
    let mut store = Store::in_memory();
    store.new_network_from(edge_overlap());
    let app = StudioApp::with_store(Box::new(TestPlatform::default()), store);
    let mut h = harness(app, w, hgt);
    shot(&mut h, &dir, "edges-overlap-after");
    h.state_mut()
        .store
        .set_selection(Selection::Conductor("h3".into()));
    shot(&mut h, &dir, "edges-overlap-selected-after");
    // Close up: the curves, dashes and symbols at 250 %.
    {
        let st = h.state_mut().canvas_for_tests();
        let size = st.rect.size();
        let v = st.view_for(None);
        v.zoom = 2.5;
        v.center_on(egui::pos2(315.0, 250.0), size);
    }
    h.state_mut().store.set_selection(Selection::None);
    shot(&mut h, &dir, "edges-overlap-zoom-after");
    for (slug, short) in [
        ("lox-rp-1-thruster-transient-startup", "lox"),
        ("cryogenic-line-cooldown", "cryo"),
        (
            "spacecraft-radiator-panel-ammonia-loop-heat-pipe",
            "radiator",
        ),
    ] {
        let app = StudioApp::with_store(Box::new(TestPlatform::default()), example(slug));
        let mut h = harness(app, w, hgt);
        shot(&mut h, &dir, &format!("edges-{short}-after"));
        if short == "lox" {
            // Close up on one wall column of the convergent section.
            let n = h
                .state()
                .store
                .config()
                .solid_nodes
                .iter()
                .flatten()
                .find(|n| n.id == "conv5Fin")
                .map(|n| egui::pos2(n.x as f32 + 13.0, n.y as f32 + 13.0))
                .unwrap();
            let st = h.state_mut().canvas_for_tests();
            let size = st.rect.size();
            let v = st.view_for(None);
            v.zoom = 1.5;
            v.center_on(n, size);
            shot(&mut h, &dir, "edges-lox-zoom-after");
        }
        if short == "radiator" {
            h.state_mut().store.set_canvas_view(CanvasView::Physical);
            shot(&mut h, &dir, &format!("edges-{short}-3d-after"));
        }
    }
}

/// The steady happy path: the dock's table and profile, a custom view, and
/// the Results tab, on a small, a combustor and an incompressible-coolant
/// example at the three sizes.  Files are
/// `steady-<case>-<state>-<size>.png`.
#[test]
fn ux_steady_states() {
    let Some(dir) = dir() else { return };
    let only = std::env::var("OPENFLUME_UX_ONLY").unwrap_or_default();
    for (slug, short) in [
        ("three-pipe-junction", "junction"),
        ("lox-rp-1-thruster-combustor", "lox"),
        ("glycol-coolant-loop", "glycol"),
    ] {
        if !short.starts_with(only.as_str()) && !only.is_empty() {
            continue;
        }
        for (w, hgt, tag) in SIZES.into_iter().chain([(760.0, 520.0, "small")]) {
            let mut app = StudioApp::with_store(Box::new(TestPlatform::default()), example(slug));
            app.set_run_for_tests(true);
            let mut h = harness(app, w, hgt);
            h.run_steps(6);
            shot(&mut h, &dir, &format!("steady-{short}-1-table-{tag}"));
            h.state_mut().store.set_dock_plot(true);
            if let Some(id) = h
                .state()
                .store
                .result_view_id(openflume_app::state::result_plots::PlotKind::Profile)
            {
                h.state_mut().store.choose_result_plot(&id);
            }
            shot(&mut h, &dir, &format!("steady-{short}-2-profile-{tag}"));
            h.state_mut().store.set_active_tab(AppTab::Results);
            shot(&mut h, &dir, &format!("steady-{short}-3-results-{tag}"));
            let id = h
                .state_mut()
                .store
                .add_result_plot(openflume_app::state::channels::ResultMode::Steady);
            h.state_mut().store.choose_result_plot(&id);
            shot(&mut h, &dir, &format!("steady-{short}-4-custom-{tag}"));
        }
    }
}

/// Plot states beyond the landing views: the hover readout, two compared
/// runs, many series, a zoomed plot, a log axis, US units and a two-phase
/// quality view, at the three sizes.  Files are `plot-<state>-<size>.png`.
#[test]
fn ux_plot_states() {
    use openflume_core::schema::Param;
    let Some(dir) = dir() else { return };
    let only = std::env::var("OPENFLUME_UX_ONLY").unwrap_or_default();
    let want = |s: &str| only.is_empty() || s.starts_with(only.as_str());
    for (w, hgt, tag) in SIZES.into_iter().chain([(760.0, 520.0, "small")]) {
        let solved = |slug: &str| {
            let mut app = StudioApp::with_store(Box::new(TestPlatform::default()), example(slug));
            app.set_run_for_tests(true);
            let mut h = harness(app, w, hgt);
            h.run_steps(6);
            h.state_mut().store.set_active_tab(AppTab::Results);
            h.run_steps(4);
            h
        };
        let plot_rect = |h: &H| {
            let r = h.state().store.results();
            let id = r.active_plot_id.clone().unwrap();
            h.state()
                .results_ui_for_tests()
                .chart_state(&id)
                .unwrap()
                .plot_rects()[0]
        };
        if want("hover") {
            let mut h = solved("cryogenic-line-cooldown");
            let p = plot_rect(&h);
            h.hover_at(p.lerp_inside(egui::vec2(0.42, 0.5)));
            h.run_steps(6);
            shot(&mut h, &dir, &format!("plot-hover-{tag}"));
        }
        if want("compare") {
            let mut h = solved("tank-blowdown");
            for p0 in [400_000.0, 300_000.0] {
                h.state_mut().store.edit(|c| {
                    if let Some(n) = c.nodes.iter_mut().find(|n| n.id == "tank") {
                        n.pressure = Some(Param::Value(p0));
                    }
                });
                h.state_mut().set_run_for_tests(true);
                h.run_steps(6);
            }
            let ids: Vec<String> = h
                .state()
                .store
                .results()
                .run_history
                .iter()
                .map(|r| r.id.clone())
                .collect();
            let plot = {
                let r = h.state().store.results();
                let id = r.active_plot_id.clone().unwrap();
                r.plots.iter().find(|p| p.id == id).unwrap().clone()
            };
            let mut p = plot;
            p.compare_run_ids = ids[..ids.len() - 1].to_vec();
            h.state_mut().store.update_result_plot(p);
            shot(&mut h, &dir, &format!("plot-compare-{tag}"));
        }
        if want("many") {
            let mut h = solved("cryogenic-line-cooldown");
            h.state_mut().seed_plot_for_tests();
            shot(&mut h, &dir, &format!("plot-many-series-{tag}"));
        }
        if want("zoomed") {
            let mut h = solved("cryogenic-line-cooldown");
            let p = plot_rect(&h);
            let (a, b) = (
                p.lerp_inside(egui::vec2(0.3, 0.2)),
                p.lerp_inside(egui::vec2(0.6, 0.8)),
            );
            h.hover_at(a);
            h.step();
            h.event(egui::Event::PointerButton {
                pos: a,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            });
            for k in 1..=8 {
                h.hover_at(a + (b - a) * (k as f32 / 8.0));
                h.step();
            }
            h.event(egui::Event::PointerButton {
                pos: b,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            });
            h.run_steps(4);
            h.hover_at(egui::pos2(1.0, 1.0));
            shot(&mut h, &dir, &format!("plot-zoomed-{tag}"));
        }
        if want("log") {
            let mut h = solved("tank-blowdown");
            let id = h.state().store.results().active_plot_id.clone().unwrap();
            h.state_mut().set_chart_log_for_tests(&id, true);
            shot(&mut h, &dir, &format!("plot-log-{tag}"));
        }
        if want("us") {
            let mut h = solved("tank-blowdown");
            h.state_mut().store.set_unit_preset("US customary");
            shot(&mut h, &dir, &format!("plot-us-units-{tag}"));
        }
        if want("quality") {
            let mut h = solved("cryogenic-line-cooldown");
            if let Some(id) = h.state().store.result_view_id(
                openflume_app::state::result_plots::PlotKind::Quantity(
                    openflume_app::state::result_plots::QuantityView::Quality,
                ),
            ) {
                h.state_mut().store.choose_result_plot(&id);
            }
            shot(&mut h, &dir, &format!("plot-quality-{tag}"));
        }
    }
}
