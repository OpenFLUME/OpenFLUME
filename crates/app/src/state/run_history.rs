//! Run records and baseline comparison (port of `runHistory.ts`).
//!
//! Every completed run appends an immutable [`RunRecord`] to a ring buffer (the
//! last [`RUN_HISTORY_CAP`] **per variant**).  A record snapshots the EXACT
//! config that was solved plus its result, labelled with the stable FNV config
//! hash and a timestamp.  Running again never destroys prior records; editing
//! the model marks the displayed result stale but leaves history untouched.
//!
//! Any record can be pinned as the comparison baseline when it is compatible
//! with the displayed run: same solve mode and enough shared element ids to make
//! deltas and overlays meaningful.  Baselines may come from a DIFFERENT variant —
//! comparing variants is the point of having them.
//!
//! The serialised form is the TypeScript app's `RunRecord`, so `.runs.json`
//! sidecars move between the two builds.

use std::collections::HashSet;
use std::sync::Arc;

use openflume_core::js_compat::js_number_to_string;
use openflume_core::schema::NetworkConfig;
use serde::{Deserialize, Serialize};

use super::channels::ResultMode;
use super::convergence_diary::RunDiary;
use super::js_fmt::to_exponential;
use super::provenance::config_hash;
use super::solve::SolveOutput;

/// Ring-buffer capacity, applied PER VARIANT so a busy variant cannot evict
/// another's history.
pub const RUN_HISTORY_CAP: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RunMode {
    Steady,
    Transient,
}

impl RunMode {
    pub fn as_str(self) -> &'static str {
        match self {
            RunMode::Steady => "steady",
            RunMode::Transient => "transient",
        }
    }
    pub fn result_mode(self) -> ResultMode {
        match self {
            RunMode::Steady => ResultMode::Steady,
            RunMode::Transient => ResultMode::Transient,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunRecord {
    pub id: String,
    /// User-editable display name (default "Run N").
    pub name: String,
    /// Variant that produced the run; `None` for the Base network.
    pub variant_id: Option<String>,
    /// Epoch milliseconds.
    pub timestamp: i64,
    pub mode: RunMode,
    /// FNV-1a/64 of the canonical config JSON (stable; NOT a cryptographic hash).
    pub config_hash: String,
    /// Immutable snapshot of the solved config.
    pub config: Arc<NetworkConfig>,
    pub result: Arc<SolveOutput>,
    /// The convergence diary captured alongside the run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diary: Option<Arc<RunDiary>>,
    pub converged: bool,
    /// One-line outcome, e.g. "converged · 12 iter · res 3.20e-9".
    pub summary: String,
}

pub fn result_converged(r: &SolveOutput) -> bool {
    match r {
        SolveOutput::Steady(r) => r.converged,
        SolveOutput::Transient(r) => r.converged,
    }
}

pub fn summarize_result(result: &SolveOutput) -> String {
    let head = if result_converged(result) {
        "converged"
    } else {
        "NOT converged"
    };
    match result {
        SolveOutput::Transient(r) => format!("{head} · {} steps", r.times.len()),
        SolveOutput::Steady(r) => format!(
            "{head} · {} iter · res {}",
            r.iterations,
            to_exponential(r.residual, 2)
        ),
    }
}

fn base36(mut n: u64) -> String {
    const D: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    if n == 0 {
        return "0".into();
    }
    let mut out = Vec::new();
    while n > 0 {
        out.push(D[(n % 36) as usize]);
        n /= 36;
    }
    out.reverse();
    String::from_utf8(out).expect("ascii")
}

pub fn make_run_record(
    seq: u64,
    config: Arc<NetworkConfig>,
    result: Arc<SolveOutput>,
    now: i64,
    diary: Option<RunDiary>,
    variant_id: Option<String>,
) -> RunRecord {
    RunRecord {
        id: format!("run-{}-{seq}", base36(now.max(0) as u64)),
        name: format!("Run {seq}"),
        variant_id,
        timestamp: now,
        mode: match *result {
            SolveOutput::Transient(_) => RunMode::Transient,
            SolveOutput::Steady(_) => RunMode::Steady,
        },
        config_hash: config_hash(&config),
        converged: result_converged(&result),
        summary: summarize_result(&result),
        config,
        result,
        diary: diary.map(Arc::new),
    }
}

struct IdSets {
    nodes: HashSet<String>,
    branches: HashSet<String>,
}

fn result_id_sets(r: &SolveOutput) -> IdSets {
    match r {
        SolveOutput::Steady(r) => IdSets {
            nodes: r.nodes.keys().map(ToString::to_string).collect(),
            branches: r.branches.keys().map(ToString::to_string).collect(),
        },
        SolveOutput::Transient(r) => IdSets {
            nodes: r.nodes.keys().map(ToString::to_string).collect(),
            branches: r.branches.keys().map(ToString::to_string).collect(),
        },
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunCompatibility {
    pub ok: bool,
    pub reason: Option<String>,
}

fn incompatible(reason: impl Into<String>) -> RunCompatibility {
    RunCompatibility {
        ok: false,
        reason: Some(reason.into()),
    }
}

/// Baseline compatibility: same mode AND a non-trivial shared element basis
/// (≥ 1 shared node, and ≥ 1 shared branch when both sides have branches).  For
/// transient runs the time basis is reconciled by interpolation at overlay time,
/// so differing grids are still compatible.
pub fn check_run_compatibility(current: &RunRecord, candidate: &RunRecord) -> RunCompatibility {
    if candidate.id == current.id {
        return incompatible("A run cannot be its own baseline");
    }
    if candidate.mode != current.mode {
        return incompatible(format!(
            "Mode mismatch ({} vs {})",
            candidate.mode.as_str(),
            current.mode.as_str()
        ));
    }
    let a = result_id_sets(&current.result);
    let b = result_id_sets(&candidate.result);
    if a.nodes.intersection(&b.nodes).next().is_none() {
        return incompatible("No shared nodes");
    }
    if !a.branches.is_empty()
        && !b.branches.is_empty()
        && a.branches.intersection(&b.branches).next().is_none()
    {
        return incompatible("No shared branches");
    }
    RunCompatibility {
        ok: true,
        reason: None,
    }
}

/// Linear interpolation of `(src_t, src_v)` onto the `dst_t` grid, clamped to the
/// end values outside the source range (used to overlay a baseline whose
/// accepted-step time grid differs).
pub fn resample_series(src_t: &[f64], src_v: &[f64], dst_t: &[f64]) -> Vec<f64> {
    let n = src_t.len();
    if n == 0 || src_v.is_empty() {
        return vec![0.0; dst_t.len()];
    }
    if n == 1 {
        return vec![src_v[0]; dst_t.len()];
    }
    let mut out = Vec::with_capacity(dst_t.len());
    let mut j = 0;
    for &t in dst_t {
        if t <= src_t[0] {
            out.push(src_v[0]);
            continue;
        }
        if t >= src_t[n - 1] {
            out.push(src_v[n - 1]);
            continue;
        }
        while j < n - 2 && src_t[j + 1] < t {
            j += 1;
        }
        let (t0, t1, v0, v1) = (src_t[j], src_t[j + 1], src_v[j], src_v[j + 1]);
        let f = if t1 > t0 { (t - t0) / (t1 - t0) } else { 0.0 };
        out.push(v0 + f * (v1 - v0));
    }
    out
}

/// True when two time grids are elementwise identical (skip resampling).
pub fn same_time_grid(a: &[f64], b: &[f64]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x == y)
}

/// "run-1 (3 steps)" style detail for the run title: iterations or steps.
pub fn run_detail(r: &SolveOutput) -> String {
    match r {
        SolveOutput::Steady(r) => format!("{} iter", r.iterations),
        SolveOutput::Transient(r) => format!("{} steps", js_number_to_string(r.times.len() as f64)),
    }
}
