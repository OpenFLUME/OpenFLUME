//! Developer aid: the frames of the demo animation (`docs/public/demo.*`).
//! `tools/render-demo.py` runs it and encodes the video; by hand:
//! `OPENFLUME_DEMO_FRAMES=/abs/dir cargo test -p openflume-app --test demo_animation`
//! (a no-op without the variable, so CI never needs a GPU adapter).
//!
//! The window is 1440 × 900 points at 2×. Each frame is `frame-NNNN.png`;
//! `cursor.txt` holds one line per frame, `x y pressed` in points, where the
//! encoder draws the pointer (kittest renders none).
mod common;

use common::*;
use egui::{Pos2, pos2};
use egui_kittest::kittest::Queryable;
use openflume_app::state::channels::ChannelField;
use openflume_app::state::examples::example_by_slug;
use openflume_app::state::solve::SolveOutput;
use openflume_app::state::store::Store;
use openflume_app::ui::StudioApp;
use std::io::Write;
use std::path::PathBuf;

type H = egui_kittest::Harness<'static, StudioApp>;

struct Film {
    h: H,
    dir: PathBuf,
    n: usize,
    cursor: Pos2,
    log: std::fs::File,
}

impl Film {
    fn frame(&mut self, pressed: bool) {
        self.h.run_steps(2);
        self.n += 1;
        self.h
            .render()
            .expect("render")
            .save(self.dir.join(format!("frame-{:04}.png", self.n)))
            .unwrap();
        writeln!(
            self.log,
            "{:.1} {:.1} {}",
            self.cursor.x, self.cursor.y, pressed as u8
        )
        .unwrap();
    }

    fn hold(&mut self, frames: usize) {
        for _ in 0..frames {
            self.frame(false);
        }
    }

    /// Glide the pointer to `to` over `frames` frames (eased), hovering as it goes.
    fn glide(&mut self, to: Pos2, frames: usize) {
        let from = self.cursor;
        for k in 1..=frames {
            let t = k as f32 / frames as f32;
            let e = t * t * (3.0 - 2.0 * t);
            self.cursor = from + (to - from) * e;
            self.h.hover_at(self.cursor);
            self.frame(false);
        }
    }
}

/// AccessKit rects are in physical pixels; egui events take points.
fn points(r: egui::Rect) -> egui::Rect {
    egui::Rect::from_min_max(
        (r.min.to_vec2() / PPP).to_pos2(),
        (r.max.to_vec2() / PPP).to_pos2(),
    )
}

const PPP: f32 = 2.0;

#[test]
fn render_demo_frames() {
    let Some(dir) = std::env::var_os("OPENFLUME_DEMO_FRAMES") else {
        return;
    };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    for e in std::fs::read_dir(&dir).unwrap().flatten() {
        let p = e.path();
        if p.extension().is_some_and(|x| x == "png") {
            std::fs::remove_file(p).unwrap();
        }
    }

    let mut store = Store::in_memory();
    store.load_example(
        example_by_slug("cryogenic-line-cooldown")
            .unwrap()
            .load()
            .unwrap(),
    );
    let app = StudioApp::with_store(Box::new(TestPlatform::default()), store);
    let mut h = egui_kittest::Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .with_pixels_per_point(PPP)
        .build_state(
            |ctx, app: &mut StudioApp| {
                let mut frame = eframe::Frame::_new_kittest();
                eframe::App::update(app, ctx, &mut frame);
            },
            app,
        );
    h.run_steps(4);
    let mut film = Film {
        h,
        dir: dir.clone(),
        n: 0,
        cursor: pos2(760.0, 560.0),
        log: std::fs::File::create(dir.join("cursor.txt")).unwrap(),
    };

    // The example as it opens, then the pointer moves to Run and clicks.
    film.hold(10);
    let run = points(film.h.get_by_label("Run").rect()).center();
    film.glide(run, 14);
    film.hold(3);
    for pressed in [true, false] {
        film.h.event(egui::Event::PointerButton {
            pos: run,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        film.h.run_steps(1);
    }
    film.h.run_steps(4);
    film.frame(true);
    assert!(
        film.h.state().store.results().result.is_some(),
        "the example solved"
    );
    film.h
        .state_mut()
        .store
        .choose_color_by(Some(ChannelField::Temperature));
    film.h.state_mut().store.set_time_index(Some(0));
    film.hold(8);

    // Scrub the time slider from t = 0 to the end: the quench front moves
    // down the line on the canvas and the plot cursor follows.
    let last = film
        .h
        .state()
        .store
        .results()
        .result
        .as_deref()
        .and_then(|r| match r {
            SolveOutput::Transient(t) => Some(t.times.len() - 1),
            SolveOutput::Steady(_) => None,
        })
        .expect("a transient result");
    let slider = points(film.h.get_by_label("Time index").rect());
    let x_at = |i: usize| slider.left() + 8.0 + (slider.width() - 16.0) * i as f32 / last as f32;
    film.glide(pos2(x_at(0), slider.center().y), 12);
    for i in 0..=last {
        film.h.state_mut().store.set_time_index(Some(i));
        film.cursor = pos2(x_at(i), slider.center().y);
        film.h.hover_at(film.cursor);
        film.frame(true);
    }
    film.hold(4);

    // Hover the plot: the readout names each series at that time.
    let plot = {
        let r = film.h.state().store.results();
        let id = r.active_plot_id.clone().expect("a plot");
        film.h
            .state()
            .results_ui_for_tests()
            .chart_state(&id)
            .expect("chart state")
            .plot_rects()[0]
    };
    film.glide(plot.lerp_inside(egui::vec2(0.30, 0.45)), 14);
    film.glide(plot.lerp_inside(egui::vec2(0.52, 0.45)), 16);
    film.hold(16);
}
