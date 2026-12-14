//! Per-step timing and exact-attribution counters of a transient solve
//! (`scripts/transient-perf-harness.ts`): the decode → validate → solve path
//! of the Python bridge, with the `openflume_core::perf` counters.
//!
//! ```text
//! cargo run -p openflume-validation --release --example transient_perf -- \
//!     <config.json|config.fn> [--end S] [--out result.json] [--quiet] [--set key=value …]
//! ```
//!
//! `--set` overrides one top-level `settings` field (repeatable; the value is
//! JSON when it parses, else a string).  Prints, per step: simulated time,
//! wall ms, Newton residual evaluations, Jacobian builds, dense solves,
//! custom-h evaluations, property calls and property wall.  `--out` writes
//! the full result for `compare_transient`.  Absolute wall times are machine
//! dependent; the per-step counts are the durable quantities.

use std::time::Instant;

use openflume_core::config::decode_network_config;
use openflume_core::fluid_assignment::network_uses_real_fluid;
use openflume_core::perf::{
    PerfOptions, PerfSnapshot, get_perf_snapshot, set_perf_enabled, set_perf_enabled_with,
};
use openflume_core::transient::{TransientOptions, solve_transient};
use serde_json::Value;

fn sum_calls(s: &PerfSnapshot) -> u64 {
    let c = &s.property_calls;
    c.state_ph
        + c.derivatives_ph
        + c.internal_energy_ph
        + c.get_sat_props
        + c.get_sat_derivs
        + c.pt_flash
        + c.reporting_ph
        + c.other
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(file) = args.first().filter(|a| !a.starts_with("--")) else {
        eprintln!(
            "usage: transient_perf <config.json> [--end s] [--out f] [--quiet] [--set k=v …]"
        );
        std::process::exit(2);
    };
    let opt = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let quiet = args.iter().any(|a| a == "--quiet");
    let t0 = Instant::now();
    let text = std::fs::read_to_string(file).unwrap_or_else(|e| {
        eprintln!("{file}: {e}");
        std::process::exit(2)
    });
    let mut raw: Value = serde_json::from_str(&text).unwrap_or_else(|e| {
        eprintln!("{file}: {e}");
        std::process::exit(2)
    });
    if let Some(end) = opt("--end").and_then(|e| e.parse::<f64>().ok()) {
        raw["settings"]["endTime"] = Value::from(end);
    }
    for (i, a) in args.iter().enumerate() {
        if a != "--set" {
            continue;
        }
        let kv = args.get(i + 1).cloned().unwrap_or_default();
        let Some((k, v)) = kv.split_once('=').filter(|(k, _)| !k.is_empty()) else {
            eprintln!("--set expects key=value, got \"{kv}\"");
            std::process::exit(2);
        };
        raw["settings"][k] =
            serde_json::from_str(v).unwrap_or_else(|_| Value::String(v.to_string()));
    }
    let config = decode_network_config(&raw).unwrap_or_else(|e| {
        eprintln!("decode: {e}");
        std::process::exit(2)
    });
    let t_decode = t0.elapsed();
    let errors = openflume_core::validate::validate_network(&config);
    let t_validate = t0.elapsed();
    if !errors.is_empty() {
        eprintln!("validation errors: {:?}", &errors[..errors.len().min(5)]);
    }
    let _ = network_uses_real_fluid(&config);
    let t_init = t0.elapsed();

    set_perf_enabled_with(
        true,
        PerfOptions {
            track_unique_keys: false,
        },
    );
    let prev = std::cell::RefCell::new(get_perf_snapshot());
    let prev_wall = std::cell::Cell::new(Instant::now());
    let prev_step = std::cell::Cell::new(0usize);
    if !quiet {
        println!("      t   wall_ms  resid  jac  solve  hEvals   h_ms     props  prop_ms  skip");
    }
    let solve_start = Instant::now();
    let result = solve_transient(
        &config,
        TransientOptions {
            progress_interval: Some(1),
            on_progress: Some(Box::new(|p| {
                let now = Instant::now();
                let s = get_perf_snapshot();
                if p.step > 0 && !quiet {
                    let pv = prev.borrow();
                    let n = (p.step - prev_step.get()) as f64;
                    println!(
                        "{:>7.2} {:>9.1} {:>7} {:>5} {:>6} {:>7} {:>9.1} {:>8} {:>9.1} {:>6}",
                        p.time,
                        now.duration_since(prev_wall.get()).as_secs_f64() * 1e3 / n,
                        (s.residual_calls - pv.residual_calls) as f64 / n,
                        (s.jacobian_builds.hybrid + s.jacobian_builds.fd
                            - pv.jacobian_builds.hybrid
                            - pv.jacobian_builds.fd) as f64
                            / n,
                        (s.dense_solve_calls - pv.dense_solve_calls) as f64 / n,
                        (s.custom_h_evals - pv.custom_h_evals) as f64 / n,
                        (s.custom_h_ms - pv.custom_h_ms) / n,
                        (sum_calls(&s) - sum_calls(&pv)) as f64 / n,
                        (s.property_ms - pv.property_ms) / n,
                        s.outer_iters_skipped - pv.outer_iters_skipped,
                    );
                }
                drop(prev.borrow());
                *prev.borrow_mut() = s;
                prev_wall.set(now);
                prev_step.set(p.step);
            })),
            ..Default::default()
        },
    )
    .unwrap_or_else(|e| {
        eprintln!("solve: {e}");
        std::process::exit(1)
    });
    let solve_end = Instant::now();
    let snap = get_perf_snapshot();
    set_perf_enabled(false);
    let summary = serde_json::json!({
        "file": file,
        "endTime": config.settings.end_time,
        "steps": result.times.len() - 1,
        "converged": result.converged,
        "settings": { "dt": config.settings.dt },
        "wallMs": {
            "readDecode": t_decode.as_millis(),
            "validate": (t_validate - t_decode).as_millis(),
            "initFluids": (t_init - t_validate).as_millis(),
            "solve": solve_end.duration_since(solve_start).as_millis(),
        },
        "totals": format!("{snap:?}"),
    });
    println!("{}", serde_json::to_string_pretty(&summary).unwrap());
    if let Some(out) = opt("--out") {
        std::fs::write(&out, serde_json::to_string(&result).unwrap())
            .unwrap_or_else(|e| eprintln!("{out}: {e}"));
    }
}
