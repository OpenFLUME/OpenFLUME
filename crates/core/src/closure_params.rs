//! ClosureParams — the calibration surface for PHYSICALLY-MEANINGFUL closure
//! constants.
//!
//! # What this is
//!
//! The empirical constants of the physical closure correlations (wall heat
//! transfer, wall friction) are legitimately uncertain quantities: they were
//! fit to particular experimental databases and carry scatter when applied
//! outside them. Gradient-based calibration of THESE constants against
//! experimental data is standard, defensible practice (it is what GFSSP's
//! own validation exercises effectively do by correlation selection).
//!
//! `NetworkConfig.closureParams` exposes exactly those constants, with
//! defaults equal — bit-for-bit — to the values that were previously
//! hardcoded at the evaluation sites. A config that leaves `closureParams`
//! unspecified, or specifies only defaults, produces IDENTICAL arithmetic
//! (verified by test: default-vs-unspecified solves are bit-identical).
//!
//! # What is structurally excluded, and why
//!
//! A calibration that adjusts solver NUMERICS is scientifically indefensible:
//! it would fit the integrator, not the physics. The following are
//! therefore NOT reachable from this type — there is simply no field for
//! them, and the resolver drops unknown keys, so they cannot be smuggled in:
//!
//!   - PTC constants, trust-region radii/growth, line-search parameters
//!     (solver globalization);
//!   - `hRelax` / `H_RELAX` (correlation under-relaxation across outer
//!     iterations — a convergence device; at a converged fixed point it
//!     vanishes identically);
//!   - `FALLBACK_H_FLOOR` and per-conductor fallback h (guard rails for
//!     failed property evaluations; a clamp that binds is counted in
//!     diagnostics and invalidates the gradient);
//!   - blend sharpnesses / smoothstep edges (tanh blends, the laminar→
//!     turbulent transition blend 2300–4000, the laminar Nu = 3.66/64-Re
//!     asymptotes — regime-boundary numerics, not correlation constants);
//!   - zero-flow thresholds (`ZERO_FLOW_THRESHOLD`), iteration caps, Newton
//!     tolerances, FD step sizes, time-stepping controls;
//!   - the quality clamp [0.01, 0.99] inside the Miropolskii evaluation
//!     (a singularity guard, not physics).
//!
//! If a reviewer asks "could the fit have touched the integrator?", the
//! answer is structural: no field exists. (In Rust, `serde` ignores unknown
//! keys on deserialisation, so the same holds for configs loaded from JSON.)
//!
//! # The one non-closure member
//!
//! `solidCpScale` is NOT a closure constant. It is a MATERIAL-PROPERTY
//! nuisance parameter: a uniform multiplier on the solid specific-heat
//! curve (or constant). It exists because the NBS line's copper alloy and
//! its low-temperature cp are unrecorded (CRTech re-analysis flags
//! "copper-alloy heat capacity unknown" as a dominant unknown), and the
//! chilldown-time observable is wall-enthalpy-limited (sensitivity
//! s_cp ≈ +0.7…+1.05). It is plumbed through the same object for mechanical
//! convenience and is labeled here, in the schema, and in every calibration
//! report as a material property, never as a closure.

use crate::js_compat::js_number_to_string;
use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// Correlation parameter groups
// ---------------------------------------------------------------------------

/// Dittus–Boelter single-phase forced convection:
/// `Nu = leadingCoefficient · Re^reynoldsExponent · Pr^prandtlExponent`
/// (the heating exponent 0.4 is used uniformly in this codebase).
/// Published values: 0.023 / 0.8 / 0.4 (Dittus & Boelter 1930, as
/// reprinted in standard texts; Colburn analogue 0.023/0.8/1/3).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DittusBoelterClosureParams {
    pub leading_coefficient: f64,
    pub reynolds_exponent: f64,
    pub prandtl_exponent: f64,
}

/// Miropolskii (1963) dispersed-flow film boiling, as implemented from
/// Cross, Majumdar et al., J. Spacecraft & Rockets 39(2), 2002 (the
/// correlation GFSSP uses for cryogenic chilldown):
///
/// ```text
/// Nu = leadingCoefficient
///      · [Re_g·(x + (ρg/ρf)(1−x))]^reynoldsExponent
///      · Pr_g^prandtlExponent
///      · Y
/// Y = 1 − yCoefficient·(ρf/ρg − 1)^yDensityExponent·(1−x)^yQualityExponent
/// ```
///
/// Published values: 0.023 / 0.8 / 0.4 / 0.1 / 0.4 / 0.4.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MiropolskiiClosureParams {
    pub leading_coefficient: f64,
    pub reynolds_exponent: f64,
    pub prandtl_exponent: f64,
    pub y_coefficient: f64,
    pub y_density_exponent: f64,
    pub y_quality_exponent: f64,
}

/// Swamee–Jain explicit approximation of the Colebrook–White friction law
/// (Darcy factor):
/// `f = leadingCoefficient / log10( ε/(roughnessDivisor·D) + reynoldsCoefficient/Re^reynoldsExponent )²`
/// Published values: 0.25 / 3.7 / 5.74 / 0.9 (Swamee & Jain 1976).
/// (The laminar 64/Re asymptote and the 2300–4000 smoothstep blend are
/// regime numerics and are deliberately NOT exposed — see module header.)
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwameeJainClosureParams {
    pub leading_coefficient: f64,
    pub roughness_divisor: f64,
    pub reynolds_coefficient: f64,
    pub reynolds_exponent: f64,
}

// ---------------------------------------------------------------------------
// The config-facing type (all groups optional; partials merge over defaults).
// `Partial<T>` in the TS is a struct of `Option` fields here.
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DittusBoelterOverrides {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub leading_coefficient: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reynolds_exponent: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prandtl_exponent: Option<f64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MiropolskiiOverrides {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub leading_coefficient: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reynolds_exponent: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prandtl_exponent: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub y_coefficient: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub y_density_exponent: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub y_quality_exponent: Option<f64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SwameeJainOverrides {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub leading_coefficient: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub roughness_divisor: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reynolds_coefficient: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reynolds_exponent: Option<f64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ClosureParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dittus_boelter: Option<DittusBoelterOverrides>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub miropolskii: Option<MiropolskiiOverrides>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub swamee_jain: Option<SwameeJainOverrides>,
    /// MATERIAL-PROPERTY nuisance parameter (NOT a closure): uniform
    /// multiplier on every solid node's specific heat (constant cp values and
    /// T-dependent cp curves alike; k is untouched). Default 1.
    /// Represents the unrecorded copper-alloy heat capacity of the NBS line
    /// relative to the NIST OFHC reference curve.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub solid_cp_scale: Option<f64>,
}

/// Fully-resolved form carried by the solver context (no optionals).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedClosureParams {
    pub dittus_boelter: DittusBoelterClosureParams,
    pub miropolskii: MiropolskiiClosureParams,
    pub swamee_jain: SwameeJainClosureParams,
    pub solid_cp_scale: f64,
}

/// The published constants — EXACTLY the values hardcoded at the evaluation
/// sites before this type existed. Do not change these: they are the
/// bit-identity anchor for every pre-closure config and every golden test.
pub const DEFAULT_CLOSURE_PARAMS: ResolvedClosureParams = ResolvedClosureParams {
    dittus_boelter: DittusBoelterClosureParams {
        leading_coefficient: 0.023,
        reynolds_exponent: 0.8,
        prandtl_exponent: 0.4,
    },
    miropolskii: MiropolskiiClosureParams {
        leading_coefficient: 0.023,
        reynolds_exponent: 0.8,
        prandtl_exponent: 0.4,
        y_coefficient: 0.1,
        y_density_exponent: 0.4,
        y_quality_exponent: 0.4,
    },
    swamee_jain: SwameeJainClosureParams {
        leading_coefficient: 0.25,
        roughness_divisor: 3.7,
        reynolds_coefficient: 5.74,
        reynolds_exponent: 0.9,
    },
    solid_cp_scale: 1.0,
};

impl Default for ResolvedClosureParams {
    fn default() -> Self {
        DEFAULT_CLOSURE_PARAMS
    }
}

/// Merge user partials over the published defaults. Only fields that exist in
/// the group are merged — there is no way to name anything else (see module
/// header). Absent (`None`) values keep the default.
pub fn resolve_closure_params(p: Option<&ClosureParams>) -> ResolvedClosureParams {
    let Some(p) = p else {
        return DEFAULT_CLOSURE_PARAMS;
    };
    let d = &DEFAULT_CLOSURE_PARAMS;
    let db = p.dittus_boelter.unwrap_or_default();
    let mi = p.miropolskii.unwrap_or_default();
    let sj = p.swamee_jain.unwrap_or_default();
    ResolvedClosureParams {
        dittus_boelter: DittusBoelterClosureParams {
            leading_coefficient: db
                .leading_coefficient
                .unwrap_or(d.dittus_boelter.leading_coefficient),
            reynolds_exponent: db
                .reynolds_exponent
                .unwrap_or(d.dittus_boelter.reynolds_exponent),
            prandtl_exponent: db
                .prandtl_exponent
                .unwrap_or(d.dittus_boelter.prandtl_exponent),
        },
        miropolskii: MiropolskiiClosureParams {
            leading_coefficient: mi
                .leading_coefficient
                .unwrap_or(d.miropolskii.leading_coefficient),
            reynolds_exponent: mi
                .reynolds_exponent
                .unwrap_or(d.miropolskii.reynolds_exponent),
            prandtl_exponent: mi
                .prandtl_exponent
                .unwrap_or(d.miropolskii.prandtl_exponent),
            y_coefficient: mi.y_coefficient.unwrap_or(d.miropolskii.y_coefficient),
            y_density_exponent: mi
                .y_density_exponent
                .unwrap_or(d.miropolskii.y_density_exponent),
            y_quality_exponent: mi
                .y_quality_exponent
                .unwrap_or(d.miropolskii.y_quality_exponent),
        },
        swamee_jain: SwameeJainClosureParams {
            leading_coefficient: sj
                .leading_coefficient
                .unwrap_or(d.swamee_jain.leading_coefficient),
            roughness_divisor: sj
                .roughness_divisor
                .unwrap_or(d.swamee_jain.roughness_divisor),
            reynolds_coefficient: sj
                .reynolds_coefficient
                .unwrap_or(d.swamee_jain.reynolds_coefficient),
            reynolds_exponent: sj
                .reynolds_exponent
                .unwrap_or(d.swamee_jain.reynolds_exponent),
        },
        solid_cp_scale: p.solid_cp_scale.unwrap_or(d.solid_cp_scale),
    }
}

/// Validation for network validation. Returns error strings (empty = valid).
pub fn validate_closure_params(p: &ClosureParams) -> Vec<String> {
    let mut errs: Vec<String> = Vec::new();
    check_all(p, &mut errs);
    errs
}

enum Check {
    Positive,
    Finite,
    NonNegative,
}

fn check_all(p: &ClosureParams, errs: &mut Vec<String>) {
    let mut run = |v: Option<f64>, name: &str, check: Check| {
        let Some(v) = v else { return };
        let got = js_number_to_string(v);
        match check {
            Check::Positive => {
                if !(v.is_finite() && v > 0.0) {
                    errs.push(format!(
                        "closureParams.{name} must be a positive finite number (got {got})"
                    ));
                }
            }
            Check::Finite => {
                if !v.is_finite() {
                    errs.push(format!("closureParams.{name} must be finite (got {got})"));
                }
            }
            Check::NonNegative => {
                if !(v.is_finite() && v >= 0.0) {
                    errs.push(format!(
                        "closureParams.{name} must be a non-negative finite number (got {got})"
                    ));
                }
            }
        }
    };
    let db = p.dittus_boelter.unwrap_or_default();
    let mi = p.miropolskii.unwrap_or_default();
    let sj = p.swamee_jain.unwrap_or_default();
    run(
        db.leading_coefficient,
        "dittusBoelter.leadingCoefficient",
        Check::Positive,
    );
    run(
        db.reynolds_exponent,
        "dittusBoelter.reynoldsExponent",
        Check::Finite,
    );
    run(
        db.prandtl_exponent,
        "dittusBoelter.prandtlExponent",
        Check::Finite,
    );
    run(
        mi.leading_coefficient,
        "miropolskii.leadingCoefficient",
        Check::Positive,
    );
    run(
        mi.reynolds_exponent,
        "miropolskii.reynoldsExponent",
        Check::Finite,
    );
    run(
        mi.prandtl_exponent,
        "miropolskii.prandtlExponent",
        Check::Finite,
    );
    // yCoefficient = 0 is physically admissible (degenerates Y to 1).
    run(
        mi.y_coefficient,
        "miropolskii.yCoefficient",
        Check::NonNegative,
    );
    run(
        mi.y_density_exponent,
        "miropolskii.yDensityExponent",
        Check::Finite,
    );
    run(
        mi.y_quality_exponent,
        "miropolskii.yQualityExponent",
        Check::Finite,
    );
    run(
        sj.leading_coefficient,
        "swameeJain.leadingCoefficient",
        Check::Positive,
    );
    run(
        sj.roughness_divisor,
        "swameeJain.roughnessDivisor",
        Check::Positive,
    );
    run(
        sj.reynolds_coefficient,
        "swameeJain.reynoldsCoefficient",
        Check::Positive,
    );
    run(
        sj.reynolds_exponent,
        "swameeJain.reynoldsExponent",
        Check::Finite,
    );
    run(p.solid_cp_scale, "solidCpScale", Check::Positive);
}
