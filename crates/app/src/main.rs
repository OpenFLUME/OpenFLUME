//! Native entry point: `cargo run -p openflume-app [-- --example <slug>]`.

#[cfg(not(target_arch = "wasm32"))]
fn main() -> eframe::Result {
    env_logger::init();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1360.0, 860.0]).with_min_inner_size([760.0, 520.0]).with_title("OpenFLUME"),
        ..Default::default()
    };
    eframe::run_native(
        "OpenFLUME",
        options,
        Box::new(|_cc| Ok(Box::new(openflume_app::ui::StudioApp::new(openflume_app::platform::current())))),
    )
}

#[cfg(target_arch = "wasm32")]
fn main() {
    // The web build is started from `lib.rs` (`start_web`) by `index.html`.
}
