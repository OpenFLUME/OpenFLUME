//! Entry point.
//!
//! * native: `cargo run -p openflume-app [-- --example <slug>]`; `-- --specimen`
//!   opens the design-system specimen instead of the editor
//! * web: `trunk serve` / `trunk build --release` in `crates/app` (the same
//!   `StudioApp` on a `<canvas>`, persistence in `localStorage`, `#example=<slug>`).
//!
//! A path argument (`openflume-app model.fn`) opens that model; the Windows
//! and Linux installers register it for `.fn` files.  On macOS the Finder
//! sends an Apple Event instead, which `openflume_macos_open` receives once
//! installed before the event loop starts.  Release builds on
//! Windows are GUI programs, so no console window opens beside the editor;
//! with no console attached, writes to stdout and stderr (the logger, the
//! font report) are discarded by std rather than failing.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(not(target_arch = "wasm32"))]
fn main() -> eframe::Result {
    env_logger::init();
    // The platform's UI font (read and rebuilt once, before the window).
    openflume_app::ui::fonts::use_system_fonts();
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([1360.0, 860.0])
        .with_min_inner_size([760.0, 520.0])
        .with_title("OpenFLUME");
    // Also the macOS Dock icon: eframe sets the application icon from it.
    if let Some(icon) = openflume_app::platform::window_icon() {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }
    // glow (OpenGL); eframe defaults to wgpu.
    let options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Glow,
        // Before the application finishes launching, when macOS hands over
        // the files it was opened with.
        event_loop_builder: Some(Box::new(|_| openflume_macos_open::install())),
        ..Default::default()
    };
    if std::env::args().any(|a| a == "--specimen") {
        return eframe::run_native(
            "OpenFLUME design system",
            options,
            Box::new(|_cc| Ok(Box::<openflume_app::ui::specimen::SpecimenApp>::default())),
        );
    }
    eframe::run_native(
        "OpenFLUME",
        options,
        Box::new(|_cc| {
            Ok(Box::new(openflume_app::ui::StudioApp::new(
                openflume_app::platform::current(),
            )))
        }),
    )
}

#[cfg(target_arch = "wasm32")]
fn main() {
    use eframe::wasm_bindgen::JsCast as _;

    eframe::WebLogger::init(log::LevelFilter::Info).ok();
    // glow (WebGL); eframe defaults to wgpu.
    let web_options = eframe::WebOptions {
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    wasm_bindgen_futures::spawn_local(async {
        let document = web_sys::window()
            .expect("no window")
            .document()
            .expect("no document");
        let canvas = document
            .get_element_by_id("openflume_canvas")
            .expect("index.html must contain <canvas id=\"openflume_canvas\">")
            .dyn_into::<web_sys::HtmlCanvasElement>()
            .expect("#openflume_canvas is not a canvas");
        let started = eframe::WebRunner::new()
            .start(
                canvas,
                web_options,
                Box::new(|_cc| {
                    Ok(Box::new(openflume_app::ui::StudioApp::new(
                        openflume_app::platform::current(),
                    )))
                }),
            )
            .await;
        if let Err(e) = started {
            log::error!("failed to start OpenFLUME: {e:?}");
        }
    });
}
