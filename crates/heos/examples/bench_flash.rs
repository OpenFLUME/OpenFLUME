//! Throughput of Nitrogen (h, p) flashes in the liquid, vapor and two-phase
//! regions — the hot path of OpenFLUME's real-fluid network solver.
//!
//! Run with `cargo run --release -p openflume-heos --example bench_flash`.
//! Each region sweeps 1000 enthalpies across a band at 1 MPa (no two
//! consecutive flashes are identical, so no cached result is reused); one
//! state is reused for all flashes, as in the solver.

use openflume_heos::{HeosState, InputPair};
use std::hint::black_box;
use std::time::{Duration, Instant};

fn main() {
    let p = 1.0e6;
    let mut s = HeosState::by_name("Nitrogen").expect("Nitrogen");
    let mut h_at = |pair: InputPair, v1: f64, v2: f64| {
        s.update(pair, v1, v2).expect("reference state");
        s.hmass().expect("h")
    };
    // Region bounds at 1 MPa (Tsat ≈ 103.75 K).
    let h_liq = (h_at(InputPair::PT, p, 70.0), h_at(InputPair::PT, p, 100.0));
    let h_2ph = (h_at(InputPair::PQ, p, 0.05), h_at(InputPair::PQ, p, 0.95));
    let h_vap = (h_at(InputPair::PT, p, 110.0), h_at(InputPair::PT, p, 300.0));

    println!("Nitrogen HmassP flashes at p = 1 MPa (release build recommended)");
    for (name, (h0, h1)) in [("liquid", h_liq), ("vapor", h_vap), ("two-phase", h_2ph)] {
        let hs: Vec<f64> = (0..1000)
            .map(|i| h0 + (h1 - h0) * (i as f64 + 0.5) / 1000.0)
            .collect();
        let mut s = HeosState::by_name("Nitrogen").expect("Nitrogen");
        // Warm up (superancillary inverse, caches).
        for &h in &hs {
            s.update(InputPair::HmassP, h, p).expect("flash");
        }
        let mut n = 0u64;
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(1500) {
            for &h in &hs {
                s.update(InputPair::HmassP, black_box(h), black_box(p))
                    .expect("flash");
                black_box(s.t());
            }
            n += hs.len() as u64;
        }
        let dt = start.elapsed().as_secs_f64();
        println!(
            "{name:>10}: {:>10.0} flashes/s ({:.2} µs/flash)",
            n as f64 / dt,
            1e6 * dt / n as f64
        );
    }
}
