//! Steady solve of a `.fn` model through the library API (user manual §5.5).
//!
//! `cargo run --release -p openflume-core --example library_steady -- [model.fn]`
//!
//! Without an argument it solves `examples/sanity-orifice-hand-calc.fn`, whose
//! closed-form answer is 0.6·1e-4·√(2·1000·1e5) ≈ 0.849 kg/s.
use openflume_core::solver::{SteadyOptions, solve_steady};
use openflume_core::text::parse_text;
use std::process::ExitCode;

fn main() -> ExitCode {
    let path = std::env::args().nth(1).unwrap_or_else(|| {
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../examples/sanity-orifice-hand-calc.fn"
        )
        .to_string()
    });
    let text = std::fs::read_to_string(&path).expect("model file is readable");

    // Syntax, structural decoding and semantic validation in one call.
    // `config` is `Some` only when `errors` is empty.
    let parsed = parse_text(&text);
    let Some(config) = parsed.config else {
        for e in &parsed.errors {
            match e.line {
                Some(line) => eprintln!("line {line}: {}", e.message),
                None => eprintln!("{}", e.message),
            }
        }
        return ExitCode::from(2);
    };

    let result = solve_steady(
        &config,
        SteadyOptions {
            on_progress: Some(Box::new(|p| {
                println!("iteration {}: residual = {:.3e}", p.iteration, p.residual)
            })),
            ..Default::default()
        },
    )
    .expect("the solver accepts a validated network");

    println!(
        "converged: {} in {} iterations",
        result.converged, result.iterations
    );
    for (id, b) in &result.branches {
        println!(
            "branch {id}: mdot = {:.6} kg/s, dP = {:.1} Pa",
            b.mdot, b.d_p
        );
    }
    if result.converged {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}
