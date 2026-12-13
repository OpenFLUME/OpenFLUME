//! Exact limit-cycle detection for the transient outer (Picard) loop of the
//! state-step attempt (`solver::step`).
//!
//! Why: near a discontinuous closure (e.g. a custom h correlation that
//! switches branch at a saturation test) the outer coupling iteration of a
//! transient real-fluid step can settle into a PERIODIC orbit: every inner
//! Newton meets the certifying bar, but the state moves by more than the
//! settle tolerance each outer, so neither the convergence test nor the
//! above-bar residual-trend detector ever fires, and the step grinds to
//! maxOuter (1000). Measured on a 7 m LN2 chilldown line: a bit-exact
//! period-4 orbit established by outer ~139, after which the remaining ~860
//! outers recompute the same four iterates (~14 ms each) every step.
//!
//! The outer iteration is a DETERMINISTIC map of the state it carries from one
//! outer to the next (the iterate X, the published StepState, the
//! under-relaxed conductor h map, the trust-region radius, the round-off
//! floor, ...; every property evaluation is a pure function of its inputs —
//! the property value caches are bit-exact). So once that carried state is
//! BIT-IDENTICAL to the state at the end of an earlier outer, every later
//! outer replays the recorded ones exactly. The caller can then account for
//! the replay arithmetically (iteration counters, sticky residual
//! bookkeeping) and stop — the returned state and every reported number are
//! bit-identical to running the loop to maxOuter. This is a speed-only change:
//! no tolerance or iteration cap moves, and nothing is approximated (an orbit
//! that is merely CLOSE to periodic is never matched).

use std::cell::Cell;
use std::collections::HashMap;

/// Bit-exact image of the state one outer iteration hands to the next.
#[derive(Clone, Debug)]
pub struct OuterSnapshot {
    pub nums: Vec<f64>,
    pub strs: Vec<String>,
    pub hash: u32,
}

/// A map value an [`OuterSnapshotBuilder::map`] entry can carry (the TS
/// `number | string | undefined | Record<string, number>`).
#[derive(Clone, Copy, Debug)]
pub enum OuterValue<'a> {
    Num(f64),
    Str(&'a str),
    Undefined,
    /// A plain record of numbers, in key order.
    Record(&'a [(&'a str, f64)]),
}

/// Incrementally assembles an [`OuterSnapshot`]. Map keys and string values
/// go in `strs` (so key ORDER and identity are part of the image), numbers
/// in `nums`; container sizes and presence markers are recorded too, so two
/// differently shaped states can never compare equal.
#[derive(Clone, Debug, Default)]
pub struct OuterSnapshotBuilder {
    nums: Vec<f64>,
    strs: Vec<String>,
}

impl OuterSnapshotBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn num(&mut self, v: f64) -> &mut Self {
        self.nums.push(v);
        self
    }

    pub fn array(&mut self, vs: &[f64]) -> &mut Self {
        self.nums.push(vs.len() as f64);
        self.nums.extend_from_slice(vs);
        self
    }

    /// An ordered map of numbers / strings / undefined / records of numbers;
    /// `None` is an absent map.
    pub fn map(&mut self, tag: &str, m: Option<&[(&str, OuterValue<'_>)]>) -> &mut Self {
        let Some(m) = m else {
            self.strs.push(format!("{tag}:absent"));
            return self;
        };
        self.strs.push(format!("{tag}:{}", m.len()));
        for (k, v) in m {
            self.strs.push((*k).to_string());
            match v {
                OuterValue::Num(x) => {
                    self.strs.push("n".to_string());
                    self.nums.push(*x);
                }
                OuterValue::Str(s) => {
                    self.strs.push("s".to_string());
                    self.strs.push((*s).to_string());
                }
                OuterValue::Undefined => self.strs.push("u".to_string()),
                OuterValue::Record(rec) => {
                    self.strs.push("r".to_string());
                    for (rk, rv) in *rec {
                        self.strs.push((*rk).to_string());
                        self.nums.push(*rv);
                    }
                }
            }
        }
        self
    }

    pub fn build(&self) -> OuterSnapshot {
        const PRIME: u32 = 16777619;
        let mut h: u32 = 2166136261; // FNV-1a over the IEEE bits and the strings
        for v in &self.nums {
            // The TS hashes the Float64Array through a little-endian Uint32Array
            // view: low word first, then high word.
            let bits = v.to_bits();
            for w in [bits as u32, (bits >> 32) as u32] {
                h ^= w;
                h = h.wrapping_mul(PRIME);
            }
        }
        for s in &self.strs {
            // charCodeAt: UTF-16 code units.
            for u in s.encode_utf16() {
                h ^= u32::from(u);
                h = h.wrapping_mul(PRIME);
            }
            h ^= 0xff;
            h = h.wrapping_mul(PRIME);
        }
        OuterSnapshot {
            nums: self.nums.clone(),
            strs: self.strs.clone(),
            hash: h,
        }
    }
}

/// Bit-for-bit equality (NaN payloads and the sign of zero included).
pub fn snapshots_equal(a: &OuterSnapshot, b: &OuterSnapshot) -> bool {
    if a.hash != b.hash {
        return false;
    }
    if a.nums.len() != b.nums.len() || a.strs.len() != b.strs.len() {
        return false;
    }
    a.nums
        .iter()
        .zip(&b.nums)
        .all(|(x, y)| x.to_bits() == y.to_bits())
        && a.strs == b.strs
}

/// Records end-of-outer snapshots and reports the earliest outer whose
/// end-state is bit-identical to the one just recorded.
#[derive(Debug, Default)]
pub struct OuterCycleDetector {
    by_hash: HashMap<u32, Vec<(usize, OuterSnapshot)>>,
}

impl OuterCycleDetector {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record the end-state of `outer`; returns the earlier outer index whose
    /// end-state equals it, or `None`.
    pub fn record(&mut self, outer: usize, snap: OuterSnapshot) -> Option<usize> {
        let bucket = self.by_hash.entry(snap.hash).or_default();
        for (j, s) in bucket.iter() {
            if snapshots_equal(s, &snap) {
                return Some(*j);
            }
        }
        bucket.push((outer, snap));
        None
    }
}

/// What one outer iteration contributed to the attempt's reported
/// bookkeeping — replayed arithmetically after a short-circuit.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OuterRecord {
    /// Inner Newton iterations (Jacobian builds) this outer performed.
    pub newton_iters: u64,
    /// Whether this outer's inner loop assigned `final_residual` / `total_iter`.
    pub inner_stop_assigned: bool,
    pub final_residual: f64,
    pub total_iter: u64,
    pub return_residual: f64,
    pub last_inner_best_res_scaled: f64,
    /// Certifying scaled residual above the bar (or NaN).
    pub above_bar: bool,
    /// Last-resort property fallbacks recorded during this outer.
    pub last_resort_delta: u64,
}

thread_local! {
    static SHORT_CIRCUIT_ENABLED: Cell<bool> = const { Cell::new(true) };
}

/// Test hook: switch the exact limit-cycle short-circuit off (to compare a
/// run against the full maxOuter grind) and back on. Not part of the public
/// API. Thread-local (like `perf` and `diagnostics`): it affects solves run on
/// the calling thread, so parallel tests cannot toggle each other's runs.
pub fn set_outer_cycle_short_circuit_enabled(on: bool) {
    SHORT_CIRCUIT_ENABLED.with(|c| c.set(on));
}

pub fn outer_cycle_short_circuit_enabled() -> bool {
    SHORT_CIRCUIT_ENABLED.with(Cell::get)
}
