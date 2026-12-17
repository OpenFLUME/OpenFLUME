//! File dialogs are asynchronous: the shell asks the platform for one and
//! keeps drawing until the answer arrives.  Driven through `egui_kittest`
//! with a platform that holds every request until the test answers it, a
//! few frames later, as a native dialog or a browser picker would.
mod common;

use std::cell::RefCell;
use std::rc::Rc;

use common::*;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use openflume_app::platform::{DialogReply, FileReply, FileRequest, OpenedFile, Platform};
use openflume_app::state::examples::example_by_slug;
use openflume_app::state::persistence::Storage;
use openflume_app::state::store::Store;
use openflume_app::ui::StudioApp;

type Pending = Rc<RefCell<Vec<(FileRequest, DialogReply)>>>;

/// A platform whose dialogs stay open until the test answers them.
#[derive(Default)]
struct SlowPlatform {
    inner: TestPlatform,
    pending: Pending,
}

impl Platform for SlowPlatform {
    fn storage(&self) -> Box<dyn Storage> {
        self.inner.storage()
    }
    fn open_dialog(&self, request: FileRequest, reply: DialogReply) {
        self.pending.borrow_mut().push((request, reply));
    }
    fn startup_args(&self) -> openflume_app::platform::StartupArgs {
        Default::default()
    }
}

type H = Harness<'static, StudioApp>;

fn harness(store: Store) -> (H, Pending) {
    let platform = SlowPlatform::default();
    let pending = platform.pending.clone();
    let app = StudioApp::with_store(Box::new(platform), store);
    let mut h = Harness::builder()
        .with_size(egui::vec2(1360.0, 860.0))
        .with_step_dt(1.0 / 60.0)
        .with_max_steps(120)
        .build_state(
            |ctx, app: &mut StudioApp| {
                let mut frame = eframe::Frame::_new_kittest();
                eframe::App::update(app, ctx, &mut frame);
            },
            app,
        );
    h.run_steps(3);
    (h, pending)
}

/// Answer the oldest open dialog.
fn answer(pending: &Pending, reply: FileReply) -> FileRequest {
    let (request, slot) = pending.borrow_mut().remove(0);
    slot.send(reply);
    request
}

fn example_file(slug: &str) -> OpenedFile {
    let cfg = example_by_slug(slug).unwrap().load().unwrap();
    OpenedFile {
        name: format!("{slug}.fn"),
        text: openflume_core::text::serialize_text(&cfg),
    }
}

#[test]
fn the_ui_keeps_drawing_while_the_open_dialog_is_up_and_the_file_lands_after_it() {
    let (mut h, pending) = harness(Store::in_memory());
    h.get_by_label("Load").click();
    h.step();
    assert_eq!(pending.borrow().len(), 1);
    assert_eq!(pending.borrow()[0].0, FileRequest::OpenModel);
    assert!(h.state().dialog_open());

    // Frames go on while the dialog is open: the UI responds (the command
    // palette opens and closes) and nothing is loaded yet.
    let frames = h.state().frames;
    h.get_by_label("Commands").click();
    h.run_steps(5);
    assert!(h.state().frames >= frames + 5);
    assert!(h.state().store.view.show_command_palette);
    h.state_mut().store.set_show_command_palette(false);
    h.run_steps(2);
    assert!(h.state().store.config().nodes.is_empty());

    // The user picks a file: it lands on the next frame.
    let file = example_file("three-pipe-junction");
    let name = example_by_slug("three-pipe-junction")
        .unwrap()
        .load()
        .unwrap()
        .meta
        .name;
    answer(&pending, FileReply::Opened(Ok(file)));
    assert!(h.state().store.config().nodes.is_empty(), "not inside send");
    h.step();
    assert_eq!(h.state().store.config().meta.name, name);
    assert!(!h.state().dialog_open());
    assert_eq!(h.state().banner_len(), 0);
}

#[test]
fn only_one_dialog_is_open_at_a_time() {
    let (mut h, pending) = harness(Store::in_memory());
    h.get_by_label("Load").click();
    h.step();
    h.get_by_label("Load").click();
    h.step();
    h.get_by_label("Save").click();
    h.step();
    h.state_mut().save();
    h.run_steps(2);
    assert_eq!(pending.borrow().len(), 1, "the later requests are dropped");

    answer(&pending, FileReply::Cancelled);
    h.step();
    h.get_by_label("Save").click();
    h.step();
    assert_eq!(
        pending.borrow().len(),
        1,
        "a new dialog once the first closed"
    );
    assert!(matches!(
        pending.borrow()[0].0,
        FileRequest::Save { ext: "fn", .. }
    ));
}

#[test]
fn cancel_changes_nothing_and_frees_the_dialog() {
    let mut store = Store::in_memory();
    store.load_example(
        example_by_slug("three-pipe-junction")
            .unwrap()
            .load()
            .unwrap(),
    );
    let (mut h, pending) = harness(store);
    let before = h.state().store.config().clone();
    h.get_by_label("Load").click();
    h.step();
    answer(&pending, FileReply::Cancelled);
    h.run_steps(2);
    assert_eq!(*h.state().store.config(), before);
    assert_eq!(h.state().banner_len(), 0);
    assert_eq!(h.state().confirm_title(), None);
    assert!(!h.state().dialog_open());

    // A platform that drops the reply unanswered is a Cancel too.
    h.get_by_label("Load").click();
    h.step();
    drop(pending.borrow_mut().remove(0));
    h.run_steps(2);
    assert!(!h.state().dialog_open());
    assert_eq!(*h.state().store.config(), before);
}

#[test]
fn save_marks_the_model_clean_when_its_answer_lands() {
    let (mut h, pending) = harness(Store::in_memory());
    h.state_mut().store.update_meta_name("Renamed");
    assert!(h.state().store.dirty());
    h.get_by_label("Save").click();
    h.run_steps(3);
    assert!(
        h.state().store.dirty(),
        "still dirty while the dialog is open"
    );
    let FileRequest::Save {
        suggested_name,
        contents,
        ..
    } = answer(&pending, FileReply::Saved(Ok("/tmp/renamed.fn".into())))
    else {
        panic!("a save dialog");
    };
    assert!(suggested_name.ends_with(".fn"), "{suggested_name}");
    assert_eq!(contents, h.state().store.model_text());
    h.step();
    assert!(!h.state().store.dirty());

    // An edit made while the dialog was open stays unsaved.
    h.get_by_label("Save").click();
    h.step();
    h.state_mut().store.update_meta_name("Edited meanwhile");
    answer(&pending, FileReply::Saved(Ok("/tmp/renamed.fn".into())));
    h.step();
    assert!(h.state().store.dirty());
}

#[test]
fn a_failed_save_or_read_says_so_in_the_banner() {
    let (mut h, pending) = harness(Store::in_memory());
    h.get_by_label("Save").click();
    h.step();
    answer(
        &pending,
        FileReply::Saved(Err("cannot write /x: denied".into())),
    );
    h.step();
    assert_eq!(h.state().banner_len(), 1);
    h.get_by_label("Load").click();
    h.step();
    answer(
        &pending,
        FileReply::Opened(Err("cannot read /y: gone".into())),
    );
    h.step();
    assert_eq!(h.state().banner_len(), 2);
    h.run_steps(2);
    let name = openflume_app::state::ids::model_file_name(&h.state().store.config().meta.name);
    h.get_by_label_contains(&format!("Failed to save {name}: cannot write /x: denied"));
    h.get_by_label_contains("Failed to load file: cannot read /y: gone");
}

#[test]
fn the_runs_sidecar_is_asked_for_after_the_model_is_saved() {
    let mut store = Store::in_memory();
    store.load_example(
        example_by_slug("three-pipe-junction")
            .unwrap()
            .load()
            .unwrap(),
    );
    let (mut h, pending) = harness(store);
    h.state_mut().set_run_for_tests(true);
    h.run_steps(3);
    assert_eq!(h.state().store.results().run_history.len(), 1);
    h.get_by_label("Save").click();
    h.step();
    assert_eq!(pending.borrow().len(), 1, "the model first");
    answer(&pending, FileReply::Saved(Ok("/tmp/model.fn".into())));
    h.step();
    let next = &pending.borrow()[0].0;
    assert!(
        matches!(next, FileRequest::Save { suggested_name, ext: "json", .. } if suggested_name.ends_with(".runs.json")),
        "{next:?}"
    );
}

#[test]
fn an_answer_wakes_the_ui() {
    let ctx = egui::Context::default();
    let (reply, rx) = DialogReply::channel(Some(ctx.clone()));
    // From another thread, as the native dialogs answer.
    std::thread::spawn(move || reply.send(FileReply::Cancelled))
        .join()
        .unwrap();
    assert_eq!(rx.try_recv(), Ok(FileReply::Cancelled));
    assert!(ctx.has_requested_repaint());
}

/// A platform whose every write fails, with the reason and path a native
/// write gives.
#[derive(Default)]
struct ReadOnlyPlatform {
    inner: TestPlatform,
}

impl Platform for ReadOnlyPlatform {
    fn storage(&self) -> Box<dyn Storage> {
        self.inner.storage()
    }
    fn open_dialog(&self, request: FileRequest, reply: DialogReply) {
        match request {
            FileRequest::Save { suggested_name, .. } => reply.send(FileReply::Saved(Err(format!(
                "cannot write /read-only/{suggested_name}: Permission denied (os error 13)"
            )))),
            _ => reply.send(FileReply::Cancelled),
        }
    }
    fn startup_args(&self) -> openflume_app::platform::StartupArgs {
        Default::default()
    }
}

/// The banner reads "Failed to save <file ending in name_suffix>: cannot
/// write /read-only/<file>: …".
fn last_banner_says(h: &H, name_suffix: &str) {
    let says = |text: &str| h.query_all_by_label_contains(text).count() > 0;
    assert!(says("Failed to save "));
    assert!(
        says(&format!("{name_suffix}: cannot write /read-only/")),
        "a banner for {name_suffix}"
    );
}

/// Every export and save reports a failed write the same way: "Failed to
/// save <file>: <reason with the path>", in the banner.
#[test]
fn every_failed_write_is_reported_with_the_file_and_the_reason() {
    use openflume_app::state::workspace::AppTab;
    let mut store = Store::in_memory();
    store.load_example(example_by_slug("tank-blowdown").unwrap().load().unwrap());
    let app = StudioApp::with_store(Box::new(ReadOnlyPlatform::default()), store);
    let mut h = Harness::builder()
        .with_size(egui::vec2(1360.0, 860.0))
        .with_step_dt(1.0 / 60.0)
        .with_max_steps(120)
        .build_state(
            |ctx, app: &mut StudioApp| {
                let mut frame = eframe::Frame::_new_kittest();
                eframe::App::update(app, ctx, &mut frame);
            },
            app,
        );
    h.run_steps(3);
    let mut banners = 0;
    let mut expect = |h: &mut H, what: &str| {
        h.run_steps(3);
        banners += 1;
        assert_eq!(h.state().banner_len(), banners, "{what}");
        last_banner_says(h, what);
    };

    // The model.
    h.get_by_label("Save").click();
    let model = openflume_app::state::ids::model_file_name(&h.state().store.config().meta.name);
    expect(&mut h, &model);

    // A Model table's CSV (it used to fail silently).
    h.state_mut().request_model_view_for_tests(false);
    h.run_steps(3);
    h.get_all_by_label("CSV").next().expect("a table").click();
    expect(&mut h, "-nodes.csv");
    h.get_by_label("Close Model table").click();
    h.run_steps(2);

    // A chart export from the Results tab.
    h.get_by_label("Run").click();
    h.run_steps(4);
    h.state_mut().store.set_active_tab(AppTab::Results);
    h.state_mut().seed_plot_for_tests();
    h.run_steps(6);
    h.get_by_label("More").click();
    h.run_steps(3);
    h.get_by_label("CSV").click();
    expect(&mut h, ".csv");
}

/// The runs sidecar that follows a model save reports its own failure.
#[test]
fn a_failed_runs_sidecar_names_the_sidecar() {
    let mut store = Store::in_memory();
    store.load_example(
        example_by_slug("three-pipe-junction")
            .unwrap()
            .load()
            .unwrap(),
    );
    let (mut h, pending) = harness(store);
    h.state_mut().set_run_for_tests(true);
    h.run_steps(3);
    h.get_by_label("Save").click();
    h.step();
    answer(&pending, FileReply::Saved(Ok("/tmp/model.fn".into())));
    h.step();
    let FileRequest::Save { suggested_name, .. } = answer(
        &pending,
        FileReply::Saved(Err(
            "cannot write /ro/x.runs.json: Read-only file system".into()
        )),
    ) else {
        panic!("the sidecar");
    };
    h.run_steps(2);
    let text = format!(
        "Failed to save {suggested_name}: cannot write /ro/x.runs.json: Read-only file system"
    );
    assert!(h.query_all_by_label_contains(&text).count() > 0, "{text}");
}
