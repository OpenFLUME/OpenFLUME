//! Headless UI smoke tests: the whole studio shell is built and run for a number
//! of frames through `egui_kittest`, with different documents and tabs, so a
//! panic in any panel (outline, canvas, inspector, setup, model views) fails CI.

mod common;

use common::*;
use egui_kittest::Harness;
use openflume_app::state::examples::examples;
use openflume_app::state::selection::Selection;
use openflume_app::state::store::Store;
use openflume_app::state::workspace::{AppTab, SettingsTab};
use openflume_app::ui::StudioApp;

fn harness(app: StudioApp) -> Harness<'static, StudioApp> {
    Harness::builder()
        .with_size(egui::vec2(1360.0, 860.0))
        .build_eframe(|_cc| app)
}

fn app_with(store: Store) -> StudioApp {
    StudioApp::with_store(Box::new(TestPlatform::default()), store)
}

#[test]
fn the_empty_studio_renders() {
    let mut h = harness(app_with(Store::in_memory()));
    h.run_steps(4);
    assert!(h.state().frames >= 4);
}

#[test]
fn every_example_renders_on_the_canvas_with_a_selection_in_the_inspector() {
    for ex in examples() {
        let mut store = Store::in_memory();
        store.load_example(ex.load().unwrap());
        // Select the first node / branch so the inspector draws too.
        if let Some(n) = store.config().nodes.first() {
            let id = n.id.clone();
            store.set_selection(Selection::Node(id));
        }
        let mut h = harness(app_with(store));
        h.run_steps(3);
        let branch = h
            .state()
            .store
            .config()
            .branches
            .first()
            .map(|b| b.id.clone());
        if let Some(b) = branch {
            h.state_mut().store.set_selection(Selection::Branch(b));
            h.run_steps(3);
        }
        let cond = h
            .state()
            .store
            .config()
            .conductors
            .iter()
            .flatten()
            .next()
            .map(|c| c.id.clone());
        if let Some(c) = cond {
            h.state_mut().store.set_selection(Selection::Conductor(c));
            h.run_steps(3);
        }
        let solid = h
            .state()
            .store
            .config()
            .solid_nodes
            .iter()
            .flatten()
            .next()
            .map(|c| c.id.clone());
        if let Some(c) = solid {
            h.state_mut().store.set_selection(Selection::SolidNode(c));
            h.run_steps(3);
        }
    }
}

#[test]
fn every_setup_section_renders_for_a_rich_model() {
    let mut store = Store::in_memory();
    let ex =
        openflume_app::state::examples::example_by_slug("water-water-counterflow-heat-exchanger")
            .unwrap();
    store.load_example(ex.load().unwrap());
    store.set_active_tab(AppTab::Config);
    let mut h = harness(app_with(store));
    for tab in [
        SettingsTab::Solver,
        SettingsTab::Physics,
        SettingsTab::Fluids,
        SettingsTab::Species,
        SettingsTab::Units,
        SettingsTab::Extensibility,
    ] {
        h.state_mut().store.set_settings_tab(tab);
        h.run_steps(3);
    }
    for tab in [AppTab::Sweep, AppTab::Results, AppTab::Editor] {
        h.state_mut().store.set_active_tab(tab);
        h.run_steps(2);
    }
}

#[test]
fn the_command_palette_and_subnetwork_tab_render() {
    let mut store = Store::in_memory();
    let ex = openflume_app::state::examples::example_by_slug("three-pipe-junction").unwrap();
    store.load_example(ex.load().unwrap());
    let ids: Vec<openflume_core::schema::NodeId> = store
        .config()
        .nodes
        .iter()
        .take(2)
        .map(|n| n.id.clone())
        .collect();
    store.set_canvas_selection(ids);
    let gid = store.create_subnetwork().unwrap();
    let mut h = harness(app_with(store));
    h.run_steps(3);
    h.state_mut().store.open_group_tab(&gid);
    h.run_steps(3);
    h.state_mut().store.set_show_command_palette(true);
    h.run_steps(3);
}

#[test]
fn startup_example_link_loads_the_example() {
    let platform = TestPlatform {
        args: openflume_app::platform::StartupArgs {
            example: Some("tank-blowdown".into()),
            ..Default::default()
        },
        ..Default::default()
    };
    let mut h = harness(StudioApp::with_store(
        Box::new(platform),
        Store::in_memory(),
    ));
    h.run_steps(2);
    assert_eq!(h.state().store.config().meta.name, "Tank blowdown");
}

#[test]
fn a_startup_link_over_existing_work_asks_before_replacing() {
    let platform = TestPlatform {
        args: openflume_app::platform::StartupArgs {
            example: Some("tank-blowdown".into()),
            ..Default::default()
        },
        ..Default::default()
    };
    let mut h = harness(StudioApp::with_store(Box::new(platform), store()));
    h.run_steps(2);
    assert_eq!(
        h.state().store.config().meta.name,
        "Test",
        "not replaced until accepted"
    );
}

#[test]
fn a_model_named_on_the_command_line_opens_at_startup() {
    let platform = TestPlatform {
        startup_file: Some(Ok(model_file("model.fn", "From the command line"))),
        ..Default::default()
    };
    let mut h = harness(StudioApp::with_store(
        Box::new(platform),
        Store::in_memory(),
    ));
    h.run_steps(2);
    assert_eq!(h.state().store.config().meta.name, "From the command line");
}

fn model_file(name: &str, model: &str) -> openflume_app::platform::OpenedFile {
    let mut cfg = openflume_app::state::examples::example_by_slug("tank-blowdown")
        .expect("example")
        .load()
        .expect("loads");
    cfg.meta.name = model.into();
    openflume_app::platform::OpenedFile {
        name: name.into(),
        text: openflume_core::text::serialize_text(&cfg),
    }
}

#[test]
fn files_from_the_finder_open_the_first_and_name_the_rest() {
    let platform = TestPlatform {
        opened_files: std::cell::RefCell::new(vec![
            Ok(model_file("a.fn", "Model A")),
            Ok(model_file("b.fn", "Model B")),
            Err("cannot read /m/c.fn: denied".into()),
        ]),
        ..Default::default()
    };
    let mut h = harness(StudioApp::with_store(
        Box::new(platform),
        Store::in_memory(),
    ));
    h.run_steps(2);
    assert_eq!(h.state().store.config().meta.name, "Model A");
    let notice = h.state().store.notice().to_string();
    assert!(
        notice.contains("b.fn") && notice.contains("c.fn"),
        "{notice}"
    );
    assert_eq!(h.state().banner_len(), 0);
}

#[test]
fn a_file_from_the_finder_asks_before_replacing_unsaved_work() {
    let platform = TestPlatform {
        opened_files: std::cell::RefCell::new(vec![Ok(model_file("a.fn", "Model A"))]),
        ..Default::default()
    };
    let mut edited = store();
    edited.update_meta_name("Unsaved");
    assert!(edited.would_discard_work());
    let mut h = harness(StudioApp::with_store(Box::new(platform), edited));
    h.run_steps(2);
    assert_eq!(h.state().confirm_title(), Some("Load file"));
    assert_eq!(h.state().store.config().meta.name, "Unsaved");
    h.state_mut().resolve_confirm(true);
    assert_eq!(h.state().store.config().meta.name, "Model A");
}

#[test]
fn an_unreadable_model_on_the_command_line_is_reported() {
    let platform = TestPlatform {
        startup_file: Some(Err("cannot read /x/model.fn: not found".into())),
        ..Default::default()
    };
    let mut h = harness(StudioApp::with_store(Box::new(platform), store()));
    h.run_steps(2);
    assert_eq!(h.state().banner_len(), 1);
    assert_eq!(h.state().store.config().meta.name, "Test");
}

#[test]
fn the_command_line_tool_answer_reaches_the_notice_line() {
    let mut h = harness(StudioApp::with_store(
        Box::new(TestPlatform::default()),
        Store::in_memory(),
    ));
    h.run_steps(2);
    let ctx = h.ctx.clone();
    h.state_mut()
        .cli_tool(&ctx, openflume_app::state::cli_tool::CliToolAction::Install);
    h.run_steps(2);
    assert_eq!(
        h.state().store.notice(),
        openflume_app::state::cli_tool::NOTE_WEB
    );
}

#[test]
fn an_unknown_example_slug_leaves_the_model_alone() {
    let platform = TestPlatform {
        args: openflume_app::platform::StartupArgs {
            example: Some("nope".into()),
            ..Default::default()
        },
        ..Default::default()
    };
    let mut h = harness(StudioApp::with_store(Box::new(platform), store()));
    h.run_steps(2);
    assert_eq!(h.state().store.config().meta.name, "Test");
}

// ── component library ──────────────────────────────────────────────────

mod library_ui {
    use super::*;
    use openflume_app::ui::StudioApp;
    use openflume_core::schema::BranchComponent;

    #[test]
    fn the_library_window_and_new_component_dialog_render() {
        let mut app = app_with(store());
        app.open_library_window_for_tests();
        app.open_component_editor_for_tests();
        let mut h = harness(app);
        h.run_steps(4);
        assert!(h.state().frames >= 4);
        // The bundled library was scanned on the first frame.
        assert_eq!(h.state().store.library().components.len(), 4);
    }

    #[test]
    fn a_branch_using_a_library_component_renders_in_the_inspector() {
        let mut s = store();
        s.set_library(
            openflume_app::state::component_library::ComponentLibrary::from_scan(
                openflume_app::state::component_library::scan_bundled_and_stored(
                    &openflume_app::state::persistence::MemoryStorage::default(),
                ),
                "bundled",
            ),
        );
        assert!(s.use_local_component("b1", "heated-resistance"));
        s.set_selection(Selection::Branch("b1".into()));
        let mut h = harness(app_with(s));
        h.run_steps(4);
        let BranchComponent::UserComponent { params, .. } =
            &h.state().store.config().branches[0].component
        else {
            panic!("user component");
        };
        assert_eq!(params.as_ref().unwrap().len(), 4);
    }

    fn model_with_component(code: &str) -> String {
        let mut c = cfg("Imported");
        c.branches[0].component = BranchComponent::UserComponent {
            component: "needle".into(),
            params: Some(Default::default()),
            area: None,
        };
        c.component_library = Some(
            serde_json::from_value(serde_json::json!({
                "needle": { "code": code, "format": "defineComponent" }
            }))
            .unwrap(),
        );
        openflume_core::text::serialize_text(&c)
    }

    const UNTRUSTED: &str =
        "const metadata = #{ name: \"needle\" };\nfn pressure_drop(args) { 123.0 }\n";

    #[test]
    fn loading_a_file_with_untrusted_embedded_code_asks_first_and_remembers_approval() {
        use openflume_app::state::component_trust::{
            component_source_trust_hash, is_component_source_trusted,
        };
        let platform = TestPlatform::default();
        let storage = platform.storage.clone();
        let store = Store::boot(Box::new(storage.clone()));
        let mut app: StudioApp = StudioApp::with_store(Box::new(platform), store);
        let text = model_with_component(UNTRUSTED);
        app.request(openflume_app::ui::dialogs::PendingAction::OpenFile {
            name: "m.fn".into(),
            text: text.clone(),
        });
        assert_eq!(app.confirm_title(), Some("Trust embedded component code?"));
        assert_eq!(app.store.config().branches.len(), 0, "nothing loaded yet");

        // Declining loads nothing and remembers nothing.
        app.resolve_confirm(false);
        assert_eq!(app.store.config().branches.len(), 0);
        assert!(!is_component_source_trusted(
            &storage,
            &component_source_trust_hash(UNTRUSTED)
        ));

        // Accepting loads the model and remembers the SHA-256 of the source.
        app.request(openflume_app::ui::dialogs::PendingAction::OpenFile {
            name: "m.fn".into(),
            text: text.clone(),
        });
        app.resolve_confirm(true);
        assert_eq!(app.store.config().branches.len(), 1);
        assert!(is_component_source_trusted(
            &storage,
            &component_source_trust_hash(UNTRUSTED)
        ));

        // The same file now loads without a prompt.
        app.request(openflume_app::ui::dialogs::PendingAction::OpenFile {
            name: "m.fn".into(),
            text,
        });
        assert_eq!(app.confirm_title(), None);
        assert_eq!(app.store.config().branches.len(), 1);
    }

    #[test]
    fn a_file_embedding_a_bundled_component_loads_without_a_prompt() {
        use openflume_app::state::component_library::bundled_sources;
        let (_, source) = bundled_sources()[1];
        let mut app = app_with(Store::in_memory());
        app.request(openflume_app::ui::dialogs::PendingAction::OpenFile {
            name: "m.fn".into(),
            text: model_with_component(source),
        });
        assert_eq!(app.confirm_title(), None);
        assert_eq!(app.store.config().branches.len(), 1);
    }
}

mod physical_view {
    use super::*;
    use openflume_app::state::projection3d::VIEW_PRESET_ORDER;
    use openflume_app::state::store::CanvasView;

    #[test]
    fn every_example_renders_in_the_3d_view_at_every_preset() {
        for ex in examples() {
            let mut store = Store::in_memory();
            store.load_example(ex.load().unwrap());
            store.set_canvas_view(CanvasView::Physical);
            let mut h = harness(app_with(store));
            h.run_steps(2);
            for preset in VIEW_PRESET_ORDER {
                h.state_mut().store.set_camera3d(preset.camera());
                h.run_steps(2);
            }
            // A subnetwork tab is projected too.
            if let Some(g) = h.state().store.config().groups.iter().flatten().next() {
                let gid = g.id.clone();
                h.state_mut().store.open_group_tab(&gid);
                h.run_steps(2);
            }
        }
    }
}

mod formula_field {
    use super::*;
    use egui::accesskit::Role;
    use egui_kittest::kittest::{NodeT, Queryable};
    use openflume_core::schema::{BranchComponent, Param};

    /// A pipe whose length is `pipe('b1').diameter * 2` (a formula with one chip).
    fn store_with_formula() -> Store {
        let mut s = store();
        s.update_branch("b1", |b| {
            if let BranchComponent::Pipe { length, .. } = &mut b.component {
                *length = Param::Expr {
                    expr: "pipe('b1').diameter * 2".into(),
                };
            }
        });
        s.set_selection(Selection::Branch("b1".into()));
        s
    }

    fn length_expr(h: &Harness<'static, StudioApp>) -> String {
        match &h.state().store.config().branches[0].component {
            BranchComponent::Pipe {
                length: Param::Expr { expr },
                ..
            } => expr.clone(),
            other => panic!("length is not a formula any more: {other:?}"),
        }
    }

    #[test]
    fn backspace_after_a_reference_removes_the_whole_reference_atomically() {
        let mut h = harness(app_with(store_with_formula()));
        h.run_steps(4);
        let field = h
            .query_all_by_role(Role::TextInput)
            .find(|n| n.value().as_deref() == Some("pipe('b1').diameter * 2"))
            .expect("the length field shows the formula source");
        field.click();
        h.run_steps(3);
        // Caret after the reference: Home, then over `pipe('b1').diameter`.
        h.key_press(egui::Key::Home);
        h.run_steps(2);
        for _ in 0.."pipe('b1').diameter".len() {
            h.key_press(egui::Key::ArrowRight);
            h.run_steps(1);
        }
        h.key_press(egui::Key::Backspace);
        h.run_steps(3);
        let value = h
            .query_all_by_role(Role::TextInput)
            .find_map(|n| n.value().filter(|v| v.contains("* 2")))
            .expect("field still shown");
        assert_eq!(value, " * 2", "the whole reference went in one Backspace");
        // Nothing is committed until the field is left.
        assert_eq!(length_expr(&h), "pipe('b1').diameter * 2");
    }

    #[test]
    fn the_formula_browser_opens_with_its_tabs_and_inserts_a_reference() {
        let mut h = harness(app_with(store_with_formula()));
        h.run_steps(4);
        h.get_all_by_label("f(x)")
            .next()
            .expect("an f(x) button")
            .click();
        h.run_steps(4);
        h.get_by_label("Model values");
        h.get_by_label("Functions");
        // A property button of the one pipe inserts its complete reference.
        h.get_all_by_label_contains("diameter")
            .find(|n| n.accesskit_node().role() == Role::Button)
            .expect("a diameter value button")
            .click();
        h.run_steps(4);
        assert!(
            h.query_by_label("Model values").is_none(),
            "the browser closes after an insert"
        );
    }
}

mod save_embeds {
    use super::*;
    use openflume_core::schema::BranchComponent;

    fn referencing(key: &str) -> Store {
        let mut s = store();
        s.update_branch("b1", |b| {
            b.component = BranchComponent::UserComponent {
                component: key.into(),
                params: Some(Default::default()),
                area: None,
            };
        });
        s
    }

    #[test]
    fn save_embeds_a_referenced_library_component_into_the_file_only() {
        let platform = TestPlatform::default();
        let saved = platform.saved.clone();
        let mut app = StudioApp::with_store(Box::new(platform), referencing("example-resistance"));
        app.save();
        let saved = saved.borrow();
        assert_eq!(saved.len(), 1, "banner: {}", app.banner_len());
        assert!(saved[0].1.contains("componentLibrary"), "{}", saved[0].1);
        assert!(saved[0].1.contains("example-resistance"));
        // The open model is untouched (the save writes a clone) and the save
        // marks it clean once its answer lands (the next frame).
        assert!(app.store.config().component_library.is_none());
        drop(saved);
        app.poll_dialogs_for_tests();
        assert!(!app.store.dirty());
    }

    #[test]
    fn save_is_blocked_by_a_reference_that_is_neither_embedded_nor_in_the_library() {
        let platform = TestPlatform::default();
        let saved = platform.saved.clone();
        let mut app = StudioApp::with_store(Box::new(platform), referencing("nowhere"));
        app.save();
        assert!(saved.borrow().is_empty());
        assert_eq!(app.banner_len(), 1);
    }

    #[test]
    fn save_without_user_components_writes_the_canonical_text() {
        let platform = TestPlatform::default();
        let saved = platform.saved.clone();
        let mut app = StudioApp::with_store(Box::new(platform), store());
        app.save();
        assert_eq!(saved.borrow()[0].1, app.store.model_text());
    }
}

#[test]
fn an_unreadable_autosave_raises_a_banner_with_download_and_dismiss() {
    use egui_kittest::kittest::Queryable;
    use openflume_app::state::persistence::{KEY_CONFIG, MemoryStorage, Storage};
    let storage = MemoryStorage::default();
    storage.set(KEY_CONFIG, "{ not json").unwrap();
    let platform = TestPlatform::default();
    let saved = platform.saved.clone();
    let app = StudioApp::with_store(Box::new(platform), Store::boot(Box::new(storage)));
    let mut h = harness(app);
    h.run_steps(2);
    h.get_by_label("Download original autosave").click();
    h.run_steps(2);
    assert_eq!(
        saved.borrow().last().map(|(_, text)| text.as_str()),
        Some("{ not json"),
        "the download is the stored text, byte for byte"
    );
    h.get_by_label("Dismiss and resume autosave").click();
    h.run_steps(2);
    assert!(h.state().store.autosave_recovery().is_none());
    assert!(h.query_by_label("Download original autosave").is_none());
}

/// Counts `prewarm` calls; otherwise the inline solver.
struct CountingBackend(
    openflume_app::state::solver_runner::InlineBackend,
    std::rc::Rc<std::cell::Cell<u32>>,
);

impl openflume_app::state::solver_runner::SolveBackend for CountingBackend {
    fn spawn(&mut self, job: openflume_app::state::solve::RunJob) -> Result<(), String> {
        self.0.spawn(job)
    }
    fn poll(&mut self) -> Vec<openflume_app::state::solver_runner::JobEvent> {
        self.0.poll()
    }
    fn cancel(&mut self, job: u64) {
        self.0.cancel(job)
    }
    fn prewarm(&mut self) {
        self.1.set(self.1.get() + 1);
    }
}

struct PrewarmPlatform(TestPlatform, std::rc::Rc<std::cell::Cell<u32>>);

impl openflume_app::platform::Platform for PrewarmPlatform {
    fn storage(&self) -> Box<dyn openflume_app::state::persistence::Storage> {
        self.0.storage()
    }
    fn open_dialog(
        &self,
        request: openflume_app::platform::FileRequest,
        reply: openflume_app::platform::DialogReply,
    ) {
        self.0.open_dialog(request, reply)
    }
    fn startup_args(&self) -> openflume_app::platform::StartupArgs {
        self.0.startup_args()
    }
    fn solver_backend(
        &self,
        _wake: openflume_app::platform::Waker,
    ) -> Box<dyn openflume_app::state::solver_runner::SolveBackend> {
        Box::new(CountingBackend(Default::default(), self.1.clone()))
    }
}

#[test]
fn the_solver_backend_is_prewarmed_once_after_the_first_frame() {
    let count = std::rc::Rc::new(std::cell::Cell::new(0));
    let platform = PrewarmPlatform(TestPlatform::default(), count.clone());
    let mut h = harness(StudioApp::with_store(
        Box::new(platform),
        Store::in_memory(),
    ));
    h.run_steps(5);
    assert_eq!(count.get(), 1, "once, without a Run");
}

#[test]
fn the_about_box_credits_coolprop() {
    use egui_kittest::kittest::Queryable;
    let mut h = harness(app_with(Store::in_memory()));
    h.run_steps(2);
    h.get_by_label("About OpenFLUME").click();
    h.run_steps(2);
    for line in openflume_app::ui::dialogs::ABOUT_CREDITS {
        h.get_by_label(line);
    }
    assert!(
        openflume_app::ui::dialogs::ABOUT_CREDITS
            .iter()
            .any(|l| l.contains("CoolProp") && l.contains("Bell et al."))
    );
    h.get_by_label(&format!("OpenFLUME {}", env!("CARGO_PKG_VERSION")));
    h.get_by_label("Close").click();
    h.run_steps(2);
    assert!(
        h.query_by_label(&format!("OpenFLUME {}", env!("CARGO_PKG_VERSION")))
            .is_none()
    );
}

/// Setup → Fluids offers the property backend of a real fluid: the default
/// shows as "tabular (default)" with no `params.backend` in the model;
/// choosing HEOS persists `params.backend = "heos"`, choosing the default
/// again removes the key.
#[test]
fn the_real_fluid_card_selects_the_property_backend() {
    use egui_kittest::kittest::Queryable;
    let backend = |h: &Harness<'static, StudioApp>| {
        h.state()
            .store
            .config()
            .fluid
            .params
            .as_ref()
            .and_then(|p| p.get("backend"))
            .and_then(|v| v.as_text())
            .map(str::to_string)
    };
    let mut store = Store::in_memory();
    let ex = openflume_app::state::examples::example_by_slug(
        "extension-cryo-tank-vent-control-transient",
    )
    .unwrap();
    store.load_example(ex.load().unwrap());
    store.set_active_tab(AppTab::Config);
    store.set_settings_tab(SettingsTab::Fluids);
    let mut h = harness(app_with(store));
    h.run_steps(3);
    assert_eq!(backend(&h), None);
    h.get_by_value("tabular (default)").click();
    h.run_steps(2);
    h.get_by_label("heos (direct EOS)").click();
    h.run_steps(3);
    assert_eq!(backend(&h).as_deref(), Some("heos"));
    h.get_by_value("heos (direct EOS)").click();
    h.run_steps(2);
    h.get_by_label("tabular (default)").click();
    h.run_steps(3);
    assert_eq!(backend(&h), None);
}
