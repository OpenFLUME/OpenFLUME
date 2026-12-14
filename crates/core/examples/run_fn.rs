//! Solve a `.fn` model per its mode and print a short summary (development
//! aid: `cargo run --release -p openflume-core --example run_fn -- model.fn [endTime]`).
use openflume_core::schema::SolveMode;
use openflume_core::solver::{SteadyOptions, solve_steady};
use openflume_core::text::parse_text;
use openflume_core::transient::{TransientOptions, solve_transient};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let text = std::fs::read_to_string(&args[1]).expect("read");
    let mut cfg = parse_text(&text).config.expect("valid config");
    if let Some(e) = args.get(2) {
        cfg.settings.end_time = Some(e.parse().unwrap());
    }
    let t0 = std::time::Instant::now();
    match cfg.settings.mode {
        SolveMode::Steady => {
            let r = solve_steady(&cfg, SteadyOptions::default()).unwrap();
            println!(
                "converged={} iterations={} residual={:e}",
                r.converged, r.iterations, r.residual
            );
        }
        SolveMode::Transient => {
            let r = solve_transient(&cfg, TransientOptions::default()).unwrap();
            let first = r.branches.values().next().unwrap();
            println!(
                "{:?} {}",
                r.step_newton_iterations,
                first
                    .mdot
                    .iter()
                    .map(|x| format!("{x:.17}"))
                    .collect::<Vec<_>>()
                    .join(" ")
            );
        }
    }
    eprintln!("{:.1} ms", t0.elapsed().as_secs_f64() * 1e3);
}
