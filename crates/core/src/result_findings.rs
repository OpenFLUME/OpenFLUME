//! Deterministic reading of a solved result.
//!
//! Port of `resultFindings.ts`. The companion to `model_advisor`: that one
//! inspects a model before it runs, this one inspects the answer afterwards.
//! Both are pure rules with stated reasons — no heuristics that cannot be
//! explained, no scoring, nothing that changes between runs of the same
//! numbers.
//!
//! A finding is something a reviewer would circle: the loss that dominates the
//! system, a branch flowing backwards, a near-sonic component, mass that does
//! not balance at a junction. Each carries the elements it is about, so the UI
//! can click straight to them, exactly as the readiness checks do.
//!
//! Convergence and staleness are deliberately NOT findings: those are run
//! metadata and the toolbar and run strip already report them.

use serde::{Deserialize, Serialize};

use crate::js_compat::{js_number_to_string, js_round};
use crate::schema::BranchId;
use crate::schema::{NetworkConfig, NodeKind, SteadyResult, TransientResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FindingSeverity {
    Info,
    Warn,
    Error,
}

impl FindingSeverity {
    fn rank(self) -> u8 {
        match self {
            FindingSeverity::Error => 0,
            FindingSeverity::Warn => 1,
            FindingSeverity::Info => 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FindingTargetKind {
    Node,
    Branch,
    SolidNode,
    Conductor,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FindingTarget {
    pub kind: FindingTargetKind,
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResultFinding {
    pub id: String,
    pub severity: FindingSeverity,
    /// Short headline, e.g. "Dominant loss".
    pub label: String,
    /// One line naming the numbers behind it.
    pub detail: String,
    pub targets: Vec<FindingTarget>,
}

/// A solved result of either mode.
#[derive(Debug, Clone, Copy)]
pub enum ResultRef<'a> {
    Steady(&'a SteadyResult),
    Transient(&'a TransientResult),
}

impl<'a> From<&'a SteadyResult> for ResultRef<'a> {
    fn from(r: &'a SteadyResult) -> Self {
        ResultRef::Steady(r)
    }
}

impl<'a> From<&'a TransientResult> for ResultRef<'a> {
    fn from(r: &'a TransientResult) -> Self {
        ResultRef::Transient(r)
    }
}

/// Mach at or above this is transonic enough to warrant a look.
const NEAR_SONIC: f64 = 0.8;
/// A junction imbalance beyond this fraction of its throughput is suspect.
const IMBALANCE_FRACTION: f64 = 0.01;
/// "Dominant" needs both tests: at least half the total loss AND at least twice
/// the runner-up. An even 50/50 split across two components clears the share
/// bar while being the very opposite of dominant.
const DOMINANT_SHARE: f64 = 0.5;
const DOMINANT_MARGIN: f64 = 2.0;
const EPS: f64 = 1e-12;

#[derive(Clone, Copy)]
enum Field {
    Mdot,
    Mach,
    DP,
}

/// Last finite sample of a history.
fn last_finite(values: &[f64]) -> Option<f64> {
    values.iter().rev().copied().find(|v| v.is_finite())
}

/// Steady scalar, or the last finite sample of a transient history.
fn branch_scalar(result: ResultRef<'_>, id: &BranchId, field: Field) -> Option<f64> {
    match result {
        ResultRef::Steady(r) => {
            let b = r.branches.get(id)?;
            let v = match field {
                Field::Mdot => Some(b.mdot),
                Field::Mach => b.mach,
                Field::DP => Some(b.d_p),
            }?;
            v.is_finite().then_some(v)
        }
        ResultRef::Transient(r) => {
            let b = r.branches.get(id)?;
            match field {
                Field::Mdot => last_finite(&b.mdot),
                Field::Mach => b.flow.mach.as_deref().and_then(last_finite),
                Field::DP => b.flow.d_p.as_deref().and_then(last_finite),
            }
        }
    }
}

/// JS `x.toExponential(f)` digits, as `(mantissa_digits, exponent)` with the
/// JS tie rule ("if there are two such n, pick the larger n"; the sign is
/// handled first, so ties round away from zero) — Rust's `{:e}` rounds ties to
/// even. `x` must be finite and non-zero.
fn exponential_digits(x: f64, fraction_digits: usize) -> (String, i32) {
    let ax = x.abs();
    let standard = format!("{ax:.fraction_digits$e}");
    // Exact expansion to detect a tie: digit f+1 is '5' and everything after
    // is zero (a double that is not exactly the midpoint cannot look like this
    // for 40 more digits).
    let wide = format!("{ax:.prec$e}", prec = fraction_digits + 40);
    let (wide_mant, _) = wide.split_once('e').expect("exponential format");
    let wide_digits: String = wide_mant.chars().filter(char::is_ascii_digit).collect();
    let tail = &wide_digits[fraction_digits + 1..];
    let is_tie = tail.starts_with('5') && tail[1..].bytes().all(|b| b == b'0');
    let (mant, exp) = if is_tie {
        // Round the kept digits up by one (carry may bump the exponent).
        let mut digits: Vec<u8> = wide_digits.as_bytes()[..=fraction_digits].to_vec();
        let (_, wide_exp) = wide.split_once('e').expect("exponential format");
        let mut exp: i32 = wide_exp.parse().expect("exponent");
        let mut i = digits.len();
        loop {
            if i == 0 {
                digits.insert(0, b'1');
                digits.pop();
                exp += 1;
                break;
            }
            i -= 1;
            if digits[i] == b'9' {
                digits[i] = b'0';
            } else {
                digits[i] += 1;
                break;
            }
        }
        (String::from_utf8(digits).expect("ascii digits"), exp)
    } else {
        let (m, e) = standard.split_once('e').expect("exponential format");
        (
            m.chars().filter(char::is_ascii_digit).collect(),
            e.parse().expect("exponent"),
        )
    };
    (mant, exp)
}

/// `Number(value.toPrecision(digits))`'s value: `value` rounded to `digits`
/// significant digits with the JS tie rule.
fn round_to_significant(value: f64, digits: usize) -> f64 {
    if value == 0.0 {
        return value;
    }
    let (mant, exp) = exponential_digits(value, digits - 1);
    let text = format!(
        "{}{}.{}e{exp}",
        if value < 0.0 { "-" } else { "" },
        &mant[..1],
        &mant[1..]
    );
    text.parse().expect("rounded decimal parses")
}

/// JS `value.toExponential(fraction_digits)` (`1.23e-4`, `1.23e+6`).
fn to_exponential(value: f64, fraction_digits: usize) -> String {
    if value == 0.0 {
        return format!(
            "0{}e+0",
            if fraction_digits > 0 {
                format!(".{}", "0".repeat(fraction_digits))
            } else {
                String::new()
            }
        );
    }
    let (mant, exp) = exponential_digits(value, fraction_digits);
    let frac = if mant.len() > 1 {
        format!(".{}", &mant[1..])
    } else {
        String::new()
    };
    format!(
        "{}{}{frac}e{}{}",
        if value < 0.0 { "-" } else { "" },
        &mant[..1],
        if exp < 0 { "-" } else { "+" },
        exp.abs()
    )
}

/// Compact number formatting for finding details: 3 significant digits,
/// exponent form outside `[1e-3, 1e6)`, `—` for non-finite values.
fn fmt(value: f64, digits: usize) -> String {
    if !value.is_finite() {
        return "—".to_string();
    }
    let abs = value.abs();
    if abs != 0.0 && !(1e-3..1e6).contains(&abs) {
        return to_exponential(value, digits - 1);
    }
    js_number_to_string(round_to_significant(value, digits))
}

fn finding(
    id: &str,
    severity: FindingSeverity,
    label: &str,
    detail: String,
    targets: Vec<FindingTarget>,
) -> ResultFinding {
    ResultFinding {
        id: id.to_string(),
        severity,
        label: label.to_string(),
        detail,
        targets,
    }
}

fn target(kind: FindingTargetKind, id: &str) -> FindingTarget {
    FindingTarget {
        kind,
        id: id.to_string(),
    }
}

/// Findings for one solved result, most severe first and stable within a
/// severity. `config` supplies labels and topology; the result supplies the
/// numbers. Absent input (no config or no result) yields no findings, so a
/// view that shows them never breaks.
pub fn assess_result(
    config: Option<&NetworkConfig>,
    result: Option<ResultRef<'_>>,
) -> Vec<ResultFinding> {
    let (Some(config), Some(result)) = (config, result) else {
        return Vec::new();
    };
    let mut findings: Vec<ResultFinding> = Vec::new();
    let branches = &config.branches;
    let nodes = &config.nodes;
    let at = |id: &BranchId, field: Field| branch_scalar(result, id, field);
    let label_of = |id: &str| -> String {
        match branches
            .iter()
            .find(|b| b.id == id)
            .and_then(|b| b.label.as_deref())
        {
            Some(l) if !l.is_empty() => l.to_string(),
            _ => id.to_string(),
        }
    };
    let transient = matches!(result, ResultRef::Transient(_));
    let when = if transient { " at the final step" } else { "" };

    // ── Solver advisories, verbatim: the solver knows things we do not ──
    // Only the steady result declares `warnings` (the transonic second-law
    // audit).
    if let ResultRef::Steady(r) = result {
        for (i, warning) in r.warnings.iter().flatten().enumerate() {
            findings.push(finding(
                &format!("solver-warning-{i}"),
                FindingSeverity::Warn,
                "Solver advisory",
                warning.clone(),
                Vec::new(),
            ));
        }
    }

    // ── Reverse flow ───────────────────────────────────────────────────
    let reversed: Vec<&str> = branches
        .iter()
        .filter(|b| at(&b.id, Field::Mdot).unwrap_or(0.0) < -EPS)
        .map(|b| b.id.as_str())
        .collect();
    if !reversed.is_empty() {
        let n = reversed.len();
        findings.push(finding(
            "reverse-flow",
            FindingSeverity::Info,
            "Reverse flow",
            format!(
                "{n} branch{} flow{} against the drawn direction{when}: {}{}. Legitimate in a loop; a surprise elsewhere.",
                if n == 1 { "" } else { "es" },
                if n == 1 { "s" } else { "" },
                reversed.iter().take(4).map(|id| label_of(id)).collect::<Vec<_>>().join(", "),
                if n > 4 { "…" } else { "" },
            ),
            reversed
                .iter()
                .map(|id| target(FindingTargetKind::Branch, id))
                .collect(),
        ));
    }

    // ── Near-sonic components ──────────────────────────────────────────
    let mut sonic: Vec<(&str, f64)> = branches
        .iter()
        .filter_map(|b| at(&b.id, Field::Mach).map(|m| (b.id.as_str(), m)))
        .filter(|(_, mach)| mach.abs() >= NEAR_SONIC)
        .collect();
    sonic.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()));
    if let Some(&(worst_id, worst_mach)) = sonic.first() {
        let supersonic = worst_mach.abs() >= 1.0;
        findings.push(finding(
            "near-sonic",
            if supersonic {
                FindingSeverity::Warn
            } else {
                FindingSeverity::Info
            },
            if supersonic {
                "Sonic flow"
            } else {
                "Near-sonic flow"
            },
            format!(
                "{} reaches Mach {}{when}{}. Compressible effects dominate here.",
                label_of(worst_id),
                fmt(worst_mach.abs(), 3),
                if sonic.len() > 1 {
                    format!(
                        " ({} branches at or above {})",
                        sonic.len(),
                        js_number_to_string(NEAR_SONIC)
                    )
                } else {
                    String::new()
                }
            ),
            sonic
                .iter()
                .map(|(id, _)| target(FindingTargetKind::Branch, id))
                .collect(),
        ));
    }

    // ── Dominant loss ──────────────────────────────────────────────────
    let mut losses: Vec<(&str, f64)> = branches
        .iter()
        .map(|b| (b.id.as_str(), at(&b.id, Field::DP).unwrap_or(0.0).abs()))
        .filter(|(_, dp)| *dp > EPS)
        .collect();
    losses.sort_by(|a, b| b.1.total_cmp(&a.1));
    let total_loss: f64 = losses.iter().fold(0.0, |sum, l| sum + l.1);
    if losses.len() > 1 && total_loss > EPS {
        let (top_id, top_dp) = losses[0];
        let runner_up = losses[1].1;
        let share = top_dp / total_loss;
        if share >= DOMINANT_SHARE && top_dp >= DOMINANT_MARGIN * runner_up {
            findings.push(finding(
                "dominant-loss",
                FindingSeverity::Info,
                "Dominant loss",
                format!(
                    "{} takes {}% of the network's total pressure drop ({} Pa of {} Pa). Size this component first.",
                    label_of(top_id),
                    js_number_to_string(js_round(share * 100.0)),
                    fmt(top_dp, 3),
                    fmt(total_loss, 3),
                ),
                vec![target(FindingTargetKind::Branch, top_id)],
            ));
        }
    }

    // ── Mass imbalance at internal nodes (steady only) ──────────────────
    // In steady state every internal node must conserve mass exactly; a
    // residual there means the solve settled short, not that the physics is
    // interesting. Transient nodes legitimately accumulate.
    if !transient {
        struct Imbalance<'a> {
            id: &'a str,
            net: f64,
            through: f64,
        }
        let mut worst: Vec<Imbalance<'_>> = Vec::new();
        for node in nodes {
            if node.node_type != NodeKind::Internal {
                continue;
            }
            let (mut net, mut through) = (0.0, 0.0);
            for branch in branches {
                let Some(mdot) = at(&branch.id, Field::Mdot) else {
                    continue;
                };
                if branch.to == node.id {
                    net += mdot;
                    through += mdot.abs();
                }
                if branch.from == node.id {
                    net -= mdot;
                    through += mdot.abs();
                }
            }
            if through <= EPS {
                continue;
            }
            if net.abs() / through > IMBALANCE_FRACTION {
                worst.push(Imbalance {
                    id: node.id.as_str(),
                    net,
                    through,
                });
            }
        }
        worst.sort_by(|a, b| {
            (b.net / b.through)
                .abs()
                .total_cmp(&(a.net / a.through).abs())
        });
        if let Some(top) = worst.first() {
            findings.push(finding(
                "mass-imbalance",
                FindingSeverity::Error,
                "Mass does not balance",
                format!(
                    "{} carries a net {} kg/s against {} kg/s through it ({}%). Tighten the tolerance or check the boundary conditions before trusting these numbers.",
                    top.id,
                    fmt(top.net, 3),
                    fmt(top.through, 3),
                    js_number_to_string(js_round(top.net.abs() / top.through * 100.0)),
                ),
                worst
                    .iter()
                    .map(|w| target(FindingTargetKind::Node, w.id))
                    .collect(),
            ));
        }
    }

    // Stable: errors first, then warnings, then info.
    findings.sort_by_key(|f| f.severity.rank());
    findings
}
