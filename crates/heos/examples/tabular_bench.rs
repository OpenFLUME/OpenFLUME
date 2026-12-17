//! Cost of one (p, h) state with the reads OpenFLUME's real-fluid model
//! makes on it (T, ρ, cp, u, μ, k and, single-phase, the six (p, h)
//! partials of ρ, T and cp), HEOS against the tabular backend.
//!
//! ```text
//! cargo run --release -p openflume-heos --example tabular_bench [-- --build-all] [fluids…]
//! ```
//!
//! Per fluid, 2000 distinct states are drawn (fixed seed) over the
//! tabulated domain: 40 % liquid / compressed liquid, 40 % gas and
//! supercritical, 20 % two-phase.
//!
//! - *HEOS*: one `HeosState` reused for all states, as core's pool does.
//! - *tabular cold*: fresh tables, first pass — includes building every
//!   tile the states touch (these states are spread over the whole domain,
//!   so this is the worst case; a solve visits a narrow band).
//! - *tabular warm*: later passes, all tiles built.
//! - `--build-all`: also builds every tile of a fresh table set and reports
//!   the time and memory of the complete tables.

use openflume_heos::{
    Fluid, HeosError, HeosState, InputPair, Param, Phase, TabularConfig, TabularFluid, TabularState,
};
use std::hint::black_box;
use std::sync::Arc;
use std::time::{Duration, Instant};

const KEY_FLUIDS: &[&str] = &[
    "Nitrogen",
    "Water",
    "ParaHydrogen",
    "Hydrogen",
    "NitrousOxide",
    "CarbonDioxide",
    "Oxygen",
    "Helium",
    "Methane",
    "R21",
    "Ammonia",
    "Air",
];

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

fn states(f: &Arc<Fluid>, n: usize) -> Vec<(f64, f64)> {
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    let mut s = HeosState::new(f.clone());
    let (pt, pc, tc) = (f.p_triple().max(1e3), f.p_critical(), f.t_critical());
    // The tables stop at the EOS's stated p_max (HEOS extrapolates beyond).
    let p_hi = (50.0 * pc).min(f.p_max());
    let mut out = Vec::with_capacity(n);
    while out.len() < n {
        let kind = out.len() % 5;
        let r = match kind {
            // Two-phase.
            0 => {
                let p = pt * openflume_heos::math::pow(0.9 * pc / pt, rng.next());
                s.update(InputPair::PQ, p, 0.05 + 0.9 * rng.next())
                    .map(|_| p)
            }
            // Liquid / compressed liquid.
            1 | 2 => {
                let p = pt * openflume_heos::math::pow(p_hi / pt, rng.next());
                let t = f.t_triple() + (tc - f.t_triple()) * 0.95 * rng.next();
                s.update(InputPair::PT, p, t).map(|_| p)
            }
            // Gas and supercritical.
            _ => {
                let p = pt * openflume_heos::math::pow(p_hi / pt, rng.next());
                // The tables stop at the EOS's T_max (HEOS's flashes
                // extrapolate to 1.5·T_max).
                let t_hi = (3.6 * tc).min(0.999 * f.t_max());
                let t = 0.6 * tc + (t_hi - 0.6 * tc) * rng.next();
                s.update(InputPair::PT, p, t).map(|_| p)
            }
        };
        if let (Ok(p), Ok(h)) = (r, s.hmass()) {
            out.push((p, h));
        }
    }
    out
}

/// The state methods the bench uses (the `EosState` surface both types
/// share).
trait State {
    fn update(&mut self, pair: InputPair, v1: f64, v2: f64) -> Result<(), HeosError>;
    fn t(&self) -> f64;
    fn rhomass(&self) -> f64;
    fn phase(&self) -> Phase;
    fn cpmass(&mut self) -> Result<f64, HeosError>;
    fn umass(&mut self) -> Result<f64, HeosError>;
    fn viscosity(&mut self) -> Result<f64, HeosError>;
    fn conductivity(&mut self) -> Result<f64, HeosError>;
    fn first_partial_deriv(&mut self, of: Param, wrt: Param, c: Param) -> Result<f64, HeosError>;
}

macro_rules! state {
    ($t:ty) => {
        impl State for $t {
            fn update(&mut self, pair: InputPair, v1: f64, v2: f64) -> Result<(), HeosError> {
                <$t>::update(self, pair, v1, v2)
            }
            fn t(&self) -> f64 {
                <$t>::t(self)
            }
            fn rhomass(&self) -> f64 {
                <$t>::rhomass(self)
            }
            fn phase(&self) -> Phase {
                <$t>::phase(self)
            }
            fn cpmass(&mut self) -> Result<f64, HeosError> {
                <$t>::cpmass(self)
            }
            fn umass(&mut self) -> Result<f64, HeosError> {
                <$t>::umass(self)
            }
            fn viscosity(&mut self) -> Result<f64, HeosError> {
                <$t>::viscosity(self)
            }
            fn conductivity(&mut self) -> Result<f64, HeosError> {
                <$t>::conductivity(self)
            }
            fn first_partial_deriv(
                &mut self,
                of: Param,
                wrt: Param,
                c: Param,
            ) -> Result<f64, HeosError> {
                <$t>::first_partial_deriv(self, of, wrt, c)
            }
        }
    };
}
state!(HeosState);
state!(TabularState);

/// The reads of core's `state_ph` / `derivatives_ph` on a positioned state.
fn reads(s: &mut impl State) -> f64 {
    let mut acc = s.t() + s.rhomass();
    acc += s.cpmass().unwrap_or(0.0) + s.umass().unwrap_or(0.0);
    acc += s.viscosity().unwrap_or(0.0) + s.conductivity().unwrap_or(0.0);
    if s.phase() != Phase::TwoPhase {
        for (of, wrt, c) in [
            (Param::Dmass, Param::P, Param::Hmass),
            (Param::Dmass, Param::Hmass, Param::P),
            (Param::T, Param::P, Param::Hmass),
            (Param::T, Param::Hmass, Param::P),
            (Param::Cpmass, Param::P, Param::Hmass),
            (Param::Cpmass, Param::Hmass, Param::P),
        ] {
            acc += s.first_partial_deriv(of, wrt, c).unwrap_or(0.0);
        }
    }
    acc
}

/// Mean time per state of one pass, and the number of states that failed.
fn pass(s: &mut impl State, pts: &[(f64, f64)]) -> (Duration, usize) {
    let t0 = Instant::now();
    let mut fails = 0;
    for &(p, h) in pts {
        if s.update(InputPair::HmassP, black_box(h), black_box(p))
            .is_ok()
        {
            black_box(reads(s));
        } else {
            fails += 1;
        }
    }
    (t0.elapsed() / pts.len() as u32, fails)
}

fn warm(s: &mut impl State, pts: &[(f64, f64)]) -> Duration {
    let t0 = Instant::now();
    let mut n = 0;
    while t0.elapsed() < Duration::from_millis(600) {
        pass(s, pts);
        n += 1;
    }
    t0.elapsed() / (n * pts.len()) as u32
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let build_all = args.iter().any(|a| a == "--build-all");
    let names: Vec<&str> = {
        let v: Vec<&str> = args
            .iter()
            .filter(|a| !a.starts_with("--"))
            .map(|s| s.as_str())
            .collect();
        if v.is_empty() { KEY_FLUIDS.to_vec() } else { v }
    };
    println!(
        "per state: HmassP update + T, rho, cp, u, mu, k (+ 6 partials single-phase); release build recommended"
    );
    println!(
        "{:>13} {:>9} {:>9} {:>9} {:>8} {:>9} {:>10} {:>22}{}",
        "fluid",
        "HEOS µs",
        "cold µs",
        "warm µs",
        "speedup",
        "fallback",
        "tiles",
        "fallbacks by reason",
        if build_all {
            "   full build: s, MB, tiles"
        } else {
            ""
        }
    );
    for name in names {
        let f = Fluid::by_name(name).expect("fluid");
        let pts = states(&f, 2000);
        let mut h = HeosState::new(f.clone());
        pass(&mut h, &pts);
        let t_heos = warm(&mut h, &pts);
        let tab = Arc::new(TabularFluid::new(f.clone(), TabularConfig::default()).expect("tables"));
        let mut t = TabularState::new(tab.clone());
        let (t_cold, _) = pass(&mut t, &pts);
        tab.reset_counters();
        let t_warm = warm(&mut t, &pts);
        let st = tab.stats();
        let fb = st.fallback_total() as f64 / (st.fallback_total() + st.table_hits) as f64;
        let mut line = format!(
            "{name:>13} {:>9.2} {:>9.1} {:>9.3} {:>7.0}x {:>8.1}% {:>5}/{:<5} {:>22}",
            t_heos.as_secs_f64() * 1e6,
            t_cold.as_secs_f64() * 1e6,
            t_warm.as_secs_f64() * 1e6,
            t_heos.as_secs_f64() / t_warm.as_secs_f64(),
            100.0 * fb,
            st.tiles_built,
            st.tiles_total,
            format!("{:?}", st.fallbacks)
        );
        if build_all {
            let full = TabularFluid::new(f.clone(), TabularConfig::default()).expect("tables");
            let t0 = Instant::now();
            full.build_all();
            let s = full.stats();
            line += &format!(
                "   {:>6.1} {:>6.1} {:>5}",
                t0.elapsed().as_secs_f64(),
                s.bytes as f64 / 1e6,
                s.tiles_built
            );
        }
        println!("{line}");
    }
}
