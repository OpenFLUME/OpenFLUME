//! Transient solve with progress reporting and cooperative cancellation
//! (user manual §5.5).
//!
//! `cargo run --release -p openflume-core --example library_transient -- [model.fn]`
//!
//! Without an argument it solves `examples/tank-blowdown.fn` twice: to
//! completion, then cancelled half way through.
use openflume_core::solver::CancelToken;
use openflume_core::text::parse_text;
use openflume_core::transient::{TransientOptions, solve_transient};
use std::process::ExitCode;

fn main() -> ExitCode {
    let path = std::env::args().nth(1).unwrap_or_else(|| {
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../examples/tank-blowdown.fn"
        )
        .to_string()
    });
    let text = std::fs::read_to_string(&path).expect("model file is readable");
    let Some(config) = parse_text(&text).config else {
        eprintln!("{path} is not a valid model");
        return ExitCode::from(2);
    };

    let full = solve_transient(
        &config,
        TransientOptions {
            on_progress: Some(Box::new(|p| {
                println!("t = {:.3} / {} s (step {})", p.time, p.end_time, p.step)
            })),
            ..Default::default()
        },
    )
    .expect("the solver accepts a validated network");
    println!(
        "converged: {}, recorded steps: {}",
        full.converged,
        full.times.len()
    );
    if let Some(tank) = full.nodes.get("tank") {
        println!("tank pressure at the end: {:?} Pa", tank.pressure.last());
    }

    // Cooperative cancellation: the token is checked once per Newton iteration
    // and per time step. It can be tripped from any thread; here the progress
    // callback does it. The result keeps the trajectory recorded so far and is
    // flagged `aborted`, so a caller can tell a partial run from a finished one.
    let cancel = CancelToken::new();
    let trip = cancel.clone();
    let half = config.settings.end_time.unwrap_or(1.0) / 2.0;
    let partial = solve_transient(
        &config,
        TransientOptions {
            on_progress: Some(Box::new(move |p| {
                if p.time >= half {
                    trip.cancel();
                }
            })),
            cancel: Some(cancel),
            ..Default::default()
        },
    )
    .expect("the solver accepts a validated network");
    println!(
        "cancelled run: aborted = {:?}, last time = {:?} s",
        partial.aborted,
        partial.times.last()
    );

    if full.converged {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}
