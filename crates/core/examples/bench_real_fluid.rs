//! Throughput of `RealFluid::state_ph` (Nitrogen, 1 MPa) in the liquid,
//! two-phase and vapor regions — the hot path of the network solver — and
//! its scaling over threads sharing ONE instance.
//!
//! Run with `cargo run --release -p openflume-core --example bench_real_fluid`.
//! Counterpart of `scripts/rust-port/bench-real-fluid-state-ph.ts` (the same
//! sweeps through the TypeScript `RealFluid`).
//!
//! Each region sweeps 1000 enthalpies across a band.  "miss" uses a distinct
//! exact `h` for every call (every pass shifts the sweep by a few ulps), so
//! every call misses the (P, h) cache and pays the real work; "hit" repeats the
//! sweep, so every call is a cache hit.

use std::hint::black_box;
use std::sync::Arc;
use std::time::{Duration, Instant};

use openflume_core::fluids::{FluidModel, RealFluid, RealFluidApi};

fn bands(f: &RealFluid, p: f64) -> [(&'static str, f64, f64); 3] {
    let sat = f.saturation_properties(p).unwrap();
    let hfg = sat.hg - sat.hf;
    [
        (
            "liquid",
            f.enthalpy_pt(p, 70.0).unwrap(),
            f.enthalpy_pt(p, 100.0).unwrap(),
        ),
        ("two-phase", sat.hf + 0.05 * hfg, sat.hf + 0.95 * hfg),
        (
            "vapor",
            f.enthalpy_pt(p, 110.0).unwrap(),
            f.enthalpy_pt(p, 300.0).unwrap(),
        ),
    ]
}

fn sweep(f: &RealFluid, p: f64, h0: f64, h1: f64, shift: f64) {
    for i in 0..1000 {
        let h = h0 + (h1 - h0) * (i as f64 + 0.5) / 1000.0 + shift;
        black_box(f.state_ph(black_box(p), black_box(h)).unwrap());
    }
}

fn rate(budget: Duration, mut pass: impl FnMut(u64)) -> f64 {
    let start = Instant::now();
    let mut n = 0u64;
    while start.elapsed() < budget {
        pass(n);
        n += 1;
    }
    n as f64 * 1000.0 / start.elapsed().as_secs_f64()
}

fn main() {
    let p = 1.0e6;
    let f = RealFluid::new("Nitrogen").unwrap();
    println!("Nitrogen RealFluid::state_ph at p = 1 MPa (release build recommended)");
    for (name, h0, h1) in bands(&f, p) {
        // Warm up (saturation caches, superancillary inverse).
        sweep(&f, p, h0, h1, 0.0);
        let miss = rate(Duration::from_millis(1500), |k| {
            sweep(&f, p, h0, h1, (k + 1) as f64 * 1e-6)
        });
        sweep(&f, p, h0, h1, 0.0);
        let hit = rate(Duration::from_millis(500), |_| sweep(&f, p, h0, h1, 0.0));
        println!(
            "{name:>10}: miss {:>10.0} calls/s ({:.2} µs)   hit {:>11.0} calls/s ({:.3} µs)",
            miss,
            1e6 / miss,
            hit,
            1e6 / hit
        );
    }

    let shared = Arc::new(RealFluid::new("Nitrogen").unwrap());
    let (_, h0, h1) = bands(&shared, p)[2];
    sweep(&shared, p, h0, h1, 0.0);
    for (title, miss) in [("miss path", true), ("hit path", false)] {
        println!("\nthread scaling, one shared instance, {title} (vapor band), calls/s total:");
        thread_scaling(&shared, p, h0, h1, miss);
    }
}

fn thread_scaling(shared: &Arc<RealFluid>, p: f64, h0: f64, h1: f64, miss: bool) {
    for threads in [1usize, 2, 4, 8] {
        let t0 = Instant::now();
        let handles: Vec<_> = (0..threads)
            .map(|t| {
                let f = shared.clone();
                std::thread::spawn(move || {
                    let mut n = 0u64;
                    let start = Instant::now();
                    while start.elapsed() < Duration::from_millis(1000) {
                        // distinct keys per thread and per pass (miss), or the
                        // same keys everywhere (hit)
                        let shift = if miss {
                            ((t as f64) + 1.0) * 1e-3 + (n + 1) as f64 * 1e-6
                        } else {
                            0.0
                        };
                        sweep(&f, p, h0, h1, shift);
                        n += 1;
                    }
                    n * 1000
                })
            })
            .collect();
        let total: u64 = handles.into_iter().map(|h| h.join().unwrap()).sum();
        let dt = t0.elapsed().as_secs_f64();
        println!("  {threads} thread(s): {:>10.0} calls/s", total as f64 / dt);
    }
}
